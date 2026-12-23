// DdcStream: group widths, lost and damaged datagrams, SYNCs and markers.
//   ddcstream_test                 the tests
//   ddcstream_test FILE OUT        decodes a capture (fakeradio --capture) into OUT, to compare with another decoder:
//                                  for each run of samples u32 DDC, u32 epoch, u64 first sample, u32 count, the samples
//   ddcstream_test bench           what decoding costs
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "ddcstream.h"
#include "wire.h"

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#define CHECK(x) do { if (!(x)) { printf("FAILED line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

using Group = std::vector<uint32_t>;

static Group group(int tag, int e, int bits, const std::vector<std::pair<int, int>> &iq) {
    std::vector<int> b;
    auto put = [&](int v, int n) { for (int j = n - 1; j >= 0; j--) b.push_back((v >> j) & 1); };
    put(tag, 4);
    put(e, 4);
    for (auto &p : iq) { put(p.second, bits); put(p.first, bits); }     // (imaginary first)
    b.resize(512);
    Group g(16);
    for (int k = 0; k < 512; k++) g[size_t(k / 32)] = g[size_t(k / 32)] << 1 | uint32_t(b[size_t(k)]);
    return g;
}
static Group flat(int tag, int v) { return group(tag, 0, 16, std::vector<std::pair<int, int>>(15, {v, v})); }
static Group marker(int tag, int epoch, int r2, int bits, uint64_t tick, bool enable = true) {
    const uint32_t r = 50u * uint32_t(r2);
    const uint32_t cfg = (r & 0x1ff) | (r >> 9 & 1) << 24 | uint32_t(enable) << 22 | uint32_t(wire::bits_code(bits)) << 19;
    Group g(16);
    g[0] = uint32_t(tag) << 28 | 15u << 24 | uint32_t(epoch) << 16 | (cfg >> 8 & 0xffff);
    g[1] = (cfg & 0xff) << 24 | (cfg >> 24 & 1) << 16 | uint32_t(tick >> 32);
    g[2] = uint32_t(tick);
    return g;
}
static Group syn(int tag, int epoch, uint32_t next) {
    Group g(16);
    g[0] = uint32_t(tag) << 28 | 14u << 24 | uint32_t(epoch) << 16 | next;
    return g;
}
static std::vector<uint8_t> datagram(uint32_t seq, uint32_t index, const std::vector<Group> &gs) {
    const uint32_t nw = uint32_t(16 * gs.size());
    std::vector<uint32_t> w = {wire::KOD1, seq, (24 + 4 * nw) << 16, wire::KOW2, seq, 7, 9, index, nw};
    for (auto &g : gs) w.insert(w.end(), g.begin(), g.end());
    std::vector<uint8_t> b(4 * w.size());
    std::memcpy(b.data(), w.data(), b.size());
    return b;
}

struct Run { int ddc; Epoch ep; uint64_t first; std::vector<cs16> s; };
struct Collect : DdcStream::Sink {
    std::vector<Run> runs;
    int desyncs = 0;
    void iq(int d, const Epoch &ep, uint64_t first, const cs16 *s, size_t n) override {
        runs.push_back({d, ep, first, std::vector<cs16>(s, s + n)});
    }
    void adc_status(uint32_t w, uint32_t s) override { CHECK(w == 7 && s == 9); }
    void desync(int) override { desyncs++; }
};
static bool feed(DdcStream &d, const std::vector<uint8_t> &b, Collect &c) { return d.datagram(b.data(), b.size(), c); }

static void widths() {
    for (int bits : {8, 10, 12, 14, 16}) {
        const int s = wire::group_samples(bits), lim = 1 << (bits - 1);
        for (int e = 0; e <= 16 - bits; e++) {
            std::vector<std::pair<int, int>> v;
            for (int k = 0; k < s; k++) v.push_back({(k * 37) % (2 * lim) - lim, lim - 1 - (k * 53) % (2 * lim)});
            const Group g = group(3, e, bits, v);
            cs16 o[32];
            CHECK(decode_group(g.data(), bits, o) == s);
            for (int k = 0; k < s; k++)
                CHECK(o[k].real() == v[size_t(k)].first * (1 << e) && o[k].imag() == v[size_t(k)].second * (1 << e));
        }
    }
}

