// HL2TRX: of the receiver project's ft8_ldpc.cpp (FT8's code) only what JS8's belief propagation takes from it: glibc
// 2.39's tanhf and the expm1f it calls, as they are there. (Its vector lanes are x86's and ARM's: one by one here.)
// The GNU C Library, Free Software Foundation (GNU LGPL v2.1 or later), from Sun Microsystems' fdlibm (freely
// distributable).
#include "ft8_ldpc.h"

#include <cmath>
#include <cstdint>
#include <cstring>

namespace ft8 {

namespace {

float bitsf(uint32_t u) {
    float f;
    std::memcpy(&f, &u, 4);
    return f;
}
uint32_t fbits(float f) {
    uint32_t u;
    std::memcpy(&u, &f, 4);
    return u;
}

// glibc's (2.39) expm1f, as tanhf calls it (sysdeps/ieee754/flt-32
// s_expm1f.c, fdlibm's), line for line; finite |x| < 88.72 only (tanhf's
// arguments: no overflow branch).
float expm1f_glibc(float x) {
    const float one = 1.0f, tiny = 1.0e-30f;
    const float ln2_hi = bitsf(0x3f317180), ln2_lo = bitsf(0x3717f7d1), invln2 = bitsf(0x3fb8aa3b);
    const float Q1 = bitsf(0xbd088889), Q2 = bitsf(0x3ad00d01), Q3 = bitsf(0xb8a670cd), Q4 = bitsf(0x36867e54),
                Q5 = bitsf(0xb457edbb);
    float hi, lo, c = 0.0f, t, e, hxs, hfx, r1, y;
    int32_t k;
    uint32_t hx = fbits(x);
    const uint32_t xsb = hx & 0x80000000u;  // sign bit of x
    hx &= 0x7fffffffu;                      // high word of |x|
    if (hx >= 0x4195b844u && xsb != 0) return tiny - one;  // x < -27*ln2, return -1.0
    // argument reduction
    if (hx > 0x3eb17218u) {      // if  |x| > 0.5 ln2
        if (hx < 0x3F851592u) {  // and |x| < 1.5 ln2
            if (xsb == 0) {
                hi = x - ln2_hi;
                lo = ln2_lo;
                k = 1;
            } else {
                hi = x + ln2_hi;
                lo = -ln2_lo;
                k = -1;
            }
        } else {
            k = static_cast<int32_t>(invln2 * x + ((xsb == 0) ? 0.5f : -0.5f));
            t = static_cast<float>(k);
            hi = x - t * ln2_hi;  // t*ln2_hi is exact here
            lo = t * ln2_lo;
        }
        x = hi - lo;
        c = (hi - x) - lo;
    } else if (hx < 0x33000000u) {  // when |x|<2**-25, return x
        return x;
    } else {
        k = 0;
    }
    // x is now in primary range
    hfx = 0.5f * x;
    hxs = x * hfx;
    r1 = one + hxs * (Q1 + hxs * (Q2 + hxs * (Q3 + hxs * (Q4 + hxs * Q5))));
    t = 3.0f - r1 * hfx;
    e = hxs * ((r1 - t) / (6.0f - x * t));
    if (k == 0) return x - (x * e - hxs);  // c is 0
    e = (x * (e - c) - c);
    e -= hxs;
    if (k == -1) return 0.5f * (x - e) - 0.5f;
    if (k == 1) {
        if (x < -0.25f) return -2.0f * (e - (x + 0.5f));
        return one + 2.0f * (x - e);
    }
    if (k <= -2 || k > 56) {  // suffice to return exp(x)-1
        y = one - (e - x);
        y = bitsf(fbits(y) + (static_cast<uint32_t>(k) << 23));  // add k to y's exponent
        return y - one;
    }
    if (k < 23) {
        t = bitsf(0x3f800000u - (0x1000000u >> k));  // t=1-2^-k
        y = t - (e - x);
    } else {
        t = bitsf(static_cast<uint32_t>(0x7f - k) << 23);  // 2^-k
        y = x - (e + t);
        y += one;
    }
    return bitsf(fbits(y) + (static_cast<uint32_t>(k) << 23));  // add k to y's exponent
}

}  // namespace

float tanhf_glibc(float x) {
    const float one = 1.0f, two = 2.0f, tiny = 1.0e-30f;
    float t, z;
    const uint32_t jx = fbits(x);
    const uint32_t ix = jx & 0x7fffffffu;
    if (ix >= 0x7f800000u) {  // x is INF or NaN
        if (!(jx >> 31)) return one / x + one;  // tanh(+-inf)=+-1
        return one / x - one;                   // tanh(NaN) = NaN
    }
    if (ix < 0x41b00000u) {               // |x|<22
        if (ix == 0) return x;            // x == +-0
        if (ix < 0x24000000u) return x * (one + x);  // |x|<2**-55: tanh(small) = small
        if (ix >= 0x3f800000u) {          // |x|>=1
            t = expm1f_glibc(two * std::fabs(x));
            z = one - two / (t + two);
        } else {
            t = expm1f_glibc(-two * std::fabs(x));
            z = -t / (t + two);
        }
    } else {  // |x| >= 22, return +-1
        z = one - tiny;
    }
    return !(jx >> 31) ? z : -z;
}

bool bp_tanhf_vector() {
#ifdef FT8_TANHF_VEC
    return true;
#else
    return false;
#endif
}

void bp_tanhf(const float* x, float* y, int n) {
    int i = 0;
#ifdef FT8_TANHF_VEC
    for (; i + 8 <= n; i += 8)
        if (!tanhf8(x + i, y + i))
            for (int l = i; l < i + 8; ++l) y[l] = tanhf_glibc(x[l]);
#endif
    for (; i < n; ++i) y[i] = tanhf_glibc(x[i]);
}

}  // namespace ft8
