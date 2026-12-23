// The driver, through SoapySDR, as a program uses it (SOAPY_SDR_PLUGIN_PATH names the folder of the module).
//
//   driver_test fake ADDRESS                     every test, against test/fakeradio --tone 10.01e6:0.5 at ADDRESS
//   driver_test bench ADDRESS RECEIVERS SECONDS [BITS] [RATE] [CF32|CS16]   losses and processor time, on any radio.
//                                                Receives only, and leaves the AGC on
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include <SoapySDR/Device.hpp>
#include <SoapySDR/Formats.hpp>
#include <SoapySDR/Logger.hpp>

#include <arpa/inet.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <unistd.h>

#include <atomic>
#include <chrono>
#include <cmath>
#include <complex>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <thread>
#include <vector>

using cf = std::complex<float>;
using Dev = SoapySDR::Device;
static const int RX = SOAPY_SDR_RX;
static const double TONE = 10.01e6, WIDE_TONE = 19.25e6;
static std::string address;

#define CHECK(x) do { if (!(x)) { printf("FAILED line %d: %s\n", __LINE__, #x); fflush(stdout); _exit(1); } } while (0)
#define NEAR(a, b, e) do { const double a_ = (a), b_ = (b); if (!(std::fabs(a_ - b_) <= (e))) { \
    printf("FAILED line %d: %s = %.9g, not %.9g\n", __LINE__, #a, a_, b_); fflush(stdout); _exit(1); } } while (0)

static double mono() { return std::chrono::duration<double>(std::chrono::steady_clock::now().time_since_epoch()).count(); }
static void nap(double s) { std::this_thread::sleep_for(std::chrono::duration<double>(s)); }

static std::string tell(const std::string &what) {
    const int fd = socket(AF_INET, SOCK_DGRAM, 0);
    timeval tv = {1, 0};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    sockaddr_in a = {};
    a.sin_family = AF_INET;
    a.sin_port = htons(1999);
    inet_pton(AF_INET, address.c_str(), &a.sin_addr);
    sendto(fd, what.data(), what.size(), 0, (sockaddr *) &a, sizeof a);
    char b[256];
    const ssize_t n = recv(fd, b, sizeof b, 0);
    close(fd);
    return n > 0 ? std::string(b, size_t(n)) : "";
}
static int stat(const std::string &key) {
    const std::string s = " " + tell("stats");
    const size_t p = s.find(" " + key + " ");
    CHECK(p != std::string::npos);
    return atoi(s.c_str() + p + key.size() + 2);
}
// another program looking for radios the usual way, on port 1024: true if it had an answer
static bool ask() {
    const int fd = socket(AF_INET, SOCK_DGRAM, 0);
    timeval tv = {0, 100000};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    sockaddr_in a = {};
    a.sin_family = AF_INET;
    a.sin_port = htons(1024);
    inet_pton(AF_INET, address.c_str(), &a.sin_addr);
    const uint8_t q[63] = {0xef, 0xfe, 0x02};
    sendto(fd, q, sizeof q, 0, (sockaddr *) &a, sizeof a);
    char b[256];
    const ssize_t n = recv(fd, b, sizeof b, 0);
    close(fd);
    return n > 0;
}
static Dev *open(const std::string &more = "") {
    return Dev::make("driver=hermeslite2,address=" + address + (more.empty() ? "" : "," + more));
}

struct Got { std::vector<cf> s; std::vector<std::pair<size_t, long long>> t; int overflows = 0, errors = 0; };

// n samples of a one-receiver stream, with the time of each read
static Got read(Dev *d, SoapySDR::Stream *st, size_t n, double limit = 5, size_t chunk = 5000) {
    Got g;
    std::vector<cf> b(chunk);
    const double end = mono() + limit;
    while (g.s.size() < n && mono() < end) {
        void *p[] = {b.data()};
        int flags = 0;
        long long ns = 0;
        const int r = d->readStream(st, p, chunk, flags, ns, 200000);
        if (r == SOAPY_SDR_OVERFLOW) g.overflows++;
        else if (r == SOAPY_SDR_STREAM_ERROR) g.errors++;
        if (r <= 0) continue;
        CHECK(flags & SOAPY_SDR_HAS_TIME);
        g.t.push_back({g.s.size(), ns});
        g.s.insert(g.s.end(), b.begin(), b.begin() + r);
    }
    return g;
}

// the samples are the tone `off` Hz from the centre: its level, and its phase at the times given, all through; zeros
// (samples lost) are counted and passed over. Returns them
static size_t tone_at(int line, const Got &g, double off, double rate, double amp, double tolerance) {
    CHECK(!g.s.empty());
    size_t zeros = 0, k0 = 0;
    while (k0 < g.s.size() && g.s[k0] == cf(0, 0)) k0++;
    CHECK(k0 < g.s.size());
    const double p0 = std::arg(g.s[k0]);
    const long long t0 = g.t[0].second;
    size_t j = 0;
    double worst = 0;
    for (size_t k = 0; k < g.s.size(); k++) {
        if (g.s[k] == cf(0, 0)) { zeros++; continue; }
        while (j + 1 < g.t.size() && g.t[j + 1].first <= k) j++;
        const double t = double(g.t[j].second - t0) * 1e-9 + (double(k - g.t[j].first) - double(k0)) / rate;
        worst = std::max(worst, std::fabs(std::remainder(std::arg(g.s[k]) - p0 - 2 * M_PI * off * t, 2 * M_PI)));
        if (std::fabs(std::abs(g.s[k]) - amp) > tolerance) {
            printf("FAILED line %d: sample %zu of %zu is %.5f, not %.3f\n", line, k, g.s.size(), std::abs(g.s[k]), amp);
            fflush(stdout);
            _exit(1);
        }
    }
    if (worst > 0.02 + 4 * tolerance / amp) { printf("FAILED line %d: phase off by %.3f rad at %.0f\n", line, worst, rate); fflush(stdout); _exit(1); }
    return zeros;
}

#define tone(...) tone_at(__LINE__, __VA_ARGS__)

static void finding() {
    auto f = Dev::enumerate("driver=hermeslite2,address=" + address);
    CHECK(f.size() == 1 && f[0]["serial"] == "00:1c:c0:a2:3f:99" && f[0]["address"] == address);
    CHECK(f[0]["label"].find("15 receivers") != std::string::npos || f[0]["label"].find("10 receivers") != std::string::npos);
    CHECK(Dev::enumerate("driver=hermeslite2,address=" + address + ",serial=00:00:00:00:00:00").empty());
    Dev *d = open();
    CHECK(d->getDriverKey() == "hermeslite2" && d->getNumChannels(RX) >= 10 && d->getNumChannels(SOAPY_SDR_TX) == 0);
    CHECK(stat("run") == 1 && stat("ddcs") == 1);                       // (the pilot)
    f = Dev::enumerate("driver=hermeslite2,address=" + address);
    CHECK(f.size() == 1 && f[0]["label"].find("in use") != std::string::npos);
    bool refused = false;
    try { open("x=1"); } catch (const std::exception &e) { refused = std::string(e.what()).find("in use") != std::string::npos; }
    CHECK(refused);
    CHECK(!ask());                              // (as the gateware does)
    if (d->getNumChannels(RX) == 10) CHECK(stat("reg34") == 0xf00);     // the transmit build: locked out
    Dev::unmake(d);
    CHECK(stat("run") == 0);
    for (const char *bad : {"bits=9", "bits=99", "gain=x", "ref_in=5m"}) {
        refused = false;
        try { open(bad); } catch (const std::exception &) { refused = true; }
        CHECK(refused && stat("run") == 0);
    }
}

static void clean(Dev *d);

// other programs: looking for radios while this one streams, and taking the radio
static void others() {
    Dev *d = open();
    d->setFrequency(RX, 0, TONE - 7.1e3);
    auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    d->activateStream(st);
    read(d, st, 50000);
    std::thread t([] { for (int k = 0; k < 5; k++) CHECK(!ask()); });   // (the answers come among the samples)
    CHECK(tone(read(d, st, 500000), 7.1e3, 768e3, 0.5, 1e-4) == 0);
    t.join();
    clean(d);
    Dev *e = open("takeover=1");
    e->setFrequency(RX, 1, TONE - 9.1e3);
    auto *su = e->setupStream(RX, SOAPY_SDR_CF32, {1});
    e->activateStream(su);
    read(e, su, 1200000);
    d->closeStream(st);
    Dev::unmake(d);                             // the one it was taken from leaves it running
    CHECK(stat("run") == 1);
    CHECK(tone(read(e, su, 300000), 9.1e3, 768e3, 0.5, 1e-4) == 0);
    e->closeStream(su);
    Dev::unmake(e);
    CHECK(stat("run") == 0);
}

// nothing was lost or damaged
static void clean(Dev *d) {
    CHECK(d->readSensor("datagrams_lost") == "0" && d->readSensor("datagrams_corrupt") == "0" && d->readSensor("groups_dropped") == "0");
}

static void rates() {
    Dev *d = open();
    const auto rs = d->listSampleRates(RX, 1);
    CHECK(rs.size() == 12 && rs.front() == 38400 && rs.back() == 768000);
    d->setFrequency(RX, 0, TONE - 12e3);
    NEAR(d->getFrequency(RX, 0), TONE - 12e3, 0.01);
    auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    for (double r : rs) {
        d->setSampleRate(RX, 0, r);
        CHECK(d->getSampleRate(RX, 0) == r);
        CHECK(d->activateStream(st) == 0);
        const double t0 = mono();
        const Got g = read(d, st, size_t(r / 4));
        NEAR(mono() - t0, 0.25, 0.2);
        CHECK(tone(g, 12e3, r, 0.5, 1e-4) == 0 && g.overflows == 0);
        CHECK(d->deactivateStream(st) == 0);
    }
    // while it runs: another rate, another frequency, below the tone too
    d->setSampleRate(RX, 0, 192e3);
    CHECK(d->activateStream(st) == 0);
    read(d, st, 20000);
    d->setSampleRate(RX, 0, 768e3);
    CHECK(tone(read(d, st, 200000), 12e3, 768e3, 0.5, 1e-4) == 0);
    d->setFrequency(RX, 0, TONE + 100e3);
    read(d, st, 100000);
    CHECK(tone(read(d, st, 200000), -100e3, 768e3, 0.5, 1e-4) == 0);
    d->setFrequencyCorrection(RX, 0, 10);                               // the radio's clock is 10 ppm fast
    read(d, st, 100000);
    CHECK(tone(read(d, st, 200000), -100e3 + (TONE + 100e3) * 10e-6, 768e3, 0.5, 1e-4) == 0);
    d->setFrequencyCorrection(RX, 0, 0);
    d->setFrequency(RX, 0, 99e6);
    CHECK(d->getFrequency(RX, 0) == 38.4e6);
    d->setSampleRate(RX, 0, 100e3);                                     // the nearest
    CHECK(d->getSampleRate(RX, 0) == 96e3);
    d->closeStream(st);
    clean(d);
    Dev::unmake(d);
}

static void widths() {
    for (int b : {8, 10, 12, 14, 16}) {
        Dev *d = open("bits=" + std::to_string(b));
        d->setFrequency(RX, 3, TONE - 30e3);
        d->setSampleRate(RX, 3, 768e3);
        auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {3});
        CHECK(d->activateStream(st) == 0);
        CHECK(tone(read(d, st, 150000), 30e3, 768e3, 0.5, 1.5 / (1 << (b - 1))) == 0);
        const int o = b == 16 ? 8 : 16;                                 // and changed while it runs
        d->writeSetting("bits", std::to_string(o));
        read(d, st, 100000);
        CHECK(tone(read(d, st, 100000), 30e3, 768e3, 0.5, 1.5 / (1 << (o - 1))) == 0);
        d->closeStream(st);
        clean(d);
        Dev::unmake(d);
    }
    Dev *d = open();                                                    // CS16
    d->setFrequency(RX, 0, TONE - 30e3);
    auto *st = d->setupStream(RX, SOAPY_SDR_CS16, {0});
    d->activateStream(st);
    std::vector<std::complex<int16_t>> v(4000);
    void *p[] = {v.data()};
    int flags;
    long long ns;
    const int n = d->readStream(st, p, v.size(), flags, ns, 1000000);
    CHECK(n > 0);
    for (int k = 0; k < n; k++) NEAR(std::hypot(v[size_t(k)].real(), v[size_t(k)].imag()), 16384, 1.5);
    d->closeStream(st);
    clean(d);
    Dev::unmake(d);
}

