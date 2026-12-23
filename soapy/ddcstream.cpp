// The kiwi-offload gateware's receiver stream: checked and decoded (see ddcstream.h).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "ddcstream.h"
#include "wire.h"

#include <algorithm>
#include <utility>

using namespace wire;

namespace {

constexpr size_t GROUP_BYTES = 64;
constexpr uint32_t LONG_BREAK = 350;     // ADC status windows of 0.85 ms: 0.3 s
constexpr int SNAP_TAG = 15;            // the transmit gateware's full-band snapshots: not used here

void words(const uint8_t *d, uint32_t g[16]) { std::memcpy(g, d, GROUP_BYTES); }

bool zeros(const uint32_t *g, int from) {
    uint32_t v = 0;
    for (int k = from; k < 16; k++) v |= g[k];
    return v == 0;
}

// {tag, F, epoch, cfg[23:8]}, {cfg[7:0], 7'0, cfg[24], tick[47:32]}, tick[31:0]. cfg: R = 50 r2 in [8:0] and [24],
// the mantissa code in [21:19], enable in [22]
bool marker_fields(const uint32_t *g, Epoch &ep, bool &enable) {
    const uint32_t cfg = (g[0] & 0xffff) << 8 | g[1] >> 24 | ((g[1] >> 16) & 1) << 24;
    const uint32_t r = (cfg & 0x1ff) | ((cfg >> 24) & 1) << 9, code = (cfg >> 19) & 7;
    enable = (cfg >> 22) & 1;
    // (a DDC being switched off has a marker too, and the rest of its configuration may be anything, zeros included)
    if (enable && (r == 0 || r % 50 != 0 || code > 4)) return false;
    ep.epoch = int((g[0] >> 16) & 0xff);
    ep.r2 = int(r / 50);
    ep.bits = enable ? code_bits(int(code)) : 0;
    ep.tick = uint64_t(g[1] & 0xffff) << 32 | g[2];
    return true;
}

bool data_ok(const uint32_t *g, int e, int bits) {
    if (e > 16 - bits) return false;
    const int used = 8 + 2 * group_samples(bits) * bits;    // the bits after them are zero
    const int w = used / 32, rem = used % 32;
    if (rem) return (g[w] & (0xffffffffu >> rem)) == 0 && zeros(g, w + 1);
    return zeros(g, w);
}

}  // namespace

// Field n of B bits, sign-extended and times 2^e. With B and n known at compile time each is two or three instructions.
template <int B, int N> static inline int16_t field(const uint32_t *g, int e) {
    constexpr int start = 8 + N * B, w = start / 32, off = start % 32;
    uint32_t v = g[w] << off;
    if constexpr (off + B > 32) v |= g[w + 1] >> (32 - off);
    return int16_t(uint32_t(int32_t(v) >> (32 - B)) << e);
}
template <int B, int... K> static inline void fields(const uint32_t *g, int e, cs16 *o, std::integer_sequence<int, K...>) {
    ((o[K] = cs16(field<B, 2 * K + 1>(g, e), field<B, 2 * K>(g, e))), ...);
}
template <int B> static int unpack(const uint32_t *g, cs16 *o) {
    constexpr int S = (512 - 8) / (2 * B);
    fields<B>(g, int((g[0] >> 24) & 15), o, std::make_integer_sequence<int, S>());
    return S;
}

int decode_group(const uint32_t g[16], int bits, cs16 *out) {
    switch (bits) {
    case 16: {                          // a pair is the 32 bits from bit 8 of its word on, which is a cs16 as it is
        uint32_t v[15];                 // (e is 0): the compiler makes vectors of this
        for (int k = 0; k < 15; k++) v[k] = g[k] << 8 | g[k + 1] >> 24;
        std::memcpy(static_cast<void *>(out), v, sizeof v);
        return 15;
    }
    case 14: return unpack<14>(g, out);
    case 12: return unpack<12>(g, out);
    case 10: return unpack<10>(g, out);
    default: return unpack<8>(g, out);
    }
}

// (128 groups between SYNCs; more only when a SYNC was lost)
cs16 *DdcStream::Ddc::room(size_t more) {
    if (n + more > cap) {
        const size_t c = std::max<size_t>(2 * cap, std::max<size_t>(n + more, 8192));
        std::unique_ptr<cs16[]> b(new cs16[c]);
        std::copy(stage.get(), stage.get() + n, b.get());
        stage = std::move(b);
        cap = c;
    }
    return stage.get() + n;
}

void DdcStream::reset() {
    for (Ddc &d : ddc_) d = Ddc();
    have_seq_ = have_index_ = false;
}

