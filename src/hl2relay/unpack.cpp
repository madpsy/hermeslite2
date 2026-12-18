// hl2relay: unpacking the radio's wideband samples (see unpack.h).
//
// The block is one MSB-first bit stream, its bytes in each 32-bit word in reverse (the words are little-endian): byte s
// of the stream is byte 3 - s % 4 of word s / 4. Eight samples take B bytes of it, so the SIMD paths work on groups of
// eight: one 16-byte load from the word the group starts in, one byte shuffle that both reverses the words and puts
// each sample's bytes at the top of its lane, a left shift per lane (the sample's bit offset in its first byte, the
// same in every group) and a mask that keeps the sample's B bits. 8, 10 and 12 bits fit 16-bit lanes (offset + B <=
// 16); 11 bits can span three bytes, so it uses 32-bit lanes and keeps their top halves. A group that starts part way
// into a word (10 and 11 bits) has a shuffle of its own for each of the four places it can start. The last group or
// two, whose 16-byte load would pass the block's end, go one sample at a time.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "unpack.h"

#include <cstddef>

#if defined(__aarch64__)
#include <arm_neon.h>
#define HL2_NEON 1
#elif defined(__x86_64__) || defined(__i386__)
#include <immintrin.h>
#define HL2_X86 1
#endif

