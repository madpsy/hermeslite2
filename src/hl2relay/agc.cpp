// hl2relay: the LNA's automatic gain control (see agc.h).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "agc.h"
#include "util.h"

#include <algorithm>
#include <cmath>
#include <vector>

static constexpr unsigned FULL = 2047;

static double dbfs(unsigned peak) { return 20 * std::log10(std::max(peak, 1u) / double(FULL)); }

// ---------------------------------------------------------------------------------------------------- the meter
void AdcMeter::add(uint32_t stat, bool window) {
    std::lock_guard<std::mutex> l(mu_);
    const unsigned tot = stat >> 16, pk = stat & 0x7ff;
    const unsigned d = have_ ? (tot - last_tot_) & 0xffff : 0;
    have_ = true;
    last_tot_ = tot;
    if (window) cur_.windows++;
    cur_.peak = std::max(cur_.peak, pk);
    cur_.clip_samples += d;
    if (d) { cur_.clip_windows++; total_ += d; last_clip_ = util::utc(); }
    blk_peak_ = std::max(blk_peak_, pk);
}

AdcBlock AdcMeter::take() {
    std::lock_guard<std::mutex> l(mu_);
    AdcBlock b = cur_;
    cur_ = AdcBlock();
    return b;
}

void AdcMeter::tick(double now) {
    std::lock_guard<std::mutex> l(mu_);
    hist_.emplace_back(now, total_);
    while (hist_.size() > 2 && now - hist_.front().first > 10) hist_.pop_front();
    peaks_.emplace_back(now, blk_peak_);
    blk_peak_ = 0;
    while (peaks_.size() > 1 && now - peaks_.front().first > 1) peaks_.pop_front();
    peak1s_ = 0;
    for (auto &p : peaks_) peak1s_ = std::max(peak1s_, p.second);
}

uint64_t AdcMeter::clip_total() const { std::lock_guard<std::mutex> l(mu_); return total_; }
double AdcMeter::last_clip_utc() const { std::lock_guard<std::mutex> l(mu_); return last_clip_; }
unsigned AdcMeter::recent_peak() const { std::lock_guard<std::mutex> l(mu_); return peak1s_; }
double AdcMeter::clip_rate() const {
    std::lock_guard<std::mutex> l(mu_);
    if (hist_.size() < 2) return 0;
    const double dt = hist_.back().first - hist_.front().first;
    return dt > 0 ? double(hist_.back().second - hist_.front().second) / dt : 0;
}

// ---------------------------------------------------------------------------------------------------- the AGC
static double pct(std::vector<double> v, double q) {
    if (v.empty()) return -200;
    size_t k = size_t(std::floor(q * double(v.size() - 1) + 0.5));
    std::nth_element(v.begin(), v.begin() + long(k), v.end());
    return v[k];
}

int Agc::change(int ng, double, const std::string &why) {
    ng = std::max(p_.min_db, std::min(p_.max_db, ng));
    if (ng == gain_) return gain_;
    reason_ = util::fmt("%d -> %d dB: %s", gain_, ng, why.c_str());
    util::log("AGC: LNA %s", reason_.c_str());
    return ng;
}

void Agc::applied(int db, double now) {
    if (db != gain_) t_change_ = now;
    gain_ = db;
}

void Agc::manual(int db, double now) {
    on_ = false;
    applied(db, now);
    reason_ = util::fmt("manual %d dB", db);
}

void Agc::enable(bool on, double now) {
    if (on && !on_) { hist_.clear(); t_change_ = now; reason_ = "enabled"; }
    on_ = on;
}

