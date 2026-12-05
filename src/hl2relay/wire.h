// hl2relay: wire formats. kiwi-offload's host protocol (kbridge.c, ko-proto) and the HL2 kiwi-offload gateware's
// stream (gateware/rtl/ko_us.v). Everything on the wire is little-endian except the HL2's command and reply packets.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <cstddef>
#include <cstdint>
#include <cstring>

static_assert(__BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__, "hl2relay assumes a little-endian host");

namespace wire {

constexpr uint32_t magic(const char (&s)[5]) {
    return uint32_t(uint8_t(s[0])) | uint32_t(uint8_t(s[1])) << 8 | uint32_t(uint8_t(s[2])) << 16 |
           uint32_t(uint8_t(s[3])) << 24;
}
constexpr uint32_t KOD1 = magic("KOD1");    // datagram header
constexpr uint32_t KOW2 = magic("KOW2");    // DDC words
constexpr uint32_t KOS1 = magic("KOS1");    // slice message
constexpr uint32_t KOT1 = magic("KOT1");    // time map
constexpr uint32_t KOQ1 = magic("KOQ1");    // request
constexpr uint32_t KOL1 = magic("KOL1");    // label
constexpr uint32_t KOJ1 = magic("KOJ1");    // info JSON record
constexpr uint32_t KOC2 = magic("KOC2");    // config preamble
constexpr uint32_t HLW1 = magic("HLW1");    // HL2 wideband block

constexpr char HELLO_WBU[] = "KIWI-OFFLOAD-WBU\n";   // TCP: a host with UDP data
constexpr char HELLO_WB2[] = "KIWI-OFFLOAD-WB2\n";   // TCP: a host with TCP data (not served)
constexpr char HELLO_INF[] = "KIWI-OFFLOAD-INF\n";   // TCP: a probe (one JSON line, then close)
constexpr char HELLO_UDP[] = "KIWI-OFFLOAD-UDP";     // UDP: where the host wants the data
constexpr size_t HELLO_LEN = 17;

#pragma pack(push, 1)
struct Config {                 // 'KOC2', sent once per connection after the TCP hello
    uint32_t magic;
    uint32_t nch;               // bits 15:0 slices; bit 16: packed (block floating point) words
    uint32_t decim[16];
    uint32_t gain[16];
    double freq_hz[16];
};
struct Request {                // 'KOQ1'
    uint32_t magic, slice, op, gain, route, bits;
    double center_hz, width_hz;
};
struct Label {                  // 'KOL1'
    uint32_t magic, slice;
    char text[72];
};
struct SliceMsg {               // 'KOS1'
    uint32_t magic, slice, ddc, rel, status, R, gain, lanes, bits;
    double freq_hz, fs;
    char msg[64];
};
struct TimeMsg {                // 'KOT1'
    uint32_t magic, src;
    uint64_t map_ticks;
    double map_utc, adc_hz;
    float age_s, t_off_c0, t_off_c1;
    uint32_t seq;
};
#pragma pack(pop)
static_assert(sizeof(Config) == 264, "KOC2");
static_assert(sizeof(Request) == 40, "KOQ1");
static_assert(sizeof(Label) == 80, "KOL1");
static_assert(sizeof(SliceMsg) == 116, "KOS1");
static_assert(sizeof(TimeMsg) == 48, "KOT1");

// requests (op): kiwi-offload's, then this relay's own (refused by a kbridge: "centre outside ...")
enum Op : uint32_t {
    OP_SET = 1, OP_DELETE = 2, OP_SNAP_PERIOD = 3, OP_WF_ROW = 4, OP_RAW_SNAP = 5, OP_ATTEN = 6, OP_BORROW = 7,
    OP_VIEW = 8, OP_TIME = 9, OP_INFO = 10,
    OP_HL2_LNA = 64,        // width_hz: LNA gain in dB (-12..48); AGC off
    OP_HL2_AGC = 65,        // width_hz != 0: AGC on; center_hz > 0: its upper gain limit (dB)
    OP_HL2_WIDEBAND = 66,   // width_hz: 0 off, or bits 8/10/11/12 (the raw 76.8 MS/s ADC stream, 'HLW1' frames); gain 0..7
};
enum Status : uint32_t { ST_ACTIVE = 0, ST_DELETED = 1, ST_REJECTED = 2, ST_PREEMPTED = 3 };
constexpr uint32_t TIME_SLICE = 255;        // the host-wide request id (time frames, info, the relay's own ops)

// the radio's datagrams: KOD1 header (12 bytes), then one frame
constexpr size_t KOD1_LEN = 12;
// KOW2 frame at 12: magic, fseq @16, ADC status window @20, ADC status @24, rd_index @28, nwords @32, words @36
// HLW1 frame at 12: magic, ADC status @16, u48 tick @20, bits @26, flags @27, block seq @28, nwords @32, words @36
constexpr size_t RADIO_HDR = 36;

inline uint32_t le32(const uint8_t *p) { uint32_t v; std::memcpy(&v, p, 4); return v; }
inline uint16_t le16(const uint8_t *p) { uint16_t v; std::memcpy(&v, p, 2); return v; }
inline void put32(uint8_t *p, uint32_t v) { std::memcpy(p, &v, 4); }
inline void put16(uint8_t *p, uint16_t v) { std::memcpy(p, &v, 2); }
inline uint64_t le48(const uint8_t *p) {
    uint64_t v = 0;
    std::memcpy(&v, p, 6);
    return v;
}

// the ADC status word: {u16 clipped samples counted (wrapping), 5 zero bits, u11 peak magnitude of the window}
inline unsigned stat_peak(uint32_t s) { return s & 0x7ff; }
inline unsigned stat_clips(uint32_t s) { return s >> 16; }

// packed groups: samples per 16-word group and bits per sample on the wire, by mantissa width
inline int group_samples(int bits) {
    switch (bits) { case 8: return 31; case 10: return 25; case 14: return 18; case 16: return 15; default: return 21; }
}
inline int bits_code(int bits) {
    switch (bits) { case 10: return 1; case 8: return 2; case 14: return 3; case 16: return 4; default: return 0; }
}
inline int code_bits(int code) {
    switch (code) { case 1: return 10; case 2: return 8; case 3: return 14; case 4: return 16; default: return 12; }
}

}  // namespace wire
