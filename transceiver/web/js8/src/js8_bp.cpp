// JS8's belief propagation decoder, check by check (js8_bp.h). Every
// float the same as js8_decoder.cpp's bpdecode174 computes it: no
// contraction (-ffp-contract=off), no reassociation, each lane of a vector
// the scalar's operations in its order.
#include "js8_bp.h"

#include <cmath>
#include <cstring>
#include <initializer_list>

#include "ft8_ldpc.h"  // tanhf (glibc 2.39's), eight at a time

namespace skimmer::js8::bp {

namespace {

float bitsf(uint32_t u) {
    float f;
    std::memcpy(&f, &u, 4);
    return f;
}
int32_t fbits(float f) {
    int32_t u;
    std::memcpy(&u, &f, 4);
    return u;
}

// glibc 2.39's log1pf (sysdeps/ieee754/flt-32/s_log1pf.c, fdlibm's), line
// for line.
float log1pf_glibc(float x) {
    const float ln2_hi = bitsf(0x3f317180), ln2_lo = bitsf(0x3717f7d1), two25 = bitsf(0x4c000000);
    const float Lp1 = bitsf(0x3F2AAAAB), Lp2 = bitsf(0x3ECCCCCD), Lp3 = bitsf(0x3E924925), Lp4 = bitsf(0x3E638E29),
                Lp5 = bitsf(0x3E3A3325), Lp6 = bitsf(0x3E1CD04F), Lp7 = bitsf(0x3E178897);
    volatile float zero = 0.0f;
    float hfsq, f = 0.0f, c = 0.0f, s, z, R, u;
    int32_t k, hx, hu = 0, ax;

    hx = fbits(x);
    ax = hx & 0x7fffffff;

    k = 1;
    if (hx < 0x3ed413d7) {      // x < 0.41422
        if (ax >= 0x3f800000) {  // x <= -1.0
            if (x == -1.0f) return -two25 / zero;  // log1p(-1)=-inf
            return (x - x) / (x - x);              // log1p(x<-1)=NaN
        }
        if (ax < 0x31000000) {  // |x| < 2**-29
            if (ax < 0x24800000) return x;  // |x| < 2**-54
            return x - x * x * 0.5f;
        }
        if (hx > 0 || hx <= static_cast<int32_t>(0xbe95f61f)) {  // -0.2929<x<0.41422
            k = 0;
            f = x;
            hu = 1;
        }
    } else if (hx >= 0x7f800000) {
        return x + x;
    }
    if (k != 0) {
        if (hx < 0x5a000000) {
            u = 1.0f + x;
            hu = fbits(u);
            k = (hu >> 23) - 127;
            // correction term
            c = (k > 0) ? 1.0f - (u - x) : x - (u - 1.0f);
            c /= u;
        } else {
            u = x;
            hu = fbits(u);
            k = (hu >> 23) - 127;
            c = 0;
        }
        hu &= 0x007fffff;
        if (hu < 0x3504f7) {
            u = bitsf(static_cast<uint32_t>(hu | 0x3f800000));  // normalize u
        } else {
            k += 1;
            u = bitsf(static_cast<uint32_t>(hu | 0x3f000000));  // normalize u/2
            hu = (0x00800000 - hu) >> 2;
        }
        f = u - 1.0f;
    }
    hfsq = 0.5f * f * f;
    if (hu == 0) {  // |f| < 2**-20
        if (f == 0.0f) {
            if (k == 0) return 0.0f;
            c += static_cast<float>(k) * ln2_lo;
            return static_cast<float>(k) * ln2_hi + c;
        }
        R = hfsq * (1.0f - 0.66666666666666666f * f);
        if (k == 0) return f - R;
        return static_cast<float>(k) * ln2_hi - ((R - (static_cast<float>(k) * ln2_lo + c)) - f);
    }
    s = f / (2.0f + f);
    z = s * s;
    R = z * (Lp1 + z * (Lp2 + z * (Lp3 + z * (Lp4 + z * (Lp5 + z * (Lp6 + z * Lp7))))));
    if (k == 0) return f - (hfsq - s * (hfsq + R));
    return static_cast<float>(k) * ln2_hi -
           ((hfsq - (s * (hfsq + R) + (static_cast<float>(k) * ln2_lo + c))) - f);
}

}  // namespace

// glibc 2.39's atanhf (sysdeps/ieee754/flt-32/e_atanhf.c), line for line.
float atanhf_glibc(float x) {
    const float xa = std::fabs(x);
    float t;
    if (std::isless(xa, 0.5f)) {
        if (xa < 0x1.0p-28f) return x;
        t = xa + xa;
        t = 0.5f * log1pf_glibc(t + t * xa / (1.0f - xa));
    } else if (std::isless(xa, 1.0f)) {
        t = 0.5f * log1pf_glibc((xa + xa) / (1.0f - xa));
    } else {
        if (std::isgreater(xa, 1.0f)) return (x - x) / (x - x);
        volatile float zero = 0.0f;
        return x / zero;
    }
    return std::copysign(t, x);
}

namespace {

typedef float V8 __attribute__((vector_size(32)));
typedef int32_t I8 __attribute__((vector_size(32)));

inline V8 vf(float a) { return V8{a, a, a, a, a, a, a, a}; }
inline I8 vi(int32_t a) { return I8{a, a, a, a, a, a, a, a}; }
inline V8 vb(uint32_t b) { return reinterpret_cast<V8>(vi(static_cast<int32_t>(b))); }
inline I8 asi(V8 x) { return reinterpret_cast<I8>(x); }
inline V8 asf(I8 x) { return reinterpret_cast<V8>(x); }
inline V8 sel(I8 m, V8 a, V8 b) { return asf((asi(a) & m) | (asi(b) & ~m)); }  // m ? a : b
inline I8 seli(I8 m, I8 a, I8 b) { return (a & m) | (b & ~m); }
inline V8 load(const float* p) {
    V8 v;
    std::memcpy(&v, p, sizeof v);
    return v;
}
inline void store(float* p, V8 v) { std::memcpy(p, &v, sizeof v); }

// log1pf_glibc for y > 0 where it takes no rare branch: k = 0 (y < 0.41422)
// or the u = 1+y reduction, not its hu == 0 branch. *rare: lanes it does
// not take (to the scalar).
inline V8 log1pf8(V8 y, I8* rare) {
    const float ln2_hi = bitsf(0x3f317180), ln2_lo = bitsf(0x3717f7d1);
    const I8 hx = asi(y);
    const I8 is0 = hx < 0x3ed413d7;  // k = 0, f = y
    // the k != 0 reduction
    V8 u = 1.0f + y;
    I8 hu = asi(u);
    I8 k = (hu >> 23) - 127;
    V8 c = sel(k > 0, 1.0f - (u - y), y - (u - 1.0f));
    c = c / u;
    hu &= 0x007fffff;
    const I8 big = hu >= 0x3504f7;
    k = seli(big, k + 1, k);
    u = sel(big, asf(hu | 0x3f000000), asf(hu | 0x3f800000));
    hu = seli(big, (0x00800000 - hu) >> 2, hu);
    const V8 f1 = u - 1.0f;
    *rare = (~is0 & (hu == 0)) | (hx < 0x31000000) | (hx >= 0x5a000000);
    const V8 f = sel(is0, y, f1);
    k = seli(is0, vi(0), k);
    const V8 hfsq = 0.5f * f * f;
    const V8 s = f / (2.0f + f);
    const V8 z = s * s;
    const V8 R = z * (bitsf(0x3F2AAAAB) +
                      z * (bitsf(0x3ECCCCCD) +
                           z * (bitsf(0x3E924925) +
                                z * (bitsf(0x3E638E29) +
                                     z * (bitsf(0x3E3A3325) + z * (bitsf(0x3E1CD04F) + z * bitsf(0x3E178897)))))));
    const V8 fk = __builtin_convertvector(k, V8);
    const V8 res0 = f - (hfsq - s * (hfsq + R));
    const V8 resk = fk * ln2_hi - ((hfsq - (s * (hfsq + R) + (fk * ln2_lo + c))) - f);
    return sel(k == 0, res0, resk);
}

// atanhf_glibc on eight floats; *rare: lanes left to the scalar (NaN,
// |x| > 1, log1pf's rare branches).
inline V8 atanhf8(V8 x, I8* rare) {
    const I8 hx = asi(x);
    const I8 ix = hx & 0x7fffffff;
    const V8 xa = asf(ix);
    const V8 tA = xa + xa;
    const V8 yA = tA + tA * xa / (1.0f - xa);
    const V8 yB = (xa + xa) / (1.0f - xa);
    const I8 isA = ix < 0x3f000000;  // xa < 0.5
    I8 lrare;
    const V8 L = log1pf8(sel(isA, yA, yB), &lrare);
    const V8 t = 0.5f * L;
    V8 r = asf((asi(t) & 0x7fffffff) | (hx & static_cast<int32_t>(0x80000000u)));  // copysign(t, x)
    const I8 tiny = ix < 0x31800000;  // xa < 2**-28: x
    r = sel(tiny, x, r);
    const I8 one = ix == 0x3f800000;  // x/0: +-inf
    r = sel(one, asf((hx & static_cast<int32_t>(0x80000000u)) | 0x7f800000), r);
    *rare = (ix > 0x3f800000) | (lrare & ~tiny & ~one);
    return r;
}

inline bool any(I8 m) {
    int32_t a[8];
    std::memcpy(a, &m, sizeof a);
    int32_t o = 0;
    for (int l = 0; l < 8; ++l) o |= a[l];
    return o != 0;
}

}  // namespace

void atanhf_n_glibc(const float* x, float* y, int n) {
    int i = 0;
    for (; i + 8 <= n; i += 8) {
        I8 rare;
        store(y + i, atanhf8(load(x + i), &rare));
        if (any(rare))
            for (int l = 0; l < 8; ++l)
                if (rare[l]) y[i + l] = atanhf_glibc(x[i + l]);
    }
    for (; i < n; ++i) y[i] = atanhf_glibc(x[i]);
}

Decoder::Decoder(const Code& code) {
    int c = 0;
    for (int w : {7, 6, 5, 4, 3, 2, 1})
        for (int i = 0; i < kM; ++i)
            if (code.nrw[i] == w) order_[c++] = i;
    if (c != kM) ok_ = false;
    for (int i = 0; i < kM; ++i)
        if (code.nrw[i] == 7) ++n7_;
    // rows 0..4 must be whole (every check five bits or more), row 5 whole
    // but for padding, row 6 its first vectors
    for (int i = 0; i < kM; ++i)
        if (code.nrw[i] < 5) ok_ = false;
    nE_ = 6 * kW + (n7_ + 7) / 8 * 8;
    for (; c < kW; ++c) order_[c] = -1;
    for (int e = 0; e < kSize; ++e) {
        ebit_[e] = kN;
        real_[e] = 0;
    }
    int nslot[kN] = {};
    for (int b = 0; b < kN; ++b)
        for (int kk = 0; kk < 3; ++kk) slot_[b][kk] = -1;
    for (c = 0; c < kW && ok_; ++c) {
        const int i = order_[c];
        if (i < 0) continue;
        for (int r = 0; r < code.nrw[i]; ++r) {
            const int b = code.nm[i][r];
            if (b < 0 || b >= kN) {
                ok_ = false;
                break;
            }
            // each check's bits distinct (Tmn leaves out exactly this slot)
            for (int r2 = 0; r2 < code.nrw[i]; ++r2)
                if (r2 != r && code.nm[i][r2] == b) ok_ = false;
            ebit_[r * kW + c] = b;
            real_[r * kW + c] = -1;
            // and the check once in the bit's Mn (toc subtracts exactly this edge's tov)
            int nmatch = 0;
            for (int kk = 0; kk < 3; ++kk)
                if (code.mn[b][kk] == i) {
                    slot_[b][kk] = r * kW + c;
                    ++nmatch;
                }
            if (nmatch != 1) ok_ = false;
            ++nslot[b];
        }
    }
    for (int b = 0; b < kN && ok_; ++b) {
        if (nslot[b] != 3) ok_ = false;
        for (int kk = 0; kk < 3; ++kk)
            if (slot_[b][kk] < 0) ok_ = false;
    }
}

int Decoder::decode(const float* llr, int8_t* decoded, int8_t* cw) const {
    constexpr int kV = kW / 8;
    const int v6 = (nE_ - 6 * kW) / 8;  // vectors with a row 6
    alignas(32) float T2[kSize] = {};   // tov, edge by edge (0 for padding)
    alignas(32) float zn[kN + 1];
    alignas(32) float zg[kSize];
    alignas(32) float buf[kSize];
    alignas(32) float th[kSize];
    zn[kN] = 0.0f;

    int ncnt = 0;
    int nclast = 0;

    for (int iter = 0; iter <= 30; ++iter) {
        // zn = llr + accumulate(tov(i, 0..2), 0.0f), in its order
        for (int i = 0; i < kN; ++i) {
            float s = 0.0f;
            s = s + T2[slot_[i][0]];
            s = s + T2[slot_[i][1]];
            s = s + T2[slot_[i][2]];
            zn[i] = llr[i] + s;
        }
        for (int i = 0; i < kN; ++i) cw[i] = zn[i] > 0 ? 1 : 0;

        // each edge's bit's zn; the checks' parities from cw (zn > 0)
        for (int e = 0; e < nE_; ++e) zg[e] = zn[ebit_[e]];
        int ncheck = 0;
        for (int v = 0; v < kV; ++v) {
            I8 p = vi(0);
            const int nr = v < v6 ? 7 : 6;
            for (int r = 0; r < nr; ++r) p ^= load(zg + r * kW + 8 * v) > 0.0f;
            for (int l = 0; l < 8; ++l) ncheck += p[l] != 0;
        }

        if (ncheck == 0) {
            std::memcpy(decoded, cw + kM, kK);
            int nerr = 0;
            for (int i = 0; i < kN; ++i)
                if ((2 * cw[i] - 1) * llr[i] < 0.0f) ++nerr;
            return nerr;
        }

        if (iter > 0) {
            const int nd = ncheck - nclast;
            ncnt = (nd < 0) ? 0 : ncnt + 1;
            if (ncnt >= 5 && iter >= 10 && ncheck > 15) return -1;
        }
        nclast = ncheck;

        // toc = zn - tov (its own edge's); tanhtoc = tanh(-toc / 2), padding 1.0
        for (int e = 0; e < nE_; e += 8) {
            const V8 toc = load(zg + e) - load(T2 + e);
            store(buf + e, asf(asi(toc) ^ static_cast<int32_t>(0x80000000u)) / 2.0f);
        }
        ft8::bp_tanhf(buf, th, nE_);
        const V8 onev = vf(1.0f);
        for (int e = 0; e < nE_; e += 8) {
            I8 m;
            std::memcpy(&m, real_ + e, sizeof m);
            store(th + e, sel(m, load(th + e), onev));
        }

        // Tmn for each slot k: 1.0 times the check's other slots in order
        // (padding's 1.0 changes no product), then tov = 2 * atanh(-Tmn)
        for (int v = 0; v < kV; ++v) {
            const int nr = v < v6 ? 7 : 6;
            V8 t[7];
            for (int r = 0; r < nr; ++r) t[r] = load(th + r * kW + 8 * v);
            for (int k = 0; k < nr; ++k) {
                V8 tmn = onev;
                for (int r = 0; r < nr; ++r)
                    if (r != k) tmn = tmn * t[r];
                store(buf + k * kW + 8 * v, asf(asi(tmn) ^ static_cast<int32_t>(0x80000000u)));
            }
        }
        atanhf_n_glibc(buf, T2, nE_);
        for (int e = 0; e < nE_; e += 8) {
            I8 m;
            std::memcpy(&m, real_ + e, sizeof m);
            store(T2 + e, asf(asi(2.0f * load(T2 + e)) & m));
        }
    }
    return -1;
}

}  // namespace skimmer::js8::bp