static void losses() {
    DdcStream d(15);
    Collect c;
    CHECK(feed(d, datagram(1, 0, {marker(2, 7, 1, 16, 1234), flat(2, 1), flat(2, 2)}), c));
    CHECK(c.runs.empty());                                              // (held until a SYNC)
    CHECK(feed(d, datagram(3, 96, {flat(2, 5), syn(2, 7, 5)}), c));     // datagram 2, two groups, is lost
    CHECK(c.runs.size() == 1 && c.runs[0].first == 0 && c.runs[0].s.size() == 75);
    for (int k = 0; k < 75; k++) { const int w[] = {1, 2, 0, 0, 5}; CHECK(c.runs[0].s[size_t(k)] == cs16(int16_t(w[k / 15]), int16_t(w[k / 15]))); }
    CHECK(d.stats().lost == 1 && d.stats().groups_missing == 2);
    CHECK(c.runs[0].ep.sample_tick(0) == ((1234 - 1028) & 0xffffffffffffull) && c.runs[0].ep.sample_tick(10) == 1234 + 1000 - 1028);
    CHECK(feed(d, datagram(4, 128, {flat(2, 6), syn(2, 7, 6)}), c));
    CHECK(c.runs.size() == 2 && c.runs[1].first == 75 && c.runs[1].s.size() == 15);
    // a new marker: what was held goes out, samples count from 0 again
    CHECK(feed(d, datagram(5, 160, {flat(2, 7), marker(2, 8, 2, 16, 99999), flat(2, 8), syn(2, 8, 1)}), c));
    CHECK(c.runs.size() == 4 && c.runs[2].first == 90 && c.runs[2].ep.epoch == 7 && c.runs[3].first == 0 && c.runs[3].ep.r2 == 2);
    // a lost marker: the epoch doesn't fit, so nothing until the next one
    CHECK(feed(d, datagram(7, 300, {flat(2, 9), syn(2, 10, 1), flat(2, 9), syn(2, 10, 2)}), c));
    CHECK(c.runs.size() == 4 && c.desyncs == 1);
    CHECK(feed(d, datagram(8, 364, {marker(2, 11, 1, 16, 5), flat(2, 1), syn(2, 11, 1)}), c));
    CHECK(c.runs.size() == 5);
    // a break too long to count: released again
    auto late = datagram(20, 0, {flat(2, 1), syn(2, 11, 9)});
    late[20] = 200;
    late[21] = 2;                               // window 712, not 7
    struct Any : Collect { void adc_status(uint32_t, uint32_t) override {} } any;
    DdcStream l = DdcStream(15);
    CHECK(feed(l, datagram(8, 364, {marker(2, 11, 1, 16, 5), flat(2, 1), syn(2, 11, 1)}), any));
    CHECK(l.datagram(late.data(), late.size(), any) && any.desyncs == 1 && any.runs.size() == 1);
    // disabled
    CHECK(feed(d, datagram(9, 412, {marker(2, 12, 1, 16, 5, false), flat(2, 1), syn(2, 12, 1)}), c));
    CHECK(c.runs.size() == 5 && c.desyncs == 1);
    // switched off with a configuration of zeros, beside another's samples
    Group off = marker(3, 9, 1, 16, 77, false);
    off[0] &= 0xffff0000;
    off[1] &= 0xffff;
    DdcStream o(15);
    Collect k;
    CHECK(feed(o, datagram(1, 0, {marker(2, 7, 1, 16, 1234), off, flat(2, 1), syn(2, 7, 1)}), k));
    CHECK(o.stats().corrupt == 0 && k.runs.size() == 1 && k.desyncs == 0);
    // but not switched on with it
    off[0] |= 1u << 14;
    CHECK(!feed(o, datagram(2, 64, {off}), k) && o.stats().corrupt == 1);
}

