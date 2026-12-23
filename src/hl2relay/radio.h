// hl2relay: the HL2's control path (gateware/README.md "Control"): discovery, port-1025 commands and their replies,
// start/stop, the DDCs, the LNA, wideband mode and the Versa 5P49V5923 clock chip over the I2C pass-through.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <netinet/in.h>
#include <cstdint>
#include <string>

constexpr double ADC_HZ = 76.8e6;           // the nominal ADC clock
constexpr int NDDC = 15;                    // DDCs 0..14
constexpr int R1 = 50;                      // the first CIC stage's decimation: R = 50 R2
constexpr int R2_MAX = 20;

struct Reply {                              // a discovery or command reply (60 bytes, big-endian fields)
    uint8_t type = 0;                       // 2 idle, 3 running
    uint8_t mac[6] = {};
    int gw_major = 0, gw_minor = 0, board = 0, receivers = 0;
    uint8_t caps = 0;                       // kiwi-offload gateware: bit 0 = it can transmit
    uint32_t response = 0;                  // the command's result (an I2C read's byte in bits 7:0)
    uint8_t resp_control = 0;
    double temperature_c = 0;
};

class Radio {
  public:
    ~Radio();
    // resolves `host` (an address, or empty: broadcast discovery picks the first HL2 that answers)
    bool open(const std::string &host, std::string &err);
    // While the radio streams, its answers from port 1024 go to the program that has the stream; those from 1025 always
    // come to whoever asked.
    bool discover(Reply &r, int timeout_ms = 400, int port = 1024);
    // a port-1025 command: {EF FE 05 7F addr<<1 d3 d2 d1 d0}; waits for the radio's reply (retries twice)
    bool cmd(uint8_t addr, uint32_t data, Reply *r = nullptr);
    // EF FE 04 81 / 00 from the data socket: the stream comes back to it. With `watchdog` (04 01) the radio stops by
    // itself about 4 s after the last keepalive().
    bool run(bool on, bool watchdog = false);
    void keepalive();
    bool lna(int db);                       // -12..48 dB
    bool ddc(int n, double hz, int r2, int bits, bool enable);
    bool tune(int n, double hz);            // only its frequency: its samples go on
    bool wideband(bool on, int bits, int gain);
    bool versa_write(uint8_t reg, uint8_t v);
    bool versa_read(uint8_t reg, uint8_t &v);
    void set_ppm(double ppm) { ppm_ = ppm; }
    double ppm() const { return ppm_; }

    int data_fd() const { return data_fd_; }
    const sockaddr_in &addr() const { return addr_; }
    std::string ip() const;
    const Reply &last_reply() const { return last_; }

  private:
    bool exchange(const uint8_t *pkt, size_t n, int port, Reply *r, int timeout_ms);
    int ctl_fd_ = -1, data_fd_ = -1;
    sockaddr_in addr_ = {};
    double ppm_ = 0;                        // the ADC clock's error: NCO words use 76.8 MHz * (1 + ppm 1e-6)
    Reply last_;
};

bool parse_reply(const uint8_t *d, size_t n, Reply &r);
std::string mac_str(const uint8_t mac[6]);
