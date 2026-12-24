// FST4 decoding: what WSJT-X's jt9 does with a period of FST4 (lib/fst4_decode.f90's decode with iwspr=0 at 567ad29ce,
// and the code under it), FST4W's counterpart being fst4w.h. The two modes share the front end (fst4w_frontend.h);
// FST4's own are its code (fst4_ldpc.h), a priori decoding, the candidates near the Rx frequency first, and the 77-bit
// messages (packjt77.h). The same decodes, SNR, dt, frequency, sync, hard errors, dmin and messages as the reference's
// to the bit on x86-64, and the same callsign tables carried from period to period as one long-running jt9 carries them.
//
// Not here: dopspread (jt9's plotspec, off as WSJT-X runs it). What it rests on: fst4w_frontend.h and fst4_ldpc.h.
//
// fst4_decode.f90, genfst4.f90: Steven Franke, K9AN, and Joe Taylor, K1JT, WSJT-X (GNU GPL v3), and so is this.
#pragma once

#include <functional>
#include <memory>
#include <string>

#include "fst4w.h"  // Result

namespace fst4 {

using fst4w::Result;

// fst4_decode's arguments that matter for FST4 (jt9 -7).
struct Options {
    int ntrperiod = 60;       // 15, 30, 60, 120, 300, 900 or 1800
    int ndepth = 1;           // 1..3 (jt9's -d; iand(ndepth,3))
    int nqsoprogress = 0;     // 0..5 (-Q): which a priori passes
    int nfa = 200, nfb = 2700;  // -L, -H: signals' lowest tones, Hz
    int nfqso = 1500;         // -f: decoded first within 20 Hz
    int ntol = 20;            // -F: how near the noise blanker's passes (nexp_decode) look
    int nexp_decode = 3 * 256;
    float emedelay = 0.0f;
    bool lapcqonly = false;
    std::string mycall, hiscall;
};

class Decoder {
public:
    Decoder();
    ~Decoder();
    Decoder(const Decoder&) = delete;
    Decoder& operator=(const Decoder&) = delete;

    // fst4_decode's decode on iwave (at least ntrperiod*12000 samples; its -32768s become -32767, as the reference's
    // blanker leaves them); on_result is called for each decode in order, as the reference's callback.
    void decode(int16_t* iwave, int nutc, const Options& o, const std::function<void(const Result&)>& on_result);
    // The same on float samples at the 16-bit scale (full scale 32768): no rounding to 16 bits, nor clipping.
    void decode(float* iwave, int nutc, const Options& o, const std::function<void(const Result&)>& on_result);

private:
    struct Impl;
    std::unique_ptr<Impl> d_;
};

}  // namespace fst4
