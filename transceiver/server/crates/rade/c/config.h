/* Opus's configuration for the parts of it RADE's transmitter uses: what Opus's configure gives the build rade_c makes
 * (cmake/BuildOpus.cmake: --enable-osce --enable-dred), less what only concerns the parts left out (DRED, OSCE, the
 * 24-bit and deep PLC options). On 64-bit ARM, Opus's NEON kernels as its own build has them; elsewhere the portable
 * ones, vec.h picking AVX or SSE from the compiler's own macros (Opus's build would choose x86 kernels at run time). DISABLE_DEBUG_FLOAT as there: Opus's own models (the pitch network, FARGAN) keep only their int8 copies of
 * the quantised layers, so the same kernels run; RADE's encoder keeps its float weights (rade_enc_data.c undefines it).
 * build.rs compiles every file with opus_rename.h included first (-include), which renames Opus's symbols. */
#ifndef HL2RADE_CONFIG_H
#define HL2RADE_CONFIG_H
#define OPUS_BUILD 1
#define FLOAT_APPROX 1
#define VAR_ARRAYS 1
#define HAVE_LRINT 1
#define HAVE_LRINTF 1
#define ENABLE_HARDENING 1
#define DISABLE_DEBUG_FLOAT 1
#define SUPPRESS_PERF_WARNINGS 1
/* 64-bit ARM: Opus's NEON kernels, chosen at build time as its own build for such a CPU does (every one has NEON). The
 * dot-product instructions aren't assumed (the Pi 4's CPU hasn't them): they change only how integer sums are made, not
 * what they come to. */
#if defined(__aarch64__)
#define OPUS_ARM_MAY_HAVE_NEON_INTR 1
#define OPUS_ARM_PRESUME_NEON_INTR 1
#define OPUS_ARM_PRESUME_AARCH64_NEON_INTR 1
#endif
#endif
