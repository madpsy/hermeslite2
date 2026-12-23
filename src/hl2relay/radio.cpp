// hl2relay: the HL2's control path.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "radio.h"
#include "util.h"
#include "wire.h"

#include <arpa/inet.h>
#include <netdb.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#include <cmath>
#include <cstring>

std::string mac_str(const uint8_t m[6]) {
    return util::fmt("%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4], m[5]);
}

bool parse_reply(const uint8_t *d, size_t n, Reply &r) {
    if (n < 0x24 || d[0] != 0xef || d[1] != 0xfe || (d[2] != 2 && d[2] != 3)) return false;
    r.type = d[2];
    std::memcpy(r.mac, d + 3, 6);
    r.gw_major = d[9];
    r.board = d[10];
    r.receivers = d[0x13];
    r.gw_minor = d[0x15];
    r.caps = d[0x16];
    r.response = uint32_t(d[0x17]) << 24 | uint32_t(d[0x18]) << 16 | uint32_t(d[0x19]) << 8 | d[0x1a];
    r.resp_control = d[0x1b];
    unsigned t = unsigned(d[0x1c]) << 8 | d[0x1d];
    r.temperature_c = (3.26 * (t / 4096.0) - 0.5) / 0.01;
    return true;
}

Radio::~Radio() {
    if (ctl_fd_ >= 0) close(ctl_fd_);
    if (data_fd_ >= 0) close(data_fd_);
}

std::string Radio::ip() const {
    char b[INET_ADDRSTRLEN];
    inet_ntop(AF_INET, &addr_.sin_addr, b, sizeof b);
    return b;
}

static int udp_socket(int rcvbuf) {
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return -1;
    if (rcvbuf > 0) {
#ifdef SO_RCVBUFFORCE
        if (setsockopt(fd, SOL_SOCKET, SO_RCVBUFFORCE, &rcvbuf, sizeof rcvbuf) < 0)
#endif
            for (int sz = rcvbuf; sz >= (1 << 20); sz /= 2)
                if (setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &sz, sizeof sz) == 0) break;
    }
    sockaddr_in a = {};
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_ANY);
    if (bind(fd, (sockaddr *) &a, sizeof a) < 0) { close(fd); return -1; }
    return fd;
}

bool Radio::open(const std::string &host, std::string &err) {
    ctl_fd_ = udp_socket(0);
    data_fd_ = udp_socket(64 << 20);
    if (ctl_fd_ < 0 || data_fd_ < 0) { err = std::string("socket: ") + strerror(errno); return false; }
    addr_.sin_family = AF_INET;
    addr_.sin_port = htons(1024);
    if (host.empty()) {                     // broadcast discovery: the first HL2 that answers
        int on = 1;
        setsockopt(ctl_fd_, SOL_SOCKET, SO_BROADCAST, &on, sizeof on);
        uint8_t pkt[63] = {0xef, 0xfe, 0x02};
        sockaddr_in b = addr_;
        b.sin_addr.s_addr = htonl(INADDR_BROADCAST);
        sendto(ctl_fd_, pkt, sizeof pkt, 0, (sockaddr *) &b, sizeof b);
        pollfd p = {ctl_fd_, POLLIN, 0};
        double end = util::mono() + 1.0;
        while (util::mono() < end && poll(&p, 1, 100) >= 0) {
            uint8_t d[128];
            sockaddr_in src;
            socklen_t sl = sizeof src;
            ssize_t k = recvfrom(ctl_fd_, d, sizeof d, MSG_DONTWAIT, (sockaddr *) &src, &sl);
            Reply r;
            if (k > 0 && parse_reply(d, size_t(k), r)) { addr_.sin_addr = src.sin_addr; return true; }
        }
        err = "no HL2 answered a broadcast discovery (give its address with -r)";
        return false;
    }
    addrinfo hints = {}, *ai = nullptr;
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_DGRAM;
    if (getaddrinfo(host.c_str(), nullptr, &hints, &ai) != 0 || !ai) { err = "can't resolve " + host; return false; }
    addr_.sin_addr = ((sockaddr_in *) ai->ai_addr)->sin_addr;
    freeaddrinfo(ai);
    return true;
}