const char *DdcStream::check(const uint8_t *d, size_t len) const {
    if (len < RADIO_HDR || le32(d) != KOD1) return "header";
    if (le16(d + 8) != 0 || le16(d + 10) != len - KOD1_LEN) return "KOD1 length";
    if (le32(d + 12) != KOW2) return "frame magic";
    const uint32_t nw = le32(d + 32);
    if (nw % 16 != 0 || nw > 1024 || RADIO_HDR + 4 * size_t(nw) != len) return "KOW2 length";
    if (have_seq_ && have_index_ && le32(d + 4) == last_seq_ + 1 && le32(d + 28) != next_index_) return "word index";
    int bits[MAX_DDC];                  // as the markers in this datagram leave them (0: not known)
    for (int k = 0; k < nddc_; k++) bits[k] = ddc_[k].live ? ddc_[k].ep.bits : 0;
    for (uint32_t k = 0; k < nw / 16; k++) {
        uint32_t g[16];
        words(d + RADIO_HDR + GROUP_BYTES * k, g);
        const int tag = int(g[0] >> 28), e = int((g[0] >> 24) & 15);
        if (tag == SNAP_TAG) {
            if (e != 1 && e != 3) return "snapshot group type";
            continue;
        }
        if (tag >= nddc_) return "DDC tag";
        if (e == 15) {
            Epoch ep;
            bool enable;
            if (!zeros(g, 3)) return "marker padding";
            if (!marker_fields(g, ep, enable)) return "marker configuration";
            bits[tag] = ep.bits;
        } else if (e == 14) {
            if (!zeros(g, 1)) return "SYNC padding";
        } else if (bits[tag] && !data_ok(g, e, bits[tag])) {
            return "data group";
        }
    }
    return nullptr;
}

void DdcStream::lose() {
    for (Ddc &d : ddc_)
        if (d.live && !d.loss) { d.loss = true; d.loss_at = d.n; }
    have_index_ = false;
}

bool DdcStream::datagram(const uint8_t *d, size_t len, Sink &sink) {
    if (const char *bad = check(d, len)) {
        why_ = bad;
        stats_.corrupt++;
        lose();
        return false;
    }
    stats_.datagrams++;
    const uint32_t seq = le32(d + 4), nw = le32(d + 32);
    if (have_seq_) {
        const uint32_t gap = seq - last_seq_ - 1;
        if (gap != 0 && gap < 1000000) { stats_.lost += gap; lose(); }
        // a SYNC's group number has 16 bits, 0.64 s of them each way at the full rate: after a longer break it can't
        // say how many are missing
        if (gap != 0 && le32(d + 20) - last_window_ > LONG_BREAK)
            for (int k = 0; k < nddc_; k++) if (ddc_[k].live) drop(k, sink);
    }
    last_window_ = le32(d + 20);
    have_seq_ = have_index_ = true;
    last_seq_ = seq;
    next_index_ = le32(d + 28) + nw;
    sink.adc_status(le32(d + 20), le32(d + 24));
    for (uint32_t k = 0; k < nw / 16; k++) {
        uint32_t g[16];
        words(d + RADIO_HDR + GROUP_BYTES * k, g);
        const int tag = int(g[0] >> 28), e = int((g[0] >> 24) & 15);
        if (tag == SNAP_TAG) continue;
        if (e == 15) marker(tag, g, sink);
        else if (e == 14) sync(tag, g, sink);
        else if (ddc_[tag].live) {
            Ddc &x = ddc_[tag];
            x.n += size_t(decode_group(g, x.ep.bits, x.room(32)));
            x.groups++;
        }
    }
    return true;
}

void DdcStream::marker(int tag, const uint32_t *g, Sink &sink) {
    Epoch ep;
    bool enable = false;
    if (!marker_fields(g, ep, enable)) return;
    Ddc &d = ddc_[tag];
    // what the old epoch still held goes out as it is, up to where something was lost
    const size_t n = d.loss ? d.loss_at : d.n;
    if (d.live && n) sink.iq(tag, d.ep, d.committed, d.stage.get(), n);
    d.n = 0;
    d.loss = false;
    d.groups = 0;
    d.committed = 0;
    d.live = enable;
    d.ep = ep;
}

void DdcStream::drop(int tag, Sink &sink) {
    Ddc &d = ddc_[tag];
    d.live = d.loss = false;
    d.n = 0;
    stats_.desyncs++;
    sink.desync(tag);
}

// {tag, E, epoch, the DDC's next group number}: every 128th group
void DdcStream::sync(int tag, const uint32_t *g, Sink &sink) {
    Ddc &d = ddc_[tag];
    if (!d.live) return;
    const uint32_t missing = ((g[0] & 0xffff) - d.groups) & 0xffff;
    if (int((g[0] >> 16) & 0xff) != d.ep.epoch || missing >= 0x8000) return drop(tag, sink);
    if (missing) {
        const size_t at = d.loss ? d.loss_at : d.n, z = missing * size_t(group_samples(d.ep.bits));
        d.room(z);
        cs16 *s = d.stage.get();
        std::copy_backward(s + at, s + d.n, s + d.n + z);
        std::fill(s + at, s + at + z, cs16(0, 0));
        d.n += z;
        d.groups += missing;
        stats_.groups_missing += missing;
    }
    if (d.n) sink.iq(tag, d.ep, d.committed, d.stage.get(), d.n);
    d.committed += d.n;
    d.n = 0;
    d.loss = false;
}
