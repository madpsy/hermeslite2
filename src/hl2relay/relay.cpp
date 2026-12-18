// hl2relay: the relay (see relay.h).
//
// Slices. A host's slice (id 0..254) gets a DDC: the one it has, else the lowest free one. Its rate is the slowest the
// gateware has (768 kHz / R2, R2 = 1..20, R = 50 R2) whose flat 80 % holds the width asked for, as kbridge picks R;
// wider than 614.4 kHz usable is refused. Every change reprograms the DDC (NCO, rate, config): one reset release, one
// marker group in the stream, and a 'KOS1' with the release's number (rel = the FPGA's per-DDC epoch), which krec
// pairs with the marker. The epochs: read from the markers once at start (the census: every DDC enabled for a moment),
// then counted (+1 per config write, +1 for every DDC when the stream starts or wideband mode ends) and checked
// against each new marker: a wrong guess gets a corrected 'KOS1'. The gain field (0..8) is echoed and otherwise not
// used: the gateware's scaler is set for unity gain and the output is block floating point.
//
// The pilot. While the host has no slices (or no host is attached), DDC 14 runs at 38.4 kS/s, 8 bits (~0.6 Mbit/s,
// not forwarded): the ADC status and the tick windows keep coming, so the AGC and the time map run all the time.
//
// Extensions (requests a kbridge refuses): op 64 sets the LNA (AGC off), op 65 turns the AGC on or off, op 66 switches
// the radio to wideband mode (the raw ADC stream as 'HLW1' frames: only for hosts that ask for it; never with slices).
//
// --stdout. No hosts: the radio stays in wideband mode from the start and its samples go to standard output as 16-bit
// values (stdout.h); the AGC, the time map and the clock reference run as they do for hosts.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "relay.h"
#include "util.h"

#include <arpa/inet.h>
#include <netinet/tcp.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>
#include <algorithm>
#include <cerrno>
#include <cmath>
#include <cstring>

using namespace wire;

static constexpr int PILOT = NDDC - 1;
static constexpr double PILOT_HZ = 10e6;
static constexpr double FMAX = 38.4e6;
static constexpr double T_OFF_C0 = 0, T_OFF_C1 = -20;   // a sample's offset from its 2R k slot: about -20 R ticks
                                                        // (tools/kodelay.py: within a few microseconds)

static std::string addr_str(const sockaddr_in &a) {
    char b[INET_ADDRSTRLEN];
    inet_ntop(AF_INET, &a.sin_addr, b, sizeof b);
    return util::fmt("%s:%d", b, ntohs(a.sin_port));
}
static void nonblock(int fd) { fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK); }
static int64_t mono_ns() {
    timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return int64_t(t.tv_sec) * 1000000000 + t.tv_nsec;
}
static void send_small(int fd, const void *p, size_t n) {     // a reply on the control connection
    const char *s = static_cast<const char *>(p);
    for (int tries = 0; n && tries < 200; tries++) {
#ifdef MSG_NOSIGNAL
        ssize_t k = send(fd, s, n, MSG_NOSIGNAL);
#else
        ssize_t k = send(fd, s, n, 0);
#endif
        if (k > 0) { s += k; n -= size_t(k); continue; }
        if (k < 0 && errno != EAGAIN && errno != EWOULDBLOCK) return;
        usleep(1000);
    }
}

// ---------------------------------------------------------------------------------------------------- downlink
void Downlink::attach(const sockaddr_in &dst) {
    std::lock_guard<std::mutex> l(mu_);
    dst_ = dst;
    seq_ = 0;
    active_ = true;
}
void Downlink::detach() {
    std::lock_guard<std::mutex> l(mu_);
    active_ = false;
}
void Downlink::retarget(const sockaddr_in &dst) {
    std::lock_guard<std::mutex> l(mu_);
    dst_ = dst;
}
sockaddr_in Downlink::dst() const {
    std::lock_guard<std::mutex> l(mu_);
    return dst_;
}
void Downlink::forward(uint8_t *p, size_t n) {
    std::lock_guard<std::mutex> l(mu_);
    if (!active_) return;
    put32(p + 4, seq_++);
    if (sendto(fd_, p, n, 0, (const sockaddr *) &dst_, sizeof dst_) < 0) errs_++;
    else sent_++;
}
void Downlink::skip() {
    std::lock_guard<std::mutex> l(mu_);
    if (active_) seq_++;
}
void Downlink::inject(const void *frame, size_t n) {
    uint8_t b[1500];
    if (n + KOD1_LEN > sizeof b) return;
    put32(b, KOD1);
    put16(b + 8, 0);
    put16(b + 10, uint16_t(n));
    std::memcpy(b + KOD1_LEN, frame, n);
    std::lock_guard<std::mutex> l(mu_);
    if (!active_) return;
    put32(b + 4, seq_++);
    if (sendto(fd_, b, n + KOD1_LEN, 0, (const sockaddr *) &dst_, sizeof dst_) < 0) errs_++;
    else sent_++;
}

// ---------------------------------------------------------------------------------------------------- setup
Relay::Relay(const RelayConfig &c)
    : cfg_(c), tm_(ADC_HZ), agc_(c.agc_params, c.lna_db), clock_(radio_, tm_, "") {
    tm_.set_latency(c.latency_us * 1e-6);
    epoch_.fill(-1);
    rx_mc_.fill(-1);
    rx_ep_.fill(-1);
    if (!c.agc) agc_.manual(c.lna_db, util::mono());
}

Relay::~Relay() {
    rx_stop_ = true;
    if (rx_.joinable()) rx_.join();
    if (listen_fd_ >= 0) close(listen_fd_);
    if (udp_fd_ >= 0) close(udp_fd_);
}

