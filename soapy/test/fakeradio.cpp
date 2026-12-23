// A Hermes-Lite 2 with the kiwi-offload gateware, for the tests: discovery, commands, the clock chip's registers, the
// watchdog and the receivers' stream, with tones whose phase is exact at every ADC tick.
//
//   fakeradio [--ip A] [--receivers N] [--tx] [--tick T] [--stock] [--slow N] [--tone HZ:AMPLITUDE]...
//                                             (--slow N: its clock runs N times slower)
//   fakeradio --capture FILE SECONDS          the same stream into a file (u16 length, datagram), some of it lost or
//                                             damaged: for comparing decoders
//
// Text commands on UDP port 1999: "drop N", "corrupt N" (the next N datagrams), "badclock", "mute MS", "reboot", "steal MS"
// (running, for someone else), "stats".
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include <arpa/inet.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <map>
#include <random>
#include <string>
#include <vector>

static double mono() {
    timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return double(t.tv_sec) + double(t.tv_nsec) * 1e-9;
}
static int udp(const char *ip, int port) {
    const int fd = socket(AF_INET, SOCK_DGRAM, 0), sz = 8 << 20;
    setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &sz, sizeof sz);
    sockaddr_in a = {};
    a.sin_family = AF_INET;
    a.sin_port = htons(uint16_t(port));
    inet_pton(AF_INET, ip, &a.sin_addr);
    if (bind(fd, (sockaddr *) &a, sizeof a) < 0) { perror("fakeradio: bind"); exit(1); }
    return fd;
}

struct Tone { uint32_t word; double amp; size_t tens; };  // tens: of kHz
struct Ddc {
    bool on = false, marker = false;
    uint32_t nco = 0, cfg = 0;
    int r2 = 1, code = 4, epoch = 0;
    uint64_t release = 0, group = 0;
};
// The wideband mode's blocks. The tones repeat every 7680 ticks (all are whole multiples of 10 kHz), so a few blocks
// made beforehand are all there are: 76.8 MS/s costs next to nothing.
struct WideMode {
    bool on = false;
    int bits = 11, samples = 1024;
    std::vector<std::vector<uint8_t>> block;    // datagrams, but for their numbers and ticks
    uint64_t next = 0;                          // the next block's first tick
    uint32_t seq = 0;
    void make(const std::vector<Tone> &tones, int b) {
        bits = b;
        samples = b == 12 ? 896 : 1024;
        const int words = samples * b / 32;
        size_t n = 1;
        while (n * size_t(samples) % 7680) n++;
        block.assign(n, std::vector<uint8_t>(size_t(36 + 4 * words)));
        double peak = 0;
        for (const Tone &t : tones) peak += t.amp;
        for (size_t k = 0; k < n; k++) {
            std::vector<uint32_t> w(static_cast<size_t>(words));
            for (int i = 0; i < samples; i++) {
                double x = 0;
                for (const Tone &t : tones) x += t.amp * std::cos(2 * M_PI * double((k * size_t(samples) + size_t(i)) * t.tens % 7680) / 7680);
                const long top = 1L << (b - 1), q = std::max(-top, std::min(top - 1, std::lround(x * double(top))));
                for (int j = 0; j < b; j++) if (q >> (b - 1 - j) & 1) w[size_t((i * b + j) / 32)] |= 1u << (31 - (i * b + j) % 32);
            }
            const uint32_t h[9] = {0x31444f4b, 0, uint32_t(24 + 4 * words) << 16, 0x31574c48, uint32_t(peak * 2047), 0,
                                   uint32_t(b) << 16 | 2u << 24, 0, uint32_t(words)};
            std::memcpy(&block[k][0], h, 36);
            std::memcpy(&block[k][36], w.data(), w.size() * 4);
        }
    }
    const std::vector<uint8_t> &datagram() {
        std::vector<uint8_t> &d = block[size_t(next / uint64_t(samples) % block.size())];
        const uint64_t t = next & 0xffffffffffffull;
        std::memcpy(&d[4], &seq, 4);
        std::memcpy(&d[20], &t, 6);
        std::memcpy(&d[28], &seq, 4);
        next += uint64_t(samples);
        seq++;
        return d;
    }
};
static const int BITS[] = {12, 10, 8, 14, 16}, PAIRS[] = {21, 25, 31, 18, 15};

