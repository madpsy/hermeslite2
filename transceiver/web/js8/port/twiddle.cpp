// HL2TRX: sin and cos for FFTW's twiddle factors (build.sh compiles it with these in place of its own), glibc 2.39's
// (sysdeps/ieee754/dbl-64/s_sin.c and usncs.h, IBM Accurate Mathematical Library, Copyright (C) 2001-2024 Free Software
// Foundation, Inc., LGPL v2.1 or later), its operations as x86-64 does them on a CPU with FMA: what GCC fused there is
// an fma here (checked against it: check.sh). Emscripten's own differ in the last bit now and then, and one float in
// some hundred million of a spectrum with it. FFTW asks for angles from 0 to pi / 4 alone; anything past where the
// tables end is the platform's.
#include <cmath>
#include <cstdint>
#include <cstring>

#include "sincostab.h"

namespace {

constexpr double big = 0x1.8000000000000p45, end = 0x1.b6p-1;
constexpr double sn3 = -1.66666666666664880952546298448555E-01, sn5 = 8.33333214285722277379541354343671E-03;
constexpr double cs2 = 4.99999999999999999999950396842453E-01, cs4 = -4.16666666666664434524222570944589E-02,
                 cs6 = 1.38888874007937613028114285595617E-03;

// x's nearest k / 128, and what's left of x.
const double* split(double& x) {
    const double u = big + x;
    uint64_t bits;
    std::memcpy(&bits, &u, sizeof bits);
    x -= u - big;
    return SINCOS_TABLE[bits & 0xff];
}

}  // namespace

extern "C" double hl2js8_sin(double x) {
    if (!(x >= 0 && x < end)) return std::sin(x);
    if (x < 0x1p-26) return x;
    if (x < 0.126) {
        const double xx = x * x;
        double p = -0x1.ADDFFC2FCDF59p-26;
        p = std::fma(p, xx, 0x1.71DE27B9A7ED9p-19);
        p = std::fma(p, xx, -0x1.A01A019DB08B8p-13);
        p = std::fma(p, xx, 0x1.1111111110ECEp-7);
        p = std::fma(p, xx, -0x1.5555555555555p-3);
        return x + p * x * xx;
    }
    const double* t = split(x);
    const double sn = t[0], ssn = t[1], cs = t[2], ccs = t[3];
    const double xx = x * x;
    const double s = x + x * xx * std::fma(xx, sn5, sn3);
    const double c = xx * std::fma(xx, std::fma(xx, cs6, cs4), cs2);
    return sn + std::fma(cs, s, std::fma(-sn, c, std::fma(s, ccs, ssn)));
}

extern "C" double hl2js8_cos(double x) {
    if (!(x >= 0 && x < end)) return std::cos(x);
    if (x < 0x1p-27) return 1;
    const double* t = split(x);
    const double sn = t[0], ssn = t[1], cs = t[2], ccs = t[3];
    const double xx = x * x;
    const double s = std::fma(x * xx, std::fma(xx, sn5, sn3), x);
    const double c = xx * std::fma(xx, std::fma(xx, cs6, cs4), cs2);
    return cs + std::fma(-sn, s, std::fma(-cs, c, std::fma(-s, ssn, ccs)));
}