bool Relay::start(std::string &err) {
    if (!radio_.open(cfg_.radio, err)) return false;
    radio_.set_ppm(cfg_.ppm);
    {
        // the stream comes in bursts the receive thread has to keep up with: a small buffer drops datagrams whenever
        // it is late (Linux caps the request at net.core.rmem_max unless the relay has CAP_NET_ADMIN)
        int got = 0;
        socklen_t gl = sizeof got;
        getsockopt(radio_.data_fd(), SOL_SOCKET, SO_RCVBUF, &got, &gl);
        if (got < (8 << 20))
            util::log("the radio's data socket has only a %d kB receive buffer (%.1f ms of wideband at 12 bits): "
                      "datagrams will be lost; raise net.core.rmem_max (e.g. sysctl -w net.core.rmem_max=67108864) "
                      "or run with CAP_NET_ADMIN", got >> 10, got / (ADC_HZ * 12 / 8 * 1.07) * 1e3);
    }
    if (!radio_.discover(disc_)) { err = "the radio at " + radio_.ip() + " does not answer discovery"; return false; }
    util::log("radio %s: MAC %s, gateware %d.%d, board %d, %d receivers, %s, %.1f C", radio_.ip().c_str(),
              mac_str(disc_.mac).c_str(), disc_.gw_major, disc_.gw_minor, disc_.board, disc_.receivers,
              disc_.type == 3 ? "running" : "idle", disc_.temperature_c);
    if (disc_.receivers != NDDC) {
        err = util::fmt("the radio reports %d receivers: not the kiwi-offload gateware (15)", disc_.receivers);
        return false;
    }
    // the clock chip's crystal settings are kept per radio
    std::string dir = cfg_.state_dir;
    if (dir.empty()) {
        const char *xs = getenv("XDG_STATE_HOME"), *home = getenv("HOME");
        dir = xs ? std::string(xs) + "/hl2relay" : home ? std::string(home) + "/.local/state/hl2relay" : ".";
    }
    for (size_t k = 1; k <= dir.size(); k++)
        if (k == dir.size() || dir[k] == '/') mkdir(dir.substr(0, k).c_str(), 0755);
    std::string mac = mac_str(disc_.mac);
    std::replace(mac.begin(), mac.end(), ':', '-');
    clock_.set_state_file(dir + "/versa-" + mac + ".txt");

    if (cfg_.to_stdout) {
        sink_.reset(new StdoutSink(STDOUT_FILENO, ADC_HZ));
        if (!sink_->start(err)) return false;
        rx_ = std::thread(&Relay::rx_loop, this);
        if (!radio_setup()) { err = "the radio did not take its settings"; return false; }
        std::string cerr;
        if (!clock_.init(cerr)) util::log("clock: %s: the clock settings are left alone", cerr.c_str());
        else if (cfg_.ref_in != RefIn::Crystal || cfg_.ref_out != RefOut::Off) clock_.want(cfg_.ref_in, cfg_.ref_out, util::mono());
        util::log("wideband to standard output: 76.8 MS/s real, signed 16-bit little-endian (%.1f MB/s); %d bits from "
                  "the radio%s (~%.0f Mbit/s of samples)", ADC_HZ * 2 / 1e6, wb_bits, wb_gain ? util::fmt(", gain x%d", 1 << wb_gain).c_str() : "",
                  ADC_HZ * wb_bits / 1e6);
        return true;
    }

    // the host's sockets
    sockaddr_in a = {};
    a.sin_family = AF_INET;
    a.sin_port = htons(uint16_t(cfg_.port));
    if (inet_pton(AF_INET, cfg_.bind.c_str(), &a.sin_addr) != 1) { err = "bad --bind address"; return false; }
    int on = 1;
    listen_fd_ = socket(AF_INET, SOCK_STREAM, 0);
    setsockopt(listen_fd_, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on);
    if (bind(listen_fd_, (sockaddr *) &a, sizeof a) < 0 || listen(listen_fd_, 8) < 0) {
        err = util::fmt("TCP port %d: %s", cfg_.port, strerror(errno));
        return false;
    }
    nonblock(listen_fd_);
    udp_fd_ = socket(AF_INET, SOCK_DGRAM, 0);
    int sb = 8 << 20;
    setsockopt(udp_fd_, SOL_SOCKET, SO_SNDBUF, &sb, sizeof sb);
    if (bind(udp_fd_, (sockaddr *) &a, sizeof a) < 0) { err = util::fmt("UDP port %d: %s", cfg_.port, strerror(errno)); return false; }
    nonblock(udp_fd_);
    down_.open(udp_fd_);

    rx_ = std::thread(&Relay::rx_loop, this);
    if (!radio_setup()) { err = "the radio did not take its settings"; return false; }
    std::string cerr;
    if (!clock_.init(cerr)) util::log("clock: %s: the clock settings are left alone", cerr.c_str());
    else if (cfg_.ref_in != RefIn::Crystal || cfg_.ref_out != RefOut::Off) clock_.want(cfg_.ref_in, cfg_.ref_out, util::mono());
    util::log("serving kiwi-offload hosts on %s:%d (TCP control, UDP data)", cfg_.bind.c_str(), cfg_.port);
    return true;
}

bool Relay::radio_setup() {
    radio_.run(false);
    usleep(20000);
    if (cfg_.to_stdout) {                   // (no DDCs: no census, no pilot)
        wb_ = true;
        wb_bits = cfg_.wb_bits;
        wb_gain = cfg_.wb_gain;
        rx_switch_ns_ = mono_ns();
        bool ok = radio_.wideband(true, wb_bits, wb_gain) && radio_.lna(agc_.gain());
        radio_.run(true);
        running_ = true;
        return ok;
    }
    bool ok = radio_.wideband(false, 11, 0);
    for (auto &d : ddc_) d = Ddc();
    wb_ = false;
    ok = ok && radio_.lna(agc_.gain());
    radio_.run(true);
    running_ = true;
    usleep(20000);
    census();
    pilot_update();
    return ok;
}

// the epochs: every DDC enabled once (38.4 kS/s, 8 bits), its marker read, then disabled again
void Relay::census() {
    std::array<uint32_t, NDDC> c0;
    for (int d = 0; d < NDDC; d++) c0[d] = marker_[d].load();
    for (int d = 0; d < NDDC; d++) radio_.ddc(d, PILOT_HZ, R2_MAX, 8, true);
    usleep(80000);
    int known = 0;
    for (int d = 0; d < NDDC; d++) {
        uint32_t m = marker_[d].load();
        epoch_[d] = (m >> 8) != (c0[d] >> 8) ? int(m & 0xff) : -1;
        known += epoch_[d] >= 0;
    }
    for (int d = 0; d < NDDC; d++) write_ddc(d);    // (all inactive)
    if (known < NDDC) util::log("radio: the epochs of %d DDCs are unknown (no marker seen): they are learnt later",
                                NDDC - known);
    else util::debug("radio: epochs read");
}

bool Relay::write_ddc(int d) {
    const Ddc &x = ddc_[d];
    const uint32_t cnt = marker_[d].load() >> 8;
    bool ok = x.active ? radio_.ddc(d, x.hz, x.r2, x.bits, true) : radio_.cmd(0x30, uint32_t(d) << 28);
    if (epoch_[d] >= 0) epoch_[d] = (epoch_[d] + 1) & 0xff;
    epoch_check_[d] = x.active;             // (a disabled DDC sends no marker)
    epoch_t_[d] = util::mono();
    marker_cnt_[d] = cnt;
    return ok;
}

