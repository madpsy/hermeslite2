// SoapyHermesLite2: a SoapySDR driver ("hermeslite2") for a Hermes-Lite 2 running this repository's kiwi-offload
// gateware: the receive-only build (15 receivers) or the one with a transmitter (10 receivers; receive only here, with
// its transmitter locked out). It talks to the radio itself: nothing else has to run. See README.md.
//
//   rx thread       the radio's datagrams, in batches -> DdcStream (checks, decodes) -> a ring for each receiver
//   control thread  the LNA's AGC, the radio's watchdog, the clock reference, receivers and radios that went quiet
//                   (above 768 kS/s: the wideband stream, unpacked -> WideRing)
//   readStream      the rings -> the program's buffers, receivers of one stream lined up by their ADC ticks
//                   (above 768 kS/s: WideRing -> WideChain, the filters -> the program's buffer)
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "ddcstream.h"
#include "wideband.h"

#include "agc.h"
#include "radio.h"
#include "refclock.h"
#include "stdout.h"
#include "timemap.h"
#include "util.h"
#include "wire.h"

#include <SoapySDR/Device.hpp>
#include <SoapySDR/Formats.hpp>
#include <SoapySDR/Logger.hpp>
#include <SoapySDR/Registry.hpp>

#include <arpa/inet.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <map>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <thread>
#include <vector>

namespace {

constexpr char DRIVER[] = "hermeslite2";
constexpr double DDC_HZ = 768e3;                // a receiver's rate at r2 = 1
constexpr int R2S[] = {20, 16, 15, 12, 10, 8, 6, 5, 4, 3, 2, 1};    // the rates offered: whole numbers of Hz
constexpr double FLAT = 0.8;                    // of the rate: flat and free of aliases
constexpr double MAX_HZ = 38.4e6;
constexpr int LNA_MIN = -12, LNA_MAX = 48, LNA_START = 20;
constexpr double PILOT_HZ = 10e6;
constexpr uint64_t MASK48 = 0xffffffffffffull;

constexpr size_t WIDE_RING = size_t(1) << 25;   // samples: 0.44 s, 64 MB

using Lock = std::unique_lock<std::mutex>;

int64_t ticks_ns(int64_t ticks) { return ticks / 48 * 625 + ticks % 48 * 625 / 48; }   // 76.8 MHz: 625/48 ns

void to_soapy_log(int level, const char *msg) {
    SoapySDR::logf(level > 0 ? SOAPY_SDR_DEBUG : SOAPY_SDR_INFO, "Hermes-Lite 2: %s", msg);
}

std::string arg(const SoapySDR::Kwargs &a, const char *key, const std::string &def = "") {
    const auto it = a.find(key);
    return it == a.end() || it->second.empty() ? def : it->second;
}
bool truthy(const std::string &s) { return s == "1" || s == "true" || s == "yes" || s == "on"; }

int number(const std::string &s, const char *what, int lo, int hi) {
    char *end = nullptr;
    const long v = std::strtol(s.c_str(), &end, 10);
    if (end == s.c_str() || *end || v < lo || v > hi)
        throw std::invalid_argument(util::fmt("Hermes-Lite 2: %s=%s: a whole number from %d to %d", what, s.c_str(), lo, hi));
    return int(v);
}
int bits_number(const std::string &s) {
    const int b = number(s, "bits", 8, 16);
    if (b % 2) throw std::invalid_argument("Hermes-Lite 2: bits: 8, 10, 12, 14 or 16");
    return b;
}

int wide_bits_number(const std::string &s) {
    const int b = number(s, "wide_bits", 8, 12);
    if (b == 9) throw std::invalid_argument("Hermes-Lite 2: wide_bits: 8, 10, 11 or 12");
    return b;
}

// ---------------------------------------------------------------------------------------------------- discovery
struct Found { std::string address; Reply r; };

bool usable(const Reply &r) {
    // (a locally administered MAC is a program answering as a radio, not a radio)
    return r.board == 6 && r.gw_minor >= 200 && !(r.mac[0] & 2) && r.receivers > 0 && r.receivers <= NDDC;
}

// Asked on the command port: a radio that is streaming answers there, and on port 1024 only to the program it streams to.
constexpr int ASK_PORT = 1025;

// every radio that answers at `address`, or on any of this computer's networks
std::vector<Found> discover(const std::string &address, int wait_ms) {
    std::vector<Found> out;
    if (!address.empty()) {
        Radio radio;
        std::string err;
        Reply r;
        if (radio.open(address, err) && radio.discover(r, wait_ms, ASK_PORT)) out.push_back({radio.ip(), r});
        return out;
    }
    const int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return out;
    const int on = 1;
    setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &on, sizeof on);
    std::vector<in_addr> to;
    ifaddrs *ifs = nullptr;
    if (getifaddrs(&ifs) == 0) {
        for (ifaddrs *i = ifs; i; i = i->ifa_next)
            if (i->ifa_addr && i->ifa_addr->sa_family == AF_INET && (i->ifa_flags & IFF_UP) &&
                (i->ifa_flags & IFF_BROADCAST) && i->ifa_broadaddr)
                to.push_back(reinterpret_cast<sockaddr_in *>(i->ifa_broadaddr)->sin_addr);
        freeifaddrs(ifs);
    }
    if (to.empty()) to.push_back({htonl(INADDR_BROADCAST)});
    const uint8_t pkt[63] = {0xef, 0xfe, 0x02};
    for (const in_addr &a : to) {
        sockaddr_in dst = {};
        dst.sin_family = AF_INET;
        dst.sin_port = htons(ASK_PORT);
        dst.sin_addr = a;
        sendto(fd, pkt, sizeof pkt, 0, reinterpret_cast<sockaddr *>(&dst), sizeof dst);
    }
    const double end = util::mono() + wait_ms / 1e3;
    for (;;) {
        const int left = int((end - util::mono()) * 1e3);
        pollfd p = {fd, POLLIN, 0};
        if (left <= 0 || poll(&p, 1, left) <= 0) break;
        uint8_t d[256];
        sockaddr_in src = {};
        socklen_t sl = sizeof src;
        const ssize_t n = recvfrom(fd, d, sizeof d, MSG_DONTWAIT, reinterpret_cast<sockaddr *>(&src), &sl);
        Reply r;
        if (n <= 0 || !parse_reply(d, size_t(n), r)) continue;
        char ip[INET_ADDRSTRLEN];
        inet_ntop(AF_INET, &src.sin_addr, ip, sizeof ip);
        if (std::none_of(out.begin(), out.end(), [&](const Found &f) { return !std::memcmp(f.r.mac, r.mac, 6); }))
            out.push_back({ip, r});
    }
    close(fd);
    return out;
}

SoapySDR::KwargsList find(const SoapySDR::Kwargs &args) {
    SoapySDR::KwargsList out;
    const std::string serial = arg(args, "serial");
    for (const Found &f : discover(arg(args, "address"), 400)) {
        const std::string mac = mac_str(f.r.mac);
        if (!serial.empty() && serial != mac) continue;
        if (!usable(f.r)) {
            SoapySDR::logf(SOAPY_SDR_DEBUG, "Hermes-Lite 2: %s (%s) runs gateware %d.%d: this driver needs the "
                           "kiwi-offload gateware", f.address.c_str(), mac.c_str(), f.r.gw_major, f.r.gw_minor);
            continue;
        }
        SoapySDR::Kwargs k;
        k["driver"] = DRIVER;
        k["serial"] = mac;
        k["address"] = f.address;
        k["label"] = util::fmt("Hermes-Lite 2 %s (%s, %d receivers%s)", mac.c_str(), f.address.c_str(), f.r.receivers,
                               f.r.type == 3 ? ", in use" : "");
        out.push_back(k);
    }
    return out;
}

// ---------------------------------------------------------------------------------------------------- the rings
// A receiver's samples between the rx thread and readStream, each with its ADC tick. Its stream's lock guards it.
class Ring {
  public:
    void start(size_t cap) {
        if (cap != cap_) { buf_.reset(new cs16[cap]); cap_ = cap; }
        clear();
    }
    void stop() { clear(); buf_.reset(); cap_ = 0; }
    void clear() { rd_ = wr_ = 0; pos_ = 0; segs_.clear(); }

