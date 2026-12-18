// hl2relay: serves an HL2 running the kiwi-offload gateware to kiwi-offload hosts (krec, the HPSDR bridge, ...),
// as a KiwiSDR's kbridge does. See README.md.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#include "relay.h"
#include "util.h"

#include <csignal>
#include <cstdlib>
#include <cstring>
#include <string>

static std::atomic<bool> g_stop{false};
static void on_signal(int) { g_stop = true; }

static void usage() {
    fprintf(stderr,
R"(usage: hl2relay [options]            serve the radio to kiwi-offload hosts
       hl2relay [options] --stdout   the radio's 0-38.4 MHz samples on standard output
       hl2relay [-r ADDR] clock      show the clock chip's registers (read only)

  -r, --radio ADDR       the HL2 (default: the first that answers a broadcast discovery)
  -p, --port N           TCP control and UDP data port for hosts (default 9073, as kbridge)
  --bind ADDR            listen on this address only (default all)

  gain:
  --lna DB               fixed LNA gain, -12..48 dB (turns the AGC off)
  --agc                  automatic gain (the default), starting at --agc-start
  --agc-start DB         the AGC's first gain (default 20)
  --agc-min DB           the AGC's range (default -12..48)
  --agc-max DB
  --agc-target DBFS      where a raise brings the loudest blocks, just under full scale (default -0.5)
  --agc-low DBFS         raise only when the loudest blocks are below this (default -1.5)
  --agc-high DBFS        cut when the median peak is above this (default -0.3)
  --agc-align S          raises only just after UTC multiples of S seconds (e.g. 15: between FT8 slots)

  clock:
  --ref-in SRC           crystal (default), 10m (10 MHz on CL1), 76.8m (another HL2's CL2 on CL1)
  --ref-out OUT          CL2 output: off (default), 10m, 76.8m
  --ref-keep             leave the clock settings as they are at exit (default: back to the crystal)
  --ppm X                the ADC clock's error in ppm, for tuning (default 0)

  standard output:
  --stdout               no hosts: the raw ADC stream, 76.8 MS/s real, as signed 16-bit little-endian samples
                         (153.6 MB/s), one per sample, no header; lost blocks are sent as zeros
  --wb-bits N            the stream's bits per sample from the radio: 12 (default, ~975 Mbit/s on the wire: a
                         gigabit link carrying nothing else), 11 (~13 %% headroom), 10 or 8
  --wb-gain G            digital gain x2^G (0..7) before fewer than 12 bits are kept (default 0)

  --latency-us US        the network's fixed delay, taken off the time map (default 25)
  --no-pilot             no slow DDC while the host has none (the AGC and time map pause then)
  --state-dir DIR        where the clock chip's crystal settings are kept (default ~/.local/state/hl2relay)
  -v                     more log
  --version              the version
)");
}