// a marker that arrived after a change: the epoch the FPGA gave it. A wrong guess: the host gets a corrected 'KOS1'
void Relay::check_epochs() {
    const double now = util::mono();
    for (int d = 0; d < NDDC; d++) {
        if (!epoch_check_[d]) continue;
        const uint32_t m = marker_[d].load();
        if ((m >> 8) == marker_cnt_[d]) {
            if (now - epoch_t_[d] > 2) epoch_check_[d] = false;
            continue;
        }
        const int e = int(m & 0xff);
        if (epoch_[d] >= 0 && e == ((epoch_[d] + 255) & 0xff)) {   // (the previous release's marker, late)
            marker_cnt_[d] = m >> 8;
            continue;
        }
        epoch_check_[d] = false;
        if (e == epoch_[d]) continue;
        util::debug("ddc%d: epoch %d (expected %d)", d, e, epoch_[d]);
        epoch_[d] = e;
        if (ddc_[d].active && !ddc_[d].pilot) slice_msg(d, ddc_[d].slice, ST_ACTIVE, "changed");
    }
}

void Relay::pilot_update() {
    const bool want = cfg_.pilot && running_ && !wb_ && host_slices() == 0;
    Ddc &p = ddc_[PILOT];
    if (want && !p.active) {
        p = Ddc();
        p.active = p.pilot = true;
        p.r2 = R2_MAX;
        p.bits = 8;
        p.hz = PILOT_HZ;
        write_ddc(PILOT);
    } else if (!want && p.active && p.pilot) {
        p = Ddc();
        write_ddc(PILOT);
    }
}

int Relay::host_slices() const {
    int n = 0;
    for (const Ddc &d : ddc_) n += d.active && !d.pilot;
    return n;
}

void Relay::apply_gain(int db) {
    if (radio_.lna(db)) agc_.applied(db, util::mono());
}

// the radio went quiet: it may have restarted (power, a reflash) or lost its run state. Start it again and reprogram
// it; the epochs are learnt again from the markers
void Relay::recover() {
    Reply r;
    if (!radio_.discover(r)) { util::log("radio: no data and no answer to discovery"); return; }
    util::log("radio: no data for 3 s (radio %s): starting it again", r.type == 3 ? "running" : "idle");
    radio_.run(false);
    usleep(20000);
    radio_.wideband(cfg_.to_stdout, wb_bits, wb_gain);
    radio_.lna(agc_.gain());
    epoch_.fill(-1);
    radio_.run(true);
    usleep(20000);
    for (int d = 0; d < NDDC; d++) if (ddc_[d].active) write_ddc(d);
    if (wb_) radio_.wideband(true, wb_bits, wb_gain);
}

// ---------------------------------------------------------------------------------------------------- receive
#ifdef __linux__
#define TS_OPT SO_TIMESTAMPNS
#define TS_TYPE SCM_TIMESTAMPNS
#else
#define TS_OPT SO_TIMESTAMP
#define TS_TYPE SCM_TIMESTAMP
#endif

static double msg_time(msghdr &mh) {
    for (cmsghdr *c = CMSG_FIRSTHDR(&mh); c; c = CMSG_NXTHDR(&mh, c)) {
        if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != TS_TYPE) continue;
#ifdef __linux__
        timespec ts;
        std::memcpy(&ts, CMSG_DATA(c), sizeof ts);
        return ts.tv_sec + ts.tv_nsec * 1e-9;
#else
        timeval tv;
        std::memcpy(&tv, CMSG_DATA(c), sizeof tv);
        return tv.tv_sec + tv.tv_usec * 1e-6;
#endif
    }
    return util::utc();
}

void Relay::rx_loop() {
    const int fd = radio_.data_fd();
    int on = 1;
    setsockopt(fd, SOL_SOCKET, TS_OPT, &on, sizeof on);
#ifdef __linux__
    timeval to = {0, 100000};               // (recvmmsg waits for the first datagram, at most 100 ms: no poll)
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &to, sizeof to);
#endif
    constexpr int B = 64;
    static uint8_t buf[B][2048];
    static uint8_t ctl[B][128];
    iovec iov[B];
    sockaddr_in src[B];
#ifdef __linux__
    mmsghdr mm[B];
#else
    msghdr mm[B];
#endif
    const in_addr_t radio = radio_.addr().sin_addr.s_addr;
    for (int i = 0; i < B; i++) {
        iov[i] = {buf[i], sizeof buf[i]};
#ifdef __linux__
        msghdr &h = mm[i].msg_hdr;
#else
        msghdr &h = mm[i];
#endif
        h = msghdr();
        h.msg_name = &src[i];
        h.msg_namelen = sizeof src[i];
        h.msg_iov = &iov[i];
        h.msg_iovlen = 1;
        h.msg_control = ctl[i];
        h.msg_controllen = sizeof ctl[i];
    }
    auto rearm = [&](int n) {               // (the kernel changes the lengths of those it filled)
        for (int i = 0; i < n; i++) {
#ifdef __linux__
            msghdr &h = mm[i].msg_hdr;
#else
            msghdr &h = mm[i];
#endif
            h.msg_namelen = sizeof src[i];
            h.msg_controllen = sizeof ctl[i];
            h.msg_flags = 0;
        }
    };
#ifndef __linux__
    bool more = false;                      // the last batch was full: read on without waiting
#endif
    while (!rx_stop_) {
#ifndef __linux__
        if (!more) {
            pollfd p = {fd, POLLIN, 0};
            if (poll(&p, 1, 100) <= 0) continue;
        }
#endif
        int got = 0;                        // (the radio's datagrams: counted once per batch, with one clock read)
#ifdef __linux__
        int n = recvmmsg(fd, mm, B, MSG_WAITFORONE, nullptr);
        for (int i = 0; i < n; i++)
            if (src[i].sin_addr.s_addr == radio) got += rx_datagram(buf[i], mm[i].msg_len, msg_time(mm[i].msg_hdr));
#else
        int n = 0;
        for (; n < B; n++) {
            ssize_t k = recvmsg(fd, &mm[n], MSG_DONTWAIT);
            if (k <= 0) break;
            if (src[n].sin_addr.s_addr == radio) got += rx_datagram(buf[n], size_t(k), msg_time(mm[n]));
        }
        more = n == B;
#endif
        rearm(std::min(std::max(n, 0) + 1, B));    // (and the one a failed read may have touched)
        if (rx_tm_have_) {                  // the batch's least-delayed wideband block (see rx_datagram)
            tm_.observe(rx_tm_tick_, rx_tm_t_);
            rx_tm_have_ = false;
        }
        if (got) {
            rx_dg_.fetch_add(uint64_t(got), std::memory_order_relaxed);
            last_rx_ns_.store(mono_ns(), std::memory_order_relaxed);
        }
    }
}