    // false: no room (the reader fell behind)
    bool push(uint64_t tick, uint32_t step, const cs16 *s, size_t n) {
        if (cap_ - size_t(wr_ - rd_) < n) return false;
        if (segs_.empty() || segs_.back().step != step ||
            segs_.back().tick + (wr_ - segs_.back().at) * step != tick)
            segs_.push_back({wr_, tick, step});
        if (rd_ == wr_) pos_ = 0;       // (empty: from the start again, in memory the processor still has at hand)
        const size_t w = wrap(pos_ + size_t(wr_ - rd_)), a = std::min(n, cap_ - w);
        std::memcpy(static_cast<void *>(&buf_[w]), s, a * sizeof *s);
        std::memcpy(static_cast<void *>(&buf_[0]), s + a, (n - a) * sizeof *s);
        wr_ += n;
        return true;
    }
    // samples that follow on from each other at the read point
    size_t ready() {
        while (segs_.size() > 1 && segs_[1].at <= rd_) segs_.pop_front();
        return size_t((segs_.size() > 1 ? segs_[1].at : wr_) - rd_);
    }
    // (after ready() gave some)
    uint64_t tick() const { return segs_.front().tick + (rd_ - segs_.front().at) * segs_.front().step; }
    uint32_t step() const { return segs_.front().step; }
    // the samples from `skip` on that lie in one piece, at most n
    const cs16 *at(size_t skip, size_t &n) const {
        const size_t r = wrap(pos_ + skip);
        n = std::min(n, cap_ - r);
        return &buf_[r];
    }
    void take(size_t n) { rd_ += n; pos_ = wrap(pos_ + n); }

  private:
    struct Seg { uint64_t at, tick; uint32_t step; };   // from sample `at` on: its tick, and ticks a sample
    std::unique_ptr<cs16[]> buf_;
    size_t wrap(size_t p) const { return p >= cap_ ? p - cap_ : p; }
    size_t cap_ = 0, pos_ = 0;          // pos_: where in buf_ sample rd_ is
    uint64_t rd_ = 0, wr_ = 0;
    std::deque<Seg> segs_;
};

// The whole band's samples and the filters that make a receiver of them
struct Wide {
    WideRing ring{WIDE_RING};
    WideChain chain;                    // (the stream's lock guards this and the rest)
    uint64_t run = ~uint64_t(0);        // the ring's run the filters are in
    size_t skip = 0;                    // samples to come that are made while the filters fill
    std::vector<float> i, q;            // samples made but not read yet, from `at` on
    size_t at = 0;
    uint64_t tick = 0;                  // the next of them's

    // up to n samples in a row, the first one's tick in t
    size_t read(void *out, size_t n, bool cf32, uint64_t &t);
    size_t left() const { return i.size() - at; }
};

struct RxStream {
    std::vector<size_t> channels;
    bool cf32 = true;
    std::mutex mu;                      // guards everything below, and its channels' rings
    std::condition_variable cv;
    bool active = false, over = false, dead = false, waiting = false;
    std::vector<Ring> rings;            // as channels
    std::unique_ptr<Wide> wide;         // instead of rings, above 768 kS/s
};

void copy_out(const cs16 *s, size_t n, bool cf32, void *out, size_t at) {
    if (!cf32) {
        std::memcpy(static_cast<cs16 *>(out) + at, s, n * sizeof *s);
        return;
    }
    const int16_t *i = reinterpret_cast<const int16_t *>(s);
    float *o = static_cast<float *>(out) + 2 * at;
    for (size_t k = 0; k < 2 * n; k++) o[k] = float(i[k]) * (1.0f / 32768);     // (made into vectors)
}

void copy_iq(const float *__restrict i, const float *__restrict q, size_t n, bool cf32, void *out, size_t at) {
    if (cf32) {
        float *__restrict o = static_cast<float *>(out) + 2 * at;
        for (size_t k = 0; k < n; k++) { o[2 * k] = i[k]; o[2 * k + 1] = q[k]; }
    } else {
        int16_t *__restrict o = static_cast<int16_t *>(out) + 2 * at;
        const auto s = [](float v) {
            v = v * 32768 + 32768.5f;   // (positive: cutting it off rounds it)
            v = v < 0 ? 0 : v;
            v = v > 65535 ? 65535 : v;
            return int16_t(int32_t(v) - 32768);
        };
        for (size_t k = 0; k < n; k++) { o[2 * k] = s(i[k]); o[2 * k + 1] = s(q[k]); }
    }
}

size_t Wide::read(void *out, size_t n, bool cf32, uint64_t &t) {
    size_t done = 0;
    const uint64_t d = uint64_t(chain.d());
    const auto put = [&](const float *x, const float *y, size_t k) { copy_iq(x, y, k, cf32, out, done); done += k; };
    t = tick;
    if (left()) {
        const size_t k = std::min(n, left());
        put(&i[at], &q[at], k);
        at += k;
        tick += k * d;
    }
    while (done < n) {
        size_t have = ring.ready();
        if (ring.run() != run) {
            if (done) break;            // (a read has samples in a row only)
            if (have < 4) break;
            ring.take(size_t(-int64_t(ring.tick()) & 3));      // (the filters start at a multiple of 4)
            run = ring.run();
            chain.reset();
            skip = chain.settle();
            have = ring.ready();
            if (ring.run() != run) continue;
        }
        if (have < WideChain::BLOCK) break;
        const uint64_t t0 = ring.tick(), t1 = chain.first(t0);
        const float *x, *y;
        chain.run(ring.at(WideChain::BLOCK), t0, &x, &y);
        ring.take(WideChain::BLOCK);
        const size_t m = chain.out(), s = std::min(m, skip), k = std::min(m - s, n - done);
        skip -= s;
        if (!done) t = t1 + s * d;
        put(x + s, y + s, k);
        tick = t1 + (s + k) * d;
        i.assign(x + s + k, x + m);
        q.assign(y + s + k, y + m);
        at = 0;
    }
    return done;
}

// ---------------------------------------------------------------------------------------------------- receiving
#ifdef __linux__
#define TS_OPT SO_TIMESTAMPNS
#define TS_TYPE SCM_TIMESTAMPNS
#else
#define TS_OPT SO_TIMESTAMP
#define TS_TYPE SCM_TIMESTAMP
#endif

// Datagrams read together. The kernel's time of arrival is asked for only of those that need it.
class Batch {
  public:
    static constexpr int N = 64, SLOT = 1536;
    Batch() : buf_(new uint8_t[size_t(N) * SLOT]) {
        for (int k = 0; k < N; k++) {
            iov_[k] = {&buf_[size_t(k) * SLOT], SLOT};
            msghdr &h = hdr(k);
            h = msghdr();
            h.msg_iov = &iov_[k];
            h.msg_iovlen = 1;
        }
    }
    // what is there now, up to N; 0 when nothing is
    int read(int fd) {
#ifdef __linux__
        for (int k = 0; k < N; k++) prepare(k);
        const int n = recvmmsg(fd, m_, N, MSG_DONTWAIT, nullptr);
        for (int k = 0; k < n; k++) len_[k] = m_[k].msg_len;
        return n < 0 ? 0 : n;
#else
        int n = 0;
        for (; n < N; n++) {
            prepare(n);
            const ssize_t r = recvmsg(fd, &m_[n], MSG_DONTWAIT);
            if (r < 0) break;
            len_[n] = size_t(r);
        }
        return n;
#endif
    }
    const uint8_t *data(int k) const { return &buf_[size_t(k) * SLOT]; }
    size_t size(int k) const { return len_[k]; }
    const sockaddr_in &from(int k) const { return src_[k]; }
    double arrived(int k) {
        msghdr &h = hdr(k);
        for (cmsghdr *c = CMSG_FIRSTHDR(&h); c; c = CMSG_NXTHDR(&h, c)) {
            if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != TS_TYPE) continue;
#ifdef __linux__
            timespec t;
            std::memcpy(&t, CMSG_DATA(c), sizeof t);
            return double(t.tv_sec) + double(t.tv_nsec) * 1e-9;
#else
            timeval t;
            std::memcpy(&t, CMSG_DATA(c), sizeof t);
            return double(t.tv_sec) + double(t.tv_usec) * 1e-6;
#endif
        }
        return util::utc();
    }

  private:
    void prepare(int k) {
        msghdr &h = hdr(k);
        h.msg_name = &src_[k];
        h.msg_namelen = sizeof src_[k];
        h.msg_control = ctl_[k].b;
        h.msg_controllen = sizeof ctl_[k].b;
    }
    union Ctl { cmsghdr align; char b[CMSG_SPACE(sizeof(timespec))]; };