int main(int argc, char **argv) {
    RelayConfig c;
    bool clock_dump = false, lna_set = false;
    for (int i = 1; i < argc; i++) {
        std::string a = argv[i];
        auto val = [&](const char *what) -> std::string {
            if (i + 1 >= argc) { fprintf(stderr, "hl2relay: %s needs a value\n", what); exit(2); }
            return argv[++i];
        };
        auto num = [&](const char *what) -> double {
            std::string v = val(what);
            char *e;
            double d = strtod(v.c_str(), &e);
            if (*e) { fprintf(stderr, "hl2relay: %s: not a number: %s\n", what, v.c_str()); exit(2); }
            return d;
        };
        if (a == "-r" || a == "--radio") c.radio = val("--radio");
        else if (a == "-p" || a == "--port") c.port = int(num("--port"));
        else if (a == "--bind") c.bind = val("--bind");
        else if (a == "--lna") { c.lna_db = int(num("--lna")); c.agc = false; lna_set = true; }
        else if (a == "--agc") c.agc = true;
        else if (a == "--agc-start") c.lna_db = int(num("--agc-start"));
        else if (a == "--agc-min") c.agc_params.min_db = int(num("--agc-min"));
        else if (a == "--agc-max") c.agc_params.max_db = int(num("--agc-max"));
        else if (a == "--agc-target") c.agc_params.target_dbfs = num("--agc-target");
        else if (a == "--agc-low") c.agc_params.low_dbfs = num("--agc-low");
        else if (a == "--agc-high") c.agc_params.high_dbfs = num("--agc-high");
        else if (a == "--agc-align") c.agc_params.align_s = num("--agc-align");
        else if (a == "--ref-in") { if (!parse_ref_in(val("--ref-in"), c.ref_in)) { usage(); return 2; } }
        else if (a == "--ref-out") { if (!parse_ref_out(val("--ref-out"), c.ref_out)) { usage(); return 2; } }
        else if (a == "--ref-keep") c.ref_restore = false;
        else if (a == "--ppm") c.ppm = num("--ppm");
        else if (a == "--latency-us") c.latency_us = num("--latency-us");
        else if (a == "--no-pilot") c.pilot = false;
        else if (a == "--state-dir") c.state_dir = val("--state-dir");
        else if (a == "--stdout") c.to_stdout = true;
        else if (a == "--wb-bits") c.wb_bits = int(num("--wb-bits"));
        else if (a == "--wb-gain") c.wb_gain = int(num("--wb-gain"));
        else if (a.size() >= 2 && a.find_first_not_of('v', 1) == std::string::npos && a[0] == '-')
            util::verbose += int(a.size()) - 1;
        else if (a == "clock") clock_dump = true;
        else if (a == "-h" || a == "--help") { usage(); return 0; }
        else if (a == "--version") { printf("hl2relay %s\n", HL2_VERSION); return 0; }
        else { fprintf(stderr, "hl2relay: unknown argument %s\n", a.c_str()); usage(); return 2; }
    }
    AgcParams &p = c.agc_params;
    if (p.min_db < -12 || p.max_db > 48 || p.min_db > p.max_db || c.lna_db < -12 || c.lna_db > 48 ||
        !(p.low_dbfs < p.target_dbfs && p.target_dbfs < p.high_dbfs && p.high_dbfs < 0)) {
        fprintf(stderr, "hl2relay: gains are -12..48 dB, and --agc-low < --agc-target < --agc-high < 0 dBFS\n");
        return 2;
    }
    if (c.wb_bits != 8 && c.wb_bits != 10 && c.wb_bits != 11 && c.wb_bits != 12) {
        fprintf(stderr, "hl2relay: --wb-bits is 8, 10, 11 or 12\n");
        return 2;
    }
    if (c.wb_gain < 0 || c.wb_gain > 7 || (c.wb_bits == 12 && c.wb_gain)) {
        fprintf(stderr, "hl2relay: --wb-gain is 0..7, and 0 at 12 bits (no room above them)\n");
        return 2;
    }
    if (c.agc && !lna_set) c.lna_db = std::max(p.min_db, std::min(p.max_db, c.lna_db));
    signal(SIGPIPE, SIG_IGN);

    if (clock_dump) {
        Radio r;
        TimeMap tm(ADC_HZ);
        std::string err, out;
        Reply d;
        if (!r.open(c.radio, err)) { fprintf(stderr, "hl2relay: %s\n", err.c_str()); return 1; }
        if (!r.discover(d)) { fprintf(stderr, "hl2relay: no answer from %s\n", r.ip().c_str()); return 1; }
        RefClock rc(r, tm, "");
        if (!rc.dump(out)) { fprintf(stderr, "hl2relay: I2C read failed\n"); return 1; }
        printf("Versa 5P49V5923 on the HL2 at %s (MAC %s):\n%s", r.ip().c_str(), mac_str(d.mac).c_str(), out.c_str());
        return 0;
    }

    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
    Relay relay(c);
    std::string err;
    if (!relay.start(err)) {
        util::log("hl2relay: %s", err.c_str());
        relay.shutdown();
        return 1;
    }
    relay.run(g_stop);
    relay.shutdown();
    return 0;
}