// A KOW2 datagram as the radio sends it: its length, its word index following on, and every group well formed: a data
// group's exponent within its DDC's mantissa width and its padding bits zero; a marker's or SYNC's zero words zero, a
// SYNC's epoch that of its DDC's marker. (Nothing is changed here.)
const char *Relay::kow2_check(const uint8_t *p, size_t n, bool consecutive) const {
    const uint32_t nw = le32(p + 32);
    if (nw % 16 || RADIO_HDR + size_t(nw) * 4 != n) return "length";
    if (rx_have_idx_ && consecutive && le32(p + 28) != rx_next_idx_) return "word index";
    std::array<int8_t, NDDC> mc = rx_mc_;
    std::array<int16_t, NDDC> ep = rx_ep_;
    const uint8_t *w = p + RADIO_HDR;
    for (uint32_t g = 0; g < nw; g += 16) {
        const uint32_t w0 = le32(w + 4 * g);
        const unsigned tag = w0 >> 28, e = (w0 >> 24) & 15;
        if (tag >= unsigned(NDDC)) return "tag";
        if (e < 14) {
            if (mc[tag] < 0) continue;
            const int M = code_bits(mc[tag]), S = group_samples(M);
            const int pad = 512 - 8 - 2 * S * M;
            if (int(e) > 16 - M) return "exponent";
            if (pad > 0 && (le32(w + 4 * (g + 15)) & ((1u << pad) - 1))) return "padding";
            continue;
        }
        for (int k = e == 15 ? 3 : 1; k < 16; k++)
            if (le32(w + 4 * (g + k))) return e == 15 ? "marker" : "SYNC";
        if (e == 15) {
            const int code = int(((w0 & 0xffff) >> 11) & 7);
            if (code > 4) return "marker width";
            mc[tag] = int8_t(code);
            ep[tag] = int16_t((w0 >> 16) & 0xff);
        } else if (ep[tag] >= 0 && int((w0 >> 16) & 0xff) != ep[tag]) {
            return "SYNC epoch";
        }
    }
    return nullptr;
}

bool Relay::rx_datagram(uint8_t *p, size_t n, double t) {
    if (n < RADIO_HDR || le32(p) != KOD1) return false;
    const uint32_t seq = le32(p + 4);
    const bool consecutive = rx_have_seq_ && seq == rx_seq_ + 1;
    if (rx_have_seq_ && seq != rx_seq_ + 1 && seq - rx_seq_ - 1 < 1000000) rx_lost_ += seq - rx_seq_ - 1;
    rx_seq_ = seq;
    rx_have_seq_ = true;
    const uint32_t m = le32(p + 12);
    const char *bad = m == KOW2 ? kow2_check(p, n, consecutive) : m == HLW1 && !hlw1_ok(p, n) ? "wideband frame" : nullptr;
    if (bad) {
        // corrupted on the way (the radio sends no UDP checksum): the host gets a lost datagram instead, which it
        // recovers from at the next SYNC; nothing in it reaches the time map, the AGC or the group counts
        util::debug("radio: datagram %u dropped: %s", seq, bad);
        rx_have_idx_ = false;
        rx_gknown_.fill(false);
        down_.skip();
        // (the radio's own: a mode switch empties its stream FIFO under the datagram it is sending)
        if (mono_ns() - rx_switch_ns_ < 300000000) return true;
        rx_corrupt_++;
        if (util::mono() - rx_corrupt_logged_ > 60) {
            rx_corrupt_logged_ = util::mono();
            util::log("radio: a corrupted datagram dropped (%llu so far): bytes changed between the radio and here, "
                      "e.g. by a faulty network adapter", (unsigned long long) rx_corrupt_.load());
        }
        return true;
    }
    if (m == KOW2) {
        const uint32_t win = le32(p + 20), st = le32(p + 24);
        if (!rx_have_win_ || win != rx_last_win_) {
            if (rx_have_win_) {                 // (a gateware without the status: bytes 20.. read 15 and 0, always)
                tm_.observe(uint64_t(win) << 16, t);
                meter_.add(st);
                rx_status_++;
            }
            rx_have_win_ = true;
            rx_last_win_ = win;
        }
        const uint32_t nw = le32(p + 32);
        // (well formed: kow2_valid.) The groups are counted as a kiwi-offload host does: each marker starts a DDC's
        // group count, each SYNC says what it should be; a SYNC ahead of the count means groups the radio dropped
        rx_next_idx_ = le32(p + 28) + nw;
        rx_have_idx_ = true;
        const uint8_t *w = p + RADIO_HDR;
        for (uint32_t g = 0; g < nw; g += 16) {
            const uint32_t w0 = le32(w + 4 * g);
            const unsigned tag = w0 >> 28, e = (w0 >> 24) & 15;
            if (e < 14) { rx_gk_[tag]++; continue; }
            if (e == 15) {                      // marker: {tag, F, epoch, cfg[23:8]}, ...; SYNC: {tag, E, epoch, next}
                std::atomic<uint32_t> &mk = marker_[tag];
                mk = (((mk.load() >> 8) + 1) << 8) | ((w0 >> 16) & 0xff);
                rx_mc_[tag] = int8_t(((w0 & 0xffff) >> 11) & 7);   // cfg[21:19]
                rx_ep_[tag] = int16_t((w0 >> 16) & 0xff);
                rx_gk_[tag] = 0;
                rx_gknown_[tag] = true;
            } else {
                const uint32_t want = w0 & 0xffff, dx = (want - rx_gk_[tag]) & 0xffff;
                if (rx_gknown_[tag] && dx) {
                    rx_sync_err_++;
                    if (dx < 0x8000) rx_groups_missing_ += dx;
                    util::debug("radio: ddc%u SYNC says group %u, %u counted", tag, want, rx_gk_[tag] & 0xffff);
                }
                rx_gk_[tag] = want;
                rx_gknown_[tag] = true;
            }
        }
        if (fwd_ddc_) {
            put16(p + 20, NDDC);                // kiwi-offload's nch, decim, flags, out_gain
            put16(p + 22, 0);
            put32(p + 24, 0);
            down_.forward(p, n);
        }
    } else if (m == HLW1) {
        rx_have_idx_ = false;                   // (the word index starts again from 0 with the next DDC datagram)
        const uint32_t st = le32(p + 16);
        const uint64_t tick = le48(p + 20), bs = p[26] == 12 ? 896 : 1024;
        const bool window = ((tick + bs) >> 16) != (tick >> 16);     // a status window closed within this block
        if (st != rx_last_wbst_ || window) {
            meter_.add(st, window);
            if (st != rx_last_wbst_) rx_status_++;
            rx_last_wbst_ = st;
        }
        if (p[27] & 1) rx_wb_drops_++;
        // the time map keeps the least-delayed (tick, arrival) of each second: the batch's least-delayed is enough,
        // one call (and one lock) a batch rather than one per datagram
        const double key = t - double(tick + bs) / ADC_HZ;
        if (!rx_tm_have_ || key < rx_tm_key_) {
            rx_tm_have_ = true;
            rx_tm_key_ = key;
            rx_tm_tick_ = tick + bs;
            rx_tm_t_ = t;
        }
        if (fwd_wb_) down_.forward(p, n);
        if (sink_) sink_->block(p + RADIO_HDR, int(le32(p + 32)), p[26], tick);
    }
    return true;
}