#ifdef __linux__
    msghdr &hdr(int k) { return m_[k].msg_hdr; }
    mmsghdr m_[N];
#else
    msghdr &hdr(int k) { return m_[k]; }
    msghdr m_[N];
#endif
    std::unique_ptr<uint8_t[]> buf_;
    iovec iov_[N];
    sockaddr_in src_[N];
    Ctl ctl_[N];
    size_t len_[N] = {};
};

// ---------------------------------------------------------------------------------------------------- the device
class HermesLite2 : public SoapySDR::Device, private DdcStream::Sink {
  public:
    explicit HermesLite2(const SoapySDR::Kwargs &args);
    ~HermesLite2() override;

    std::string getDriverKey() const override { return DRIVER; }
    std::string getHardwareKey() const override { return "Hermes-Lite 2"; }
    SoapySDR::Kwargs getHardwareInfo() const override {
        SoapySDR::Kwargs k;
        k["serial"] = mac_str(disc_.mac);
        k["address"] = radio_.ip();
        k["gateware"] = util::fmt("%d.%d", disc_.gw_major, disc_.gw_minor);
        k["receivers"] = std::to_string(disc_.receivers);
        k["driver_version"] = HL2_VERSION;
        return k;
    }
    size_t getNumChannels(const int dir) const override { return dir == SOAPY_SDR_RX ? ch_.size() : 0; }
    bool getFullDuplex(const int, const size_t) const override { return false; }

    // ---- streams
    std::vector<std::string> getStreamFormats(const int, const size_t) const override {
        return {SOAPY_SDR_CF32, SOAPY_SDR_CS16};
    }
    std::string getNativeStreamFormat(const int, const size_t, double &full) const override {
        full = 32768;
        return SOAPY_SDR_CS16;
    }
    SoapySDR::Stream *setupStream(const int dir, const std::string &format, const std::vector<size_t> &channels,
                                  const SoapySDR::Kwargs &) override;
    void closeStream(SoapySDR::Stream *s) override;
    size_t getStreamMTU(SoapySDR::Stream *s) const override;
    int activateStream(SoapySDR::Stream *s, const int flags, const long long, const size_t n) override;
    int deactivateStream(SoapySDR::Stream *s, const int flags, const long long) override;
    int readStream(SoapySDR::Stream *s, void *const *buffs, const size_t n, int &flags, long long &ns,
                   const long timeout_us) override;

    // ---- the antenna, the LNA (one for every receiver)
    std::vector<std::string> listAntennas(const int, const size_t) const override { return {"RX"}; }
    std::string getAntenna(const int, const size_t) const override { return "RX"; }
    void setAntenna(const int, const size_t, const std::string &) override {}
    std::vector<std::string> listGains(const int, const size_t) const override { return {"LNA"}; }
    bool hasGainMode(const int, const size_t) const override { return true; }
    void setGainMode(const int, const size_t, const bool on) override {
        Lock l(ctl_);
        agc_chosen_ = true;
        agc(on);
    }
    bool getGainMode(const int, const size_t) const override { Lock l(ctl_); return agc_.enabled(); }
    void setGain(const int, const size_t, const double db) override;
    void setGain(const int d, const size_t c, const std::string &, const double db) override { setGain(d, c, db); }
    double getGain(const int, const size_t) const override { Lock l(ctl_); return agc_.gain(); }
    double getGain(const int d, const size_t c, const std::string &) const override { return getGain(d, c); }
    SoapySDR::Range getGainRange(const int, const size_t) const override { return {LNA_MIN, LNA_MAX, 1}; }
    SoapySDR::Range getGainRange(const int d, const size_t c, const std::string &) const override {
        return getGainRange(d, c);
    }

    // ---- frequency
    std::vector<std::string> listFrequencies(const int, const size_t) const override { return {"RF"}; }
    void setFrequency(const int dir, const size_t c, const double hz, const SoapySDR::Kwargs &) override;
    void setFrequency(const int dir, const size_t c, const std::string &, const double hz,
                      const SoapySDR::Kwargs &k) override { setFrequency(dir, c, hz, k); }
    double getFrequency(const int dir, const size_t c) const override {
        Lock l(ctl_);
        const Chan &x = chan(dir, c);
        return x.wide == 2 ? WIDE_CENTRE : x.hz;        // (the whole band: it can't be anywhere else)
    }
    double getFrequency(const int d, const size_t c, const std::string &) const override { return getFrequency(d, c); }
    SoapySDR::RangeList getFrequencyRange(const int, const size_t) const override { return {{0, MAX_HZ}}; }
    SoapySDR::RangeList getFrequencyRange(const int d, const size_t c, const std::string &) const override {
        return getFrequencyRange(d, c);
    }
    bool hasFrequencyCorrection(const int, const size_t) const override { return true; }
    void setFrequencyCorrection(const int, const size_t, const double ppm) override;
    double getFrequencyCorrection(const int, const size_t) const override { Lock l(ctl_); return radio_.ppm(); }

    // ---- rates
    std::vector<double> listSampleRates(const int, const size_t c) const override {
        std::vector<double> v;
        for (int r2 : R2S) v.push_back(DDC_HZ / r2);
        if (c == 0 && can_wide()) for (int d : WIDE_D) v.push_back(ADC_HZ / d);
        return v;
    }
    SoapySDR::RangeList getSampleRateRange(const int d, const size_t c) const override {
        SoapySDR::RangeList v;
        for (double r : listSampleRates(d, c)) v.push_back({r, r});
        return v;
    }
    void setSampleRate(const int dir, const size_t c, const double hz) override;
    double getSampleRate(const int dir, const size_t c) const override { Lock l(ctl_); return chan(dir, c).rate(); }
    // (the filter goes with the rate)
    void setBandwidth(const int, const size_t, const double) override {}
    double getBandwidth(const int d, const size_t c) const override {
        const double r = getSampleRate(d, c);
        return r > 38e6 ? WIDE_FLAT : FLAT * r;
    }
    std::vector<double> listBandwidths(const int d, const size_t c) const override { return {getBandwidth(d, c)}; }
    SoapySDR::RangeList getBandwidthRange(const int d, const size_t c) const override {
        return {{getBandwidth(d, c), getBandwidth(d, c)}};
    }

    // ---- clock and time
    std::vector<std::string> listClockSources() const override { return {"crystal", "10m", "76.8m"}; }
    void setClockSource(const std::string &s) override;
    std::string getClockSource() const override { Lock l(ctl_); return clock_in_; }
    bool hasHardwareTime(const std::string &what) const override { return what.empty(); }
    long long getHardwareTime(const std::string &) const override;
    void setHardwareTime(const long long ns, const std::string &) override;

    // ---- sensors and settings
    std::vector<std::string> listSensors() const override {
        return {"temperature", "adc_peak", "adc_clips", "agc", "clock", "adc_rate", "datagrams_lost",
                "datagrams_corrupt", "groups_dropped"};
    }
    SoapySDR::ArgInfo getSensorInfo(const std::string &key) const override;
    std::string readSensor(const std::string &key) const override;
    SoapySDR::ArgInfoList getSettingInfo() const override;
    void writeSetting(const std::string &key, const std::string &value) override;
    std::string readSetting(const std::string &key) const override;

  private:
    struct Chan {
        double hz = 10e6;
        int r2 = 1;
        int wide = 0;                   // above 768 kS/s: ADC ticks a sample, from the wideband stream (0: not)
        double rate() const { return wide ? ADC_HZ / wide : DDC_HZ / r2; }
        RxStream *stream = nullptr;     // the stream that has it
        bool on = false;                // released: its samples come
        double t_on = 0;                // when it was last released
    };

    void check_channel(int dir, size_t c) const {
        if (dir != SOAPY_SDR_RX) throw std::runtime_error("Hermes-Lite 2: this driver only receives");
        if (c >= ch_.size()) throw std::out_of_range(util::fmt("Hermes-Lite 2: receivers 0 to %zu", ch_.size() - 1));
    }
    const Chan &chan(int dir, size_t c) const { check_channel(dir, c); return ch_[c]; }

    // (all with ctl_ held)
    void agc(bool on);
    void lna(int db);
    void release(size_t c);             // a receiver as its Chan says, from a new marker on
    void silence(size_t c);
    void tune(size_t c);
    void pilot();
    void start_radio();
    void clock_in(const std::string &s);
    void clock_out(const std::string &s);
    bool clock_ready();
    void check_streams(double now);
    void set_dead(bool dead);
    void stop_channels(RxStream *s);
    int start_channels(RxStream *s);
    bool can_wide() const { return !(disc_.caps & 1); }     // (the build with a transmitter has no wideband mode)

