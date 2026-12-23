// Tests of the wideband receiver's buffer and filters. "wideband_test D": the filters for one sample in D only;
// "quick": all but the filters; "bench": what they cost.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "stdout.h"
#include "wideband.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <complex>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <thread>
#include <vector>

#define CHECK(x) do { if (!(x)) { printf("FAILED line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

constexpr double FS = 76.8e6;
using cd = std::complex<double>;

// a real tone's level in the output `at` Hz from the centre, dB from the tone's own, and its phase against its tick
struct Level { double db, phase; };
static Level level(int d, double centre, double tone, double at, uint64_t start = 0) {
    WideChain c;
    c.set(d, centre, 0);
    const double amp = 0.9;
    std::vector<int16_t> x(WideChain::BLOCK);
    const int skip = 1 + d / 8, blocks = skip + std::max(3, d / 2);
    cd z = 0, turn = std::polar(1.0, 2 * M_PI * tone / FS);
    cd sum = 0;
    double w = 0;
    size_t n = 0;
    const size_t total = size_t(blocks - skip) * c.out();
    for (int b = 0; b < blocks; b++) {
        const uint64_t t0 = start + uint64_t(b) * WideChain::BLOCK;
        z = std::polar(amp * 32767, 2 * M_PI * std::remainder(tone / FS * double(t0), 1.0));
        for (size_t k = 0; k < x.size(); k++, z *= turn) x[k] = int16_t(std::lround(z.real()));
        const float *i, *q;
        c.run(x.data(), t0, &i, &q);
        if (b < skip) continue;
        const uint64_t t1 = c.first(t0);
        for (size_t k = 0; k < c.out(); k++, n++) {
            const double h = 0.42 - 0.5 * std::cos(2 * M_PI * (double(n) + 0.5) / double(total)) + 0.08 * std::cos(4 * M_PI * (double(n) + 0.5) / double(total));
            const double p = 2 * M_PI * std::remainder(at / FS * double(t1 + k * uint64_t(d)), 1.0);
            sum += h * cd(i[k], q[k]) * std::polar(1.0, -p);
            w += h;
        }
    }
    sum /= w * amp * 32767 / 32768;
    return {20 * std::log10(std::abs(sum) + 1e-12), std::arg(sum)};
}

static void filters(int only) {
    for (int d : WIDE_D) {
        if (only && d != only) continue;
        const double rate = FS / d, flat = d == 2 ? WIDE_FLAT / 2 : 0.4 * rate;
        for (double centre : {5.2e6, 14.1e6, 19.2e6, 33.3e6}) {
            if (d == 2 ? centre != WIDE_CENTRE : centre - flat < 1e6 || centre + flat > 37e6) continue;
            double lo = 0, hi = -200, img = -200;
            for (double u : {-1.0, -0.93, -0.5, -0.013, 0.27, 0.74, 1.0}) {
                const double f = centre + u * flat, off = f - centre;
                const Level g = level(d, centre, f, off, 123456 * 4);
                lo = std::min(lo, g.db);
                hi = std::max(hi, g.db);
                CHECK(std::fabs(g.phase) < 1e-3);       // the tone's own phase at the tick, less the oscillator's
                // everything that folds onto it: the outputs' aliases, from both sides of zero
                for (int k = -d / 2; k <= d / 2; k++) {
                    const double real = f + k * rate;
                    for (double t : {real, -real}) {
                        if (t <= 0 || t >= FS / 2 || std::fabs(t - f) < 1 || std::fabs(t - f) < 1e-3 * rate) continue;
                        // (at the ends of the band the ADC's own spectrum meets its image: no filter parts them)
                        img = std::max(img, level(d, centre, t, off, 0).db);
                    }
                }
            }
            printf("%5.1f MS/s at %4.1f MHz: flat within %.3f dB, everything folding in %.1f dB down\n", rate / 1e6, centre / 1e6, hi - lo, -img);
            CHECK(hi < 0.02 && lo > -0.02);
            CHECK(img < -70);
        }
    }
}