// receivers in one stream give samples of the same moments; two streams go side by side, at rates of their own
static void several() {
    Dev *d = open();
    const std::vector<size_t> ch = {0, 4, 9};
    for (size_t c : ch) { d->setSampleRate(RX, c, 768e3); d->setFrequency(RX, c, TONE - 20e3); }
    d->setSampleRate(RX, 1, 48e3);
    d->setFrequency(RX, 1, TONE - 5e3);
    auto *a = d->setupStream(RX, SOAPY_SDR_CF32, ch);
    auto *b = d->setupStream(RX, SOAPY_SDR_CF32, {1});
    bool refused = false;
    try { d->setupStream(RX, SOAPY_SDR_CF32, {4}); } catch (const std::exception &) { refused = true; }
    CHECK(refused);
    CHECK(d->activateStream(a) == 0 && d->activateStream(b) == 0);
    CHECK(stat("ddcs") == 4);
    std::vector<std::vector<cf>> v(3, std::vector<cf>(3000));
    size_t total = 0;
    long long next = 0;
    const double t0 = mono();
    while (total < 300000) {
        void *p[] = {v[0].data(), v[1].data(), v[2].data()};
        int flags;
        long long ns;
        const int n = d->readStream(a, p, 3000, flags, ns, 1000000);
        if (n <= 0) printf("read: %d after %zu; %s lost, %s damaged; radio: %s\n", n, total, d->readSensor("datagrams_lost").c_str(), d->readSensor("datagrams_corrupt").c_str(), tell("stats").c_str());
        CHECK(n > 0);
        if (next) NEAR(double(ns - next), 0, 2);
        next = ns + llround(n / 768e3 * 1e9);
        total += size_t(n);
        for (int k = 0; k < n; k++)
            for (size_t c = 1; c < 3; c++)          // (their samples are taken within a sample of each other)
                CHECK(std::fabs(std::arg(v[c][size_t(k)] * std::conj(v[0][size_t(k)]))) < 2 * M_PI * 20e3 / 768e3 + 0.01);
    }
    NEAR(mono() - t0, 0.39, 0.2);
    CHECK(tone(read(d, b, 24000), 5e3, 48e3, 0.5, 1e-4) == 0);
    d->deactivateStream(a);
    CHECK(stat("ddcs") == 1);
    CHECK(tone(read(d, b, 24000), 5e3, 48e3, 0.5, 1e-4) == 0);
    d->setSampleRate(RX, 4, 96e3);                                      // unequal rates in one stream
    CHECK(d->activateStream(a) == SOAPY_SDR_NOT_SUPPORTED);
    d->closeStream(a);
    d->closeStream(b);
    CHECK(stat("ddcs") == 1);
    clean(d);
    Dev::unmake(d);
}

