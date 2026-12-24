// js8_simd.cpp: see js8_simd.h. Built with -ffp-contract=off (no fused
// multiply-add anywhere: each multiply and add rounded as written), -O3 and
// -mno-fma under GCC before 13 on x86 (FT8_FP_OPTIONS), and otherwise with
// the global flags, so AVX2 on x86-64 and NEON on aarch64.
// GCC's vector extensions lower to either, lane by lane.

#include "js8_simd.h"

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <limits>

namespace skimmer::js8::simd
{
namespace
{
    using V8  = float   __attribute__((vector_size(8  * sizeof(float))));

    // The widest vector the target has (AVX2's 8 floats; NEON's or SSE's
    // 4): GCC makes poor code of a wider one (lanes copied through memory).
#if defined(__AVX__)
    constexpr int W = 8;
#else
    constexpr int W = 4;
#endif
    using VW = float   __attribute__((vector_size(W * sizeof(float))));
    using IW = int32_t __attribute__((vector_size(W * sizeof(int32_t))));

    template <typename V>
    V
    loadu(float const * const p)
    {
        V v;
        std::memcpy(&v, p, sizeof v);
        return v;
    }

    // std::norm(std::transform_reduce(w, w + N, cd, complex{}, plus, cd * w))
    // as libstdc++ 13 does it: four products a step, (p0 + p1) + (p2 + p3)
    // added to the running sum; each product (a + bi)(c + di) as GCC makes
    // it for finite values, (ac - bd, ad + bc).
    template <int N>
    float
    normDot(float const * const re,
            float const * const im,
            float const * const w)
    {
        static_assert(N % 4 == 0);

        float sr = 0.0f;
        float si = 0.0f;

        for (int k = 0; k < N; k += 4)
        {
            float pr[4];
            float pi[4];

            for (int m = 0; m < 4; ++m)
            {
                float const a = re[k + m];
                float const b = im[k + m];
                float const c = w[2 * (k + m)];
                float const d = w[2 * (k + m) + 1];

                pr[m] = a * c - b * d;
                pi[m] = a * d + b * c;
            }

            float const v1r = pr[0] + pr[1];
            float const v1i = pi[0] + pi[1];
            float const v2r = pr[2] + pr[3];
            float const v2i = pi[2] + pi[3];

            sr = sr + (v1r + v2r);
            si = si + (v1i + v2i);
        }

        return sr * sr + si * si;
    }

    template <int N>
    void
    syncTimeT(int           const np2,
              float const * const re,
              float const * const im,
              float const * const w,
              int           const i0,
              int           const count,
              float       * const out)
    {
        V8 sync = {};

        for (int i = 0; i < 3; ++i)
        {
            for (int j = 0; j < 7; ++j)
            {
                int           const o  = 36 * i * N + i0 + j * N;  // lane 0's
                float const * const wb = w + 2 * N * (7 * i + j);

                // Lanes l with o + l >= 0 and o + l + N <= np2: [lo, hi).

                int const lo = std::max(0, -o);
                int const hi = std::min(count, np2 - N - o + 1);

                if (hi <= lo) continue;

                if (lo == 0 && hi == count)
                {
                    V8 sr = {};
                    V8 si = {};

                    for (int k = 0; k < N; k += 4)
                    {
                        V8 pr[4];
                        V8 pi[4];

                        for (int m = 0; m < 4; ++m)
                        {
                            V8    const a = loadu<V8>(re + o + k + m);
                            V8    const b = loadu<V8>(im + o + k + m);
                            float const c = wb[2 * (k + m)];
                            float const d = wb[2 * (k + m) + 1];

                            pr[m] = a * c - b * d;
                            pi[m] = a * d + b * c;
                        }

                        sr = sr + ((pr[0] + pr[1]) + (pr[2] + pr[3]));
                        si = si + ((pi[0] + pi[1]) + (pi[2] + pi[3]));
                    }

                    sync += sr * sr + si * si;
                }
                else
                {
                    for (int l = lo; l < hi; ++l)
                    {
                        sync[l] += normDot<N>(re + o + l, im + o + l, wb);
                    }
                }
            }
        }

        for (int l = 0; l < count; ++l) out[l] = sync[l];
    }

    template <int N>
    void
    syncFreqT(int           const np2,
              float const * const re,
              float const * const im,
              float const * const wT,
              int           const i0,
              float       * const out)
    {
        constexpr int G = 16 / W;  // vectors for the 16 lanes

        VW sync[G] = {};

        for (int i = 0; i < 3; ++i)
        {
            for (int j = 0; j < 7; ++j)
            {
                int const o = 36 * i * N + i0 + j * N;

                if (o < 0 || o + N > np2) continue;

                float const * const wb = wT + 32 * N * (7 * i + j);

                VW sr[G] = {};
                VW si[G] = {};

                for (int k = 0; k < N; k += 4)
                {
                    VW pr[4][G];
                    VW pi[4][G];

                    for (int m = 0; m < 4; ++m)
                    {
                        float const a = re[o + k + m];
                        float const b = im[o + k + m];

                        for (int g = 0; g < G; ++g)
                        {
                            VW const c = loadu<VW>(wb + 32 * (k + m) + W * g);
                            VW const d = loadu<VW>(wb + 32 * (k + m) + 16 + W * g);

                            pr[m][g] = a * c - b * d;
                            pi[m][g] = a * d + b * c;
                        }
                    }

                    for (int g = 0; g < G; ++g)
                    {
                        sr[g] = sr[g] + ((pr[0][g] + pr[1][g]) + (pr[2][g] + pr[3][g]));
                        si[g] = si[g] + ((pi[0][g] + pi[1][g]) + (pi[2][g] + pi[3][g]));
                    }
                }

                for (int g = 0; g < G; ++g) sync[g] += sr[g] * sr[g] + si[g] * si[g];
            }
        }

        std::memcpy(out, sync, sizeof sync);
    }