// An HLW1 datagram as the radio sends it: the KOD1 payload length, a block of 8, 10, 11 or 12-bit real samples
// (flags bit 1) and its length. (The samples themselves carry no check.)
bool Relay::hlw1_ok(const uint8_t *p, size_t n) const {
    const int bits = p[26];
    if (bits != 8 && bits != 10 && bits != 11 && bits != 12) return false;
    const uint32_t nw = le32(p + 32);
    return (p[27] & 2) && nw == uint32_t(wb_block_words(bits)) && n == RADIO_HDR + size_t(nw) * 4 &&
           le16(p + 10) == n - KOD1_LEN;
}

// ---------------------------------------------------------------------------------------------------- the host
void Relay::slice_msg(int d, uint32_t slice, uint32_t status, const std::string &msg) {
    SliceMsg m;
    std::memset(&m, 0, sizeof m);
    m.magic = KOS1;
    m.slice = slice;
    m.ddc = d < 0 ? 0xff : uint32_t(d);
    m.status = status;
    if (d >= 0) {
        const Ddc &x = ddc_[d];
        m.rel = epoch_[d] >= 0 ? uint32_t(epoch_[d]) : 0;
        m.R = uint32_t(R1 * x.r2);
        m.gain = uint32_t(x.gain);
        m.bits = uint32_t(x.bits);
        m.freq_hz = x.hz;
        m.fs = ADC_HZ / (2.0 * m.R);
    }
    snprintf(m.msg, sizeof m.msg, "%s", msg.c_str());
    down_.inject(&m, sizeof m);
}

void Relay::ext_msg(uint32_t slice, uint32_t status, const std::string &msg) {
    if (status == ST_REJECTED) util::log("host request refused: %s", msg.c_str());
    slice_msg(-1, slice, status, msg);
}

void Relay::time_msg() {
    const TimeFix f = tm_.fix();
    TimeMsg k;
    std::memset(&k, 0, sizeof k);
    k.magic = KOT1;
    k.adc_hz = ADC_HZ;
    if (f.valid) {
        k.src = 1;                          // the system clock
        k.map_ticks = f.map_ticks;
        k.map_utc = f.map_utc;
        if (f.rate_measured) k.adc_hz = f.adc_hz;
        k.age_s = float(util::mono() - f.renewed);
        k.seq = f.seq;
    }
    k.t_off_c0 = float(T_OFF_C0);
    k.t_off_c1 = float(T_OFF_C1);
    down_.inject(&k, sizeof k);
    t_time_ = util::mono();
}

void Relay::set_slice(const Request &q) {
    int cur = -1;
    for (int d = 0; d < NDDC; d++) if (ddc_[d].active && !ddc_[d].pilot && ddc_[d].slice == q.slice) cur = d;
    if (q.slice >= TIME_SLICE) return ext_msg(q.slice, ST_REJECTED, "slice ids are 0..254");
    if (wb_) return ext_msg(q.slice, ST_REJECTED, "the radio is in wideband mode (op 66, width 0: off)");
    if (q.width_hz <= 0 && cur < 0) return ext_msg(q.slice, ST_REJECTED, "new slice needs a width");
    if (!(q.center_hz >= 0 && q.center_hz <= FMAX)) return ext_msg(q.slice, ST_REJECTED, "centre outside 0..38.4 MHz");
    int r2;
    if (q.width_hz > 0) {
        const double rneed = std::floor(ADC_HZ / 2 / (q.width_hz / 0.8));
        if (rneed < R1) return ext_msg(q.slice, ST_REJECTED, "too wide: max 0.614 MHz usable (768 kS/s)");
        r2 = std::min(R2_MAX, int(rneed) / R1);
    } else r2 = ddc_[cur].r2;
    const int bits = (q.bits == 8 || q.bits == 10 || q.bits == 12 || q.bits == 14 || q.bits == 16) ? int(q.bits)
                     : cur >= 0 ? ddc_[cur].bits : 12;
    const int gain = q.gain <= 8 ? int(q.gain) : cur >= 0 ? ddc_[cur].gain : 4;
    int d = cur;
    if (d < 0) {
        if (ddc_[PILOT].pilot) { ddc_[PILOT] = Ddc(); write_ddc(PILOT); }     // (the host's first slice)
        for (int k = 0; k < NDDC && d < 0; k++) if (!ddc_[k].active) d = k;
        if (d < 0) return ext_msg(q.slice, ST_REJECTED, "no DDC free (15 in use)");
    }
    Ddc &x = ddc_[d];
    x = Ddc();
    x.active = true;
    x.slice = q.slice;
    x.r2 = r2;
    x.bits = bits;
    x.gain = gain;
    x.hz = q.center_hz;
    write_ddc(d);
    fwd_ddc_ = true;
    slice_msg(d, q.slice, ST_ACTIVE, cur < 0 ? "created" : "changed");
    util::log("slice %u -> ddc%d %.3f kHz R=%d fs=%.0f %d-bit", q.slice, d, x.hz / 1e3, R1 * r2,
              ADC_HZ / (2.0 * R1 * r2), bits);
}