static void faults() {
    Dev *d = open();
    d->setFrequency(RX, 0, TONE - 7.1e3);
    auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    d->activateStream(st);
    read(d, st, 50000);
    tell("drop 3");                             // lost: as many zeros, and the time runs on
    size_t z = tone(read(d, st, 300000), 7.1e3, 768e3, 0.5, 1e-4);
    CHECK(z > 0 && z % 15 == 0 && d->readSensor("datagrams_lost") == "3");
    tell("corrupt 2");
    z = tone(read(d, st, 300000), 7.1e3, 768e3, 0.5, 1e-4);
    CHECK(z > 0 && z % 15 == 0 && d->readSensor("datagrams_corrupt") == "2");
    nap(1.6);                                   // the program too slow: told once, then on from now
    Got g = read(d, st, 200000);
    CHECK(g.overflows == 1 && tone(g, 7.1e3, 768e3, 0.5, 1e-4) == 0);
    tell("mute 1500");                          // a break in the network
    read(d, st, 768000 * 2, 2.2);
    CHECK(tone(read(d, st, 200000), 7.1e3, 768e3, 0.5, 1e-4) == 0);
    tell("reboot");                             // the radio starts again, its ticks from 0
    const long long before = d->getHardwareTime();
    g = read(d, st, 1u << 30, 6);
    CHECK(!g.s.empty());
    g = read(d, st, 200000);
    CHECK(tone(g, 7.1e3, 768e3, 0.5, 1e-4) == 0);
    NEAR(double(g.t[0].second - before) * 1e-9, 6, 0.5);
    tell("steal 9000");                         // another program has it: errors, no taking it back; then it's free
    g = read(d, st, 1u << 30, 8.8);
    CHECK(g.errors > 0 && stat("run") == 0);
    g = read(d, st, 200000, 8);
    CHECK(g.s.size() >= 200000 && tone(g, 7.1e3, 768e3, 0.5, 1e-4) == 0);
    d->closeStream(st);
    Dev::unmake(d);
    CHECK(stat("run") == 0);
}

