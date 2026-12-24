// js8_simd.h: the JS8 decoder's (js8_decoder.cpp) sync kernels, in their
// own file built with the global -march (AVX2 on x86-64; NEON on aarch64)
// and no contraction, each vector lane doing exactly the decoder's scalar
// operations on its own values in the decoder's order, so every lane's
// result is the decoder's to the bit (IEEE adds, multiplies, divides and
// compares are lane-wise the same at any width). Plain functions only: no
// inline or template float code shared with the decoder (CMakeLists.txt).

#pragma once

#include <cstddef>

namespace skimmer::js8::simd
{
    // syncjs8()'s sync metric over bins ia..ib, a bin a lane, 64 at once
    // (see syncjs8() in js8_decoder.cpp for what each lane computes).
    struct MetricArgs
    {
        float const *         S;          // spectra, row by row (zero padded)
        std::size_t           sStride;    // floats a row of S
        float *               metric;     // a first pass's kept metric, or null
        std::size_t           mStride;    // floats a row of metric
        unsigned char const * useKept;    // by j + jz: take metric's value
        int const *           costas;     // [3][7]
        int                   jz;
        int                   jstrt;
        int                   nhsym;
        int                   ia;
        int                   ib;
        float *               maxValue;   // by bin - ia
        int *                 maxIndex;   // by bin - ia
    };

    void syncMetric(MetricArgs const & a);

    // syncjs8d(i0 + l, delf) for l in [0, count), count <= 8: re and im the
    // real and imaginary parts of cd0 (np2 of them, then at least 8 more
    // readable), w syncjs8d()'s adjusted Costas waveform for delf
    // ([3][7][n] complex, interleaved). A lane whose result is a NaN is the
    // caller's to make again with syncjs8d() itself (its complex multiply
    // recovers infinities from NaNs; ours does not).
    void syncTime(int n, int np2, float const * re, float const * im,
                  float const * w, int i0, int count, float * out);

    // syncjs8d(i0, ifr / 2) for the 16 lanes l = ifr + NFSRCH (lanes past
    // 2 * NFSRCH computed from wT's padding and dropped): wT the adjusted
    // waveforms by [3][7][n], then re of 16 lanes, then im of 16 lanes.
    void syncFreq(int n, int np2, float const * re, float const * im,
                  float const * wT, int i0, float * out);
}