static void damage() {
    const auto good = datagram(1, 0, {marker(0, 1, 1, 10, 0), group(0, 2, 10, std::vector<std::pair<int, int>>(25, {5, -5})), syn(0, 1, 1)});
    DdcStream ok(15);
    Collect c;
    CHECK(feed(ok, good, c) && c.runs.size() == 1);
    auto bad = [&](size_t at, uint8_t x, const char *why) {
        auto b = good;
        b[at] ^= x;
        DdcStream d(15);
        Collect n;
        CHECK(!feed(d, b, n) && n.runs.empty() && d.stats().corrupt == 1);
        if (std::string(d.why()) != why) { printf("FAILED: %s, not %s\n", d.why(), why); exit(1); }
    };
    bad(0, 1, "header");
    bad(10, 1, "KOD1 length");
    bad(12, 1, "frame magic");
    bad(32, 16, "KOW2 length");
    bad(36 + 64 + 3, 0x0b, "data group");       // e = 9 with 10 bits
    bad(36 + 64 + 60, 1, "data group");         // its padding
    bad(36 + 128 + 40, 1, "SYNC padding");
    bad(36 + 30, 1, "marker padding");
    bad(36 + 7, 1, "marker configuration");     // R no multiple of 50
    DdcStream ten(10);                          // a receiver the radio hasn't got
    CHECK(!feed(ten, datagram(1, 0, {flat(12, 1)}), c) && std::string(ten.why()) == "DDC tag");
    DdcStream tx(10);                           // the transmit build's snapshot groups are passed over
    Group snap(16);
    snap[0] = 15u << 28 | 1u << 24;
    CHECK(feed(tx, datagram(1, 0, {snap}), c));
}

static int decode_file(const char *in, const char *out) {
    struct Out : DdcStream::Sink {
        FILE *f;
        void iq(int d, const Epoch &ep, uint64_t first, const cs16 *s, size_t n) override {
            const uint32_t h[2] = {uint32_t(d), uint32_t(ep.epoch)}, c = uint32_t(n);
            fwrite(h, 4, 2, f);
            fwrite(&first, 8, 1, f);
            fwrite(&c, 4, 1, f);
            fwrite(static_cast<const void *>(s), 4, n, f);
        }
        void adc_status(uint32_t, uint32_t) override {}
        void desync(int) override {}
    } o;
    FILE *f = fopen(in, "rb");
    o.f = fopen(out, "wb");
    if (!f || !o.f) return 1;
    DdcStream d(15);
    uint16_t n;
    std::vector<uint8_t> b(65536);
    while (fread(&n, 2, 1, f) == 1 && fread(b.data(), 1, n, f) == n) d.datagram(b.data(), n, o);
    fclose(o.f);
    printf("%llu datagrams, %llu lost, %llu corrupt, %llu groups missing, %llu desyncs\n", (unsigned long long) d.stats().datagrams,
           (unsigned long long) d.stats().lost, (unsigned long long) d.stats().corrupt, (unsigned long long) d.stats().groups_missing,
           (unsigned long long) d.stats().desyncs);
    return 0;
}

static void bench() {
    struct Count : DdcStream::Sink {
        uint64_t n = 0;
        void iq(int, const Epoch &, uint64_t, const cs16 *, size_t k) override { n += k; }
        void adc_status(uint32_t, uint32_t) override {}
        void desync(int) override {}
    };
    for (int bits : {8, 10, 12, 14, 16}) {
        const int s = wire::group_samples(bits);
        std::vector<std::pair<int, int>> v;
        for (int k = 0; k < s; k++) v.push_back({k * 5 - 60, 70 - k * 3});
        const Group g = group(0, 0, bits, v);
        Count c;
        DdcStream d(15);
        const auto m = datagram(0, 0, {marker(0, 1, 1, bits, 0)});
        d.datagram(m.data(), m.size(), c);
        std::vector<std::vector<uint8_t>> all;
        uint32_t index = 16, groups = 0;
        for (uint32_t k = 0; k < 20000; k++) {
            std::vector<Group> gs(22, g);
            groups += 21;
            gs.back() = syn(0, 1, groups & 0xffff);
            all.push_back(datagram(k + 1, index, gs));
            index += 22 * 16;
        }
        const auto t0 = std::chrono::steady_clock::now();
        for (auto &b : all) d.datagram(b.data(), b.size(), c);
        const double t = std::chrono::duration<double>(std::chrono::steady_clock::now() - t0).count();
        CHECK(c.n == 20000ull * 21 * uint64_t(s));
        printf("%2d bits: %.0f MS/s; 15 receivers at 768 kS/s take %.2f %% of a core\n", bits, double(c.n) / t / 1e6,
               15 * 768e3 / (double(c.n) / t) * 100);
    }
}

int main(int argc, char **argv) {
    if (argc == 3) return decode_file(argv[1], argv[2]);
    if (argc == 2) { bench(); return 0; }
    widths();
    losses();
    damage();
    printf("ddcstream: ok\n");
}