    void rx_loop();
    void control_loop();
    void wide_block(const uint8_t *d, size_t n, Batch &b, int k);
    void iq(int ddc, const Epoch &ep, uint64_t first, const cs16 *s, size_t n) override;
    void adc_status(uint32_t window, uint32_t stat) override;
    void desync(int ddc) override { again_[size_t(ddc)] = true; }

    // ctl_: the radio's commands and everything about what it should be doing. Taken before a stream's lock, never
    // after it. The rx thread takes only route_ and a stream's.
    mutable std::mutex ctl_;
    Radio radio_;
    Reply disc_;
    TimeMap tm_;
    Agc agc_;
    AdcMeter meter_;
    std::unique_ptr<RefClock> clock_;   // when the program has set the reference or the output
    std::string clock_in_ = "crystal", clock_out_ = "off";
    RefIn want_in_ = RefIn::Crystal;
    RefOut want_out_ = RefOut::Off;
    bool clock_keep_ = false;
    std::vector<Chan> ch_;
    int bits_ = 16, wide_bits_ = 11, manual_db_ = LNA_START;
    bool agc_chosen_ = false, pilot_on_ = false, radio_lost_ = false;
    bool wide_on_ = false;              // the radio sends the ADC's samples, and nothing for the receivers
    std::vector<std::unique_ptr<RxStream>> streams_;

    // where the rx thread puts a receiver's samples, and at which rate (others are from before a change)
    struct Route { RxStream *s = nullptr; size_t index = 0; int r2 = 0; };
    std::mutex route_;
    RxStream *wide_to_ = nullptr;
    BlockTimeline wide_tl_{ADC_HZ};     // (the rx thread's, as are the next three)
    bool wide_seq_ok_ = false;
    uint32_t wide_seq_ = 0;
    uint64_t wide_lost_ = 0, wide_bad_ = 0, wide_dropped_ = 0;
    std::array<Route, NDDC> to_;
    std::array<std::atomic<double>, NDDC> last_iq_{};
    std::array<std::atomic<bool>, NDDC> again_{};

    // the ADC's ticks as 64 bits and as time (the rx thread's; time_ guards what others read)
    mutable std::mutex time_;
    bool have_tick_ = false;
    int64_t tick_ = 0;                  // the newest status window's end
    double tick_mono_ = 0;              // util::mono() then
    int64_t ns0_ = 0;                   // the time at tick 0
    bool have_ns0_ = false;
    uint32_t window_ = 0;
    double arrived_ = 0;                // the datagram being decoded

    std::atomic<double> last_rx_{0};
    std::atomic<uint64_t> n_lost_{0}, n_corrupt_{0}, n_groups_{0};
    std::atomic<bool> restart_{false}, stop_{false};
    std::unique_ptr<DdcStream> dec_;
    std::thread rx_, control_;
};

int start_gain(const SoapySDR::Kwargs &a) {
    return number(arg(a, "gain", std::to_string(LNA_START)), "gain", LNA_MIN, LNA_MAX);
}
AgcParams agc_params(const SoapySDR::Kwargs &a) {
    AgcParams p;
    p.max_db = number(arg(a, "agc_max", std::to_string(LNA_MAX)), "agc_max", LNA_MIN, LNA_MAX);
    return p;
}

HermesLite2::HermesLite2(const SoapySDR::Kwargs &args)
    : tm_(ADC_HZ), agc_(agc_params(args), std::min(start_gain(args), agc_params(args).max_db)),
      manual_db_(start_gain(args)) {
    bits_ = bits_number(arg(args, "bits", "16"));
    wide_bits_ = wide_bits_number(arg(args, "wide_bits", "11"));
    clock_keep_ = truthy(arg(args, "ref_keep"));
    RefIn ri;                           // (checked before the radio is touched)
    RefOut ro;
    if (!parse_ref_in(arg(args, "ref_in", "crystal"), ri)) throw std::invalid_argument("Hermes-Lite 2: ref_in: crystal, 10m or 76.8m");
    if (!parse_ref_out(arg(args, "ref_out", "off"), ro)) throw std::invalid_argument("Hermes-Lite 2: ref_out: off, 10m or 76.8m");
    std::string address = arg(args, "address");
    if (address.empty()) {
        const std::string serial = arg(args, "serial");
        for (const Found &f : discover("", 500))
            if (usable(f.r) && (serial.empty() ? f.r.type != 3 : serial == mac_str(f.r.mac))) { address = f.address; break; }
        if (address.empty())
            throw std::runtime_error(serial.empty() ? "Hermes-Lite 2: no free radio with the kiwi-offload gateware "
                                                      "answered (give address=)"
                                                    : "Hermes-Lite 2: radio " + serial + " did not answer (give address=)");
    }
    std::string err;
    if (!radio_.open(address, err)) throw std::runtime_error("Hermes-Lite 2: " + err);
    if (!radio_.discover(disc_, 400, ASK_PORT)) throw std::runtime_error("Hermes-Lite 2: no answer from " + address);
    if (!usable(disc_))
        throw std::runtime_error(util::fmt("Hermes-Lite 2: %s runs gateware %d.%d: this driver needs the kiwi-offload "
                                           "gateware (hl2tool flash --latest)", address.c_str(), disc_.gw_major, disc_.gw_minor));
    if (disc_.type == 3 && !truthy(arg(args, "takeover")))
        throw std::runtime_error("Hermes-Lite 2: " + address + " is in use by another program (takeover=1 takes it "
                                 "all the same)");
    ch_.resize(size_t(disc_.receivers));
    if (!arg(args, "ppm").empty()) radio_.set_ppm(std::strtod(arg(args, "ppm").c_str(), nullptr));
    if (!arg(args, "gain").empty()) { agc_chosen_ = true; agc_.manual(manual_db_, util::mono()); }
    // the clock chip is only read, and left as it is, unless the program asks for something or its settings make no
    // sense: a radio restarted while its clock was on CL1 may have the crystal's multiplier with CL1 still as its input,
    // and the ADC then runs at quite another rate (the receive-only build sets only a part of the chip when it starts)
    uint8_t r10 = 0, r13 = 0, r17 = 0, r18 = 0;
    bool clock_wrong = false;
    if (radio_.versa_read(0x10, r10) && radio_.versa_read(0x13, r13) && radio_.versa_read(0x17, r17) && radio_.versa_read(0x18, r18)) {
        const bool on_crystal = r13 == 0 && r17 == 0x04 && r18 == 0x40, cl1 = r10 == 0x40 && r13 == 0x03;
        if (cl1 && r17 == 0x12 && r18 == 0) clock_in_ = "10m";
        else if (cl1 && r17 == 0x02 && r18 == 0x20) clock_in_ = "76.8m";
        else clock_wrong = !on_crystal;
    }
    const int fd = radio_.data_fd(), on = 1;
    setsockopt(fd, SOL_SOCKET, TS_OPT, &on, sizeof on);
    int room = 0;
    socklen_t rl = sizeof room;
    getsockopt(fd, SOL_SOCKET, SO_RCVBUF, &room, &rl);
    if (room < (2 << 20))
        SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: the socket's receive buffer is only %d kB: with many fast "
                       "receivers samples may be lost (Linux: raise net.core.rmem_max)", room >> 10);
    dec_.reset(new DdcStream(disc_.receivers));
    {
        Lock l(ctl_);
        if (clock_wrong) {
            SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: the clock chip is half on CL1 and half on the crystal (%02x %02x %02x %02x): "
                           "back to the crystal", r10, r13, r17, r18);
            clock_ready();
        }
        start_radio();
        if (!arg(args, "ref_in").empty()) clock_in(arg(args, "ref_in"));
        if (!arg(args, "ref_out").empty()) clock_out(arg(args, "ref_out"));
    }
    rx_ = std::thread(&HermesLite2::rx_loop, this);
    control_ = std::thread(&HermesLite2::control_loop, this);
    SoapySDR::logf(SOAPY_SDR_INFO, "Hermes-Lite 2: %s at %s, gateware %d.%d, %d receivers", mac_str(disc_.mac).c_str(),
                   radio_.ip().c_str(), disc_.gw_major, disc_.gw_minor, disc_.receivers);
}

