// hl2relay: makes an HL2 running the kiwi-offload gateware look like a KiwiSDR's kbridge to kiwi-offload hosts
// (krec, the HPSDR bridge, anything built on ko-proto): their TCP control connection and UDP data on port 9073.
//
//   host -> relay   TCP "KIWI-OFFLOAD-WBU\n" (or "-INF\n": the info line), then 'KOQ1' requests / 'KOL1' labels
//   relay -> host   'KOC2' preamble; UDP: 'KOD1' datagrams carrying the radio's 'KOW2' frames (as they come, the
//                   datagram numbers renumbered) and the relay's own 'KOS1' / 'KOT1' frames
//   relay -> radio  port-1025 commands; the stream comes back to the relay's data socket
//
// The radio's frames pass through unchanged except their KOD1 sequence number and the eight bytes where the gateware
// puts its ADC status (kiwi-offload's nch/decim/flags/out_gain: rewritten to 15, 0, 0, 0). See relay.cpp for slices,
// epochs, the pilot DDC and the extensions (LNA, AGC, wideband).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include "agc.h"
#include "radio.h"
#include "refclock.h"
#include "stdout.h"
#include "timemap.h"
#include "wire.h"

#include <netinet/in.h>
#include <array>
#include <atomic>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

struct RelayConfig {
    std::string radio;                  // address (empty: discover)
    std::string bind = "0.0.0.0";
    int port = 9073;
    int lna_db = 20;                    // the starting gain (AGC) or the fixed one
    bool agc = true;
    AgcParams agc_params;
    bool pilot = true;                  // a slow DDC while the host has none: the AGC and the time map keep running
    double latency_us = 25;             // subtracted from the time map (the network's fixed delay)
    double ppm = 0;                     // the ADC clock's error, for tuning
    RefIn ref_in = RefIn::Crystal;
    RefOut ref_out = RefOut::Off;
    bool ref_restore = true;            // back to the crystal at exit
    std::string state_dir;
    bool to_stdout = false;             // --stdout: the wideband stream as 16-bit samples on fd 1, no hosts served
    int wb_bits = 12;                   // its bits on the wire (8, 10, 11, 12) and digital gain (0..7: x2^g)
    int wb_gain = 0;
};

// the receive thread's link to the host: renumbers and sends; the control thread's frames go in the same sequence
class Downlink {
  public:
    void open(int fd) { fd_ = fd; }
    void attach(const sockaddr_in &dst);
    void detach();
    void retarget(const sockaddr_in &dst);
    void forward(uint8_t *p, size_t n);                 // a radio datagram (its seq rewritten)
    void inject(const void *frame, size_t n);           // a frame of the relay's, in a datagram of its own
    void skip();                                        // a datagram number left out: the host sees a loss
    bool attached() const { return active_; }
    sockaddr_in dst() const;
    uint64_t datagrams() const { return sent_; }
    uint64_t send_errors() const { return errs_; }

  private:
    mutable std::mutex mu_;
    int fd_ = -1;
    sockaddr_in dst_ = {};
    std::atomic<bool> active_{false};
    uint32_t seq_ = 0;
    std::atomic<uint64_t> sent_{0}, errs_{0};
};

class Relay {
  public:
    explicit Relay(const RelayConfig &c);
    ~Relay();
    bool start(std::string &err);       // the radio, the clock, the sockets, the receive thread
    void run(const std::atomic<bool> &stop);    // the control loop, until stop
    void shutdown();                    // the radio stopped, the clock restored

