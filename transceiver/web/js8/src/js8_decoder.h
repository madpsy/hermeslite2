// JS8 (JS8Call 2.3.x): 8-GFSK, 79 symbols a frame (three 7x7 Costas arrays
// and 58 data symbols carrying 87 bits, LDPC(174,87) coded, with a CRC-12),
// in four speeds: Normal (A, 15 s cycles, 6.25 baud), Fast (B, 10 s, 10
// baud), Turbo (C, 6 s, 20 baud) and Slow (E, 30 s, 3.125 baud). JS8Call's
// receiver, JS8.cpp/JS8.hpp (Allan Bazinet's C++ translation of
// the Fortran js8 decoder) and JS8Submode.cpp: syncjs8's candidate search
// over a Nuttall-windowed spectrogram against a polynomial noise baseline,
// js8dec's downsample, fine time and frequency sync, soft symbols, four
// belief-propagation passes and CRC check, then subtraction of each decode
// and up to three passes. It is the reference's own code with Qt and boost
// taken out and C++20 written as C++17, and must decode exactly as it does:
// the same events, floats to the bit, from the same 12 kHz samples. That
// rests on things outside the source (js8_decoder.cpp says which): its
// translation unit is built for plain x86-64 without FMA contraction, as
// the JS8Call release is, its FFTW plans are made with the reference's flag
// on 64-byte aligned buffers, and its baseline fit is Eigen 3.4's.
//
// What JS8Call does around it (the d2 ring of a minute of audio, which
// cycles to decode when, the dedupe of repeated decodes, turning a frame into
// text) lives elsewhere; Decoder::decode() is one run of JS8Call's decoder
// thread over a copy of its dec_data.
#pragma once

#include <array>
#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <variant>

