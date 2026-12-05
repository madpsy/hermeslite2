// hl2relay: the LNA's automatic gain control.
//
// The radio reports, for every 0.85 ms window, the ADC's peak magnitude and the clipped samples counted. The AGC sets
// the AD9866's LNA (-12..48 dB, 1 dB steps) from them, as a front-end protection loop rather than a level follower:
//
//   attack    clipping that is sustained (2+ clipped windows in a 100 ms block), severe (20 % of the windows) or
//             repeated (3 blocks with clipping within 10 s) cuts the gain at once: 6 dB, 12 dB if severe; then 0.3 s
//             for the measurement to settle before the next cut. A single lightning crash or static pulse (one clipped
//             window, however many samples) does not.
//   ceiling   the gain that clipped, less the release step (or the gain before a release that clipped within a
//             minute), becomes a ceiling for 5 minutes: releases stop under it. Clipping again while the ceiling holds,
//             or soon after it lapsed, doubles its time (up to an hour); a quiet spell resets it.
//   pre-empt  no clipping, but the 90th percentile of the 100 ms peaks over 3 s above -2 dBFS: -3 dB.
//   release   only after 30 s without clipping and 10 s after any change; only when the 99th percentile of the 100 ms
//             peaks over the last 30 s is below -15 dBFS; by at most 3 dB, to bring it no higher than -6 dBFS and the
//             loudest peak of those 30 s no closer than 1 dB to full scale. Optionally only just after UTC multiples of
//             `align_s` (e.g. 15: between FT8 slots).
//
// The dead band between -15 and -2 dBFS is the hysteresis: a gain change never lands the level where it would trigger
// the opposite change. The history is kept input-referred (peak dBFS less the gain), so it survives gain changes.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <cstdint>
#include <deque>
#include <mutex>
#include <string>

// receive thread -> control thread: the ADC status, summed per block
struct AdcBlock {
    int windows = 0;            // status windows seen
    unsigned peak = 0;          // the largest window peak (2047: full scale)
    unsigned clip_samples = 0;
    int clip_windows = 0;
};

class AdcMeter {
  public:
    void add(uint32_t stat);    // one new status window
    AdcBlock take();            // the block since the last take
    uint64_t clip_total() const;
    double last_clip_utc() const;
    double clip_rate() const;   // clipped samples per second, over about 10 s
    unsigned recent_peak() const;   // the largest window peak over about 1 s
    void tick(double now);      // (control thread, every block: keeps the rate and the recent peak)
  private:
    mutable std::mutex mu_;
    AdcBlock cur_;
    bool have_ = false;
    unsigned last_tot_ = 0;
    uint64_t total_ = 0;
    double last_clip_ = 0;
    std::deque<std::pair<double, uint64_t>> hist_;
    std::deque<std::pair<double, unsigned>> peaks_;
    unsigned peak1s_ = 0, blk_peak_ = 0;
};

struct AgcParams {
    int min_db = -12, max_db = 48;
    double target_dbfs = -6, low_dbfs = -15, high_dbfs = -2;
    int attack_db = 6, severe_db = 12, release_db = 3;
    double attack_hold_s = 0.3, release_interval_s = 10, quiet_s = 30;
    double ceiling_s = 300, ceiling_max_s = 3600;
    double align_s = 0;
};

class Agc {
  public:
    Agc(const AgcParams &p, int gain_db) : p_(p), gain_(gain_db) {}
    // every block: the gain to use from now on (the caller sets the LNA when it changes, then calls applied())
    int step(const AdcBlock &b, double now, double utc);
    void applied(int db, double now);
    void manual(int db, double now);    // AGC off, fixed gain
    void enable(bool on, double now);
    void set_max(int db) { p_.max_db = db < p_.min_db ? p_.min_db : db > 48 ? 48 : db; }
    bool enabled() const { return on_; }
    int gain() const { return gain_; }
    const AgcParams &params() const { return p_; }
    std::string state(double now) const;
    const std::string &last_reason() const { return reason_; }
    int ceiling(double now) const { return now < ceil_until_ ? ceiling_ : 99; }

  private:
    struct H { double t, in_db; };
    int change(int ng, double now, const std::string &why);
    AgcParams p_;
    bool on_ = true;
    int gain_;
    std::deque<H> hist_;
    std::deque<double> clip_events_;
    double t_change_ = -1e9, t_attack_ = -1e9, t_increase_ = -1e9, last_clip_ = -1e9;
    int gain_before_increase_ = 0;
    int ceiling_ = 99;
    double ceil_until_ = -1e9, ceil_t_ = 0;
    bool warned_min_ = false;
    std::string reason_ = "start";
    double last_align_ = 0;
};
