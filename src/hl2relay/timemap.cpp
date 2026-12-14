// hl2relay: the radio's ADC tick -> UTC map.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "timemap.h"
#include "util.h"

#include <algorithm>
#include <cmath>
#include <vector>

static constexpr double BUCKET_S = 1.0;     // one observation kept per second
static constexpr double KEEP_S = 600;       // the fit covers up to 10 minutes
static constexpr double RATE_SPAN_S = 60;   // the rate is measured once the points span a minute

void TimeMap::observe(uint64_t tick, double t) {
    std::lock_guard<std::mutex> l(mu_);
    if (last_t_ > 0) {
        // ticks that disagree with the clock by more than 50 ms (the radio restarted: its counter starts again from
        // 0): a new map. (A little backwards is no jump: a DDC datagram's status window can end before the samples
        // of the wideband block just before it.)
        const double dt = t - last_t_, dk = double(int64_t(tick - last_tick_)) / nom_;
        if (std::fabs(dt - dk) > 0.05) {
            if (!want_reset_)
                util::debug("time map: tick %llu after %llu, %.6f s later by the clock, %.6f s by the ticks",
                            (unsigned long long) tick, (unsigned long long) last_tick_, dt, dk);
            want_reset_ = true;
        }
    }
    last_tick_ = tick;
    last_t_ = t;
    if (want_reset_) return;
    const double key = t - double(tick) / nom_;      // lateness against the nominal clock (constant + latency)
    if (have_cur_ && t >= bucket_end_) {
        pts_.push_back(cur_);
        have_cur_ = false;
    }
    if (!have_cur_) {
        have_cur_ = true;
        cur_ = {tick, t};
        cur_key_ = key;
        bucket_end_ = t + BUCKET_S;
    } else if (key < cur_key_) {
        cur_ = {tick, t};
        cur_key_ = key;
    }
}

void TimeMap::reset(const char *why) {
    std::lock_guard<std::mutex> l(mu_);
    if (!pts_.empty() || fix_.valid) util::log("time map: restarted (%s)", why);
    pts_.clear();
    have_cur_ = false;
    want_reset_ = false;
    last_t_ = 0;
    fix_ = TimeFix();
}

TimeFix TimeMap::update() {
    {
        std::unique_lock<std::mutex> l(mu_);
        if (want_reset_) {
            l.unlock();
            reset("the radio's ticks jumped");
            l.lock();
        }
        if (have_cur_ && util::utc() >= bucket_end_ + 0.5) {    // (a bucket nothing followed: close it)
            pts_.push_back(cur_);
            have_cur_ = false;
        }
        refit();
    }
    return fix();
}

TimeFix TimeMap::fix() const {
    std::lock_guard<std::mutex> l(mu_);
    return fix_;
}

void TimeMap::refit() {
    while (!pts_.empty() && pts_.back().t - pts_.front().t > KEEP_S) pts_.pop_front();
    if (pts_.size() < 3) return;
    const Pt p0 = pts_.front();
    std::vector<double> x, y;
    for (const Pt &p : pts_) {
        x.push_back(double(int64_t(p.tick - p0.tick)));
        y.push_back(p.t - p0.t);
    }
    const size_t n = x.size();
    const double span = (x.back() - x.front()) / nom_;
    std::vector<char> use(n, 1);
    double a = 0, b = 1 / nom_, rms = 0;
    for (int it = 0; it < 4; it++) {
        // fit (slope fixed at nominal until the span measures it), then drop the late outliers: a second where no
        // datagram left right after a window's end
        double sx = 0, sy = 0, sxx = 0, sxy = 0, m = 0;
        for (size_t i = 0; i < n; i++)
            if (use[i]) { sx += x[i]; sy += y[i]; sxx += x[i] * x[i]; sxy += x[i] * y[i]; m++; }
        if (m < 3) return;
        if (span >= RATE_SPAN_S) {
            const double d = m * sxx - sx * sx;
            if (d <= 0) return;
            b = (m * sxy - sx * sy) / d;
            a = (sy - b * sx) / m;
        } else {
            std::vector<double> r;
            for (size_t i = 0; i < n; i++) if (use[i]) r.push_back(y[i] - x[i] / nom_);
            std::nth_element(r.begin(), r.begin() + r.size() / 2, r.end());
            a = r[r.size() / 2];
            b = 1 / nom_;
        }
        std::vector<double> res;
        double ss = 0;
        for (size_t i = 0; i < n; i++)
            if (use[i]) { double e = y[i] - (a + b * x[i]); res.push_back(std::fabs(e)); ss += e * e; }
        rms = std::sqrt(ss / double(res.size()));
        std::nth_element(res.begin(), res.begin() + res.size() / 2, res.end());
        const double lim = std::max(3 * 1.4826 * res[res.size() / 2], 20e-6);
        bool changed = false;
        for (size_t i = 0; i < n; i++)
            if (use[i] && y[i] - (a + b * x[i]) > lim) { use[i] = 0; changed = true; }
        if (!changed) break;
    }
    const double hz = 1 / b;
    if (std::fabs(hz / nom_ - 1) > 2e-3) {          // not the ADC clock any more (its source changed): start again
        util::log("time map: the ADC clock reads %.0f Hz: restarting the map", hz);
        pts_.clear();
        fix_ = TimeFix();
        return;
    }
    // the newest point that the fit kept
    size_t k = n - 1;
    while (k > 0 && !use[k]) k--;
    fix_.valid = true;
    fix_.map_ticks = pts_[k].tick & 0xffffffffffffull;
    fix_.map_utc = p0.t + a + b * x[k] - latency_;
    fix_.adc_hz = hz;
    fix_.rate_measured = span >= RATE_SPAN_S;
    fix_.renewed = util::mono();
    fix_.seq = ++seq_;
    fix_.rms_us = rms * 1e6;
    fix_.span_s = span;
}

double TimeMap::recent_rate(double secs) const {
    std::lock_guard<std::mutex> l(mu_);
    std::vector<const Pt *> v;
    for (auto it = pts_.rbegin(); it != pts_.rend() && pts_.back().t - it->t <= secs; ++it) v.push_back(&*it);
    if (v.size() < 4 || v.front()->t - v.back()->t < secs * 0.5) return 0;
    std::vector<double> s;                          // Theil-Sen: the median of the pairwise rates
    for (size_t i = 0; i < v.size(); i++)
        for (size_t j = i + 1; j < v.size(); j++) {
            const double dt = v[i]->t - v[j]->t;
            if (dt > 0.5) s.push_back(double(int64_t(v[i]->tick - v[j]->tick)) / dt);
        }
    if (s.empty()) return 0;
    std::nth_element(s.begin(), s.begin() + s.size() / 2, s.end());
    return s[s.size() / 2];
}
