// hl2relay: the radio's ADC tick -> UTC map ('KOT1'), from the system clock.
//
// The radio stamps every datagram with its ADC status window: the window ended at tick W * 65536, and the first
// datagram after that leaves within microseconds while data flows (later ones queue behind data). So the earliest
// arrivals, the lower envelope of (arrival - tick / f), mark the ticks against the host's clock, give or take the
// network's fixed latency. Every second the best (earliest) observation is kept; a robust line through the last
// minutes of them gives the map and the ADC clock's true rate as the host's clock sees it.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#pragma once
#include <cstdint>
#include <deque>
#include <mutex>

struct TimeFix {
    bool valid = false;
    uint64_t map_ticks = 0;     // 48-bit tick
    double map_utc = 0;         // UTC at map_ticks
    double adc_hz = 0;          // measured (nominal until the span allows)
    bool rate_measured = false;
    double renewed = 0;         // util::mono() of the last renewal
    uint32_t seq = 0;           // renewals
    double rms_us = 0;          // the fit's scatter
    double span_s = 0;          // the time the fit covers
};

class TimeMap {
  public:
    explicit TimeMap(double nominal_hz) : nom_(nominal_hz) {}
    void set_latency(double s) { latency_ = s; }
    // the receive thread: a datagram that brought a new status window (tick at its end) arrived at UTC `t`
    void observe(uint64_t tick, double t);
    // the control thread, about every second: closes the current bucket, refits; returns the latest map
    TimeFix update();
    TimeFix fix() const;
    void reset(const char *why);
    // the ADC clock's rate over the last `secs` (0: not enough data), for checking the clock source
    double recent_rate(double secs) const;

  private:
    struct Pt { uint64_t tick; double t; };
    void refit();
    const double nom_;
    double latency_ = 25e-6;
    mutable std::mutex mu_;
    bool have_cur_ = false;
    Pt cur_ = {};               // this bucket's earliest (least late) observation
    double cur_key_ = 0;
    double bucket_end_ = 0;
    std::deque<Pt> pts_;        // one per bucket, the last few minutes
    uint64_t last_tick_ = 0;
    double last_t_ = 0;
    bool want_reset_ = false;
    TimeFix fix_;
    uint32_t seq_ = 0;
};
