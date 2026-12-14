// hl2relay: the HL2's clock source and clock output (see refclock.h).
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include <chrono>
#include <thread>
#include "refclock.h"
#include "radio.h"
#include "timemap.h"
#include "util.h"

#include <cmath>
#include <cstdio>
#include <fstream>
#include <vector>

// the registers this touches, and their values on an HL2 running from its crystal (read from one: they are the
// fallback when the chip is found in another state and no saved baseline exists)
static const std::map<uint8_t, uint8_t> FACTORY = {
    {0x10, 0x80}, {0x13, 0x00}, {0x17, 0x04}, {0x18, 0x40}, {0x19, 0x00}, {0x1a, 0x00}, {0x1b, 0x00}, {0x21, 0x81},
    {0x22, 0x00}, {0x23, 0x00}, {0x24, 0x00}, {0x25, 0x00}, {0x2c, 0x00}, {0x2d, 0x01}, {0x2e, 0x10}, {0x31, 0x00},
    {0x32, 0x00}, {0x33, 0x00}, {0x34, 0x00}, {0x35, 0x00}, {0x3c, 0x00}, {0x3d, 0x00}, {0x3e, 0x00}, {0x3f, 0x00},
    {0x62, 0x5b}, {0x63, 0x00}};

const char *ref_in_name(RefIn r) {
    return r == RefIn::Ext10 ? "10 MHz on CL1" : r == RefIn::Ext76 ? "76.8 MHz on CL1" : "crystal";
}
const char *ref_out_name(RefOut r) {
    return r == RefOut::Out10 ? "10 MHz" : r == RefOut::Out76 ? "76.8 MHz" : "off";
}
bool parse_ref_in(const std::string &s, RefIn &r) {
    if (s == "crystal" || s == "off" || s == "internal") r = RefIn::Crystal;
    else if (s == "10m" || s == "10") r = RefIn::Ext10;
    else if (s == "76.8m" || s == "76.8") r = RefIn::Ext76;
    else return false;
    return true;
}
bool parse_ref_out(const std::string &s, RefOut &r) {
    if (s == "off") r = RefOut::Off;
    else if (s == "10m" || s == "10") r = RefOut::Out10;
    else if (s == "76.8m" || s == "76.8") r = RefOut::Out76;
    else return false;
    return true;
}

bool RefClock::init(std::string &err) {
    std::map<uint8_t, uint8_t> now;
    for (auto &kv : FACTORY) {
        uint8_t v;
        if (!radio_.versa_read(kv.first, v)) { err = "can't read the clock chip (I2C)"; return false; }
        now[kv.first] = v;
    }
    const bool crystal = now[0x10] == 0x80 && now[0x13] == 0x00 && now[0x17] == 0x04 && now[0x18] == 0x40 &&
                         now[0x2d] == 0x01 && (now[0x2e] & 0xf0) == 0x10 && now[0x22] == 0;
    if (crystal) {
        base_ = now;
        base_[0x31] = now[0x63] ? FACTORY.at(0x31) : now[0x31];     // (CL2 left on by someone: the baseline is off)
        base_[0x63] = 0x00;
        save_baseline();
        cur_in_ = RefIn::Crystal;
        cur_out_ = now[0x63] ? RefOut::Out76 : RefOut::Off;         // (unknown: whatever it is, it gets set)
        return true;
    }
    // not on the crystal: a relay that stopped without restoring, or another program. Back to the crystal first
    if (!load_baseline()) {
        base_ = FACTORY;
        util::log("clock: the chip is not in its crystal settings and no saved baseline exists: using the HL2's "
                  "defaults");
    }
    cur_in_ = now[0x17] == 0x12 ? RefIn::Ext10 : RefIn::Ext76;
    return restore_crystal("found the clock chip off its crystal settings");
}

bool RefClock::save_baseline() {
    std::ofstream f(state_file_);
    if (!f) return false;
    f << "# hl2relay: the Versa clock chip's registers on the crystal (reg value, hex)\n";
    for (auto &kv : base_) f << util::fmt("%02x %02x\n", kv.first, kv.second);
    return bool(f);
}