HermesLite2::~HermesLite2() {
    stop_ = true;
    if (control_.joinable()) control_.join();
    {
        Lock l(ctl_);
        // (quiet: another program's by now, or gone: left alone. Its watchdog stops it if it is still ours)
        if (!radio_lost_ && util::mono() - last_rx_ < 1) {
            if (clock_ && !clock_keep_ && (clock_->external() || want_out_ != RefOut::Off)) clock_->restore_crystal("closed");
            radio_.run(false);
        }
    }
    if (rx_.joinable()) rx_.join();
}

// ---------------------------------------------------------------------------------------------------- the radio
void HermesLite2::start_radio() {
    radio_.run(false);
    std::this_thread::sleep_for(std::chrono::milliseconds(20));
    for (auto &s : streams_) {          // (its tick count may start again)
        Lock l(s->mu);
        for (Ring &r : s->rings) r.clear();
    }
    if (disc_.caps & 1) {
        // the transmit build: whatever its last program left on, no transmitting, no key jack, no PureSignal
        // receivers, no full-band snapshots
        radio_.cmd(0x34, 0xf00);
        radio_.cmd(0x38, 0);
    } else {
        // (always with the stream stopped: never a change of mode in the middle of a datagram)
        radio_.wideband(wide_on_, wide_bits_, 0);
    }
    if (!wide_on_)
        for (size_t c = 0; c < ch_.size(); c++) silence(c);
    pilot_on_ = false;
    radio_.lna(agc_.gain());
    restart_ = true;                    // (the rx thread starts its decoder again)
    last_rx_ = util::mono();
    radio_.run(true, true);
    if (wide_on_) return;
    std::this_thread::sleep_for(std::chrono::milliseconds(5));
    for (size_t c = 0; c < ch_.size(); c++)
        if (ch_[c].on) release(c);
    pilot();
}

void HermesLite2::release(size_t c) {
    Chan &x = ch_[c];
    again_[c] = false;
    x.t_on = util::mono();
    radio_.ddc(int(c), x.hz, x.r2, bits_, true);
}

void HermesLite2::tune(size_t c) {
    const Chan &x = ch_[c];
    if (!x.wide) { radio_.tune(int(c), x.hz); return; }
    Lock s(x.stream->mu);
    x.stream->wide->chain.set(x.wide, x.hz, radio_.ppm());
}

void HermesLite2::silence(size_t c) { radio_.cmd(0x30, uint32_t(c) << 28); }

// With no receiver on, the last one runs, slowly: its datagrams carry the ADC's level and ticks for the AGC, the
// clock check and the time.
void HermesLite2::pilot() {
    const bool want = std::none_of(ch_.begin(), ch_.end(), [](const Chan &x) { return x.on; });
    const size_t c = ch_.size() - 1;
    if (want && !pilot_on_) radio_.ddc(int(c), PILOT_HZ, R2_MAX, 8, true);
    else if (!want && pilot_on_ && !ch_[c].on) silence(c);
    pilot_on_ = want;
}

void HermesLite2::lna(int db) {
    if (radio_.lna(db)) agc_.applied(db, util::mono());
}

void HermesLite2::agc(bool on) {
    if (on == agc_.enabled()) return;
    const double now = util::mono();
    if (on) agc_.enable(true, now);
    else if (radio_.lna(manual_db_)) agc_.manual(manual_db_, now);
}

// A program that sets a gain without having said anything about the AGC wants that gain. One that has put the AGC on
// gets it when the AGC goes off.
void HermesLite2::setGain(const int, const size_t, const double db) {
    Lock l(ctl_);
    manual_db_ = std::max(LNA_MIN, std::min(LNA_MAX, int(std::lround(db))));
    if (agc_.enabled() && agc_chosen_) return;
    if (radio_.lna(manual_db_)) agc_.manual(manual_db_, util::mono());
}

void HermesLite2::setFrequency(const int dir, const size_t c, const double hz, const SoapySDR::Kwargs &) {
    Lock l(ctl_);
    check_channel(dir, c);
    Chan &x = ch_[c];
    x.hz = std::max(0.0, std::min(MAX_HZ, hz));
    if (x.hz != hz) SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: %.0f Hz is out of range: tuned to %.0f", hz, x.hz);
    if (x.on) tune(c);
}

void HermesLite2::setFrequencyCorrection(const int, const size_t, const double ppm) {
    Lock l(ctl_);
    radio_.set_ppm(ppm);
    for (size_t c = 0; c < ch_.size(); c++)
        if (ch_[c].on) tune(c);
}

void HermesLite2::setSampleRate(const int dir, const size_t c, const double hz) {
    Lock l(ctl_);
    check_channel(dir, c);
    int best = 1, wide = 0;
    double rate = DDC_HZ;
    for (int r2 : R2S)
        if (std::fabs(DDC_HZ / r2 - hz) < std::fabs(rate - hz)) { best = r2; rate = DDC_HZ / r2; }
    if (c == 0 && can_wide())
        for (int d : WIDE_D)
            if (std::fabs(ADC_HZ / d - hz) < std::fabs(rate - hz)) { wide = d; rate = ADC_HZ / d; }
    if (std::fabs(rate / hz - 1) > 1e-3)
        SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: no rate of %.0f Hz: %.0f", hz, rate);
    Chan &x = ch_[c];
    if (x.wide == wide && (wide || x.r2 == best)) return;
    if (x.wide && wide) {
        x.wide = wide;
        if (!x.on) return;
        tune(c);
        Lock s(x.stream->mu);
        x.stream->wide->i.clear();      // (what was made at the old rate)
        x.stream->wide->q.clear();
        x.stream->wide->at = 0;
        return;
    }
    if (x.wide || wide) {               // the radio changes what it sends
        RxStream *s = x.stream;
        const bool on = x.on;
        if (on) stop_channels(s);
        const Chan was = x;
        x.wide = wide;
        x.r2 = best;
        if (on && start_channels(s) != 0) {
            x.wide = was.wide;
            x.r2 = was.r2;
            start_channels(s);
            throw std::runtime_error("Hermes-Lite 2: rates above 768 kHz are for one receiver alone");
        }
        return;
    }
    x.r2 = best;
    if (!x.on) return;
    {
        std::lock_guard<std::mutex> r(route_);
        to_[c].r2 = best;               // (what still comes at the old rate is dropped)
        Lock s(x.stream->mu);
        x.stream->rings[to_[c].index].start(size_t(DDC_HZ / best) + 16384);
    }
    release(c);
}

// ---------------------------------------------------------------------------------------------------- the clock
bool HermesLite2::clock_ready() {
    if (clock_) return true;
    const char *xs = std::getenv("XDG_STATE_HOME"), *home = std::getenv("HOME");
    const std::string dir = xs && *xs ? std::string(xs) + "/hl2relay"           // (hl2relay's: the same settings)
                            : home ? std::string(home) + "/.local/state/hl2relay" : ".";
    for (size_t k = 1; k <= dir.size(); k++)
        if (k == dir.size() || dir[k] == '/') mkdir(dir.substr(0, k).c_str(), 0755);
    std::string mac = mac_str(disc_.mac);
    std::replace(mac.begin(), mac.end(), ':', '-');
    std::unique_ptr<RefClock> ck(new RefClock(radio_, tm_, dir + "/versa-" + mac + ".txt"));
    std::string err;
    if (!ck->init(err)) { SoapySDR::logf(SOAPY_SDR_ERROR, "Hermes-Lite 2: clock: %s", err.c_str()); return false; }
    clock_ = std::move(ck);
    return true;
}

void HermesLite2::clock_in(const std::string &s) {
    RefIn r;
    if (!parse_ref_in(s, r)) throw std::invalid_argument("Hermes-Lite 2: clock source " + s + ": crystal, 10m or 76.8m");
    if (!clock_ready()) return;
    want_in_ = r;
    clock_in_ = r == RefIn::Ext10 ? "10m" : r == RefIn::Ext76 ? "76.8m" : "crystal";
    clock_->want(want_in_, want_out_, util::mono());
}
void HermesLite2::setClockSource(const std::string &s) { Lock l(ctl_); clock_in(s); }

void HermesLite2::clock_out(const std::string &s) {
    RefOut r;
    if (!parse_ref_out(s, r)) throw std::invalid_argument("Hermes-Lite 2: ref_out " + s + ": off, 10m or 76.8m");
    if (!clock_ready()) return;
    want_out_ = r;
    clock_out_ = r == RefOut::Out10 ? "10m" : r == RefOut::Out76 ? "76.8m" : "off";
    clock_->want(want_in_, want_out_, util::mono());
}