namespace {

// byte s of the stream, as an offset from the start of the word it is in or an earlier one
inline size_t mem_index(size_t s) { return (s & ~size_t(3)) | (3 - (s & 3)); }

// samples k0..n-1, each from the (up to) three stream bytes it lies in
void tail(int16_t *out, const uint8_t *p, size_t nbytes, int B, int k0, int n) {
    const uint16_t mask = uint16_t(0xffffu << (16 - B));
    for (int k = k0; k < n; k++) {
        const size_t bit = size_t(k) * size_t(B), i = bit >> 3;
        uint32_t v = uint32_t(p[mem_index(i)]) << 16;
        if (i + 1 < nbytes) v |= uint32_t(p[mem_index(i + 1)]) << 8;
        if (i + 2 < nbytes) v |= p[mem_index(i + 2)];
        out[k] = int16_t(uint16_t(uint32_t(v << (8 + (bit & 7))) >> 16) & mask);
    }
}

struct Kernel {
    int bits = 0;                           // = stream bytes per group of eight samples
    alignas(16) uint8_t shuf[4][2][16];     // [where the group starts in its word][lanes 0-3, 4-7 (11 bits)]
    alignas(16) int16_t shift16[8];         // each sample's offset in its first byte (8, 10, 12 bits)
    alignas(16) uint16_t mult16[8];         // 2^offset (x86: a multiply is the per-lane shift)
    alignas(16) int32_t shift32[8];         // (11 bits)
    alignas(16) uint32_t mult32[8];
    uint16_t mask = 0;
};

Kernel make_kernel(int B) {
    Kernel K;
    K.bits = B;
    K.mask = uint16_t(0xffffu << (16 - B));
    for (int ph = 0; ph < 4; ph++)
        for (int h = 0; h < 2; h++)
            for (int b = 0; b < 16; b++) K.shuf[ph][h][b] = 0x80;     // (0x80: a zero byte, on NEON and SSSE3)
    for (int j = 0; j < 8; j++) {
        const int bit = j * B, i = bit >> 3, r = bit & 7;
        K.shift16[j] = int16_t(r);
        K.mult16[j] = uint16_t(1u << r);
        K.shift32[j] = r;
        K.mult32[j] = 1u << r;
        for (int ph = 0; ph < 4; ph++) {
            if (B != 11) {                  // lane j (little-endian): the low byte, then the high one
                K.shuf[ph][0][2 * j] = uint8_t(mem_index(size_t(ph + i + 1)));
                K.shuf[ph][0][2 * j + 1] = uint8_t(mem_index(size_t(ph + i)));
            } else {
                uint8_t *l = K.shuf[ph][j / 4] + 4 * (j % 4);
                l[3] = uint8_t(mem_index(size_t(ph + i)));
                l[2] = uint8_t(mem_index(size_t(ph + i + 1)));
                l[1] = uint8_t(mem_index(size_t(ph + i + 2)));
            }
        }
    }
    return K;
}

const Kernel *kernel(int B) {
    static const Kernel k8 = make_kernel(8), k10 = make_kernel(10), k11 = make_kernel(11), k12 = make_kernel(12);
    switch (B) {
    case 8: return &k8;
    case 10: return &k10;
    case 11: return &k11;
    case 12: return &k12;
    default: return nullptr;
    }
}

#if HL2_NEON
// the groups that can be loaded whole; returns the samples written
int groups(int16_t *out, const uint8_t *p, size_t nbytes, const Kernel &K, int n) {
    int k = 0;
    size_t s = 0;
    const uint16x8_t mask = vdupq_n_u16(K.mask);
    if (K.bits != 11) {
        const int16x8_t sh = vld1q_s16(K.shift16);
        const uint8x16_t t[4] = {vld1q_u8(K.shuf[0][0]), vld1q_u8(K.shuf[1][0]), vld1q_u8(K.shuf[2][0]),
                                 vld1q_u8(K.shuf[3][0])};
        for (; k + 8 <= n; k += 8, s += size_t(K.bits)) {
            const size_t a = s & ~size_t(3);
            if (a + 16 > nbytes) break;
            const uint8x16_t b = vqtbl1q_u8(vld1q_u8(p + a), t[s & 3]);
            const uint16x8_t v = vandq_u16(vshlq_u16(vreinterpretq_u16_u8(b), sh), mask);
            vst1q_s16(out + k, vreinterpretq_s16_u16(v));
        }
    } else {
        const int32x4_t sh0 = vld1q_s32(K.shift32), sh1 = vld1q_s32(K.shift32 + 4);
        for (; k + 8 <= n; k += 8, s += 11) {
            const size_t a = s & ~size_t(3);
            if (a + 16 > nbytes) break;
            const uint8x16_t x = vld1q_u8(p + a);
            const uint32x4_t v0 = vshlq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(x, vld1q_u8(K.shuf[s & 3][0]))), sh0);
            const uint32x4_t v1 = vshlq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(x, vld1q_u8(K.shuf[s & 3][1]))), sh1);
            const uint16x8_t v = vandq_u16(vcombine_u16(vshrn_n_u32(v0, 16), vshrn_n_u32(v1, 16)), mask);
            vst1q_s16(out + k, vreinterpretq_s16_u16(v));
        }
    }
    return k;
}
bool have_simd() { return true; }
const char *simd_name = "neon";
#elif HL2_X86
__attribute__((target("sse4.1")))
int groups(int16_t *out, const uint8_t *p, size_t nbytes, const Kernel &K, int n) {
    int k = 0;
    size_t s = 0;
    const __m128i mask = _mm_set1_epi16(int16_t(K.mask));
    if (K.bits != 11) {
        const __m128i mul = _mm_load_si128(reinterpret_cast<const __m128i *>(K.mult16));
        for (; k + 8 <= n; k += 8, s += size_t(K.bits)) {
            const size_t a = s & ~size_t(3);
            if (a + 16 > nbytes) break;
            const __m128i x = _mm_loadu_si128(reinterpret_cast<const __m128i *>(p + a));
            const __m128i t = _mm_load_si128(reinterpret_cast<const __m128i *>(K.shuf[s & 3][0]));
            const __m128i v = _mm_and_si128(_mm_mullo_epi16(_mm_shuffle_epi8(x, t), mul), mask);
            _mm_storeu_si128(reinterpret_cast<__m128i *>(out + k), v);
        }
    } else {
        const __m128i mul0 = _mm_load_si128(reinterpret_cast<const __m128i *>(K.mult32));
        const __m128i mul1 = _mm_load_si128(reinterpret_cast<const __m128i *>(K.mult32 + 4));
        for (; k + 8 <= n; k += 8, s += 11) {
            const size_t a = s & ~size_t(3);
            if (a + 16 > nbytes) break;
            const __m128i x = _mm_loadu_si128(reinterpret_cast<const __m128i *>(p + a));
            const __m128i t0 = _mm_load_si128(reinterpret_cast<const __m128i *>(K.shuf[s & 3][0]));
            const __m128i t1 = _mm_load_si128(reinterpret_cast<const __m128i *>(K.shuf[s & 3][1]));
            const __m128i v0 = _mm_srai_epi32(_mm_mullo_epi32(_mm_shuffle_epi8(x, t0), mul0), 16);
            const __m128i v1 = _mm_srai_epi32(_mm_mullo_epi32(_mm_shuffle_epi8(x, t1), mul1), 16);
            _mm_storeu_si128(reinterpret_cast<__m128i *>(out + k), _mm_and_si128(_mm_packs_epi32(v0, v1), mask));
        }
    }
    return k;
}
bool have_simd() {
    static const bool h = [] {
        __builtin_cpu_init();
        return __builtin_cpu_supports("sse4.1") != 0;
    }();
    return h;
}
const char *simd_name = "sse4.1";
#else
int groups(int16_t *, const uint8_t *, size_t, const Kernel &, int) { return 0; }
bool have_simd() { return false; }
const char *simd_name = "scalar";
#endif

}  // namespace

int unpack_s16_scalar(int16_t *out, const uint8_t *words, int nw, int bits) {
    if (!kernel(bits) || nw <= 0) return 0;
    const int n = int(32 * int64_t(nw) / bits);
    tail(out, words, size_t(nw) * 4, bits, 0, n);
    return n;
}

int unpack_s16(int16_t *out, const uint8_t *words, int nw, int bits) {
    const Kernel *K = kernel(bits);
    if (!K || nw <= 0) return 0;
    const int n = int(32 * int64_t(nw) / bits);
    const size_t nbytes = size_t(nw) * 4;
    const int k = have_simd() ? groups(out, words, nbytes, *K, n) : 0;
    tail(out, words, nbytes, bits, k, n);
    return n;
}

const char *unpack_simd() { return have_simd() ? simd_name : "scalar"; }