bool RefClock::load_baseline() {
    std::ifstream f(state_file_);
    if (!f) return false;
    std::map<uint8_t, uint8_t> b;
    std::string line;
    while (std::getline(f, line)) {
        unsigned r, v;
        if (line.empty() || line[0] == '#') continue;
        if (sscanf(line.c_str(), "%x %x", &r, &v) == 2) b[uint8_t(r)] = uint8_t(v);
    }
    for (auto &kv : FACTORY) if (!b.count(kv.first)) return false;
    base_ = b;
    util::log("clock: using the crystal settings saved in %s", state_file_.c_str());
    return true;
}

// output n's divider (n = 1: the ADC, 2: CL2): a 12-bit integer and a 24-bit fraction (in a 30-bit field)
void RefClock::divider(std::map<uint8_t, uint8_t> &w, int out, double div) {
    const uint8_t ri = out == 1 ? 0x2d : 0x3d, rf = out == 1 ? 0x22 : 0x32;
    const unsigned in = unsigned(std::floor(div));
    const uint32_t fr = uint32_t(std::llround((div - in) * 16777216.0));
    w[ri] = uint8_t(in >> 4);
    w[ri + 1] = uint8_t((in & 0xf) << 4 | (base_[ri + 1] & 0x0f));
    w[rf] = uint8_t(fr >> 22);
    w[rf + 1] = uint8_t(fr >> 14);
    w[rf + 2] = uint8_t(fr >> 6);
    w[rf + 3] = uint8_t((fr & 0x3f) << 2 | (base_[rf + 3] & 0x03));
}

// writes in order, each read back before the next (up to 3 tries), then reads every one back again. The radio answers
// a write at once, before its I2C transfer (~0.4 ms) is done, and drops a command that arrives while the transfer is
// still going: so 2 ms after each write before anything else.
static bool seq(Radio &r, const std::vector<std::pair<uint8_t, uint8_t>> &w, const char *what) {
    for (auto &kv : w) {
        bool done = false;
        for (int t = 0; t < 3 && !done; t++) {
            uint8_t v = 0;
            const bool sent = r.versa_write(kv.first, kv.second);
            std::this_thread::sleep_for(std::chrono::milliseconds(2));
            done = sent && r.versa_read(kv.first, v) && v == kv.second;
        }
        if (!done) {
            util::log("clock: %s: register 0x%02x did not take 0x%02x", what, kv.first, kv.second);
            return false;
        }
    }
    std::map<uint8_t, uint8_t> last;
    for (auto &kv : w) last[kv.first] = kv.second;
    for (auto &kv : last) {
        uint8_t v;
        if (!r.versa_read(kv.first, v) || v != kv.second) {
            util::log("clock: %s: register 0x%02x reads 0x%02x, wrote 0x%02x", what, kv.first, v, kv.second);
            return false;
        }
    }
    return true;
}

bool RefClock::set_in(RefIn in) {
    std::vector<std::pair<uint8_t, uint8_t>> w;
    if (cur_in_ != RefIn::Crystal && in != cur_in_) {
        // back to the crystal: the multiplier first (on the external reference that leaves the VCO low, never over
        // its 2900 MHz), then divider 1, then the input
        w = {{0x17, base_[0x17]}, {0x18, base_[0x18]}, {0x19, base_[0x19]}, {0x1a, base_[0x1a]}, {0x1b, base_[0x1b]}};
        for (uint8_t r : {0x2d, 0x2e, 0x22, 0x23, 0x24, 0x25}) w.push_back({r, base_[r]});
        w.insert(w.end(), {{0x10, 0xc4}, {0x21, base_[0x21]}, {0x13, base_[0x13]}, {0x10, base_[0x10]}});
        if (!seq(radio_, w, "crystal")) return false;
        cur_in_ = RefIn::Crystal;
        w.clear();
    }
    if (in == cur_in_) return true;
    if (in == RefIn::Ext10) {
        // hermeslite.py enable_cl1_cl2_10mhz(): CL1 in, divider 1 = 18.75, multiplier 288 (its low byte first)
        std::map<uint8_t, uint8_t> d;
        divider(d, 1, 18.75);
        w = {{0x10, 0xc0}, {0x13, 0x03}, {0x10, 0x40}, {0x2d, d[0x2d]}, {0x2e, d[0x2e]}, {0x22, d[0x22]},
             {0x23, d[0x23]}, {0x24, d[0x24]}, {0x25, d[0x25]}, {0x19, 0x00}, {0x1a, 0x00}, {0x1b, 0x00},
             {0x18, 0x00}, {0x17, 0x12}};
    } else if (in == RefIn::Ext76) {
        // hermeslite.py enable_cl1_pll1(): multiplier 34, CL1 in
        w = {{0x17, 0x02}, {0x18, 0x20}, {0x10, 0xc0}, {0x13, 0x03}, {0x10, 0x40}};
    }
    cur_in_ = in;   // (from here on: a failure part way must be undone by going back to the crystal)
    return seq(radio_, w, ref_in_name(in));
}