// ---------------------------------------------------------------------------------------------------- the control thread
void HermesLite2::set_dead(bool dead) {
    for (auto &s : streams_) {
        { Lock l(s->mu); s->dead = dead; }
        s->cv.notify_all();
    }
}

// receivers that lost their place or never started, and a radio that went quiet
void HermesLite2::check_streams(double now) {
    const double age = now - last_rx_;
    if (age > 3) {
        Reply r;
        if (!radio_.discover(r, 200, ASK_PORT)) {
            if (!radio_lost_) SoapySDR::log(SOAPY_SDR_ERROR, "Hermes-Lite 2: the radio has gone quiet");
            radio_lost_ = true;
            set_dead(true);
        } else if (r.type == 3 && age < 8) {
            // (a break in the network: its watchdog hasn't stopped it yet)
        } else if (r.type == 3) {
            if (!radio_lost_) SoapySDR::log(SOAPY_SDR_ERROR, "Hermes-Lite 2: another program has taken the radio");
            radio_lost_ = true;
            set_dead(true);
        } else {
            SoapySDR::log(SOAPY_SDR_WARNING, "Hermes-Lite 2: the radio had stopped: starting it again");
            start_radio();
        }
        return;
    }
    if (radio_lost_) {
        SoapySDR::log(SOAPY_SDR_INFO, "Hermes-Lite 2: the radio is back");
        radio_lost_ = false;
        set_dead(false);
    }
    if (wide_on_) return;
    for (size_t c = 0; c < ch_.size(); c++)
        if (ch_[c].on && now - ch_[c].t_on > 0.5 && (again_[c] || now - last_iq_[c] > 1)) release(c);
}

void HermesLite2::control_loop() {
    double t_alive = 0, t_sec = 0, t_slow = util::mono(), t_check = 0;
    while (!stop_) {
        std::this_thread::sleep_for(std::chrono::milliseconds(100));
        Lock l(ctl_);
        const double now = util::mono();
        if (now - t_alive >= 0.5 && !radio_lost_) { t_alive = now; radio_.keepalive(); }
        meter_.tick(now);
        const int g = agc_.step(meter_.take(), now, util::utc());
        if (g != agc_.gain()) lna(g);
        if (now - t_check >= (radio_lost_ ? 2 : 0.2)) { check_streams(now); t_check = util::mono(); }
        if (now - t_sec >= 1) {
            t_sec = now;
            tm_.update();
            if (clock_) clock_->supervise(now, now - last_rx_);
        }
        if (now - t_slow >= 10 && !radio_lost_) {       // the LNA again: its reply has the temperature
            t_slow = now;
            radio_.lna(agc_.gain());
        }
    }
}

// ---------------------------------------------------------------------------------------------------- the rx thread
// It doesn't wake for every datagram (up to 34,000 a second): it takes what is there, then sleeps for about as long as
// the socket's buffer can well hold what comes meanwhile, so that each system call brings many.
void HermesLite2::rx_loop() {
    const int fd = radio_.data_fd();
    const in_addr_t radio = radio_.addr().sin_addr.s_addr;
    int room = 0;
    socklen_t rl = sizeof room;
    getsockopt(fd, SOL_SOCKET, SO_RCVBUF, &room, &rl);
    const auto nap = std::chrono::microseconds(room >= (4 << 20) ? 4000 : room >= (1 << 20) ? 1500 : 500);
    Batch b;
    double t_warn = 0;
    while (!stop_) {
        const int n = b.read(fd);
        if (n == 0) {
            pollfd p = {fd, POLLIN, 0};
            if (poll(&p, 1, 100) > 0) std::this_thread::sleep_for(nap);
            continue;
        }
        if (restart_.exchange(false)) {
            dec_->reset();
            wide_tl_.reset();
            wide_seq_ok_ = false;
        }
        std::unique_lock<std::mutex> wl(route_, std::defer_lock);     // (held for the batch: once, not for each block)
        bool ours = false;
        for (int k = 0; k < n; k++) {
            const uint8_t *d = b.data(k);
            // (among them the radio's answers to other programs looking for radios)
            if (b.from(k).sin_addr.s_addr != radio || b.size(k) < 4 || wire::le32(d) != wire::KOD1) continue;
            ours = true;
            if (b.size(k) >= wire::RADIO_HDR && wire::le32(d + 12) == wire::HLW1) {
                if (!wl) wl.lock();
                wide_block(d, b.size(k), b, k);
                continue;
            }
            if (wl) wl.unlock();        // (iq() takes it)
            // (a new status window: its datagram's arrival times it)
            arrived_ = b.size(k) >= wire::RADIO_HDR && (!have_tick_ || wire::le32(d + 20) != window_) ? b.arrived(k) : 0;
            if (!dec_->datagram(d, b.size(k), *this)) {
                const double now = util::mono();
                if (now - t_warn > 60) {
                    t_warn = now;
                    SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: a datagram was damaged on the way (%s): dropped", dec_->why());
                }
            }
        }
        if (wl) {
            RxStream *s = wide_to_;
            if (s && s->wide->ring.wake()) {
                { Lock sl(s->mu); }
                s->cv.notify_one();
            }
            wl.unlock();
        }
        if (ours) last_rx_ = util::mono();
        n_lost_ = dec_->stats().lost + wide_lost_;
        n_corrupt_ = dec_->stats().corrupt + wide_bad_;
        n_groups_ = dec_->stats().groups_missing + wide_dropped_;
        if (n < Batch::N / 2) std::this_thread::sleep_for(nap);
    }
}

// A block of the ADC's samples (route_ held). The samples carry no check of their own: only the header can be seen to
// be damaged.
void HermesLite2::wide_block(const uint8_t *d, size_t n, Batch &b, int k) {
    const int bits = d[26];
    const uint32_t nw = wire::le32(d + 32), seq = wire::le32(d + 4);
    if ((bits != 8 && bits != 10 && bits != 11 && bits != 12) || !(d[27] & 2) || nw != uint32_t(wb_block_words(bits)) ||
        n != wire::RADIO_HDR + size_t(nw) * 4 || wire::le16(d + 10) != n - wire::KOD1_LEN) {
        wide_bad_++;
        wide_seq_++;                    // (it came: not lost as well)
        return;
    }
    if (wide_seq_ok_ && seq != wide_seq_ && seq - wide_seq_ < 1000000) wide_lost_ += seq - wide_seq_;
    wide_seq_ok_ = true;
    wide_seq_ = seq + 1;
    const uint64_t t48 = wire::le48(d + 20);
    const BlockTimeline::Step st = wide_tl_.place(t48, uint64_t(wb_block_samples(bits)));
    if (st.kind == BlockTimeline::STALE) return;
    if (st.kind == BlockTimeline::BAD) { wide_bad_++; return; }
    if (d[27] & 1) wide_dropped_++;     // (the radio had no room: its link is too slow)
    const uint32_t window = uint32_t(t48 >> 16);
    if (!have_tick_ || window != window_) {
        arrived_ = b.arrived(k);
        adc_status(window, wire::le32(d + 16));
    }
    if (!wide_to_) return;
    int64_t dt = int64_t((t48 - uint64_t(tick_)) & MASK48);
    if (dt > int64_t(MASK48 / 2)) dt -= int64_t(MASK48) + 1;
    const int64_t gap = st.kind == BlockTimeline::NEXT ? 0 : st.kind == BlockTimeline::GAP ? st.gap : -1;
    wide_to_->wide->ring.put(uint64_t(tick_ + dt), gap, d + wire::RADIO_HDR, int(nw), bits);
}

void HermesLite2::adc_status(uint32_t window, uint32_t stat) {
    if (have_tick_ && window == window_) return;
    meter_.add(stat);
    const int64_t t48 = int64_t(uint64_t(window) << 16);
    tm_.observe(uint64_t(t48), arrived_);
    std::lock_guard<std::mutex> l(time_);
    const double now = util::mono();
    if (!have_tick_) {
        tick_ = t48;
    } else {
        int64_t d = int64_t((uint64_t(t48) - uint64_t(tick_)) & MASK48);
        if (d > int64_t(MASK48 / 2)) d -= int64_t(MASK48) + 1;
        const double e = double(d) / ADC_HZ - (now - tick_mono_);
        tick_ += d;
        // the radio started again, its count with it: the time goes on
        if (std::fabs(e) > 0.25) ns0_ -= int64_t(e * 1e9);
    }
    // time starts from this computer's clock and runs on the ADC's from there
    if (!have_ns0_) { have_ns0_ = true; ns0_ = int64_t(arrived_ * 1e9) - ticks_ns(tick_); }
    window_ = window;
    tick_mono_ = now;
    have_tick_ = true;
}