static void gain_time_clock() {
    tell("badclock");                           // settings that make no sense are put right, whoever left them
    CHECK(stat("versa10") == 0x40);
    Dev::unmake(open());
    CHECK(stat("versa10") == 0x80 && stat("versa17") == 0x04);
    Dev *d = open();
    CHECK(d->getGainMode(RX, 0) && d->getGain(RX, 0) == 20);
    d->setGain(RX, 0, 7);                       // (nothing said about the AGC: this gain)
    CHECK(!d->getGainMode(RX, 0) && d->getGain(RX, 2) == 7 && stat("lna") == 7);
    d->setGainMode(RX, 0, true);
    d->setGain(RX, 0, 11);                      // (the AGC asked for: kept for when it is off)
    CHECK(d->getGainMode(RX, 0) && stat("lna") != 11);
    nap(5.5);                                   // the ADC's peaks are at 700 of 2047, -9 dBFS: up it goes
    CHECK(d->getGain(RX, 0) > 14 && stat("lna") == int(d->getGain(RX, 0)));
    d->writeSetting("agc_max", "12");
    CHECK(stat("lna") <= 12);
    d->setGainMode(RX, 0, false);
    CHECK(stat("lna") == 11);
    d->setGain(RX, 0, "LNA", 100);
    CHECK(d->getGain(RX, 0) == 48);
    NEAR(atof(d->readSensor("temperature").c_str()), 31.3, 0.5);
    NEAR(atof(d->readSensor("adc_peak").c_str()), -9.3, 0.1);
    timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    NEAR(double(d->getHardwareTime() - (now.tv_sec * 1000000000ll + now.tv_nsec)) * 1e-9, 0, 0.02);
    d->setHardwareTime(5000000000ll);
    NEAR(double(d->getHardwareTime()) * 1e-9, 5, 0.02);
    // the clock chip: untouched until asked, put back at the end
    CHECK(stat("versa17") == 4 && d->getClockSource() == "crystal");
    d->setClockSource("10m");
    CHECK(stat("versa17") == 0x12 && stat("versa10") == 0x40 && d->getClockSource() == "10m");
    nap(10);
    CHECK(d->readSensor("clock").find("locked") != std::string::npos);
    Dev::unmake(d);
    CHECK(stat("versa17") == 4 && stat("versa10") == 0x80);
}