// changes of tuning: the samples go on, each phase still its tick's
static void retuned() {
    WideChain c;
    c.set(8, 14e6, 0);
    std::vector<int16_t> x(WideChain::BLOCK);
    const double tone = 14.5e6;
    double centre = 14e6;
    for (int b = 0; b < 40; b++) {
        if (b == 20) { centre = 15.3e6; c.set(8, centre, 0); }
        const uint64_t t0 = (uint64_t(1) << 47) + uint64_t(b) * WideChain::BLOCK;
        // (tone / FS: 145 / 768, so that the phase is exact at any tick)
        for (size_t k = 0; k < x.size(); k++) x[k] = int16_t(std::lround(20000 * std::cos(2 * M_PI * double((t0 + k) * 145 % 768) / 768)));
        const float *i, *q;
        c.run(x.data(), t0, &i, &q);
        if (b < 3 || (b >= 20 && b < 23)) continue;
        for (size_t k = 0; k < c.out(); k += 37) {
            const uint64_t t = c.first(t0) + 8 * k;
            const long long num = std::llround((tone - centre) / 1e5);      // (in 1/768 turns a tick)
            const double p = 2 * M_PI * double((long long) (t % 768) * num % 768) / 768;
            CHECK(std::fabs(std::abs(cd(i[k], q[k])) - 20000 / 32768.0) < 1e-3);
            // (at 2^47 ticks, 21 days, a double's last place of the frequency is some thousandths of a radian)
            CHECK(std::fabs(std::remainder(std::arg(cd(i[k], q[k])) - p, 2 * M_PI)) < 2e-2);
        }
    }
}

static std::vector<uint8_t> words(int bits, int first) {
    const int n = wb_block_samples(bits);
    std::vector<uint32_t> w(size_t(wb_block_words(bits)));
    for (int k = 0; k < n; k++) {
        const uint32_t v = uint32_t((first + k) & ((1 << bits) - 1));
        for (int j = 0; j < bits; j++) if (v >> (bits - 1 - j) & 1) w[size_t((k * bits + j) / 32)] |= 1u << (31 - (k * bits + j) % 32);
    }
    std::vector<uint8_t> b(w.size() * 4);
    std::memcpy(b.data(), w.data(), b.size());
    return b;
}

static void ring() {
    for (int bits : {8, 10, 11, 12}) {
        const int n = wb_block_samples(bits), nw = wb_block_words(bits);
        WideRing r(1 << 14);
        CHECK(r.ready() == 0);
        uint64_t in = 0, out = 0;
        const uint64_t T = 5000;
        const auto put = [&](int64_t gap) {
            in += gap > 0 ? uint64_t(gap) : 0;
            const auto w = words(bits, int(in));
            r.put(T + in, gap, w.data(), nw, bits);
            in += uint64_t(n);
        };
        // over the ring's end many times: every sample in its place
        put(-1);
        for (int k = 0; k < 200; k++) {
            put(0);
            while (r.ready() >= 1000) {
                CHECK(r.tick() == T + out);
                const int16_t *p = r.at(1000);
                for (int j = 0; j < 1000; j++) CHECK(p[j] == int16_t(((out + uint64_t(j)) & uint64_t((1 << bits) - 1)) << (16 - bits)));
                r.take(1000);
                out += 1000;
            }
        }
        // a gap: zeros, and the ticks go on
        const uint64_t before = in;
        put(3 * n);
        while (r.ready()) {
            const int16_t *p = r.at(1);
            const bool gap = out >= before && out < before + uint64_t(3 * n);
            CHECK(r.tick() == T + out && *p == (gap ? 0 : int16_t((out & uint64_t((1 << bits) - 1)) << (16 - bits))));
            r.take(1);
            out++;
        }
        CHECK(out == in);
        // a break: a new run, its own ticks; what is left of the old one is given up when it is short
        const uint64_t run = r.run();
        put(0);
        in += 77777;
        put(-1);
        CHECK(r.ready() == size_t(n) && r.run() != run && r.tick() == T + in - uint64_t(n));
        r.take(r.ready());
        // the reader too slow: told once, then on from the newest
        while (!r.over()) put(0);
        put(0);
        r.want(1);
        CHECK(r.wake() && !r.wake());
        r.skip_all();
        CHECK(!r.over() && r.ready() == 0);
        put(0);
        CHECK(r.ready() == size_t(n) && r.tick() == T + in - uint64_t(n));
        // waiting
        r.take(r.ready());
        r.want(size_t(n) + 1);
        CHECK(!r.wake());
        put(0);
        CHECK(!r.wake());
        put(0);
        CHECK(r.wake() && !r.wake());
    }
}

