// hl2relay: the LNA's automatic gain control.
//
// The radio reports, for every 0.85 ms window, the ADC's peak magnitude and the clipped samples counted. The AGC sets
// the AD9866's LNA (-12..48 dB, 1 dB steps) from them. It runs the ADC the way the HL2 is meant to be run: as hot as it
// safely goes, so that the weak signals on the quiet upper bands sit above the ADC's own noise, with the ADC clipping
// only occasionally (the radio's D5 LED flashing now and then, D4, 75 % of full scale, lit much of the time). Every
// 100 ms block:
//
//   raise     2 s after any change: straight to the gain that brings the loudest blocks (the 99.5th percentile of the
//             block peaks over the last 10 s) to the target (-0.5 dBFS), when they are below the low level (-1.5 dBFS).
//             So the gain follows the band within seconds, down and up.
//             Optionally only just after UTC multiples of `align_s` (e.g. 15: between FT8 slots).
//   budget    up to 2 blocks with clipping in 10 s are tolerated. More than that: -3 dB, at most every 0.5 s, if the
//             band is near full scale (the 90th percentile within 8 dB of the target); with the band well under it the
//             clips are impulses (static crashes), which a lower gain would not stop. A block with 20 % of its windows
//             clipping: -12 dB at once.
//   ceiling   a cut for clipping caps the gain 1 dB under the gain that clipped (or at the gain before a raise that
//             clipped within a minute) for 30 s, doubling up to 2 minutes if it clips again; a quiet spell resets
//             it. It only keeps the gain off signals that are still there: a raise may pass it as far as every block
//             of the last 10 s stays under the target, so a band that has gone quieter gets its gain back at once.
//   pre-empt  the median of the block peaks over 3 s above the high level (-0.3 dBFS): -3 dB.
//
// The history is kept input-referred (peak dBFS less the gain), so it survives gain changes.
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
    // a new status word, and/or a status window closed (window). Wideband datagrams carry no window number: their
    // windows are counted from the ADC tick, since two windows in a row with the same peak and no clipping carry the
    // same word.
    void add(uint32_t stat, bool window = true);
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
    double target_dbfs = -0.5, low_dbfs = -1.5, high_dbfs = -0.3;
    int attack_db = 3, severe_db = 12;
    int clip_budget = 2;                // blocks with clipping tolerated in 10 s
    double attack_hold_s = 0.5, raise_hold_s = 2;
    double ceiling_s = 30, ceiling_max_s = 120;
    double raise_window_s = 10;         // the raise looks at the block peaks over this long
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
    struct H { double t, in_db; bool clip; };
    int change(int ng, double now, const std::string &why);
    AgcParams p_;
    bool on_ = true;
    int gain_;
    std::deque<H> hist_;
    double t_change_ = -1e9, t_attack_ = -1e9, t_increase_ = -1e9, last_clip_ = -1e9;
    int gain_before_increase_ = 0;
    int ceiling_ = 99;
    double ceil_until_ = -1e9, ceil_t_ = 0;
    bool warned_min_ = false;
    std::string reason_ = "start";
    double last_align_ = 0;
};