// above 768 kS/s: from the ADC's own samples
static void wide() {
    Dev *d = open();
    const auto rs = d->listSampleRates(RX, 0);
    CHECK(rs.size() == 18 && rs[12] == 1.2e6 && rs.back() == 38.4e6);
    auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    const auto got = [&](double secs, double off, double level = 2e-3) {        // the tone, exact all through
        const double r = d->getSampleRate(RX, 0), t0 = mono();
        const Got g = read(d, st, size_t(r * secs), 5, 65536);
        NEAR(mono() - t0, secs, 0.2);
        CHECK(double(g.s.size()) >= r * secs && g.overflows == 0 && g.errors == 0);
        CHECK(tone(g, off, r, 0.5, level) == 0);
        return g;
    };
    for (size_t k = 12; k < rs.size(); k++) {
        const double r = rs[k], off = r > 38e6 ? 50e3 : std::min(300e3, 0.35 * r);
        d->setSampleRate(RX, 0, r);
        d->setFrequency(RX, 0, WIDE_TONE - off);
        CHECK(d->getSampleRate(RX, 0) == r);
        NEAR(d->getFrequency(RX, 0), WIDE_TONE - off, 0.01);
        CHECK(d->activateStream(st) == 0 && stat("wide") == 11);
        got(0.2, off);
        CHECK(d->deactivateStream(st) == 0 && stat("wide") == 0 && stat("ddcs") == 1);
    }
    // while it runs: other frequencies and rates, in the wideband mode and out of it
    d->setSampleRate(RX, 0, 4.8e6);
    CHECK(d->activateStream(st) == 0);
    d->setFrequency(RX, 0, WIDE_TONE + 200e3);
    read(d, st, 200000);
    got(0.1, -200e3);
    d->setSampleRate(RX, 0, 19.2e6);
    read(d, st, 400000);
    got(0.1, -200e3);
    d->setSampleRate(RX, 0, 768e3);
    CHECK(stat("wide") == 0);
    read(d, st, 5000);
    CHECK(tone(read(d, st, 100000), -200e3, 768e3, 0.5, 1e-4) == 0);
    d->setSampleRate(RX, 0, 2.4e6);
    got(0.2, -200e3);
    // one receiver only, both ways round
    auto *two = d->setupStream(RX, SOAPY_SDR_CF32, {1});
    CHECK(d->activateStream(two) == SOAPY_SDR_NOT_SUPPORTED);
    got(0.1, -200e3);
    d->deactivateStream(st);
    CHECK(d->activateStream(two) == 0 && d->activateStream(st) == SOAPY_SDR_NOT_SUPPORTED);
    d->closeStream(two);
    CHECK(d->activateStream(st) == 0);
    // the samples' bits; CS16
    for (int b : {8, 10, 12, 11}) {
        d->writeSetting("wide_bits", std::to_string(b));
        CHECK(stat("wide") == b);
        read(d, st, 200000);
        got(0.1, -200e3, 4.0 / (1 << b));
    }
    clean(d);
    auto *cs = (d->closeStream(st), d->setupStream(RX, SOAPY_SDR_CS16, {0}));
    d->activateStream(cs);
    std::vector<std::complex<int16_t>> v(50000);
    void *p[] = {v.data()};
    int flags;
    long long ns;
    const int n = d->readStream(cs, p, v.size(), flags, ns, 1000000);
    CHECK(n >= 4000);
    for (int k = 0; k < n; k++) NEAR(std::hypot(v[size_t(k)].real(), v[size_t(k)].imag()), 16384, 64);
    d->closeStream(cs);
    // faults
    st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    d->activateStream(st);
    got(0.1, -200e3);
    for (const char *f : {"drop 3", "corrupt 3"}) {                     // zeros in their place, the filters over their edges
        tell(f);
        Got g = read(d, st, 1000000, 5, 65536);
        size_t bad = 0;
        for (cf &s : g.s) if (std::fabs(std::abs(s) - 0.5f) > 2e-3f) { bad++; s = 0; }
        NEAR(double(bad), 3 * 1024 / 32.0, 60);
        CHECK(tone(g, -200e3, 2.4e6, 0.5, 2e-3) == bad);
    }
    CHECK(d->readSensor("datagrams_lost") == "3" && d->readSensor("datagrams_corrupt") == "3");
    tell("mute 700");                                                   // a longer break: afresh, at the right time
    Got g = read(d, st, 4000000, 5, 65536);
    CHECK(tone(g, -200e3, 2.4e6, 0.5, 2e-3) == 0 && g.t.back().second - g.t[0].second > (long long) 2.2e9);
    nap(1.0);                                                           // the program too slow: told once
    g = read(d, st, 2000000, 5, 65536);
    CHECK(g.overflows == 1 && tone(g, -200e3, 2.4e6, 0.5, 2e-3) == 0);
    tell("reboot");
    g = read(d, st, 1u << 30, 4.5, 65536);
    got(0.2, -200e3);
    CHECK(stat("wide") == 11 && stat("switched") == 0);                 // (the mode is only changed with the stream stopped)
    d->closeStream(st);
    Dev::unmake(d);
    CHECK(stat("run") == 0);
}