void Relay::request(const Request &q) {
    const double now = util::mono();
    switch (q.op) {
    case OP_SET: return set_slice(q);
    case OP_DELETE: {
        int cur = -1;
        for (int d = 0; d < NDDC; d++) if (ddc_[d].active && !ddc_[d].pilot && ddc_[d].slice == q.slice) cur = d;
        if (cur < 0) return ext_msg(q.slice, ST_REJECTED, "no such slice");
        ddc_[cur].active = false;
        write_ddc(cur);
        slice_msg(cur, q.slice, ST_DELETED, "deleted");
        util::log("slice %u deleted (ddc%d)", q.slice, cur);
        fwd_ddc_ = host_slices() > 0;
        pilot_update();
        return;
    }
    case OP_SNAP_PERIOD: return ext_msg(q.slice, ST_REJECTED, "no DDC snapshots on an HL2");
    case OP_WF_ROW: case OP_RAW_SNAP: case OP_VIEW: return;
    case OP_ATTEN: return ext_msg(q.slice, ST_REJECTED, "no RF attenuator: the HL2's LNA is op 64");
    case OP_BORROW: return ext_msg(q.slice, ST_REJECTED, "borrowed slices are kweb's");
    case OP_TIME:
        time_on_ = q.width_hz != 0;
        ext_msg(TIME_SLICE, ST_ACTIVE, time_on_ ? "time frames on" : "time frames off");
        if (time_on_) time_msg();
        util::log("time frames to the host: %s", time_on_ ? "on" : "off");
        return;
    case OP_INFO: {
        const std::string js = info_json();
        const uint32_t hdr[2] = {KOJ1, uint32_t(js.size())};
        send_small(ctl_fd_, hdr, sizeof hdr);
        send_small(ctl_fd_, js.data(), js.size());
        return;
    }
    case OP_HL2_LNA: {
        const int db = std::max(-12, std::min(48, int(std::lround(q.width_hz))));
        agc_.manual(db, now);
        apply_gain(db);
        util::log("LNA %d dB (the host; AGC off)", db);
        return ext_msg(q.slice, ST_ACTIVE, util::fmt("LNA %d dB, AGC off", db));
    }
    case OP_HL2_AGC: {
        if (q.center_hz > 0) agc_.set_max(int(std::lround(q.center_hz)));
        agc_.enable(q.width_hz != 0, now);
        util::log("AGC %s (the host)", agc_.state(now).c_str());
        return ext_msg(q.slice, ST_ACTIVE, "AGC " + agc_.state(now));
    }
    case OP_HL2_WIDEBAND: {
        const int bits = int(std::lround(q.width_hz));
        if (bits == 0) {
            if (wb_) {
                rx_switch_ns_ = mono_ns();
                radio_.wideband(false, wb_bits, wb_gain);
                wb_ = false;
                fwd_wb_ = false;
                for (int &e : epoch_) if (e >= 0) e = (e + 1) & 0xff;     // (every DDC is released again)
                pilot_update();
                util::log("wideband off");
            }
            return ext_msg(q.slice, ST_ACTIVE, "wideband off");
        }
        if (bits != 8 && bits != 10 && bits != 11 && bits != 12)
            return ext_msg(q.slice, ST_REJECTED, "wideband bits: 8, 10, 11 or 12");
        if (host_slices() > 0) return ext_msg(q.slice, ST_REJECTED, "delete the slices first: wideband stops the DDCs");
        if (ddc_[PILOT].pilot) { ddc_[PILOT] = Ddc(); write_ddc(PILOT); }
        wb_bits = bits;
        wb_gain = q.gain <= 7 ? int(q.gain) : 0;
        wb_ = true;
        fwd_ddc_ = false;
        fwd_wb_ = true;
        rx_switch_ns_ = mono_ns();
        radio_.wideband(true, wb_bits, wb_gain);
        util::log("wideband on: %d bits, gain x%d (~%.0f Mbit/s of samples)", wb_bits, 1 << wb_gain,
                  ADC_HZ * wb_bits / 1e6);
        return ext_msg(q.slice, ST_ACTIVE, util::fmt("wideband on: 'HLW1' frames, %d bits, gain x%d", wb_bits,
                                                     1 << wb_gain));
    }
    default: return ext_msg(q.slice, ST_REJECTED, util::fmt("unknown request (op %u)", q.op));
    }
}

void Relay::accept_conn() {
    for (;;) {
        int fd = accept(listen_fd_, nullptr, nullptr);
        if (fd < 0) return;
        nonblock(fd);
#ifdef SO_NOSIGPIPE
        int on = 1;
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
        pending_.push_back({fd, std::string(), util::mono()});
    }
}

void Relay::pending_io(size_t i, double now) {
    Pending &p = pending_[i];
    char b[HELLO_LEN];
    ssize_t k = recv(p.fd, b, HELLO_LEN - p.buf.size(), 0);
    if (k > 0) p.buf.append(b, size_t(k));
    if (k == 0 || (k < 0 && errno != EAGAIN && errno != EWOULDBLOCK)) { close(p.fd); p.fd = -1; return; }
    if (p.buf.size() < HELLO_LEN) return;
    sockaddr_in pa;
    socklen_t pl = sizeof pa;
    getpeername(p.fd, (sockaddr *) &pa, &pl);
    if (p.buf == HELLO_INF) {
        std::string js = info_json() + "\n";
        send_small(p.fd, js.data(), js.size());
        close(p.fd);
    } else if (p.buf == HELLO_WBU) {
        if (host_ != NONE) {
            util::log("host %s refused: %s is attached", addr_str(pa).c_str(), host_addr_.c_str());
            close(p.fd);
        } else {
            Config c;
            std::memset(&c, 0, sizeof c);
            c.magic = KOC2;
            c.nch = 1u << 16;               // packed words; no standing slices
            int one = 1;
            setsockopt(p.fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one);
            send_small(p.fd, &c, sizeof c);
            ctl_fd_ = p.fd;
            host_ = WAIT_UDP;
            t_host_ = now;
            host_addr_ = addr_str(pa);
            host_label_.clear();
            ctl_in_.clear();
        }
    } else {
        util::log("connection from %s: %s", addr_str(pa).c_str(),
                  p.buf == HELLO_WB2 ? "TCP data (KIWI-OFFLOAD-WB2) is not served: use UDP" : "not a kiwi-offload hello");
        close(p.fd);
    }
    p.fd = -1;
}

void Relay::attach(const sockaddr_in &udp) {
    host_ = ATTACHED;
    t_host_ = util::mono();
    time_on_ = false;
    down_.attach(udp);
    fwd_ddc_ = host_slices() > 0;
    util::log("host %s attached, UDP data -> %s", host_addr_.c_str(), addr_str(udp).c_str());
}

