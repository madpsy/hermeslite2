// JS8's belief propagation LDPC decoder (js8_decoder.cpp's bpdecode174),
// laid out as FT8's (ft8_ldpc.cpp): check by check, eight checks a vector,
// every message the same float, in the same order of operations, as the
// decoder's own loop computes it. Built with -ffp-contract=off.
#pragma once

#include <cstdint>

namespace skimmer::js8::bp {

// glibc 2.39's atanhf (sysdeps/ieee754/flt-32 e_atanhf.c, with its
// s_log1pf.c, fdlibm's), line for line: the decoder's std::atanh on x86-64
// glibc 2.39, on every float (tests/test_js8_bp.cpp, [js8-atanhf-libm]).
float atanhf_glibc(float x);

// y[i] = atanhf_glibc(x[i]), i = 0..n-1: eight a vector (GCC vector
// extensions: AVX2 on x86-64-v3, NEON on aarch64), lanes the vector does
// not take (NaN, |x| > 1, log1pf's rare exact-power-of-two branch) by the
// scalar; the same bits on every float ([js8-atanhf-all]).
void atanhf_n_glibc(const float* x, float* y, int n);

// The code: Mn (each bit's three checks), each check's number of bits and
// its bits (Nm), 0-based, as js8_decoder.cpp has them.
struct Code {
    int mn[174][3];
    int nrw[87];
    int nm[87][7];
};

// bpdecode174 on Code: decode() returns what bpdecode174 returns (the hard
// errors, or -1) and leaves cw and decoded as it leaves them, the same bits,
// with tanhf as ft8_ldpc.h's (glibc 2.39's) and atanhf as atanhf_glibc.
// ok() false: the code is not of the shape this layout assumes (each
// check's bits distinct, each bit in three distinct checks, at most seven
// bits a check): then bpdecode174's own loop must run.
class Decoder {
public:
    explicit Decoder(const Code& code);
    bool ok() const { return ok_; }
    int decode(const float* llr, int8_t* decoded, int8_t* cw) const;

    static constexpr int kN = 174, kM = 87, kK = kN - kM;
    static constexpr int kW = (kM + 7) / 8 * 8;  // columns, eight a vector
    static constexpr int kSize = 7 * kW;

private:
    bool ok_ = true;
    int n7_ = 0;           // seven-bit checks: columns 0..n7_-1
    int nE_ = 0;           // edges laid out: rows 0..5 whole, row 6's first vectors
    int order_[kW];        // column -> check (-1: padding)
    int ebit_[kSize];      // the edge's bit (kN, a zero, for padding)
    int32_t real_[kSize];  // -1 for a real edge, 0 for padding
    int slot_[kN][3];      // tov(i, j)'s edge
};

}  // namespace skimmer::js8::bp
