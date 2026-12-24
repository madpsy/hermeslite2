// HL2TRX: of the receiver project's ft8_ldpc.h only what js8_bp.cpp takes from it (see ft8_ldpc.cpp).
#pragma once

namespace ft8 {

// tanhf as the reference has it: glibc 2.39's (sysdeps/ieee754/flt-32
// s_tanhf.c and the s_expm1f.c it calls, fdlibm's, no FMA in x86-64's
// build), line for line, so that every platform has the reference's tanh
// whatever its libm (glibc 2.41's tanhf, the Pi's, is CORE-MATH's correctly
// rounded one and differs in the last bit now and then; mingw's differs).
// Equal to glibc 2.39's tanhf on every float ([ft8-tanhf-libm], x86-64).
float tanhf_glibc(float x);

// y(i) = tanhf_glibc(x(i)), i < n: eight at a time on x86-64 with AVX2 and
// on aarch64 with NEON (bp_tanhf_vector() true), one by one elsewhere and
// for non-finite x. decode174_91's tanh(-toc/2).
void bp_tanhf(const float* x, float* y, int n);
bool bp_tanhf_vector();

}  // namespace ft8