    // syncMetric() for the B = W * G bins i..i + B - 1.
    template <int G>
    void
    metricBlock(MetricArgs const & a,
                int          const i)
    {
        constexpr int NFOS = 2;
        constexpr int NSSY = 4;
        constexpr int B    = W * G;

        VW max_value[G];
        IW max_index[G];

        for (int g = 0; g < G; ++g)
        {
            max_value[g] = VW{} - std::numeric_limits<float>::infinity();
            max_index[g] = IW{} - a.jz;
        }

        for (int j = -a.jz; j <= a.jz; ++j)
        {
            float * const kept = a.metric ? a.metric + static_cast<std::size_t>(j + a.jz) * a.mStride + i : nullptr;

            VW sync_value[G];

            if (a.useKept[j + a.jz])
            {
                for (int g = 0; g < G; ++g) sync_value[g] = loadu<VW>(kept + W * g);
            }
            else
            {
                VW t0[3][G];
                VW t1[3][G];

                for (int p = 0; p < 3; ++p)
                {
                    // The Costas sums, then the all-tones sums: each lane's
                    // two sums apart, each in the reference's order.

                    VW x[G] = {};
                    VW y[G] = {};

                    for (int n = 0; n < 7; ++n)
                    {
                        int const offset = j + a.jstrt + NSSY * n + p * 36 * NSSY;

                        if (offset >= 0 && offset < a.nhsym)
                        {
                            float const * const rc = a.S + static_cast<std::size_t>(offset) * a.sStride + i + NFOS * a.costas[7 * p + n];

                            for (int g = 0; g < G; ++g) x[g] += loadu<VW>(rc + W * g);
                        }
                    }

                    for (int n = 0; n < 7; ++n)
                    {
                        int const offset = j + a.jstrt + NSSY * n + p * 36 * NSSY;

                        if (offset >= 0 && offset < a.nhsym)
                        {
                            float const * const r = a.S + static_cast<std::size_t>(offset) * a.sStride + i;

                            for (int freq = 0; freq < 7; ++freq)
                            {
                                for (int g = 0; g < G; ++g) y[g] += loadu<VW>(r + NFOS * freq + W * g);
                            }
                        }
                    }

                    for (int g = 0; g < G; ++g)
                    {
                        t0[p][g] = x[g];
                        t1[p][g] = y[g];
                    }
                }

                for (int g = 0; g < G; ++g)
                {
                    auto const compute_sync = [&t0, &t1, g](int start, int end)
                    {
                        VW tx = {};
                        VW ts = {};

                        for (int k = start; k <= end; ++k)
                        {
                            tx += t0[k][g];
                            ts += t1[k][g];
                        }

                        return tx / ((ts - tx) / 6.0f);
                    };

                    VW       v = compute_sync(0, 2);
                    VW const b = compute_sync(0, 1);
                    VW const c = compute_sync(1, 2);

                    v = v < b ? b : v;
                    v = v < c ? c : v;

                    sync_value[g] = v;
                }

                if (kept) std::memcpy(kept, sync_value, sizeof sync_value);
            }

            for (int g = 0; g < G; ++g)
            {
                auto const better = sync_value[g] > max_value[g];

                max_value[g] = better ? sync_value[g] : max_value[g];
                max_index[g] = better ? IW{} + j      : max_index[g];
            }
        }

        for (int k = 0; k < B && i + k <= a.ib; ++k)
        {
            a.maxValue[i - a.ia + k] = max_value[k / W][k % W];
            a.maxIndex[i - a.ia + k] = max_index[k / W][k % W];
        }
    }
}

void
syncTime(int const n, int const np2, float const * const re, float const * const im,
         float const * const w, int const i0, int const count, float * const out)
{
    switch (n)
    {
        case 32: syncTimeT<32>(np2, re, im, w, i0, count, out); break;
        case 20: syncTimeT<20>(np2, re, im, w, i0, count, out); break;
        case 12: syncTimeT<12>(np2, re, im, w, i0, count, out); break;
        default: __builtin_trap();
    }
}

void
syncFreq(int const n, int const np2, float const * const re, float const * const im,
         float const * const wT, int const i0, float * const out)
{
    switch (n)
    {
        case 32: syncFreqT<32>(np2, re, im, wT, i0, out); break;
        case 20: syncFreqT<20>(np2, re, im, wT, i0, out); break;
        case 12: syncFreqT<12>(np2, re, im, wT, i0, out); break;
        default: __builtin_trap();
    }
}

void
syncMetric(MetricArgs const & a)
{
    // 64 bins a block, in vectors of W, while a block's reads (to 12 bins
    // past its last) stay in a row (the decoder's rows have 32 bins of
    // padding); then 32 or W bins.

    for (int i = a.ia; i <= a.ib; )
    {
        if (static_cast<std::size_t>(i + 64 + 12) <= a.sStride)
        {
            metricBlock<64 / W>(a, i);
            i += 64;
        }
        else if (static_cast<std::size_t>(i + 32 + 12) <= a.sStride)
        {
            metricBlock<32 / W>(a, i);
            i += 32;
        }
        else
        {
            metricBlock<1>(a, i);
            i += W;
        }
    }
}
}