struct Radio {
    int n = 15;
    uint64_t tick0 = 0;
    std::vector<Tone> tones;
    std::vector<Ddc> d;
    std::vector<uint32_t> words;        // waiting to go
    uint32_t seq = 0, index = 0;

    // group g of DDC k
    void data(int k, uint64_t g) {
        const Ddc &x = d[size_t(k)];
        const int b = BITS[x.code], s = PAIRS[x.code];
        double re[31] = {}, im[31] = {};
        const double half = 0.5 * 768e3 / x.r2;
        for (const Tone &t : tones) {
            const uint32_t w = t.word - x.nco;          // (its phase at a tick is w * tick, mod 2^32, exactly)
            if (std::fabs(int32_t(w) / 4294967296.0 * 76.8e6) > half) continue;
            for (int i = 0; i < s; i++) {
                const uint64_t tick = x.release + 100ull * uint64_t(x.r2) * (g * uint64_t(s) + uint64_t(i)) - (975ull * uint64_t(x.r2) + 53);
                const double p = uint32_t(w * uint32_t(tick)) * (2 * M_PI / 4294967296.0);
                re[i] += t.amp * 32768 * std::cos(p);
                im[i] += t.amp * 32768 * std::sin(p);
            }
        }
        double mx = 0;
        for (int i = 0; i < s; i++) mx = std::max(mx, std::max(std::fabs(re[i]), std::fabs(im[i])));
        int e = 0;
        while (e < 16 - b && std::lround(mx / (1 << e)) > (1 << (b - 1)) - 1) e++;
        if (b == 16) {                  // (the quick way: a pair is 32 bits, 8 bits into its word)
            uint32_t w[16] = {uint32_t(k) << 28};
            for (int i = 0; i < s; i++) {
                const uint32_t v = uint32_t(uint16_t(std::lround(im[i]))) << 16 | uint16_t(std::lround(re[i]));
                w[i] |= v >> 8;
                w[i + 1] |= v << 24;
            }
            words.insert(words.end(), w, w + 16);
            return;
        }
        uint8_t bit[512] = {};
        for (int i = 0; i < 4; i++) { bit[i] = (k >> (3 - i)) & 1; bit[4 + i] = (e >> (3 - i)) & 1; }
        int at = 8;
        for (int i = 0; i < s; i++)
            for (double v : {im[i], re[i]}) {
                const long q = std::max(-(1L << (b - 1)), std::min((1L << (b - 1)) - 1, std::lround(v / (1 << e))));
                for (int j = b - 1; j >= 0; j--) bit[at++] = (q >> j) & 1;
            }
        for (int w = 0; w < 16; w++) {
            uint32_t v = 0;
            for (int j = 0; j < 32; j++) v = v << 1 | bit[32 * w + j];
            words.push_back(v);
        }
    }