bool RefClock::set_out(RefOut out) {
    std::vector<std::pair<uint8_t, uint8_t>> w;
    if (out == RefOut::Off) {
        w = {{0x63, base_[0x63]}, {0x31, base_[0x31]}, {0x62, base_[0x62]}};
    } else {
        // hermeslite.py enable_cl2_61p44() / the 10 MHz output: CMOS 3.3 V, divider 2 from the VCO
        std::map<uint8_t, uint8_t> d;
        divider(d, 2, vco(cur_in_) / 2 / (out == RefOut::Out10 ? 10e6 : 76.8e6));
        w = {{0x62, 0x3b}, {0x2c, 0x00}, {0x31, 0x81}, {0x3d, d[0x3d]}, {0x3e, d[0x3e]}, {0x32, d[0x32]},
             {0x33, d[0x33]}, {0x34, d[0x34]}, {0x35, d[0x35]}, {0x63, 0x01}};
    }
    cur_out_ = out;   // (from here on: a failure part way must be undone)
    if (!seq(radio_, w, "CL2")) return false;
    if (out == RefOut::Out76) radio_.cmd(0x39, 0x08);     // the gateware's Versa sync reset: CL2 in step with CL1
    return true;
}

bool RefClock::apply(RefIn in, RefOut out) {
    const RefOut prev_out = cur_out_;
    if (cur_out_ != RefOut::Off && in != cur_in_ && !set_out(RefOut::Off)) return false;    // (its divider follows
    if (!set_in(in)) return false;                                                           //  the VCO)
    if (prev_out != out || cur_out_ != out) return set_out(out);
    return true;
}

void RefClock::want(RefIn in, RefOut out, double now) {
    want_in_ = in;
    want_out_ = out;
    if (in == cur_in_ && out == cur_out_ && st_ != FAILED) return;
    util::log("clock: input %s, CL2 output %s", ref_in_name(in), ref_out_name(out));
    const RefIn was = cur_in_;
    if (!apply(in, out)) { fail(now, "the clock chip's registers did not take the settings"); return; }
    if (in != was) {
        tm_.reset("clock source changed");
        st_ = in == RefIn::Crystal ? IDLE : VERIFY;
        t_apply_ = now;
        msg_ = in == RefIn::Crystal ? "crystal" : "checking the ADC clock";
    }
    if (in == RefIn::Crystal) { st_ = IDLE; msg_ = "crystal"; }
}

bool RefClock::restore_crystal(const char *why) {
    util::log("clock: back to the crystal (%s)", why);
    bool ok = cur_out_ == RefOut::Off || set_out(RefOut::Off);
    ok = set_in(RefIn::Crystal) && ok;
    if (!ok) {                              // whatever state it was in: write the whole baseline
        std::vector<std::pair<uint8_t, uint8_t>> w = {{0x10, 0xc4}};
        for (auto &kv : base_) if (kv.first != 0x10) w.push_back(kv);
        w.push_back({0x10, base_[0x10]});
        ok = seq(radio_, w, "crystal (all registers)");
        if (ok) { cur_in_ = RefIn::Crystal; cur_out_ = RefOut::Off; }
    }
    tm_.reset("clock source changed");
    return ok;
}

