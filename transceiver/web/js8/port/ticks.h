// A clock for FFTW's planner to measure plans with, where they're made (build.sh, JS8_MEASURE): it has none for
// WebAssembly, and without one only guesses.
#pragma once
#ifdef __cplusplus
extern "C"
#endif
double emscripten_get_now(void); // ms
#define HAVE_TICK_COUNTER 1
typedef double ticks;
static inline ticks getticks(void) { return emscripten_get_now() * 1e4; }
static inline double elapsed(ticks to, ticks from) { return to - from; }