    // what the receivers have made by `tick`
    void make(uint64_t tick) {
        for (int k = 0; k < n; k++) {
            Ddc &x = d[size_t(k)];
            uint32_t g[16] = {};
            if (x.marker) {
                x.marker = false;
                const uint64_t t = x.release & 0xffffffffffffull;
                g[0] = uint32_t(k) << 28 | 15u << 24 | uint32_t(x.epoch) << 16 | ((x.cfg >> 8) & 0xffff);
                g[1] = (x.cfg & 0xff) << 24 | ((x.cfg >> 24) & 1) << 16 | uint32_t(t >> 32);
                g[2] = uint32_t(t);
                words.insert(words.end(), g, g + 16);
            }
            if (!x.on) continue;
            const uint64_t per = 100ull * uint64_t(x.r2 * PAIRS[x.code]);
            while (x.release + per * (x.group + 1) <= tick) {
                if (x.group && x.group % 128 == 0) {
                    std::memset(g, 0, sizeof g);
                    g[0] = uint32_t(k) << 28 | 14u << 24 | uint32_t(x.epoch) << 16 | uint32_t(x.group & 0xffff);
                    words.insert(words.end(), g, g + 16);
                }
                data(k, x.group++);
            }
        }
    }
    // the next datagram's bytes, from the first groups waiting (a snapshot group from the transmit build among them)
    std::vector<uint8_t> datagram(uint64_t tick) {
        const uint32_t nw = uint32_t(std::min<size_t>(words.size(), 22 * 16));
        const uint32_t w[] = {0x31444f4b, seq, (24 + 4 * nw) << 16, 0x32574f4b, seq,
                              uint32_t((tick & 0xffffffffffffull) >> 16), 700, index, nw};
        std::vector<uint8_t> b(36 + 4 * nw);
        std::memcpy(&b[0], w, 36);
        std::memcpy(&b[36], words.data(), 4 * nw);
        words.erase(words.begin(), words.begin() + nw);
        seq++;
        index += nw;
        return b;
    }
    void command(int addr, uint32_t v, uint64_t tick) {
        if (addr >= 0x20 && addr < 0x20 + n) d[size_t(addr - 0x20)].nco = v;
        const int k = int(v >> 28);
        if (addr == 0x31 && k < n) d[size_t(k)].r2 = int(v & 31);
        if (addr == 0x30 && k < n) {
            Ddc &x = d[size_t(k)];
            x.cfg = v & 0x1ffffff;
            x.on = (v >> 22) & 1;
            x.code = int((v >> 19) & 7);
            x.epoch = (x.epoch + 1) & 0xff;
            x.release = tick + 37 * uint64_t(k + 1);
            x.group = 0;
            x.marker = true;            // (switched off too)
        }
    }
};