int Agc::step(const AdcBlock &b, double now, double utc) {
    if (now >= ceil_until_ && ceiling_ != 99) {
        util::log("AGC: ceiling %d dB lapsed", ceiling_);
        ceiling_ = 99;
    }
    if (now - ceil_until_ > 2 * ceil_t_) ceil_t_ = 0;      // a quiet spell: the next ceiling starts short again
    if (!on_ || b.windows == 0) return gain_;
    if (now - t_change_ < 0.15) return gain_;               // (the block that straddles a change mixes two gains)

    hist_.push_back({now, dbfs(b.peak) - gain_, b.clip_windows > 0});
    while (!hist_.empty() && now - hist_.front().t > 60) hist_.pop_front();
    if (b.clip_windows) last_clip_ = now;

    // clipped blocks over the last 10 s at this gain and over the raise's window; the band's level over 30 s, and
    // the block peaks over the raise's window
    int clip10 = 0, clipr = 0;
    std::vector<double> v30, vr;
    for (const H &h : hist_) {
        const double age = now - h.t;
        if (age > 30) continue;
        v30.push_back(h.in_db);
        if (age <= p_.raise_window_s) vr.push_back(h.in_db);
        if (!h.clip) continue;
        if (age <= p_.raise_window_s) clipr++;
        if (age <= 10 && h.t > t_change_) clip10++;
    }
    const double lvl90 = v30.size() >= 30 ? pct(v30, 0.9) + gain_ : 0;

    // too much clipping. It counts against the budget only when the band itself is near full scale: with the band well
    // under it, the clips are impulses (static crashes), which a lower gain would not stop.
    const bool severe = b.clip_windows >= std::max(2, b.windows / 5);
    const bool over = clip10 > p_.clip_budget && lvl90 >= p_.target_dbfs - 8;
    if ((severe || over) && now - t_attack_ >= p_.attack_hold_s) {
        if (gain_ <= p_.min_db) {
            if (!warned_min_) util::log("AGC: clipping at the lowest gain allowed (%d dB)", p_.min_db);
            warned_min_ = true;
            return gain_;
        }
        warned_min_ = false;
        int ceil = gain_ - 1;
        if (now - t_increase_ < 60) ceil = std::min(ceil, gain_before_increase_);   // that raise was a mistake
        const bool again = now < ceil_until_ + ceil_t_;     // clipping while (or soon after) a ceiling held
        ceil_t_ = again && ceil_t_ > 0 ? std::min(2 * ceil_t_, p_.ceiling_max_s) : p_.ceiling_s;
        ceiling_ = now < ceil_until_ ? std::min(ceiling_, ceil) : ceil;
        ceil_until_ = now + ceil_t_;
        t_attack_ = now;
        std::string why = severe
            ? util::fmt("heavy clipping (%d of %d windows, %u samples); ceiling %d dB for %.0f s", b.clip_windows,
                        b.windows, b.clip_samples, ceiling_, ceil_t_)
            : util::fmt("clipping in %d blocks within 10 s; ceiling %d dB for %.0f s", clip10, ceiling_, ceil_t_);
        return change(gain_ - (severe ? p_.severe_db : p_.attack_db), now, why);
    }

    // pre-empt: most of the blocks at full scale
    if (now - t_change_ >= 3 && now - t_attack_ >= 3) {
        std::vector<double> v;
        for (const H &h : hist_) if (now - h.t <= 3) v.push_back(h.in_db + gain_);
        if (v.size() >= 20) {
            const double p50 = pct(v, 0.5);
            if (p50 > p_.high_dbfs && gain_ > p_.min_db) {
                t_attack_ = now;
                return change(gain_ - 3, now, util::fmt("peaks near full scale (%.1f dBFS, median over 3 s)", p50));
            }
        }
    }

    // raise: straight to the gain that brings the loudest blocks to the target
    bool aligned = true;
    if (p_.align_s > 0) {
        const double k = std::floor(utc / p_.align_s);
        aligned = utc - k * p_.align_s < 1.0 && k != last_align_;
    }
    if (aligned && now - t_change_ >= p_.raise_hold_s && now - t_attack_ >= p_.raise_hold_s &&
        clipr <= p_.clip_budget && vr.size() >= 30) {
        const double top = pct(vr, 0.995) + gain_;
        // the ceiling keeps the gain off the signals that clipped while they are about: above it only as far as the
        // loudest block of the raise's window stays under the target
        int lim = p_.max_db;
        if (ceiling(now) < lim) {
            const double mx = *std::max_element(vr.begin(), vr.end());
            lim = std::min(p_.max_db, std::max(ceiling(now), int(std::floor(p_.target_dbfs - mx))));
        }
        if (top < p_.low_dbfs && lim > gain_) {
            const int ng = std::min(lim, gain_ + int(std::floor(p_.target_dbfs - top)));
            if (ng > gain_) {
                if (p_.align_s > 0) last_align_ = std::floor(utc / p_.align_s);
                t_increase_ = now;
                gain_before_increase_ = gain_;
                return change(ng, now, util::fmt("level low (loudest blocks %.1f dBFS over %.0f s)", top,
                                                 double(vr.size()) * 0.1));
            }
        }
    }
    return gain_;
}

std::string Agc::state(double now) const {
    if (!on_) return util::fmt("manual, %d dB", gain_);
    std::string s = util::fmt("on, %d dB (%d..%d)", gain_, p_.min_db, p_.max_db);
    if (now < ceil_until_) s += util::fmt(", ceiling %d dB for %.0f s", ceiling_, ceil_until_ - now);
    return s;
}
