// The FT2 decoder for the page's worker (embind). The decoder's sources (src/) keep their state in globals, as the
// program they're from does with its one FT2 thread: one instance of the module is one receiver, and carries what it
// heard from one window to the next.
//
// Copyright (C) 2026 madpsy. GPL-3.0-or-later.
#include <emscripten/bind.h>
#include <emscripten/val.h>
#include <time.h>

#include <algorithm>
#include <cmath>
#include <string>
#include <vector>

#include "Detector/FtxApStorico.hpp"

extern "C" {
void ftx_ft2_async_decode_stage7_c(short const* iwave, int* nqsoprogress, int* nfqso, int* nfa, int* nfb, int* ndepth,
                                   int* ncontest, char const* mycall, char const* hiscall, int* snrs, float* dts,
                                   float* freqs, int* naps, float* quals, signed char* bits77, char* decodeds,
                                   int* nout);
void ftx_ft2_stage7_clravg_c();
void ftx_ft2_set_async_expected_c(float f, int lo, int hi);
}
void hl2trx_set_hash_calls(std::vector<std::string> const& calls);  // (FtxFt2Stage7.cpp)

namespace {
constexpr int kSamples = 45000;  // 3.75 s at 12 kHz
constexpr int kLines = 100;
constexpr int kChars = 37;
long long g_ms = 0;  // the decoder's clock: when the window ends
}  // namespace

// What was heard two periods ago is looked for again by the clock. A window is decoded some time after it ended, later
// on a slow machine: the decoder's clock is the audio's. (In the place of the C library's own.)
extern "C" int clock_gettime(clockid_t, struct timespec* t) {
    t->tv_sec = g_ms / 1000;
    t->tv_nsec = (g_ms % 1000) * 1000000L;
    return 0;
}

using emscripten::val;

namespace {

std::string field(std::string s) {
    s.resize(12, ' ');
    return s;
}

// samples: a Float32Array (-1..1) of the window, 45,000 of them (fewer: silence after them). options: time (ms, UTC,
// of the window's end), depth (1-3), freqLow, freqHigh, rxFreq (Hz), myCall, hisCall, qsoProgress (0-5), and expect
// {freq, from, to}, where and when (s in the window) an answer is due; hashCalls, calls known already (compound and
// special ones, sent as a hash in most messages: one with a hash nobody knows isn't decoded). Returns [{snr, dt, freq, message,
// lowConfidence, ap, quality}], dt the signal's start in the window in seconds less 0.5.
val decode(const val& samples, const val& o) {
    auto num = [&](const char* k, double d) {
        const val v = o[k];
        return v.isNumber() ? v.as<double>() : d;
    };
    auto text = [&](const char* k) {
        const val v = o[k];
        return v.isString() ? v.as<std::string>() : std::string();
    };
    g_ms = static_cast<long long>(num("time", static_cast<double>(g_ms)));
    int progress = std::clamp(static_cast<int>(num("qsoProgress", 0)), 0, 5);
    int nfqso = std::clamp(static_cast<int>(num("rxFreq", 1500)), 0, 5000);
    int nfa = std::clamp(static_cast<int>(num("freqLow", 200)), 0, 5000);
    int nfb = std::max(nfa + 50, std::clamp(static_cast<int>(num("freqHigh", 4000)), 0, 5000));
    int depth = std::clamp(static_cast<int>(num("depth", 3)), 1, 3);
    int contest = 0;
    const std::string my = field(text("myCall")), his = field(text("hisCall"));
    const val e = o["expect"];
    if (!e.isUndefined() && !e.isNull()) {
        // (in the decoder's 1333.33 samples a second, within what it can search)
        const int lo = std::max(-688, static_cast<int>(std::floor(e["from"].as<double>() * 1333.33)));
        const int hi = std::min(2024, static_cast<int>(std::ceil(e["to"].as<double>() * 1333.33)));
        ftx_ft2_set_async_expected_c(e["freq"].as<float>(), lo, hi);
    }
    const val known = o["hashCalls"];
    hl2trx_set_hash_calls(known.isArray() ? emscripten::vecFromJSArray<std::string>(known) : std::vector<std::string>());
    // 16-bit samples, as the program has them from the sound card.
    std::vector<float> f = emscripten::convertJSArrayToNumberVector<float>(samples);
    f.resize(kSamples, 0.0f);
    std::vector<short> w(kSamples);
    for (int i = 0; i < kSamples; ++i) {
        const float x = f[i] * 32768.0f;
        w[i] = x >= 32767.0f ? 32767 : x <= -32768.0f ? -32768 : x == x ? static_cast<short>(std::lrint(x)) : 0;
    }
    std::vector<int> snr(kLines), nap(kLines);
    std::vector<float> dt(kLines), freq(kLines), qual(kLines);
    std::vector<signed char> bits(kLines * 77);
    std::string dec(kLines * kChars, ' ');
    int n = 0;
    ftx_ft2_async_decode_stage7_c(w.data(), &progress, &nfqso, &nfa, &nfb, &depth, &contest, my.data(), his.data(),
                                  snr.data(), dt.data(), freq.data(), nap.data(), qual.data(), bits.data(), dec.data(),
                                  &n);
    ftx_ft2_set_async_expected_c(0.0f, 0, -1);
    val out = val::array();
    for (int i = 0; i < std::min(n, kLines); ++i) {
        std::string m = dec.substr(static_cast<size_t>(i) * kChars, kChars);
        while (!m.empty() && (m.back() == ' ' || m.back() == '\0')) m.pop_back();
        val v = val::object();
        v.set("snr", snr[i]);
        v.set("dt", dt[i]);
        v.set("freq", freq[i]);
        v.set("message", m);
        v.set("lowConfidence", nap[i] != 0 && qual[i] < 0.17f);
        v.set("ap", nap[i]);
        v.set("quality", qual[i]);
        out.call<void>("push", v);
    }
    return out;
}

// Forgets everything heard: another band, or a break in the audio.
void reset() {
    ftx_ft2_stage7_clravg_c();
    decodium::apstorico::azzera();
}

}  // namespace

EMSCRIPTEN_BINDINGS(hl2_ft2) {
    emscripten::function("decode", &decode);
    emscripten::function("reset", &reset);
}
