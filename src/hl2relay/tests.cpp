// hl2relay: unit tests for the standard-output path (stdout.h): unpacking, the block timeline and the sink.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "stdout.h"

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

static int failures = 0;
#define CHECK(c)                                                                \
    do {                                                                        \
        if (!(c)) { fprintf(stderr, "%s:%d: CHECK(%s)\n", __FILE__, __LINE__, #c); failures++; } \
    } while (0)

// B-bit samples packed MSB first into little-endian 32-bit words, as the gateware sends them
static std::vector<uint8_t> pack(const std::vector<int> &s, int B) {
    std::vector<uint8_t> out;
    uint64_t acc = 0;
    int nb = 0;
    for (int v : s) {
        acc = (acc << B) | (uint64_t(uint32_t(v)) & ((1u << B) - 1));
        nb += B;
        while (nb >= 32) {
            const uint32_t w = uint32_t(acc >> (nb - 32));
            nb -= 32;
            for (int k = 0; k < 4; k++) out.push_back(uint8_t(w >> (8 * k)));
        }
    }
    CHECK(nb == 0);
    return out;
}

static std::vector<int> ramp(int n, int B, int seed) {
    std::vector<int> s(static_cast<size_t>(n));
    const int lo = -(1 << (B - 1)), span = 1 << B;
    for (int i = 0; i < n; i++) s[size_t(i)] = lo + int((uint32_t(i) * 2654435761u + uint32_t(seed)) % uint32_t(span));
    s[0] = lo;                              // the extremes
    s[1] = (1 << (B - 1)) - 1;
    s[2] = 0;
    s[3] = -1;
    return s;
}

static void test_unpack() {
    for (int B : {8, 10, 11, 12}) {
        const int n = wb_block_samples(B), nw = wb_block_words(B);
        CHECK(n * B == nw * 32);
        const std::vector<int> s = ramp(n, B, B);
        const std::vector<uint8_t> w = pack(s, B);
        CHECK(int(w.size()) == nw * 4);
        std::vector<int16_t> out(size_t(n) + 8, 0x5555);
        CHECK(unpack_s16(out.data(), w.data(), nw, B) == n);
        bool same = true;
        for (int i = 0; i < n; i++) same &= out[size_t(i)] == int16_t(s[size_t(i)] * (1 << (16 - B)));
        CHECK(same);
        CHECK(out[size_t(n)] == 0x5555);    // nothing written past the block
        CHECK(out[0] == -32768);
        CHECK(out[1] == 32767 - ((1 << (16 - B)) - 1));
    }
    int16_t o[4];
    uint8_t w[4] = {};
    CHECK(unpack_s16(o, w, 1, 9) == 0);     // (not a width the radio sends)
}

// the SIMD path against the scalar one: random words (every bit pattern, the extremes too), every length from one word
// to a block and past it, so that each group start in a word and every tail length is covered
static void test_unpack_simd() {
    uint32_t x = 12345;
    std::vector<uint8_t> w(4 * 400);
    for (auto &b : w) { x = x * 1664525u + 1013904223u; b = uint8_t(x >> 24); }
    for (int i = 0; i < 8; i++) w[size_t(i)] = i < 4 ? 0xff : 0x00;
    for (int B : {8, 10, 11, 12}) {
        bool same = true;
        for (int nw = 1; nw <= 400; nw++) {
            const int n = 32 * nw / B;
            std::vector<int16_t> a(size_t(n) + 16, 0x1234), b(size_t(n) + 16, 0x1234);
            same &= unpack_s16(a.data(), w.data(), nw, B) == n;
            same &= unpack_s16_scalar(b.data(), w.data(), nw, B) == n;
            same &= a == b;                             // (including nothing written past n)
        }
        for (int off = 1; off < 4; off++) {             // (words not 4-byte aligned in memory)
            const int nw = wb_block_words(B), n = wb_block_samples(B);
            std::vector<int16_t> a(static_cast<size_t>(n)), b(static_cast<size_t>(n));
            unpack_s16(a.data(), w.data() + off, nw, B);
            unpack_s16_scalar(b.data(), w.data() + off, nw, B);
            same &= a == b;
        }
        CHECK(same);
    }
    int16_t o[8];
    CHECK(unpack_s16(o, w.data(), 0, 12) == 0);
    CHECK(unpack_s16_scalar(o, w.data(), 4, 9) == 0);
}

// (not a check) how fast a block unpacks, both ways
static void bench_unpack() {
    std::vector<uint8_t> w(4 * 400, 0x5a);
    std::vector<int16_t> o(1024);
    for (int B : {12, 11, 10, 8}) {
        const int nw = wb_block_words(B), n = wb_block_samples(B), reps = 200000;
        double t[2];
        for (int simd = 0; simd < 2; simd++) {
            auto t0 = std::chrono::steady_clock::now();
            for (int r = 0; r < reps; r++) {
                w[size_t(r % 64)] = uint8_t(r);
                if (simd) unpack_s16(o.data(), w.data(), nw, B);
                else unpack_s16_scalar(o.data(), w.data(), nw, B);
                asm volatile("" : : "r"(o.data()) : "memory");
            }
            t[simd] = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count() / reps / n * 1e9;
        }
        printf("unpack %d bits: %s %.3f ns/sample, scalar %.3f ns/sample (%.1f x); 76.8 MS/s takes %.0f %% of a core\n",
               B, unpack_simd(), t[1], t[0], t[0] / t[1], t[1] * 76.8e6 / 1e9 * 100);
    }
}

static void test_timeline() {
    using T = BlockTimeline;
    const uint64_t bs = 1024;
    {
        T tl(76.8e6);
        CHECK(tl.place(5000, bs).kind == T::FIRST);
        CHECK(tl.place(5000 + bs, bs).kind == T::NEXT);
        T::Step s = tl.place(5000 + 4 * bs, bs);            // two blocks lost
        CHECK(s.kind == T::GAP && s.gap == int64_t(2 * bs));
        CHECK(tl.place(5000 + 5 * bs, bs).kind == T::NEXT);
        CHECK(tl.place(5000 + 3 * bs, bs).kind == T::STALE);  // late, already filled with zeros
        CHECK(tl.place(5000 + 5 * bs, bs).kind == T::STALE);  // a duplicate
        CHECK(tl.place(5000 + 6 * bs, bs).kind == T::NEXT);
    }
    {
        T tl(76.8e6);                                       // a damaged header, then the stream as before
        tl.place(0, bs);
        CHECK(tl.place(bs + 7, bs).kind == T::BAD);         // not a whole number of blocks
        CHECK(tl.place(2 * bs, bs).kind == T::GAP);         // (the damaged block's samples: zeros)
        CHECK(tl.place(3 * bs, bs).kind == T::NEXT);
    }
    {
        T tl(76.8e6);                                       // the radio restarted: believed when the next follows
        tl.place(1000000000, bs);
        CHECK(tl.place(1000000000 + bs, bs).kind == T::NEXT);
        CHECK(tl.place(77, bs).kind == T::BAD);
        CHECK(tl.place(500, bs).kind == T::BAD);            // (doesn't follow on from 77)
        T::Step s = tl.place(500 + bs, bs);
        CHECK(s.kind == T::RESYNC);
        CHECK(tl.place(500 + 2 * bs, bs).kind == T::NEXT);
    }
    {
        T tl(76.8e6);                                       // 48-bit wrap
        const uint64_t top = (uint64_t(1) << 48) - 512;
        tl.place(top, bs);
        CHECK(tl.place(top + bs, bs).kind == T::NEXT);      // (passes the wrap)
        CHECK(tl.place((top + 2 * bs) & ((uint64_t(1) << 48) - 1), bs).kind == T::NEXT);
        T::Step s = tl.place((top + 5 * bs) & ((uint64_t(1) << 48) - 1), bs);
        CHECK(s.kind == T::GAP && s.gap == int64_t(2 * bs));
    }
    {
        T tl(76.8e6);                                       // more than a second ahead: not believed at once
        tl.place(0, bs);
        const uint64_t far = (uint64_t(76.8e6) / bs + 2) * bs;
        CHECK(tl.place(far, bs).kind == T::BAD);
        CHECK(tl.place(far + bs, bs).kind == T::RESYNC);
    }
}

static std::vector<uint8_t> block_words(int B, int seed, std::vector<int16_t> *expect) {
    const std::vector<int> s = ramp(wb_block_samples(B), B, seed);
    if (expect)
        for (int v : s) expect->push_back(int16_t(v * (1 << (16 - B))));
    return pack(s, B);
}

static std::vector<int16_t> drain_all(StdoutSink &k) {
    std::vector<uint8_t> b(1 << 22);
    const size_t n = k.drain(b.data(), b.size());
    std::vector<int16_t> s(n / 2);
    std::memcpy(s.data(), b.data(), n & ~size_t(1));
    return s;
}

static void test_sink() {
    const int B = 12, bs = wb_block_samples(B), nw = wb_block_words(B);
    {
        StdoutSink k(-1, 76.8e6);                           // in order, then a gap, a stale block and a bad header
        std::vector<int16_t> want;
        std::vector<uint8_t> w0 = block_words(B, 1, &want), w1 = block_words(B, 2, &want);
        k.block(w0.data(), nw, B, 100);
        k.block(w1.data(), nw, B, 100 + bs);
        want.insert(want.end(), size_t(2 * bs), 0);         // blocks 2 and 3 lost
        std::vector<uint8_t> w4 = block_words(B, 4, &want);
        k.block(w4.data(), nw, B, 100 + 4 * bs);
        k.block(w1.data(), nw, B, 100 + bs);                // stale: dropped
        k.block(w1.data(), nw, B, 100 + 5 * bs + 3);        // a damaged header: dropped
        want.insert(want.end(), size_t(bs), 0);             // (and its samples are zeros)
        std::vector<uint8_t> w6 = block_words(B, 6, &want);
        k.block(w6.data(), nw, B, 100 + 6 * bs);
        CHECK(drain_all(k) == want);
        CHECK(k.samples_lost() == uint64_t(3 * bs));
        CHECK(k.gaps() == 2);
        CHECK(k.samples_overrun() == 0 && k.restarts() == 0);
    }
    {
        StdoutSink k(-1, 76.8e6, size_t(bs) * 2 * 3);       // room for three blocks: the reader stalls
        std::vector<int16_t> want;
        std::vector<uint8_t> w[6];
        for (int i = 0; i < 6; i++) w[i] = block_words(B, 10 + i, i < 3 || i == 5 ? &want : nullptr);
        for (int i = 0; i < 5; i++) k.block(w[i].data(), nw, B, uint64_t(i) * bs);
        CHECK(k.samples_overrun() == uint64_t(2 * bs));     // blocks 3 and 4: no room
        std::vector<int16_t> got = drain_all(k);            // the reader comes back
        CHECK(got.size() == size_t(3 * bs));
        k.block(w[5].data(), nw, B, 5 * uint64_t(bs));      // zeros for 3 and 4, then 5
        std::vector<int16_t> rest = drain_all(k);
        got.insert(got.end(), rest.begin(), rest.end());
        want.insert(want.begin() + 3 * bs, size_t(2 * bs), 0);
        CHECK(got == want);
        CHECK(k.samples_lost() == 0);
    }
    {
        StdoutSink k(-1, 3 * 896 + 100, size_t(bs) * 2);    // a 'second' of 3.1 blocks; room for one
        std::vector<int16_t> want;
        std::vector<uint8_t> w0 = block_words(B, 20, &want), w5 = block_words(B, 25, &want);
        k.block(w0.data(), nw, B, 0);
        for (int i = 1; i <= 4; i++) k.block(w0.data(), nw, B, uint64_t(i) * bs);   // all owed
        CHECK(k.samples_overrun() == uint64_t(4 * bs));
        std::vector<int16_t> got = drain_all(k);
        k.block(w5.data(), nw, B, 5 * uint64_t(bs));        // owed 4 blocks > a second: dropped, timing afresh
        CHECK(k.restarts() == 1);
        std::vector<int16_t> rest = drain_all(k);
        got.insert(got.end(), rest.begin(), rest.end());
        CHECK(got == want);
    }
    {
        StdoutSink k(-1, 76.8e6);                           // 8 bits: 1024-sample blocks, scaled to 16 bits
        std::vector<int16_t> want;
        std::vector<uint8_t> w = block_words(8, 30, &want);
        k.block(w.data(), wb_block_words(8), 8, 0);
        CHECK(drain_all(k) == want);
    }
}

int main() {
    test_unpack();
    test_unpack_simd();
    test_timeline();
    test_sink();
    if (getenv("HL2_BENCH")) bench_unpack();
    if (failures) { fprintf(stderr, "%d checks failed\n", failures); return 1; }
    printf("hl2relay tests: all passed\n");
    return 0;
}