// a writer and a reader in threads of their own, with gaps, breaks and a reader that falls behind: every sample still has
// its tick (its value is the tick's low bits)
static void threads() {
    WideRing r(1 << 14);
    std::atomic<bool> stop{false};
    const auto w = words(11, 0);                // (block starts are multiples of 2048: a sample's value is known)
    std::thread rx([&] {
        uint64_t t = 1 << 20;
        for (int k = 0; !stop; k++, t += 2048) {
            // (every other block is missing: 1024 zeros)
            r.put(t, k == 0 || k % 97 == 0 ? -1 : 1024, w.data(), wb_block_words(11), 11);
            if (r.wake() || k % 7 == 0) std::this_thread::yield();
            if (k % 97 == 96) t += 40960;
        }
    });
    uint64_t runs = 0, got = 0, last = 0, overs = 0, seen = ~uint64_t(0);
    const auto t0 = std::chrono::steady_clock::now();
    while (runs < 200 || got < 3000000 || overs < 5) {
        CHECK(std::chrono::steady_clock::now() - t0 < std::chrono::seconds(40));
        if (r.over()) { r.skip_all(); overs++; continue; }
        const size_t n = std::min<size_t>(r.ready(), 1000);
        if (!n) { r.want(1000); std::this_thread::yield(); r.want(0); continue; }
        if (r.run() != seen) { seen = r.run(); runs++; }
        const uint64_t t = r.tick();
        CHECK(t >= last);
        const int16_t *p = r.at(n);
        for (size_t k = 0; k < n; k++) CHECK(p[k] == ((t + k) & 1024 ? 0 : int16_t(((t + k) & 1023) << 5)));
        r.take(n);
        got += n;
        last = t + n;
    }
    stop = true;
    rx.join();
}

static void bench() {
    const auto now = [] { return std::chrono::duration<double>(std::chrono::steady_clock::now().time_since_epoch()).count(); };
    std::vector<int16_t> x(WideChain::BLOCK);
    for (int16_t &v : x) v = int16_t(rand());
    for (int bits : {8, 10, 11, 12}) {
        const auto w = words(bits, 1);
        std::unique_ptr<WideRing> r(new WideRing(1 << 25));
        const double t0 = now();
        uint64_t n = 0;
        for (; now() - t0 < 0.5;)
            for (int k = 0; k < 64; k++, n += uint64_t(wb_block_samples(bits))) {
                r->put(n, n ? 0 : -1, w.data(), wb_block_words(bits), bits);
                if (r->ready() > 1 << 20) r->take(r->ready());
            }
        printf("unpacking %2d bits (%s): %4.1f %% of a core\n", bits, unpack_simd(), 100 * 76.8e6 / (double(n) / (now() - t0)));
    }
    for (int d : WIDE_D) {
        for (double hz : {19.2e6, 5e6}) {
            if (d == 2 && hz != WIDE_CENTRE) continue;
            WideChain c;
            c.set(d, hz, 0);
            const float *i, *q;
            const double t0 = now();
            uint64_t n = 0;
            for (; now() - t0 < 0.5;)
                for (int k = 0; k < 64; k++, n += WideChain::BLOCK) c.run(x.data(), n, &i, &q);
            printf("%4.1f MS/s at %4.1f MHz: %4.1f %% of a core\n", 76.8 / d, hz / 1e6, 100 * 76.8e6 / (double(n) / (now() - t0)));
        }
    }
}

int main(int argc, char **argv) {
    if (argc > 1 && std::string(argv[1]) == "bench") { bench(); return 0; }
    if (argc > 1 && atoi(argv[1])) { filters(atoi(argv[1])); return 0; }     // (one rate: for running them side by side)
    ring();
    threads();
    retuned();
    if (argc > 1 && std::string(argv[1]) == "quick") { printf("wideband: ok\n"); return 0; }
    filters(0);
    printf("wideband: ok\n");
}