int main(int argc, char **argv) {
    std::string ip = "127.0.0.1", capture;
    double cap_s = 0;
    bool tx = false, stock = false;
    Radio r;
    double slow = 1;
    r.tick0 = 5000000;
    auto tone = [&](double hz, double a) { r.tones.push_back({uint32_t(int64_t(std::llround(hz / 76.8e6 * 4294967296.0))), a, size_t(std::llround(hz / 1e4))}); };
    for (int i = 1; i < argc; i++) {
        const std::string a = argv[i];
        if (a == "--ip") ip = argv[++i];
        else if (a == "--receivers") r.n = atoi(argv[++i]);
        else if (a == "--tx") tx = true;
        else if (a == "--stock") stock = true;
        else if (a == "--slow") slow = atof(argv[++i]);
        else if (a == "--tick") r.tick0 = strtoull(argv[++i], nullptr, 0);
        else if (a == "--tone") { char *e; const double hz = strtod(argv[++i], &e); tone(hz, atof(e + 1)); }
        else if (a == "--capture") { capture = argv[++i]; cap_s = atof(argv[++i]); }
        else { fprintf(stderr, "fakeradio: %s?\n", a.c_str()); return 2; }
    }
    if (r.tones.empty()) tone(10.01e6, 0.5);
    r.d.resize(size_t(r.n));
    std::mt19937 rnd(1);

    if (!capture.empty()) {             // every width, several rates; one DDC restarted half way; 1 % lost, 0.3 % damaged
        FILE *f = fopen(capture.c_str(), "wb");
        const uint64_t end = r.tick0 + uint64_t(cap_s * 76.8e6);
        for (int k = 0; k < r.n; k++) {
            r.command(0x20 + k, uint32_t(int64_t(std::llround((9.99e6 + 1e3 * k) / 76.8e6 * 4294967296.0))), r.tick0);
            r.command(0x31, uint32_t(k) << 28 | uint32_t(1 + k % 6), r.tick0);
            r.command(0x30, uint32_t(k) << 28 | 50u * uint32_t(1 + k % 6) | 1u << 22 | uint32_t(k % 5) << 19, r.tick0);
        }
        bool again = false;
        for (uint64_t t = r.tick0; t < end; t += 38400) {
            if (!again && t > r.tick0 + (end - r.tick0) / 2) {
                again = true;
                r.command(0x30, 1u << 28 | 100u | 1u << 22 | 4u << 19, t);
            }
            r.make(t);
            while (!r.words.empty()) {
                std::vector<uint8_t> b = r.datagram(t);
                const unsigned dice = rnd() % 1000;
                if (dice < 10 && r.seq > 40) continue;
                if (dice < 13 && r.seq > 40) b[36 + rnd() % (b.size() - 36)] ^= uint8_t(1 + rnd() % 255);
                const uint16_t n = uint16_t(b.size());
                fwrite(&n, 2, 1, f);
                fwrite(b.data(), 1, b.size(), f);
            }
        }
        fclose(f);
        return 0;
    }

    const int fd = udp(ip.c_str(), 1024), cmd = udp(ip.c_str(), 1025), ctl = udp(ip.c_str(), 1999);
    std::map<int, uint8_t> versa = {{0x10, 0x80}, {0x17, 0x04}, {0x18, 0x40}, {0x21, 0x81}, {0x2d, 0x01}, {0x2e, 0x10}, {0x62, 0x5b}};
    std::map<int, uint32_t> regs;
    bool run = false, dog = false;
    double t_alive = 0, mute = 0, steal = 0, t0 = mono();
    int drop = 0, corrupt = 0, switched = 0;
    WideMode wide;
    uint64_t sent = 0;
    sockaddr_in to = {};
    uint32_t response = 0;
    auto reply = [&](int sock, const sockaddr_in &a) {
        uint8_t b[60] = {0xef, 0xfe, uint8_t(run || mono() < steal ? 3 : 2), 0x00, 0x1c, 0xc0, 0xa2, 0x3f, 0x99, 74, 6};
        b[0x13] = uint8_t(r.n);
        b[0x15] = stock ? 2 : 204;
        b[0x16] = tx ? 3 : 0;
        for (int k = 0; k < 4; k++) b[0x17 + k] = uint8_t(response >> (24 - 8 * k));
        b[0x1c] = 1022 >> 8;            // 31.4 C
        b[0x1d] = 1022 & 0xff;
        sendto(sock, b, sizeof b, 0, (const sockaddr *) &a, sizeof a);
    };
    for (;;) {
        pollfd p[3] = {{fd, POLLIN, 0}, {cmd, POLLIN, 0}, {ctl, POLLIN, 0}};
        poll(p, 3, 1);
        const double now = mono();
        const uint64_t tick = r.tick0 + uint64_t((now - t0) / slow * 76.8e6);
        for (int s = 0; s < 3; s++) {
            uint8_t b[512];
            sockaddr_in a = {};
            for (;;) {
                socklen_t al = sizeof a;
                const ssize_t n = recvfrom(p[s].fd, b, sizeof b - 1, MSG_DONTWAIT, (sockaddr *) &a, &al);
                if (n <= 0) break;
                if (s == 2) {
                    b[n] = 0;
                    char w[16] = "";
                    int v = 0;
                    sscanf((char *) b, "%15s %d", w, &v);
                    const std::string c = w;
                    if (c == "drop") drop = v;
                    if (c == "corrupt") corrupt = v;
                    if (c == "badclock") { versa[0x10] = 0x40; versa[0x13] = 0x03; }    // (CL1 with the crystal's multiplier)
                    if (c == "mute") mute = now + v / 1e3;
                    if (c == "steal") { steal = now + v / 1e3; run = false; }
                    if (c == "reboot") {
                        run = false;
                        for (Ddc &x : r.d) x = Ddc();
                        r.words.clear();
                        r.seq = r.index = 0;
                        r.tick0 = 1000;
                        t0 = now;
                    }
                    int on = 0;
                    for (const Ddc &x : r.d) on += x.on;
                    char o[256];
                    const int m = snprintf(o, sizeof o, "run %d ddcs %d lna %d reg34 %u versa17 %d versa10 %d wide %d switched %d sent %llu", run, on,
                                           int(regs[0x0a] & 0x3f) - 12, regs[0x34], versa[0x17], versa[0x10], wide.on ? wide.bits : 0, switched, (unsigned long long) sent);
                    sendto(ctl, o, size_t(m), 0, (sockaddr *) &a, al);
                    continue;
                }
                if (n < 3 || b[0] != 0xef || b[1] != 0xfe || now < mute) continue;
                // (streaming, it answers on port 1024 only to the program it streams to, as the gateware does)
                if (s == 0 && b[2] == 2 && now >= steal) reply(fd, run ? to : a);
                if (s == 1 && b[2] == 2) reply(cmd, a);
                if (s == 0 && b[2] == 1) t_alive = now;
                if (s == 0 && b[2] == 4) {
                    run = b[3] & 1;
                    dog = !(b[3] & 0x80);
                    if (run) wide.next = tick / uint64_t(wide.samples * int(std::max<size_t>(1, wide.block.size()))) * uint64_t(wide.samples * int(std::max<size_t>(1, wide.block.size())));
                    if (run) wide.seq = 0;
                    if (run) { to = a; t_alive = now; steal = 0; r.words.clear(); r.seq = r.index = 0; }
                }
                if (s == 1 && b[2] == 5) {
                    const int addr = b[4] >> 1;
                    const uint32_t v = uint32_t(b[5]) << 24 | uint32_t(b[6]) << 16 | uint32_t(b[7]) << 8 | b[8];
                    regs[addr] = v;
                    if (addr == 0x32 && !tx) {
                        if (run) switched++;    // (a change of mode while it streams: what the driver must not do)
                        const int b = (v >> 1 & 3) == 0 ? 11 : (v >> 1 & 3) == 1 ? 10 : (v >> 1 & 3) == 2 ? 8 : 12;
                        wide.on = v & 1;
                        if (wide.on && (wide.block.empty() || wide.bits != b)) wide.make(r.tones, b);
                    }
                    r.command(addr, v, tick);
                    response = 0;
                    if (addr == 0x3c && (v >> 16 & 0x7f) == 0x6a) {
                        const int reg = int(v >> 8 & 0xff);
                        if (v >> 24 == 6) versa[reg] = uint8_t(v);
                        else response = versa[reg];
                    }
                    reply(cmd, a);
                }
            }
        }
        if (run && dog && now - t_alive > 4.3) run = false;
        if (!run) continue;
        if (wide.on) {
            while (wide.next + uint64_t(wide.samples) <= tick) {
                const std::vector<uint8_t> &b = wide.datagram();
                if (now < mute) continue;
                if (drop) { drop--; continue; }
                if (corrupt) {
                    corrupt--;
                    std::vector<uint8_t> x = b;
                    x[32] ^= 0x55;
                    sendto(fd, x.data(), x.size(), 0, (sockaddr *) &to, sizeof to);
                    continue;
                }
                sendto(fd, b.data(), b.size(), 0, (sockaddr *) &to, sizeof to);
                sent++;
            }
            continue;
        }
        r.make(tick);
        while (!r.words.empty()) {
            std::vector<uint8_t> b = r.datagram(tick);
            if (now < mute) continue;
            if (drop) { drop--; continue; }
            if (corrupt) { corrupt--; b[b.size() - 30] ^= 0x55; b[36 + 3] ^= 0x0f; }
            sendto(fd, b.data(), b.size(), 0, (sockaddr *) &to, sizeof to);
            sent++;
        }
    }
}
