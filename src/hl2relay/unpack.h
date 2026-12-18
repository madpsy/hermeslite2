// hl2relay: unpacking the radio's wideband samples (B bits each, MSB first within little-endian 32-bit words) into
// int16 at the ADC's full scale: a sample's B bits are the top bits of its int16.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <cstdint>

// nw words of B-bit samples (B = 8, 10, 11 or 12) into out[]; returns the samples written (32 nw / B, rounded down;
// 0 for another B). Uses NEON on arm64 and SSE4.1 on x86 when the CPU has it, else unpack_s16_scalar.
int unpack_s16(int16_t *out, const uint8_t *words, int nw, int bits);

// the same, one sample at a time (the reference, and the tail of a block)
int unpack_s16_scalar(int16_t *out, const uint8_t *words, int nw, int bits);

// what unpack_s16 uses here: "neon", "sse4.1" or "scalar"
const char *unpack_simd();