void HermesLite2::iq(int ddc, const Epoch &ep, uint64_t first, const cs16 *s, size_t n) {
    const size_t c = size_t(ddc);
    std::lock_guard<std::mutex> r(route_);
    const Route &to = to_[c];
    if (!to.s || to.r2 != ep.r2) return;
    last_iq_[c] = util::mono();
    // the 48-bit tick nearest the newest status window's (this thread's own tick_: no lock)
    int64_t d = int64_t((ep.sample_tick(first) - uint64_t(tick_)) & MASK48);
    if (d > int64_t(MASK48 / 2)) d -= int64_t(MASK48) + 1;
    {
        Lock l(to.s->mu);
        if (!to.s->active) return;
        if (!to.s->rings[to.index].push(uint64_t(tick_ + d), ep.step(), s, n)) to.s->over = true;
        // the reader is woken once all its receivers have something, not by each
        if (!to.s->waiting) return;
        if (!to.s->over)
            for (Ring &x : to.s->rings) if (!x.ready()) return;
        to.s->waiting = false;
    }
    to.s->cv.notify_one();
}

long long HermesLite2::getHardwareTime(const std::string &) const {
    std::lock_guard<std::mutex> l(time_);
    if (!have_tick_) return 0;
    return ns0_ + ticks_ns(tick_) + int64_t((util::mono() - tick_mono_) * 1e9);
}
void HermesLite2::setHardwareTime(const long long ns, const std::string &) {
    std::lock_guard<std::mutex> l(time_);
    if (!have_tick_) return;
    ns0_ = ns - ticks_ns(tick_) - int64_t((util::mono() - tick_mono_) * 1e9);
}

// ---------------------------------------------------------------------------------------------------- streams
SoapySDR::Stream *HermesLite2::setupStream(const int dir, const std::string &format, const std::vector<size_t> &channels,
                                           const SoapySDR::Kwargs &) {
    if (format != SOAPY_SDR_CF32 && format != SOAPY_SDR_CS16)
        throw std::runtime_error("Hermes-Lite 2: format " + format + ": CF32 or CS16");
    std::unique_ptr<RxStream> s(new RxStream);
    s->channels = channels.empty() ? std::vector<size_t>{0} : channels;
    s->cf32 = format == SOAPY_SDR_CF32;
    s->rings.resize(s->channels.size());
    Lock l(ctl_);
    for (size_t i = 0; i < s->channels.size(); i++) {
        const size_t c = s->channels[i];
        check_channel(dir, c);
        if (ch_[c].stream || std::count(s->channels.begin(), s->channels.end(), c) > 1)
            throw std::runtime_error(util::fmt("Hermes-Lite 2: receiver %zu is in a stream already", c));
    }
    s->dead = radio_lost_;
    for (size_t c : s->channels) ch_[c].stream = s.get();
    streams_.push_back(std::move(s));
    return reinterpret_cast<SoapySDR::Stream *>(streams_.back().get());
}

int HermesLite2::activateStream(SoapySDR::Stream *h, const int flags, const long long, const size_t n) {
    if (flags != 0 || n != 0) return SOAPY_SDR_NOT_SUPPORTED;
    Lock l(ctl_);
    return start_channels(reinterpret_cast<RxStream *>(h));
}

size_t HermesLite2::getStreamMTU(SoapySDR::Stream *h) const {
    Lock l(ctl_);
    const int d = ch_[reinterpret_cast<const RxStream *>(h)->channels[0]].wide;
    return d ? std::max<size_t>(8192, 131072 / size_t(d)) : 8192;       // (above 2.4 MS/s: 1.7 ms)
}

int HermesLite2::start_channels(RxStream *s) {
    const Chan &first = ch_[s->channels[0]];
    const bool others = std::any_of(ch_.begin(), ch_.end(), [&](const Chan &x) { return x.on && x.stream != s; });
    if (wide_on_ ? others : first.wide && (others || s->channels.size() > 1)) {
        SoapySDR::log(SOAPY_SDR_ERROR, "Hermes-Lite 2: above 768 kHz the radio has one receiver only, receiver 0");
        return SOAPY_SDR_NOT_SUPPORTED;
    }
    if (first.wide) {
        {
            Lock sl(s->mu);
            if (s->active) return 0;
            s->wide.reset(new Wide);
            s->wide->chain.set(first.wide, first.hz, radio_.ppm());
            s->active = true;
            s->over = false;
        }
        {
            std::lock_guard<std::mutex> r(route_);
            wide_to_ = s;
        }
        ch_[s->channels[0]].on = true;
        wide_on_ = true;
        if (!radio_lost_) start_radio();
        return 0;
    }
    for (size_t c : s->channels)
        if (ch_[c].wide || ch_[c].r2 != first.r2) {
            SoapySDR::log(SOAPY_SDR_ERROR, "Hermes-Lite 2: the receivers of one stream need one sample rate");
            return SOAPY_SDR_NOT_SUPPORTED;
        }
    {
        Lock sl(s->mu);
        if (s->active) return 0;
        for (size_t i = 0; i < s->channels.size(); i++)
            s->rings[i].start(size_t(DDC_HZ / ch_[s->channels[i]].r2) + 16384);     // a second
        s->active = true;
        s->over = false;
    }
    {
        std::lock_guard<std::mutex> r(route_);
        for (size_t i = 0; i < s->channels.size(); i++) to_[s->channels[i]] = {s, i, ch_[s->channels[i]].r2};
    }
    for (size_t c : s->channels) {
        ch_[c].on = true;
        last_iq_[c] = util::mono();
        release(c);
    }
    pilot();
    return 0;
}

void HermesLite2::stop_channels(RxStream *s) {
    {
        std::lock_guard<std::mutex> r(route_);
        for (Route &t : to_) if (t.s == s) t = Route();
        if (wide_to_ == s) wide_to_ = nullptr;
    }
    {
        Lock sl(s->mu);
        if (!s->active) return;
        s->active = false;
        for (Ring &r : s->rings) r.stop();
        s->wide.reset();
    }
    s->cv.notify_all();
    for (size_t c : s->channels) ch_[c].on = false;
    if (wide_on_) {
        wide_on_ = false;
        if (!radio_lost_) start_radio();
        return;
    }
    if (radio_lost_) return;
    pilot();                            // (first: the last receiver may be the pilot next)
    for (size_t c : s->channels)
        if (!(pilot_on_ && c == ch_.size() - 1)) silence(c);
}

int HermesLite2::deactivateStream(SoapySDR::Stream *h, const int flags, const long long) {
    if (flags != 0) return SOAPY_SDR_NOT_SUPPORTED;
    Lock l(ctl_);
    stop_channels(reinterpret_cast<RxStream *>(h));
    return 0;
}

void HermesLite2::closeStream(SoapySDR::Stream *h) {
    RxStream *s = reinterpret_cast<RxStream *>(h);
    Lock l(ctl_);
    stop_channels(s);
    for (size_t c : s->channels) ch_[c].stream = nullptr;
    streams_.erase(std::remove_if(streams_.begin(), streams_.end(), [&](const std::unique_ptr<RxStream> &p) { return p.get() == s; }),
                   streams_.end());
}