void Relay::detach(const char *why) {
    util::log("host %s detached (%s)", host_addr_.c_str(), why);
    fwd_ddc_ = false;
    fwd_wb_ = false;
    down_.detach();
    for (int d = 0; d < NDDC; d++)
        if (ddc_[d].active && !ddc_[d].pilot) { ddc_[d].active = false; write_ddc(d); }
    if (wb_) {
        radio_.wideband(false, wb_bits, wb_gain);
        wb_ = false;
        for (int &e : epoch_) if (e >= 0) e = (e + 1) & 0xff;
    }
    if (ctl_fd_ >= 0) close(ctl_fd_);
    ctl_fd_ = -1;
    host_ = NONE;
    time_on_ = false;
    host_label_.clear();
    pilot_update();
}

void Relay::udp_hello() {
    for (;;) {
        char b[64];
        sockaddr_in src;
        socklen_t sl = sizeof src;
        ssize_t k = recvfrom(udp_fd_, b, sizeof b, 0, (sockaddr *) &src, &sl);
        if (k < 0) return;
        if (k < 16 || std::memcmp(b, HELLO_UDP, 16) != 0) continue;
        if (host_ == WAIT_UDP) attach(src);
        else if (host_ == ATTACHED && util::mono() - t_host_ < 5) {
            const sockaddr_in cur = down_.dst();
            if (cur.sin_port != src.sin_port || cur.sin_addr.s_addr != src.sin_addr.s_addr) {
                down_.retarget(src);
                util::log("UDP data -> %s (a newer hello)", addr_str(src).c_str());
            }
        }
    }
}

void Relay::host_io() {
    uint8_t b[4096];
    ssize_t k = recv(ctl_fd_, b, sizeof b, 0);
    if (k == 0 || (k < 0 && errno != EAGAIN && errno != EWOULDBLOCK)) { detach("connection closed"); return; }
    if (k > 0) ctl_in_.insert(ctl_in_.end(), b, b + k);
    while (ctl_in_.size() >= sizeof(Request)) {
        const uint32_t mg = le32(ctl_in_.data());
        if (mg == KOL1) {
            if (ctl_in_.size() < sizeof(Label)) break;
            Label l;
            std::memcpy(&l, ctl_in_.data(), sizeof l);
            l.text[sizeof l.text - 1] = 0;
            if (l.slice == 0xffffffffu && host_label_ != l.text) {
                host_label_ = l.text;
                util::log("host: %s", l.text);
            }
            ctl_in_.erase(ctl_in_.begin(), ctl_in_.begin() + sizeof l);
            continue;
        }
        if (mg != KOQ1) { ctl_in_.clear(); break; }     // garbage: dropped
        Request q;
        std::memcpy(&q, ctl_in_.data(), sizeof q);
        ctl_in_.erase(ctl_in_.begin(), ctl_in_.begin() + sizeof q);
        request(q);
        if (host_ != ATTACHED) break;
    }
}

std::string Relay::info_json() {
    const double now = util::mono(), utc = util::utc();
    const TimeFix f = tm_.fix();
    const double last_clip = meter_.last_clip_utc();
    const unsigned pk = meter_.recent_peak();
    const double rx_age = last_rx_ns_ ? (mono_ns() - last_rx_ns_) * 1e-9 : -1;
    std::string hl2 = util::fmt(
        "{\"mac\":\"%s\",\"address\":\"%s\",\"gateware\":\"%d.%d\",\"temperature_c\":%.1f,\"lna_db\":%d,"
        "\"agc\":{\"on\":%s,\"state\":\"%s\",\"last\":\"%s\",\"max_db\":%d},\"adc_peak_dbfs\":%.1f,\"clock\":%s,"
        "\"adc_hz_measured\":%.1f,\"time_map_rms_us\":%.1f,\"time_map_span_s\":%.0f,\"wideband\":%s,"
        "\"radio_datagrams\":%llu,\"radio_datagrams_lost\":%llu,\"wideband_blocks_dropped\":%llu,\"data_age_s\":%.2f,"
        "\"host_datagrams\":%llu,\"host_send_errors\":%llu,\"ppm\":%.3f,\"radio_datagrams_corrupt\":%llu,"
        "\"sync_errors\":%llu,\"groups_dropped\":%llu}",
        mac_str(disc_.mac).c_str(), radio_.ip().c_str(), disc_.gw_major, disc_.gw_minor,
        radio_.last_reply().temperature_c, agc_.gain(), agc_.enabled() ? "true" : "false",
        util::json_str(agc_.state(now)).c_str(), util::json_str(agc_.last_reason()).c_str(), agc_.params().max_db,
        20 * std::log10(std::max(pk, 1u) / 2047.0), clock_.json().c_str(), f.rate_measured ? f.adc_hz : 0.0,
        f.rms_us, f.span_s, wb_ ? "true" : "false", (unsigned long long) rx_dg_.load(),
        (unsigned long long) rx_lost_.load(), (unsigned long long) rx_wb_drops_.load(), rx_age,
        (unsigned long long) down_.datagrams(), (unsigned long long) down_.send_errors(), radio_.ppm(),
        (unsigned long long) rx_corrupt_.load(), (unsigned long long) rx_sync_err_.load(),
        (unsigned long long) rx_groups_missing_.load());
    const std::string hw = util::fmt(
        "{\"model\":0,\"adc_overload_per_s\":%.1f,\"adc_overload_total\":%llu,\"adc_overload_age_s\":%.0f,"
        "\"attenuator\":false,\"attenuator_db\":0.0}",
        meter_.clip_rate(), (unsigned long long) meter_.clip_total(), last_clip > 0 ? utc - last_clip : -1.0);
    int ncores = int(sysconf(_SC_NPROCESSORS_ONLN));
    return util::fmt(
        "{\"kiwi_offload\":1,\"kbridge\":\"hl2relay 1.0\",\"fpga\":\"hl2 kiwi-offload gateware %d.%d\","
        "\"fpga_build\":\"\",\"ddcs\":%d,\"narrow_ddcs\":%d,\"host_ddcs\":%d,\"web_ddcs\":0,\"spi_max_bps\":900000000,"
        "\"lanes_max_bps\":0,\"total_max_bps\":900000000,\"snapshot_bps\":0,\"snapshot_link\":\"off\","
        "\"adc_hz\":%.1f,\"ext_clock\":%s,\"time_frames\":true,\"time_source\":\"%s\",\"host_attached\":%s,"
        "\"host\":\"%s\",\"host_label\":\"%s\",\"host_ddcs_in_use\":%d,\"web_ddcs_in_use\":0,\"standing_slices\":0,"
        "\"max_slice\":%d,\"utc\":%.3f,\"time_map_age_s\":%.2f,\"gps\":null,\"hw\":%s,"
        "\"fpga_drops\":{\"spi\":%llu,\"lanes\":0},\"board\":\"hermeslite2\",\"adc_bits\":12,\"cores\":%d,"
        "\"narrow_max_r\":%d,\"max_r\":%d,\"hl2\":%s}",
        disc_.gw_major, disc_.gw_minor, NDDC, NDDC, NDDC, f.valid && f.rate_measured ? f.adc_hz : ADC_HZ,
        clock_.external() ? "true" : "false", f.valid ? "system clock" : "none",
        host_ == ATTACHED ? "true" : "false", util::json_str(host_ == ATTACHED ? host_addr_ : "").c_str(),
        util::json_str(host_ == ATTACHED ? host_label_ : "").c_str(), host_slices(), NDDC - 1, utc,
        f.valid ? now - f.renewed : -1.0, hw.c_str(), (unsigned long long) rx_groups_missing_.load(), ncores, R1 * R2_MAX, R1 * R2_MAX, hl2.c_str());
}