void RefClock::fail(double now, const std::string &why) {
    util::log("clock: %s %s", ref_in_name(want_in_), why.c_str());
    restore_crystal("the external reference failed");
    if (want_out_ != RefOut::Off) set_out(want_out_);      // (CL2 from the crystal meanwhile)
    st_ = FAILED;
    msg_ = why;
    t_retry_ = now + backoff_;
    util::log("clock: retrying in %.0f s", backoff_);
    backoff_ = std::min(backoff_ * 2, 1800.0);
}

void RefClock::supervise(double now, double data_age) {
    if (st_ == FAILED) {
        if (now >= t_retry_) {
            st_ = IDLE;
            want(want_in_, want_out_, now);
        }
        return;
    }
    if (st_ != VERIFY && st_ != LOCKED) return;
    if (now - t_check_ < 1) return;
    t_check_ = now;
    if (data_age > 3 && now - t_apply_ > 3) { fail(now, "stopped the radio's data (no ADC clock?)"); return; }
    if (now - t_regs_ >= 10) {
        // the gateware's own lost-clock fallback rewrites the chip to the crystal (0x10 = 0x80, 0x13 = 0x00,
        // multiplier 68). From 76.8 MHz on CL1 its divider 17 still gives 76.8 MHz, so the rate check can't see it.
        t_regs_ = now;
        uint8_t r10 = 0, r13 = 0, r17 = 0;
        if (radio_.versa_read(0x10, r10) && radio_.versa_read(0x13, r13) && radio_.versa_read(0x17, r17) &&
            !(r10 == 0x40 && r13 == 0x03 && r17 == (cur_in_ == RefIn::Ext10 ? 0x12 : 0x02))) {
            fail(now, util::fmt("was dropped by the clock chip (0x10 %02x, 0x13 %02x, 0x17 %02x: %s)", r10, r13, r17,
                                r13 == 0x00 ? "the gateware's lost-clock fallback" : "unexpected settings"));
            return;
        }
    }
    if (st_ == VERIFY) {
        if (now - t_apply_ < 7) return;
        const double r = tm_.recent_rate(5);
        if (r <= 0) {
            if (now - t_apply_ > 20) fail(now, "could not be checked (no data from the radio)");
            return;
        }
        ppm_ = (r / 76.8e6 - 1) * 1e6;
        if (std::fabs(ppm_) > 300) { fail(now, util::fmt("gives an ADC clock of %.6f MHz", r / 1e6)); return; }
        st_ = LOCKED;
        backoff_ = 60;
        msg_ = util::fmt("locked (%+.1f ppm against the host's clock)", ppm_);
        util::log("clock: %s %s", ref_in_name(cur_in_), msg_.c_str());
        return;
    }
    const double r = tm_.recent_rate(10);       // LOCKED: keep checking
    if (r > 0) {
        ppm_ = (r / 76.8e6 - 1) * 1e6;
        if (std::fabs(ppm_) > 500) fail(now, util::fmt("lost? the ADC clock reads %.6f MHz", r / 1e6));
    }
}

std::string RefClock::state() const {
    return util::fmt("input %s (%s), CL2 %s", ref_in_name(cur_in_), msg_.c_str(), ref_out_name(cur_out_));
}

std::string RefClock::json() const {
    const char *s = st_ == VERIFY ? "checking" : st_ == LOCKED ? "locked" : st_ == FAILED ? "failed" : "crystal";
    return util::fmt("{\"input\":\"%s\",\"wanted\":\"%s\",\"state\":\"%s\",\"message\":\"%s\",\"cl2_output\":\"%s\"}",
                     ref_in_name(cur_in_), ref_in_name(want_in_), s, util::json_str(msg_).c_str(),
                     ref_out_name(cur_out_));
}

bool RefClock::dump(std::string &out) {
    for (auto &kv : FACTORY) {
        uint8_t v;
        if (!radio_.versa_read(kv.first, v)) return false;
        out += util::fmt("0x%02x = 0x%02x%s\n", kv.first, v,
                         base_.count(kv.first) && base_.at(kv.first) != v ? "   (crystal baseline: changed)" : "");
    }
    return true;
}
