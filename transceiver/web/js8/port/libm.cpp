// HL2TRX: the maths functions the decoder calls by their C names, glibc 2.39's (carried in ft8_maths.cpp, ft8_ldpc.cpp
// and js8_bp.cpp) in place of Emscripten's, whose last bits differ: with them the module's every float is the decoder's
// on x86-64 (checked: check.sh). Emscripten's C library gives way to a program's own function of the same name.
#include "ft8_ldpc.h"
#include "ft8_maths.h"
#include "js8_bp.h"

extern "C" {

float logf(float x) { return ft8::logf_glibc(x); }
float log10f(float x) { return ft8::log10f_glibc(x); }
float powf(float x, float y) { return ft8::powf_glibc(x, y); }
float sinf(float x) { return ft8::sinf_glibc(x); }
float cosf(float x) { return ft8::cosf_glibc(x); }
void sincosf(float x, float* s, float* c) { ft8::sincosf_glibc(x, s, c); }
float tanhf(float x) { return ft8::tanhf_glibc(x); }
float atanhf(float x) { return skimmer::js8::bp::atanhf_glibc(x); }

}  // extern "C"