namespace skimmer::js8 {

// commons.h
constexpr int RX_SAMPLE_RATE = 12000;
constexpr int NTMAX = 60;                                // seconds in d2
constexpr int RX_SAMPLE_SIZE = NTMAX * RX_SAMPLE_RATE;   // 720000 samples in d2
constexpr int NUM_SYMBOLS = 79;
constexpr int NSPS = 6192;                               // JS8Call's block is NSPS / 2

// Submode ids (Varicode::SubModeType): what Decoded::mode carries. Ultra is
// known but never scheduled (JS8_ENABLE_JS8I 0 in JS8Call).
enum Submode : int { Normal = 0, Fast = 1, Turbo = 2, Slow = 4, Ultra = 8 };

namespace costas {
// Normal keeps FT8's Costas array; the others use the modified ones.
enum class Type { ORIGINAL, MODIFIED };
using Array = std::array<std::array<int, 7>, 3>;
inline constexpr std::array<Array, 2> COSTAS = {{
    {{{4, 2, 5, 6, 1, 3, 0}, {4, 2, 5, 6, 1, 3, 0}, {4, 2, 5, 6, 1, 3, 0}}},
    {{{0, 6, 2, 3, 5, 4, 1}, {1, 5, 0, 2, 3, 6, 4}, {2, 5, 0, 6, 4, 1, 3}}},
}};
constexpr const Array& array(Type type) { return COSTAS[static_cast<std::size_t>(type)]; }
}  // namespace costas

// JS8Submode.hpp: constant data per submode; each throws submode::error for
// an id it does not know.
namespace submode {
struct error : std::runtime_error {
    explicit error(const std::string& what) : std::runtime_error(what) {}
};
const char* name(int);   // "NORMAL", "FAST", "TURBO", "SLOW", "ULTRA" (untranslated)
unsigned int bandwidth(int);
costas::Type costas(int);
unsigned int framesPerCycle(int);
unsigned int framesForSymbols(int);
unsigned int framesNeeded(int);
unsigned int period(int);
int rxSNRThreshold(int);
int rxThreshold(int);
unsigned int startDelayMS(int);
unsigned int symbolSamples(int);
double toneSpacing(int);
double txDuration(int);
int computeCycleForDecode(int submode, int k);
int computeAltCycleForDecode(int submode, int k, int offsetFrames);
double computeRatio(int submode, double period);
}  // namespace submode

// JS8::encode: the 79 tones of a frame from its 12 characters (the 64-char
// alphabet "0-9A-Za-z-+"; throws std::runtime_error on any other) and its
// 3-bit type.
void encode(int type, const costas::Array& costas, const char* message, int* tones);

// JS8::Event: what a decode run reports, in order.
namespace event {
struct DecodeStarted {
    int submodes;
};
struct SyncStart {  // only with DecParams::syncStats
    int position;
    int size;
};
struct SyncState {  // only with DecParams::syncStats
    enum class Type { CANDIDATE, DECODED } type;
    int mode;
    float frequency;
    float dt;
    union {
        int candidate;
        float decoded;
    } sync;
};
struct Decoded {
    int utc;  // DecParams::nutc
    int snr;
    float xdt;
    float frequency;  // tone 0, Hz
    std::string data;  // the frame's 12 characters
    int type;          // the 3 frame-type bits
    float quality;
    int mode;  // Submode
};
struct DecodeFinished {
    std::size_t decoded;
};
using Variant = std::variant<DecodeStarted, SyncStart, SyncState, Decoded, DecodeFinished>;
using Emitter = std::function<void(const Variant&)>;
}  // namespace event

// dec_data.params, as JS8Call's scheduler fills it (kin and newdat are not
// read by the decoder).
struct DecParams {
    int nutc = 0;   // hhmmss, put in every Decoded
    int nfqso = 0;  // the selected offset: candidates within 10 Hz decoded first
    bool newdat = false;
    int nfa = 0;  // decode range, Hz
    int nfb = 0;
    bool syncStats = false;
    int kin = 0;
    int kposA = 0, kposB = 0, kposC = 0, kposE = 0, kposI = 0;  // start in d2
    int kszA = 0, kszB = 0, kszC = 0, kszE = 0, kszI = 0;       // samples
    int nsubmodes = 0;  // bits: A 1, B 2, C 4, E 8, I 16
};

// JS8::Decoder's worker. Construction allocates the five submodes' decoders
// (about 54 MB, zeroed) and makes their FFTW plans, holding the skimmer's
// planner lock (fft.cpp) throughout, with the skimmer's wisdom set aside:
// 4 to 8 s of CPU (more on a loaded machine), during which every other
// skimmer::Fft made or destroyed anywhere in the process waits. So make
// every Decoder once, at start-up before the streams (and their
// channelizers, RTTY and audio-preview FFTs) start, or on a thread of its
// own before anything latency-sensitive needs a new Fft; never lazily as a
// band starts, and keep it (a dial restarting reuses its Decoder).
// decode() calls are serialised (a mutex): a Decoder may be shared by
// streams, which then wait for each other's runs.
class Decoder {
public:
    // HL2TRX: the submodes made (DecParams::nsubmodes' bits), all of them unless told: each takes its own time to plan
    // and its share of the memory, and a browser needs only those listened to. make() adds more later; a run leaves
    // out any not made. wisdom: FFTW's, of these same plans, made when the module was built (null: planned anew).
    explicit Decoder(int set = 31, const char* wisdom = nullptr);
    void make(int set, const char* wisdom = nullptr);
    ~Decoder();
    Decoder(const Decoder&) = delete;
    Decoder& operator=(const Decoder&) = delete;

    // One run of Worker::Impl: DecodeStarted, then each submode whose bit is
    // in params.nsubmodes, in the order Ultra, Slow, Turbo, Fast, Normal,
    // over its kpos/ksz window of the 720000-sample ring d2 (wrapping), then
    // DecodeFinished. Events go to emit as they happen; returns the number of
    // distinct frames decoded.
    std::size_t decode(const int16_t* d2, const DecParams& params, const event::Emitter& emit);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
    std::mutex decode_mu_;
};

}  // namespace skimmer::js8