// ---------------------------------------------------------------------------------------------------- control loop
void Relay::run(const std::atomic<bool> &stop) {
    double t_blk = 0, t_sec = 0, t_slow = util::mono(), t_log = util::mono();
    uint64_t dg_log = 0, out_log = 0;
    bool warned_status = false;
    const double t_start = util::mono();
    while (!stop) {
        if (sink_ && sink_->closed()) break;
        std::vector<pollfd> pf = {{listen_fd_, POLLIN, 0}, {udp_fd_, POLLIN, 0}};
        if (host_ == ATTACHED) pf.push_back({ctl_fd_, POLLIN, 0});
        const size_t np0 = pf.size();
        for (const Pending &p : pending_) pf.push_back({p.fd, POLLIN, 0});
        poll(pf.data(), nfds_t(pf.size()), 20);
        const double now = util::mono();
        if (pf[0].revents) accept_conn();
        if (pf[1].revents) udp_hello();
        if (host_ == ATTACHED && pf[2].revents) host_io();
        for (size_t i = 0; i < pending_.size(); i++)
            if (np0 + i < pf.size() && pf[np0 + i].revents) pending_io(i, now);
        for (Pending &p : pending_)
            if (p.fd >= 0 && now - p.t0 > 2) { close(p.fd); p.fd = -1; }
        pending_.erase(std::remove_if(pending_.begin(), pending_.end(), [](const Pending &p) { return p.fd < 0; }),
                       pending_.end());
        if (host_ == WAIT_UDP && now - t_host_ > 3) {
            util::log("host %s: no UDP hello", host_addr_.c_str());
            close(ctl_fd_);
            ctl_fd_ = -1;
            host_ = NONE;
        }

        if (now - t_blk >= 0.1) {           // the AGC, every 100 ms
            t_blk = now;
            meter_.tick(now);
            const int g = agc_.step(meter_.take(), now, util::utc());
            if (g != agc_.gain()) apply_gain(g);
            check_epochs();
        }
        if (now - t_sec >= 1) {             // the time map, the clock, the radio's health, once a second
            t_sec = now;
            tm_.update();
            const double age = last_rx_ns_ ? (mono_ns() - last_rx_ns_) * 1e-9 : now - t_start;
            clock_.supervise(now, age);
            if (time_on_ && host_ == ATTACHED) time_msg();
            if (running_ && age > 3 && now - t_recover_ > 5 && !clock_.external()) { t_recover_ = now; recover(); }
            if (!warned_status && now - t_start > 5 && rx_dg_ > 100 && rx_status_ == 0) {
                warned_status = true;
                util::log("radio: its datagrams carry no ADC status (an older gateware?): no AGC and no time map");
            }
        }
        if (now - t_slow >= 10) {           // the LNA again (a keepalive; its reply has the temperature)
            t_slow = now;
            radio_.lna(agc_.gain());
        }
        if (now - t_log >= 60) {
            const uint64_t dg = rx_dg_;
            const TimeFix f = tm_.fix();
            std::string out = host_ == ATTACHED ? util::fmt("host %s, %d slices", host_addr_.c_str(), host_slices())
                                                : "host none";
            if (sink_) {
                const uint64_t b = sink_->bytes_written();
                out = util::fmt("stdout %.1f MB/s, %.3f s lost on the way (%llu gaps), %.3f s the reader had no room "
                                "for, %llu restarts", double(b - out_log) / (now - t_log) / 1e6,
                                sink_->samples_lost() / ADC_HZ, (unsigned long long) sink_->gaps(),
                                sink_->samples_overrun() / ADC_HZ, (unsigned long long) sink_->restarts());
                out_log = b;
            }
            util::log("status: radio %.0f datagrams/s (%llu lost, %llu corrupt, %llu groups dropped), %.1f C; ADC peak %.1f dBFS, %.1f clips/s; LNA %s; "
                      "time map %s; clock %s; %s",
                      double(dg - dg_log) / (now - t_log), (unsigned long long) rx_lost_.load(),
                      (unsigned long long) rx_corrupt_.load(), (unsigned long long) rx_groups_missing_.load(),
                      radio_.last_reply().temperature_c,
                      20 * std::log10(std::max(meter_.recent_peak(), 1u) / 2047.0), meter_.clip_rate(),
                      agc_.state(now).c_str(),
                      f.valid ? util::fmt("%.1f us rms, %.3f ppm", f.rms_us,
                                          f.rate_measured ? (f.adc_hz / ADC_HZ - 1) * 1e6 : 0.0).c_str() : "none",
                      clock_.state().c_str(), out.c_str());
            dg_log = dg;
            t_log = now;
        }
    }
}

void Relay::shutdown() {
    if (host_ != NONE) detach("the relay is stopping");
    radio_.run(false);
    if (cfg_.to_stdout && running_) radio_.wideband(false, 11, 0);
    running_ = false;
    if (cfg_.ref_restore && (clock_.external() || cfg_.ref_out != RefOut::Off)) clock_.restore_crystal("exit");
    rx_stop_ = true;
    if (rx_.joinable()) rx_.join();
    if (sink_) sink_->stop();
    util::log("radio stopped");
}