// one thread reads while another changes everything (a slowed radio, so that it is the same under the checkers)
static void busy() {
    Dev *d = open();
    auto *st = d->setupStream(RX, SOAPY_SDR_CF32, {0});
    d->setSampleRate(RX, 0, 2.4e6);
    d->activateStream(st);
    std::atomic<bool> stop{false};
    std::atomic<uint64_t> total{0};
    std::thread reader([&] {
        std::vector<cf> v(20000);
        void *p[] = {v.data()};
        int flags;
        long long ns;
        while (!stop) {
            const int r = d->readStream(st, p, v.size(), flags, ns, 20000);
            if (r > 0) total += uint64_t(r);
        }
    });
    const auto rs = d->listSampleRates(RX, 0);
    uint64_t before = 0;
    int quiet = 0;
    for (int k = 0; k < 40; k++) {
        // (from 384 kS/s up: slowed, the lower ones have nothing to give for seconds)
        d->setSampleRate(RX, 0, rs[10 + size_t(k * 5) % 8]);
        for (int j = 0; j < 5; j++) { d->setFrequency(RX, 0, 5e6 + 1e6 * j); nap(0.02); }
        if (k % 5 == 4) { d->deactivateStream(st); d->activateStream(st); }
        if (k % 9 == 8) d->writeSetting("wide_bits", k % 2 ? "8" : "11");
        d->readSensor("adc_peak");
        d->getHardwareTime();
        nap(0.1);
        if (total == before) quiet++;
        before = total;
    }
    CHECK(quiet < 5 && stat("switched") == 0);
    stop = true;
    reader.join();
    d->closeStream(st);
    Dev::unmake(d);
}