  private:
    struct Ddc {
        bool active = false, pilot = false;
        uint32_t slice = 0;
        int r2 = 1, bits = 12, gain = 4;
        double hz = 0;
    };
    // receive thread
    void rx_loop();
    bool rx_datagram(uint8_t *p, size_t n, double t_utc);    // false: not one of the radio's
    const char *kow2_check(const uint8_t *p, size_t n, bool consecutive) const;
    // radio
    bool radio_setup();
    bool write_ddc(int d);              // programs DDC d from ddc_[d] (one release: epoch + 1)
    void census();
    void pilot_update();
    void recover();
    // host
    void accept_conn();
    void pending_io(size_t i, double now);
    void udp_hello();
    void host_io();
    void request(const wire::Request &q);
    void set_slice(const wire::Request &q);
    void slice_msg(int d, uint32_t slice, uint32_t status, const std::string &msg);
    void ext_msg(uint32_t slice, uint32_t status, const std::string &msg);
    void time_msg();
    void attach(const sockaddr_in &udp);
    void detach(const char *why);
    std::string info_json();
    void check_epochs();
    int host_slices() const;
    void apply_gain(int db);
    bool hlw1_ok(const uint8_t *p, size_t n) const;

    RelayConfig cfg_;
    Radio radio_;
    TimeMap tm_;
    AdcMeter meter_;
    Agc agc_;
    RefClock clock_;
    Downlink down_;
    Reply disc_;
    std::unique_ptr<StdoutSink> sink_;  // --stdout (made before the receive thread starts)

    int listen_fd_ = -1, udp_fd_ = -1;
    std::thread rx_;
    std::atomic<bool> rx_stop_{false};

    // radio state (control thread)
    std::array<Ddc, NDDC> ddc_;
    bool wb_ = false;
    int wb_bits = 11, wb_gain = 0;
    bool running_ = false;
    std::array<int, NDDC> epoch_ = {};          // the epoch each DDC's latest change gets (-1: unknown)
    std::array<double, NDDC> epoch_t_ = {};     // when it changed (the marker comes after)
    std::array<bool, NDDC> epoch_check_ = {};
    std::array<uint32_t, NDDC> marker_cnt_ = {};   // markers seen when it changed
    double t_recover_ = 0;

    // receive thread -> control thread
    std::atomic<bool> fwd_ddc_{false}, fwd_wb_{false};
    std::atomic<int64_t> last_rx_ns_{0};
    std::atomic<int64_t> rx_switch_ns_{0};         // when the control thread last switched wideband on or off
    std::atomic<uint64_t> rx_dg_{0}, rx_lost_{0}, rx_wb_drops_{0}, rx_status_{0};
    std::array<std::atomic<uint32_t>, NDDC> marker_{};     // per DDC: markers seen << 8 | the last one's epoch
    uint32_t rx_seq_ = 0;
    bool rx_have_seq_ = false;
    uint32_t rx_last_win_ = 0, rx_last_wbst_ = 0;
    std::array<uint32_t, NDDC> rx_gk_ = {};         // data groups counted since each DDC's marker / SYNC
    std::array<bool, NDDC> rx_gknown_ = {};
    std::atomic<uint64_t> rx_sync_err_{0}, rx_groups_missing_{0}, rx_corrupt_{0};
    std::array<int8_t, NDDC> rx_mc_;                // each DDC's mantissa code from its marker (-1: none yet)
    std::array<int16_t, NDDC> rx_ep_;               // and epoch
    double rx_corrupt_logged_ = -1e9;
    uint32_t rx_next_idx_ = 0;
    bool rx_have_idx_ = false;
    bool rx_have_win_ = false;
    bool rx_tm_have_ = false;                       // the batch's least-delayed wideband block, for the time map
    uint64_t rx_tm_tick_ = 0;
    double rx_tm_t_ = 0, rx_tm_key_ = 0;

    // the host
    struct Pending { int fd; std::string buf; double t0; };
    std::vector<Pending> pending_;
    enum { NONE, WAIT_UDP, ATTACHED } host_ = NONE;
    int ctl_fd_ = -1;
    double t_host_ = 0;
    std::string host_addr_, host_label_;
    std::vector<uint8_t> ctl_in_;
    bool time_on_ = false;
    double t_time_ = 0;
};