bool Radio::exchange(const uint8_t *pkt, size_t n, int port, Reply *r, int timeout_ms) {
    sockaddr_in dst = addr_;
    dst.sin_port = htons(port);
    for (int attempt = 0; attempt < 3; attempt++) {
        uint8_t d[256];
        while (recv(ctl_fd_, d, sizeof d, MSG_DONTWAIT) > 0) {}     // (stale replies)
        if (sendto(ctl_fd_, pkt, n, 0, (sockaddr *) &dst, sizeof dst) < 0) return false;
        double end = util::mono() + timeout_ms / 1e3;
        for (;;) {
            int left = int((end - util::mono()) * 1e3);
            if (left <= 0) break;
            pollfd p = {ctl_fd_, POLLIN, 0};
            if (poll(&p, 1, left) <= 0) break;
            sockaddr_in src;
            socklen_t sl = sizeof src;
            ssize_t k = recvfrom(ctl_fd_, d, sizeof d, 0, (sockaddr *) &src, &sl);
            Reply rr;
            if (k > 0 && src.sin_addr.s_addr == addr_.sin_addr.s_addr && parse_reply(d, size_t(k), rr)) {
                last_ = rr;
                if (r) *r = rr;
                return true;
            }
        }
    }
    return false;
}

bool Radio::discover(Reply &r, int timeout_ms, int port) {
    uint8_t pkt[63] = {0xef, 0xfe, 0x02};
    return exchange(pkt, sizeof pkt, port, &r, timeout_ms);
}

bool Radio::cmd(uint8_t addr, uint32_t data, Reply *r) {
    uint8_t pkt[60] = {0xef, 0xfe, 0x05, 0x7f, uint8_t((addr & 0x3f) << 1), uint8_t(data >> 24), uint8_t(data >> 16),
                       uint8_t(data >> 8), uint8_t(data)};
    bool ok = exchange(pkt, sizeof pkt, 1025, r, 60);
    if (!ok) util::log("radio: no reply to command 0x%02x (data 0x%08x)", addr, data);
    return ok;
}

bool Radio::run(bool on, bool watchdog) {
    uint8_t pkt[64] = {0xef, 0xfe, 0x04, uint8_t(!on ? 0x00 : watchdog ? 0x01 : 0x81)};   // bit 7: no watchdog
    sockaddr_in dst = addr_;
    dst.sin_port = htons(1024);
    return sendto(data_fd_, pkt, sizeof pkt, 0, (sockaddr *) &dst, sizeof dst) == ssize_t(sizeof pkt);
}

// the start of a host data (EP2) frame: all the radio's watchdog looks for
void Radio::keepalive() {
    uint8_t pkt[8] = {0xef, 0xfe, 0x01, 0x02};
    sockaddr_in dst = addr_;
    dst.sin_port = htons(1024);
    sendto(data_fd_, pkt, sizeof pkt, 0, (sockaddr *) &dst, sizeof dst);
}

bool Radio::lna(int db) {
    if (db < -12) db = -12;
    if (db > 48) db = 48;
    return cmd(0x0a, 0x40u | uint32_t(db + 12));
}

bool Radio::tune(int n, double hz) {
    const double adc = ADC_HZ * (1 + ppm_ * 1e-6);
    return cmd(uint8_t(0x20 + n), uint32_t(int64_t(std::llround(hz / adc * 4294967296.0)) & 0xffffffff));
}

bool Radio::ddc(int n, double hz, int r2, int bits, bool enable) {
    if (n < 0 || n >= NDDC) return false;
    if (r2 < 1) r2 = 1;
    if (r2 > R2_MAX) r2 = R2_MAX;
    const uint32_t shift = r2 > 1 ? uint32_t(std::ceil(4 * std::log2(double(r2)) - 1e-9)) : 0;   // unity gain
    const uint32_t R = uint32_t(R1 * r2);
    const uint32_t cfg = (R & 0x1ff) | ((R >> 9) & 1) << 24 | (enable ? 1u << 22 : 0) |
                         uint32_t(wire::bits_code(bits)) << 19;
    return tune(n, hz) && cmd(0x31, uint32_t(n) << 28 | shift << 8 | uint32_t(r2)) &&
           cmd(0x30, uint32_t(n) << 28 | cfg);
}

bool Radio::wideband(bool on, int bits, int gain) {
    uint32_t code = bits == 10 ? 1 : bits == 8 ? 2 : bits == 12 ? 3 : 0;
    return cmd(0x32, (on ? 1u : 0u) | code << 1 | uint32_t(gain & 7) << 4);
}

// the Versa 5P49V5923 at I2C address 0x6a: {0x06 write | 0x07 read, 0xea (0x80 | 0x6a: stop), reg, data}
bool Radio::versa_write(uint8_t reg, uint8_t v) {
    return cmd(0x3c, 0x06u << 24 | 0xeau << 16 | uint32_t(reg) << 8 | v);
}

bool Radio::versa_read(uint8_t reg, uint8_t &v) {
    Reply r;
    if (!cmd(0x3c, 0x07u << 24 | 0xeau << 16 | uint32_t(reg) << 8, &r)) return false;
    v = uint8_t(r.response & 0xff);
    return true;
}