static void bench(size_t n, double secs, const std::string &bits, double rate, const std::string &format) {
    Dev *d = open((rate > 768e3 ? "wide_bits=" : "bits=") + bits);
    std::vector<size_t> ch;
    for (size_t c = 0; c < n; c++) {
        ch.push_back(c);
        d->setSampleRate(RX, c, rate);
        d->setFrequency(RX, c, TONE - 30e3 + 1e6 * double(c % 2));
    }
    auto *st = d->setupStream(RX, format, ch);
    const size_t mtu = d->getStreamMTU(st);
    std::vector<std::vector<cf>> v(n, std::vector<cf>(mtu));
    std::vector<void *> p;
    for (auto &x : v) p.push_back(x.data());
    d->activateStream(st);
    uint64_t total = 0, calls = 0;
    int over = 0, bad = 0;
    auto cpu = [] { rusage u; getrusage(RUSAGE_SELF, &u); return std::make_pair(double(u.ru_utime.tv_sec) + double(u.ru_utime.tv_usec) * 1e-6,
                                                                               double(u.ru_stime.tv_sec) + double(u.ru_stime.tv_usec) * 1e-6); };
    auto spin = [&](double s) {
        for (const double end = mono() + s; mono() < end;) {
            int flags;
            long long ns;
            const int r = d->readStream(st, p.data(), mtu, flags, ns, 100000);
            calls++;
            if (r > 0) total += uint64_t(r);
            else if (r == SOAPY_SDR_OVERFLOW) over++;
            else bad++;
        }
    };
    spin(1);
    total = calls = 0;
    over = bad = 0;
    const int lost0 = atoi(d->readSensor("datagrams_lost").c_str());
    const auto own = [] { timespec t; clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t); return double(t.tv_sec) + double(t.tv_nsec) * 1e-9; };
    const double o0 = own();
    const auto c0 = cpu();
    const double t0 = mono();
    spin(secs);
    const double t = mono() - t0;
    const auto c1 = cpu();
    const double o1 = own();
    printf("%zu receivers at %.0f, %s bits, %s: %.1f kS/s each, %d datagrams lost, %s damaged, %d overflows, %d other; processor %.1f %% of a core "
           "(%.1f program, %.1f system; %.1f in the reading thread); %.0f reads/s; LNA %.0f dB, ADC peak %s dBFS, %s C\n",
           n, rate, bits.c_str(), format.c_str(), double(total) / t / 1e3, atoi(d->readSensor("datagrams_lost").c_str()) - lost0,
           d->readSensor("datagrams_corrupt").c_str(), over, bad,
           (c1.first - c0.first + c1.second - c0.second) / t * 100, (c1.first - c0.first) / t * 100, (c1.second - c0.second) / t * 100, (o1 - o0) / t * 100,
           double(calls) / t, d->getGain(RX, 0), d->readSensor("adc_peak").c_str(), d->readSensor("temperature").c_str());
    d->closeStream(st);
    Dev::unmake(d);
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    address = argv[2];
    if (std::string(argv[1]) == "bench") {
        SoapySDR::setLogLevel(SOAPY_SDR_WARNING);
        bench(size_t(atoi(argv[3])), atof(argv[4]), argc > 5 ? argv[5] : "16", argc > 6 ? atof(argv[6]) : 768e3, argc > 7 ? argv[7] : "CF32");
        return 0;
    }
    SoapySDR::setLogLevel(SOAPY_SDR_ERROR);
    const struct { const char *name; void (*f)(); } T[] = {{"finding", finding}, {"others", others}, {"rates", rates}, {"widths", widths}, {"several", several},
                                                          {"faults", faults}, {"gain, time, clock", gain_time_clock}, {"wide", wide}, {"busy", busy}};
    for (auto &t : T) {
        if (argc > 3 && std::string(t.name).find(argv[3]) == std::string::npos) continue;
        const double t0 = mono();
        t.f();
        printf("ok  %s (%.1f s)\n", t.name, mono() - t0);
        fflush(stdout);
    }
}