int HermesLite2::readStream(SoapySDR::Stream *h, void *const *buffs, const size_t want, int &flags, long long &ns,
                            const long timeout_us) {
    RxStream &s = *reinterpret_cast<RxStream *>(h);
    flags = 0;
    ns = 0;
    const auto until = std::chrono::steady_clock::now() + std::chrono::microseconds(std::max(0L, timeout_us));
    Lock l(s.mu);
    for (;;) {
        if (!s.active || s.dead) {      // (waited out, so that a program that reads again at once doesn't spin)
            s.cv.wait_until(l, until, [&] { return s.active && !s.dead; });
            if (!s.active || s.dead) return SOAPY_SDR_STREAM_ERROR;
        }
        if (s.over) {                   // the reader fell a second behind: it goes on from now
            s.over = false;
            for (Ring &r : s.rings) r.clear();
            return SOAPY_SDR_OVERFLOW;
        }
        if (s.wide) {
            Wide &w = *s.wide;
            if (w.ring.over()) {
                w.ring.skip_all();
                return SOAPY_SDR_OVERFLOW;
            }
            // a good many at once, unless the time runs out
            const size_t d = size_t(w.chain.d()), most = std::min(want, 131072 / d);
            const size_t need = most > w.left() ? (most - w.left()) * d + WideChain::BLOCK : 0;
            if (w.ring.total() < need && std::chrono::steady_clock::now() < until) {
                w.ring.want(need);
                if (w.ring.total() < need && !w.ring.over()) s.cv.wait_until(l, until);
                if (s.wide) s.wide->ring.want(0);
                continue;
            }
            uint64_t t = 0;
            const size_t n = w.read(buffs[0], want, s.cf32, t);
            if (!n) {
                if (std::chrono::steady_clock::now() >= until) return SOAPY_SDR_TIMEOUT;
                continue;
            }
            l.unlock();
            std::lock_guard<std::mutex> g(time_);
            ns = ns0_ + ticks_ns(int64_t(t));
            flags = SOAPY_SDR_HAS_TIME;
            return int(n);
        }
        // how much every receiver has, from the same moment on
        size_t n = want;
        for (Ring &r : s.rings) n = std::min(n, r.ready());
        if (n > 0 && s.rings.size() > 1) {
            uint64_t t = 0;
            uint32_t step = s.rings[0].step();
            for (Ring &r : s.rings) { t = std::max(t, r.tick()); if (r.step() != step) step = 0; }
            if (step == 0) {            // one of them is at another rate for the moment
                n = 0;
            } else {
                // whole samples only: each receiver starts at a tick of its own, so they end up within one sample.
                // (To the nearest sample there may be no end to it: three can each be over half of one from another)
                bool moved = false;
                for (Ring &r : s.rings) {
                    const size_t behind = size_t((t - r.tick()) / step);
                    if (behind) { r.take(std::min(behind, r.ready())); moved = true; }
                }
                if (moved) continue;
            }
        }
        if (n > 0) {
            const int64_t tick = int64_t(s.rings[0].tick());
            for (size_t i = 0; i < s.rings.size(); i++) {
                for (size_t k = 0; k < n;) {
                    size_t m = n - k;
                    const cs16 *p = s.rings[i].at(k, m);
                    copy_out(p, m, s.cf32, buffs[i], k);
                    k += m;
                }
                s.rings[i].take(n);
            }
            l.unlock();
            std::lock_guard<std::mutex> t(time_);
            ns = ns0_ + ticks_ns(tick);
            flags = SOAPY_SDR_HAS_TIME;
            return int(n);
        }
        s.waiting = true;
        const bool late = s.cv.wait_until(l, until) == std::cv_status::timeout;
        s.waiting = false;
        if (late) return SOAPY_SDR_TIMEOUT;
    }
}

// ---------------------------------------------------------------------------------------------------- sensors, settings
SoapySDR::ArgInfo HermesLite2::getSensorInfo(const std::string &key) const {
    static const std::map<std::string, std::array<const char *, 3>> INFO = {
        {"temperature", {"Temperature", "C", "the radio's own sensor"}},
        {"adc_peak", {"ADC peak", "dBFS", "the highest sample of the last second"}},
        {"adc_clips", {"ADC clipping", "samples/s", "over the last 10 s"}},
        {"agc", {"AGC", "", "what the LNA's automatic gain is doing"}},
        {"clock", {"Clock", "", "the reference and the CL2 output"}},
        {"adc_rate", {"ADC clock", "Hz", "measured against this computer's clock; 0 in the first minute"}},
        {"datagrams_lost", {"Datagrams lost", "", "between the radio and this program"}},
        {"datagrams_corrupt", {"Datagrams damaged", "", "dropped by the driver's checks"}},
        {"groups_dropped", {"Sample groups missing", "", "replaced by zeros"}}};
    SoapySDR::ArgInfo a;
    a.key = key;
    const auto it = INFO.find(key);
    if (it == INFO.end()) return a;
    a.name = it->second[0];
    a.units = it->second[1];
    a.description = it->second[2];
    a.type = key == "agc" || key == "clock" ? SoapySDR::ArgInfo::STRING
             : *it->second[1] ? SoapySDR::ArgInfo::FLOAT : SoapySDR::ArgInfo::INT;
    return a;
}

std::string HermesLite2::readSensor(const std::string &key) const {
    if (key == "datagrams_lost") return std::to_string(n_lost_.load());
    if (key == "datagrams_corrupt") return std::to_string(n_corrupt_.load());
    if (key == "groups_dropped") return std::to_string(n_groups_.load());
    if (key == "adc_peak") return util::fmt("%.1f", 20 * std::log10(std::max(meter_.recent_peak(), 1u) / 2047.0));
    if (key == "adc_clips") return util::fmt("%.1f", meter_.clip_rate());
    Lock l(ctl_);
    if (key == "temperature") return util::fmt("%.1f", radio_.last_reply().temperature_c);
    if (key == "agc") return agc_.state(util::mono());
    if (key == "clock") return clock_ ? clock_->state() : "input " + clock_in_ + " (as found)";
    if (key == "adc_rate") {
        const TimeFix f = tm_.fix();
        return util::fmt("%.1f", f.rate_measured ? f.adc_hz : 0.0);
    }
    return "";
}

SoapySDR::ArgInfoList HermesLite2::getSettingInfo() const {
    SoapySDR::ArgInfo b;
    b.key = "bits";
    b.name = "Bits";
    b.description = "a sample's bits on the network: fewer take less of it, with more noise";
    b.type = SoapySDR::ArgInfo::INT;
    b.value = "16";
    b.options = {"8", "10", "12", "14", "16"};
    SoapySDR::ArgInfo m;
    m.key = "agc_max";
    m.name = "AGC's highest gain";
    m.units = "dB";
    m.type = SoapySDR::ArgInfo::INT;
    m.value = std::to_string(LNA_MAX);
    m.range = SoapySDR::Range(LNA_MIN, LNA_MAX, 1);
    SoapySDR::ArgInfo o;
    o.key = "ref_out";
    o.name = "CL2 output";
    o.description = "10 MHz for other equipment, or 76.8 MHz for another Hermes-Lite 2's CL1";
    o.type = SoapySDR::ArgInfo::STRING;
    o.value = "off";
    o.options = {"off", "10m", "76.8m"};
    if (!can_wide()) return {b, m, o};
    SoapySDR::ArgInfo w;
    w.key = "wide_bits";
    w.name = "Bits above 768 kHz";
    w.description = "an ADC sample's bits on the network, at the rates above 768 kHz: 12 fill a gigabit link";
    w.type = SoapySDR::ArgInfo::INT;
    w.value = "11";
    w.options = {"8", "10", "11", "12"};
    return {b, m, o, w};
}

void HermesLite2::writeSetting(const std::string &key, const std::string &value) {
    Lock l(ctl_);
    if (key == "bits") {
        const int b = bits_number(value);
        if (b == bits_) return;
        bits_ = b;
        for (size_t c = 0; c < ch_.size(); c++) if (ch_[c].on) release(c);
    } else if (key == "wide_bits") {
        const int b = wide_bits_number(value);
        if (b == wide_bits_) return;
        wide_bits_ = b;
        if (wide_on_ && !radio_lost_) start_radio();
    } else if (key == "agc_max") {
        agc_.set_max(number(value, "agc_max", LNA_MIN, LNA_MAX));
        if (agc_.enabled() && agc_.gain() > agc_.params().max_db) lna(agc_.params().max_db);
    } else if (key == "ref_out") {
        clock_out(value);
    } else {
        SoapySDR::logf(SOAPY_SDR_WARNING, "Hermes-Lite 2: no setting %s", key.c_str());
    }
}

std::string HermesLite2::readSetting(const std::string &key) const {
    Lock l(ctl_);
    if (key == "bits") return std::to_string(bits_);
    if (key == "wide_bits") return std::to_string(wide_bits_);
    if (key == "agc_max") return std::to_string(agc_.params().max_db);
    if (key == "ref_out") return clock_out_;
    return "";
}

SoapySDR::Device *make(const SoapySDR::Kwargs &args) { return new HermesLite2(args); }

struct Register {
    Register() { util::log_sink = to_soapy_log; }
    SoapySDR::Registry reg{DRIVER, &find, &make, SOAPY_SDR_ABI_VERSION};
} registered;

}  // namespace
