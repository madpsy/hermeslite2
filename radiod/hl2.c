// hl2.c: a ka9q-radio (radiod) front end driver for the Hermes-Lite 2 running this repository's kiwi-offload
// gateware (gateware/, firmware/hl2b5up_ko.rbf), in its wideband mode.
//
// In wideband mode the radio sends the AD9866's own samples over UDP: 76.8 MS/s, real, 0..38.4 MHz, 8 to 12 bits,
// in 'HLW1' blocks that each carry the ADC tick of their first sample and the ADC's peak and clip count. That is
// what radiod wants from an HF front end (the RX888 gives it the same thing over USB), so this driver only moves the
// samples into radiod's input filter, fills lost blocks with zeros (the ticks say exactly how many samples are
// missing, so sample timing never slips), runs the LNA's gain control, keeps the radio's watchdog fed and, if asked,
// locks the ADC clock to a 10 MHz reference on CL1.
//
//   [global]
//   hardware = hl2
//   [hl2]
//   device = hl2
//   address = 192.168.9.67       # default: the first HL2 that answers a broadcast discovery
//   bits = 12                    # 12 (~975 Mbit/s on the wire: a dedicated gigabit link) or 11, 10, 8
//
// Other keys: see Hl2_keys below and radiod/README.md.
//
// Built as hl2.so against the radiod it is loaded into (it uses radiod's structures directly): copy this file into
// ka9q-radio's src/ and `make hl2.so`. The capture-time anchor (UberSDR's capture_note(), patches/0003 in
// ubersdr-radiod) is used when radiod has it.
//
// Copyright (c) 2026 madpsy. GPL v3 or later.
#ifndef _GNU_SOURCE
#define _GNU_SOURCE 1
#endif
#include <arpa/inet.h>
#include <assert.h>
#include <errno.h>
#include <inttypes.h>
#include <iniparser/iniparser.h>
#include <limits.h>
#include <math.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sysexits.h>
#include <time.h>
#include <unistd.h>

#include "config.h"
#include "misc.h"
#include "radio.h"
#include "sched.h"
#if __has_include("defaults.h")
#include "defaults.h"            // ka9q-radio from October 2026: DEFAULT_PRIO replaced default_prio()
#define HL2_PRIO (DEFAULT_PRIO)
#else
#define HL2_PRIO (default_prio())
#endif

// UberSDR's capture-time anchor (ubersdr-radiod patches/0003): used when this radiod has it
#pragma weak capture_note
void capture_note(struct frontend *frontend, int64_t arrival_ns, uint64_t samples_end, bool discontinuity);

static double const ADC_HZ = 76.8e6;         // the nominal ADC clock (the HL2's Versa chip: crystal 38.4 MHz)
static double const XTAL_HZ = 38.4e6;        // its crystal (the ADC clock is twice it)
static double const NYQUIST = 0.47;           // usable top, relative to samprate (as the RX888 driver)
static double const MIN_IF = 10000;           // usable bottom, Hz
static double const PTC = 0.1;                // time constant of the input power average, s
static double const DEFAULT_GAINCAL = 0.0;    // dBm in for 0 dBFS at 0 dB LNA gain (to be measured)
static int const DEFAULT_LNA = 20;            // dB

#define RING_SLOTS 32768                      // power of 2: ~0.38 s of datagrams at 12 bits
#define SLOT_BYTES 1472
#define BATCH 128                             // datagrams a read, at most
#define COLLECT_US 300                        // between reads: ~26 datagrams arrive at 12 bits
#define RATE_POINTS 600                       // per-second clock observations kept (10 minutes)

static char const *Hl2_keys[] = {
  "address",            // the radio: a name or address (default: broadcast discovery)
  "agc",                // LNA gain control, default on unless gain is given
  "agc-high",           // dBFS: peaks above this (the median over 3 s) take 3 dB off; default -0.3
  "agc-low",            // dBFS: a raise needs the loudest blocks (99.5th percentile over 10 s) below this; default -1.5
  "agc-max",            // dB: the AGC's highest gain; default 48
  "agc-min",            // dB: its lowest; default -12
  "agc-target",         // dBFS: where a raise brings the loudest blocks; default -0.5
  "bits",               // 8, 10, 11 or 12; default 12
  "description",
  "device",
  "filter",             // the N2ADR filter board: none, hpf, lpf160..lpf10, a band (its usual RX setting) or 0..0x7f; default none
  "gain",               // dB, -12..48: a fixed LNA gain (turns the AGC off)
  "gaincal",            // dBm in for 0 dBFS at 0 dB gain
  "latency",            // s: the radio's and the network's fixed delay, taken off the capture times; default 25e-6
  "library",
  "rcvbuf",             // the data socket's receive buffer, MB; default 64
  "ref-in",             // crystal, 10m (10 MHz on CL1) or 76.8m (another HL2's CL2 on CL1); default crystal
  "ref-keep",           // leave the clock chip as it is at exit; default no (back to the crystal)
  "ref-out",            // the CL2 output: off, 10m or 76.8m; default off
  "reference",          // Hz: the 38.4 MHz crystal's true frequency, as the RX888's key; scales the sample rate
  "samprate",           // informational: must be 76.8 MHz if given (the HL2's ADC clock is fixed)
  "state-dir",          // where the clock chip's crystal settings are kept; default /var/lib/ka9q-radio
  "wbgain",             // 0..7: digital gain x2^g before cutting to fewer than 12 bits; default 0
  NULL
};

enum ref_in { REF_CRYSTAL, REF_10M, REF_76M };
enum ref_out { OUT_OFF, OUT_10M, OUT_76M };
enum run_state { STOPPED, STARTING, RUNNING, STOPPING };

// ---------------------------------------------------------------------------------------------------- AGC
// The LNA's gain control. It runs the ADC the way the HL2 is meant to be run: as hot as it safely goes, so that the
// weak signals on the quiet upper bands sit above the ADC's own noise, with the ADC clipping only occasionally (the
// radio's D5 LED flashing now and then). The radio reports the ADC's peak and clipped samples for every 0.85 ms
// window; every 100 ms block:
//   raise     2 s after any change: straight to the gain that brings the loudest blocks (the 99.5th percentile of the
//             block peaks over the last 10 s) to agc-target, just under full scale, when they are below agc-low. So the
//             gain follows the band within seconds, down and up.
//   budget    up to 2 blocks with clipping in 10 s are tolerated. More than that: -3 dB, at most every 0.5 s, if the
//             band is near full scale (the 90th percentile within 8 dB of agc-target); with the band well under it the
//             clips are impulses (static crashes), which a lower gain would not stop. A block with 20 % of its windows
//             clipping: -12 dB at once.
//   ceiling   a cut for clipping caps the gain 1 dB under the gain that clipped (or at the gain before a raise that
//             clipped within a minute) for 30 s, doubling up to 2 minutes if it clips again. It only keeps the gain off
//             signals that are still there: a raise may pass it as far as every block of the last 10 s stays under
//             agc-target, so a band that has gone quieter since gets its gain back at once.
//   pre-empt  the median of the block peaks over 3 s above agc-high: -3 dB.
#define AGC_HIST 600
#define AGC_TOP_Q 0.995                       // the percentile of the block peaks brought to agc-target
#define AGC_CLIP_BUDGET 2                     // blocks with clipping tolerated in 10 s
#define AGC_RAISE_S 10                        // the raise looks at the block peaks over this many seconds
#define ADC_75 1536                           // 75 % of full scale: the radio's D4 LED
struct agc_block { int windows; unsigned peak, clip_samples; int clip_windows; };
struct agc {
  int min_db, max_db;
  double target, low, high;
  bool on;
  int gain;
  struct { double t, in_db; bool clip; } hist[AGC_HIST];
  int nhist, hist0;
  double t_change, t_attack, t_increase, last_clip;
  int gain_before_increase;
  int ceiling;
  double ceil_until, ceil_t;
  bool warned_min;
};

// ---------------------------------------------------------------------------------------------------- state
struct hl2 {
  struct frontend *frontend;
  // configuration
  char host[256];
  int bits, wbgain;
  double latency_ns;
  double ppm;                           // from reference
  enum ref_in ref_in;
  enum ref_out ref_out;
  bool ref_keep;
  char state_file[PATH_MAX];
  int rcvbuf_mb;
  uint8_t filter;                       // the filter board's outputs OC0..OC6 (pins 1..7)
  enum { FB_UNKNOWN, FB_OK, FB_ABSENT } filter_board;

  // the radio
  int ctl_fd, data_fd;
  struct sockaddr_in addr;
  uint8_t mac[6];
  int gw_major, gw_minor, receivers;
  double temperature;
  pthread_mutex_t cmd_mutex;
  uint32_t ep2_seq;
  pthread_mutex_t agc_mutex;            // the AGC and the LNA: the control thread and radiod's gain command (hl2_gain)

  // threads
  _Atomic int state;
  pthread_t rx_thread, proc_thread, ctl_thread;

  // receive thread -> processing thread: a single-producer, single-consumer ring of datagrams
  uint8_t *ring;
  uint16_t *ring_len;
  int64_t *ring_ns;                     // arrival, CLOCK_REALTIME ns (the kernel's timestamp where there is one)
  _Atomic uint64_t ring_head, ring_tail;

  // processing thread
  int block_samples, block_words;
  bool have_tick;
  uint64_t next_tick;                   // the tick the next block should start at (unwrapped from 48 bits)
  bool have_cand;
  uint64_t cand_next;                   // a resync candidate: the tick after a block that didn't fit
  bool discontinuity;
  uint32_t last_stat;
  double power_smooth;
  bool have_dc;
  double dc;                            // the ADC's DC offset, wire units (see DC_ALPHA)
  _Atomic(float) scale;                 // wire sample -> radiod's input units (scale_AD and the wire's own scaling)
  double wire_power;                    // wire units^2 -> A/D units^2

  // counters
  _Atomic uint64_t datagrams, ring_full, bad, stale, lost_samples, gaps, radio_drops, resyncs, restarts;
  _Atomic int64_t last_rx_mono;         // ns
  uint64_t gaps_logged, drops_logged, bad_logged;

  // the ADC status meter (processing thread -> control thread)
  pthread_mutex_t meter_mutex;
  struct agc_block meter;
  bool meter_have;
  unsigned meter_last_tot;
  uint64_t clip_total;
  unsigned blk_peak;
  unsigned peak_1s;
  double peaks[10];
  int npeaks;
  struct agc agc;
  unsigned sum_blocks, sum_hot, sum_clip;     // 100 ms blocks over the 10-minute summary: all, 75 %, clipping
  uint64_t sum_clip_samples;

  // the ADC clock's rate against the host's clock: the per-second least-delayed (tick, arrival) pairs
  pthread_mutex_t rate_mutex;
  struct { uint64_t tick; int64_t ns; } rate_pt[RATE_POINTS];
  int nrate, rate0;
  int64_t rate_sec;
  uint64_t rate_tick;
  int64_t rate_ns;
  double rate_off;
  bool rate_have;

  // the clock chip
  uint8_t base[256];                    // the crystal settings of the registers touched
  bool base_valid;
  enum ref_in cur_in;
  enum ref_out cur_out;
  enum { CLK_IDLE, CLK_VERIFY, CLK_LOCKED, CLK_FAILED } clk_state;
  double clk_apply, clk_retry, clk_backoff, clk_check;
  double clk_ppm;
};

static struct hl2 *Hl2;                 // for hl2_shutdown()

// ---------------------------------------------------------------------------------------------------- small things
static double mono(void){
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC,&ts);
  return ts.tv_sec + 1e-9 * ts.tv_nsec;
}
static int64_t mono_ns(void){
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC,&ts);
  return (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}
static int64_t real_ns(void){
  struct timespec ts;
  clock_gettime(CLOCK_REALTIME,&ts);
  return (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}
static inline uint32_t le32(uint8_t const *p){
  return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}
static void msleep(int ms){
  struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };
  nanosleep(&ts,NULL);
}

// ---------------------------------------------------------------------------------------------------- control path
// a discovery or command reply (60 bytes; the gateware's usopenhpsdr1-compatible responder)
struct reply {
  uint8_t type;                         // 2 idle, 3 running
  uint8_t mac[6];
  int gw_major, gw_minor, board, receivers;
  uint32_t response;
  double temperature;
};

static bool parse_reply(uint8_t const *d,ssize_t n,struct reply *r){
  if(n < 0x24 || d[0] != 0xef || d[1] != 0xfe || (d[2] != 2 && d[2] != 3))
    return false;
  r->type = d[2];
  memcpy(r->mac,d + 3,6);
  r->gw_major = d[9];
  r->board = d[10];
  r->receivers = d[0x13];
  r->gw_minor = d[0x15];
  r->response = (uint32_t)d[0x17] << 24 | (uint32_t)d[0x18] << 16 | (uint32_t)d[0x19] << 8 | d[0x1a];
  unsigned const t = (unsigned)d[0x1c] << 8 | d[0x1d];
  r->temperature = (3.26 * (t / 4096.0) - 0.5) / 0.01;
  return true;
}

// sends pkt to the radio's port and waits for its reply (three tries)
static bool exchange(struct hl2 *sdr,uint8_t const *pkt,size_t n,int port,struct reply *r,int timeout_ms){
  struct sockaddr_in dst = sdr->addr;
  dst.sin_port = htons(port);
  for(int attempt = 0; attempt < 3; attempt++){
    uint8_t d[256];
    while(recv(sdr->ctl_fd,d,sizeof d,MSG_DONTWAIT) > 0)
      ; // (stale replies)
    if(sendto(sdr->ctl_fd,pkt,n,0,(struct sockaddr *)&dst,sizeof dst) < 0)
      return false;
    double const end = mono() + timeout_ms / 1e3;
    for(;;){
      int const left = (int)((end - mono()) * 1e3);
      if(left <= 0)
        break;
      struct pollfd p = { sdr->ctl_fd, POLLIN, 0 };
      if(poll(&p,1,left) <= 0)
        break;
      struct sockaddr_in src;
      socklen_t sl = sizeof src;
      ssize_t const k = recvfrom(sdr->ctl_fd,d,sizeof d,0,(struct sockaddr *)&src,&sl);
      struct reply rr;
      if(k > 0 && src.sin_addr.s_addr == sdr->addr.sin_addr.s_addr && parse_reply(d,k,&rr)){
        sdr->temperature = rr.temperature;
        if(r != NULL)
          *r = rr;
        return true;
      }
    }
  }
  return false;
}

static bool discover(struct hl2 *sdr,struct reply *r){
  uint8_t pkt[63] = { 0xef, 0xfe, 0x02 };
  pthread_mutex_lock(&sdr->cmd_mutex);
  bool const ok = exchange(sdr,pkt,sizeof pkt,1024,r,400);
  pthread_mutex_unlock(&sdr->cmd_mutex);
  return ok;
}

// a port-1025 command: {EF FE 05 7F addr<<1 d3 d2 d1 d0}, answered by a reply
static bool command(struct hl2 *sdr,uint8_t addr,uint32_t data,struct reply *r){
  uint8_t pkt[60] = { 0xef, 0xfe, 0x05, 0x7f, (uint8_t)((addr & 0x3f) << 1), (uint8_t)(data >> 24),
                      (uint8_t)(data >> 16), (uint8_t)(data >> 8), (uint8_t)data };
  pthread_mutex_lock(&sdr->cmd_mutex);
  bool const ok = exchange(sdr,pkt,sizeof pkt,1025,r,60);
  pthread_mutex_unlock(&sdr->cmd_mutex);
  if(!ok)
    fprintf(stderr,"hl2: no reply to command 0x%02x (data 0x%08x)\n",addr,data);
  return ok;
}

// start/stop, from the data socket: the stream comes back to it. Bit 7 clear: the radio's watchdog is on, so it
// stops by itself ~4 s after the last keepalive if radiod goes away.
static bool run_cmd(struct hl2 *sdr,bool on){
  uint8_t pkt[64] = { 0xef, 0xfe, 0x04, (uint8_t)(on ? 0x01 : 0x00) };
  struct sockaddr_in dst = sdr->addr;
  dst.sin_port = htons(1024);
  return sendto(sdr->data_fd,pkt,sizeof pkt,0,(struct sockaddr *)&dst,sizeof dst) == (ssize_t)sizeof pkt;
}

// asks for a discovery reply, which carries the temperature: from the data socket, where the radio sends it while
// it streams (the processing thread reads it)
static void query_status(struct hl2 *sdr){
  uint8_t pkt[63] = { 0xef, 0xfe, 0x02 };
  struct sockaddr_in dst = sdr->addr;
  dst.sin_port = htons(1024);
  sendto(sdr->data_fd,pkt,sizeof pkt,0,(struct sockaddr *)&dst,sizeof dst);
}

// the keepalive: the start of a host data (EP2) frame, which is all the radio's watchdog looks for
static void keepalive(struct hl2 *sdr){
  uint32_t const s = sdr->ep2_seq++;
  uint8_t pkt[8] = { 0xef, 0xfe, 0x01, 0x02, (uint8_t)(s >> 24), (uint8_t)(s >> 16), (uint8_t)(s >> 8), (uint8_t)s };
  struct sockaddr_in dst = sdr->addr;
  dst.sin_port = htons(1024);
  sendto(sdr->data_fd,pkt,sizeof pkt,0,(struct sockaddr *)&dst,sizeof dst);
}

static bool set_lna(struct hl2 *sdr,int db){
  if(db < -12)
    db = -12;
  if(db > 48)
    db = 48;
  return command(sdr,0x0a,0x40u | (uint32_t)(db + 12),NULL);
}

static bool set_wideband(struct hl2 *sdr,bool on){
  uint32_t const code = sdr->bits == 10 ? 1 : sdr->bits == 8 ? 2 : sdr->bits == 12 ? 3 : 0;
  return command(sdr,0x32,(on ? 1u : 0u) | code << 1 | (uint32_t)(sdr->wbgain & 7) << 4,NULL);
}

// ---------------------------------------------------------------------------------------------------- filter board
// The N2ADR filter board: an MCP23008 at 0x20 on the HL2's I2C bus 2 drives relays K1..K7. Its outputs OC0..OC6
// (pins 1..7) are command 0x00's bits [23:17]; when they change, the gateware (i2c_bus2.v) writes them to the
// expander's output latch (register 0x0a) and sets its pins to outputs. With no relay on, the six low-pass filters
// are bypassed and the receive high-pass filter is out.
//   pin 1  LPF 160 m          pin 4  LPF 30/20 m        pin 7  RX HPF: ~3 MHz (1.9 MHz 14 dB under 3.5 MHz in the
//   pin 2  LPF 80 m           pin 5  LPF 17/15 m               HL2 factory test's FILTER_HPF), for medium-wave
//   pin 3  LPF 60/40 m        pin 6  LPF 12/10 m               broadcast overload
// Several low-pass filters at once are in series. The rest of command 0x00 stays 0: bit 11 would put band volts on
// the fan output, bit 12 would turn off the power supply's sync clock, bit 13 is the expander's GP7.
#define FILTER_HPF 0x40
struct filter_name { char const *name; uint8_t bits; };
static struct filter_name const Filter_names[] = {
  { "none", 0 }, { "off", 0 }, { "bypass", 0 },
  { "hpf", FILTER_HPF },
  { "lpf160", 0x01 }, { "lpf80", 0x02 }, { "lpf60", 0x04 }, { "lpf40", 0x04 }, { "lpf30", 0x08 }, { "lpf20", 0x08 },
  { "lpf17", 0x10 }, { "lpf15", 0x10 }, { "lpf12", 0x20 }, { "lpf10", 0x20 },
  // the usual receive settings for the N2ADR board on an HL2, by band: the band's low-pass filter,
  // and the high-pass filter on every band above 160 m
  { "160m", 0x01 }, { "80m", 0x02 | FILTER_HPF }, { "60m", 0x04 | FILTER_HPF }, { "40m", 0x04 | FILTER_HPF },
  { "30m", 0x08 | FILTER_HPF }, { "20m", 0x08 | FILTER_HPF }, { "17m", 0x10 | FILTER_HPF }, { "15m", 0x10 | FILTER_HPF },
  { "12m", 0x20 | FILTER_HPF }, { "10m", 0x20 | FILTER_HPF },
  // and for the broadcast bands: the high-pass filter alone
  { "120m", FILTER_HPF }, { "90m", FILTER_HPF }, { "61m", FILTER_HPF }, { "49m", FILTER_HPF }, { "41m", FILTER_HPF },
  { "31m", FILTER_HPF }, { "25m", FILTER_HPF }, { "22m", FILTER_HPF }, { "19m", FILTER_HPF }, { "16m", FILTER_HPF },
  { "14m", FILTER_HPF }, { "13m", FILTER_HPF }, { "11m", FILTER_HPF },
};

// "hpf", "10m", "lpf40 + hpf", "0x60": names and numbers joined by +, commas or spaces, ORed together. -1 if not valid.
static int parse_filter(char const *s){
  char buf[256];
  strlcpy(buf,s,sizeof buf);
  int bits = 0;
  char *save = NULL;
  for(char *t = strtok_r(buf,"+, \t",&save); t != NULL; t = strtok_r(NULL,"+, \t",&save)){
    bool found = false;
    for(size_t i = 0; i < sizeof Filter_names / sizeof Filter_names[0] && !found; i++){
      if(strcasecmp(t,Filter_names[i].name) == 0){
        bits |= Filter_names[i].bits;
        found = true;
      }
    }
    if(!found){
      char *end = NULL;
      unsigned long const v = strtoul(t,&end,0);
      if(end == t || *end != '\0' || v > 0x7f)
        return -1;
      bits |= (int)v;
    }
  }
  return bits;
}

// what the setting does, for the log: "LPF 12/10 m + HPF"
static char const *filter_text(uint8_t bits,char *buf,size_t n){
  static char const *Pins[] = { "LPF 160 m", "LPF 80 m", "LPF 60/40 m", "LPF 30/20 m", "LPF 17/15 m", "LPF 12/10 m",
                                "HPF" };
  buf[0] = '\0';
  for(int i = 0; i < 7; i++){
    if(bits & (1 << i)){
      if(buf[0] != '\0')
        strlcat(buf," + ",n);
      strlcat(buf,Pins[i],n);
    }
  }
  if(buf[0] == '\0')
    strlcpy(buf,"none (all bypassed)",n);
  return buf;
}

// the expander's output latch, through the gateware's I2C read (bus 2, address 0x20, register 0x0a). Nothing on the
// bus reads as 0xff, which a setting never is (GP7 stays 0).
static bool filter_read(struct hl2 *sdr,uint8_t *v){
  struct reply r;
  if(!command(sdr,0x3d,0x07u << 24 | 0xa0u << 16 | 0x0au << 8,&r))
    return false;
  *v = (uint8_t)(r.response & 0xff);
  return true;
}

// a direct write to the expander (bus 2, address 0x20)
static bool filter_reg_write(struct hl2 *sdr,uint8_t reg,uint8_t v){
  bool const ok = command(sdr,0x3d,0x06u << 24 | 0xa0u << 16 | (uint32_t)reg << 8 | v,NULL);
  usleep(2000);
  return ok;
}

// sets the relays and, when a filter is wanted, reads them back. The radio answers command 0x00 before its I2C write is
// done and drops a command that arrives during it, so 2 ms before the read (as the clock chip's writes). The gateware
// only writes the expander when command 0x00's bits change, so if the relays read wrong after it (something wrote the
// expander directly), the latch and the pin directions are written directly.
static void filter_apply(struct hl2 *sdr){
  char text[128];
  if(sdr->filter_board == FB_ABSENT)
    return;
  for(int t = 0; t < 3; t++){
    bool sent;
    if(t == 0){
      sent = command(sdr,0x00,(uint32_t)sdr->filter << 17,NULL);
      usleep(2000);
    } else {
      sent = filter_reg_write(sdr,0x0a,sdr->filter) && filter_reg_write(sdr,0x00,0x00);   // OLAT, then IODIR: outputs
    }
    if(!sent)
      continue;
    if(sdr->filter == 0 && sdr->filter_board == FB_UNKNOWN)
      return;                           // (nothing asked for: no need to look for the board)
    uint8_t v = 0;
    if(!filter_read(sdr,&v))
      continue;
    if(v == 0xff){
      fprintf(stderr,"hl2: filter board: nothing answers at I2C 0x20 on bus 2 (no N2ADR board?): filter %s not set\n",
              filter_text(sdr->filter,text,sizeof text));
      sdr->filter_board = FB_ABSENT;
      return;
    }
    if(v == sdr->filter){
      if(sdr->filter_board != FB_OK)
        fprintf(stderr,"hl2: filter board: %s\n",filter_text(sdr->filter,text,sizeof text));
      sdr->filter_board = FB_OK;
      return;
    }
    fprintf(stderr,"hl2: filter board: wrote 0x%02x, reads 0x%02x\n",sdr->filter,v);
  }
  fprintf(stderr,"hl2: filter board: %s not confirmed\n",filter_text(sdr->filter,text,sizeof text));
}

// once a minute: puts the relays back if something else changed them (another program, a radio restart)
static void filter_check(struct hl2 *sdr){
  uint8_t v = 0;
  if(sdr->filter_board != FB_OK || !filter_read(sdr,&v) || v == sdr->filter)
    return;
  fprintf(stderr,"hl2: filter board: reads 0x%02x instead of 0x%02x: setting it again\n",v,sdr->filter);
  sdr->filter_board = FB_UNKNOWN;
  filter_apply(sdr);
}

// ---------------------------------------------------------------------------------------------------- clock chip
// The ADC clock comes from the Versa 5P49V5923 (I2C 0x6a), normally from the 38.4 MHz crystal: VCO 2611.2 MHz,
// output divider 17. CL1 can replace the crystal: 10 MHz (VCO 2880 MHz, divider 18.75; hermeslite.py's
// enable_cl1_cl2_10mhz() sequence) or another HL2's 76.8 MHz (multiplier 34). CL2 can output 10 or 76.8 MHz from the
// same VCO. Nothing says whether the PLL locked, so the ADC tick rate is checked against the host's clock and the
// crystal settings (as read before any change, kept in a state file) are put back if it is off. As hl2relay's
// refclock.cpp.
static uint8_t const Versa_regs[] = { 0x10, 0x13, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x21, 0x22, 0x23, 0x24, 0x25, 0x2c,
                                      0x2d, 0x2e, 0x31, 0x32, 0x33, 0x34, 0x35, 0x3c, 0x3d, 0x3e, 0x3f, 0x62, 0x63 };
static uint8_t const Versa_factory[] = { 0x80, 0x00, 0x04, 0x40, 0x00, 0x00, 0x00, 0x81, 0x00, 0x00, 0x00, 0x00, 0x00,
                                         0x01, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5b, 0x00 };
#define NVERSA (sizeof Versa_regs)

static char const *ref_in_name(enum ref_in r){
  return r == REF_10M ? "10 MHz on CL1" : r == REF_76M ? "76.8 MHz on CL1" : "crystal";
}
static char const *ref_out_name(enum ref_out r){
  return r == OUT_10M ? "10 MHz" : r == OUT_76M ? "76.8 MHz" : "off";
}

static bool versa_write(struct hl2 *sdr,uint8_t reg,uint8_t v){
  return command(sdr,0x3c,0x06u << 24 | 0xeau << 16 | (uint32_t)reg << 8 | v,NULL);
}
static bool versa_read(struct hl2 *sdr,uint8_t reg,uint8_t *v){
  struct reply r;
  if(!command(sdr,0x3c,0x07u << 24 | 0xeau << 16 | (uint32_t)reg << 8,&r))
    return false;
  *v = (uint8_t)(r.response & 0xff);
  return true;
}

struct wr { uint8_t reg, v; };

// writes in order, each read back before the next (up to 3 tries), then reads each register back again. The radio
// answers a write at once, before its I2C transfer (~0.4 ms) is done, and drops a command that arrives while the
// transfer is still going: so 2 ms after each write before anything else.
static bool versa_seq(struct hl2 *sdr,struct wr const *w,int n,char const *what){
  for(int i = 0; i < n; i++){
    bool done = false;
    for(int t = 0; t < 3 && !done; t++){
      uint8_t v = 0;
      bool const sent = versa_write(sdr,w[i].reg,w[i].v);
      usleep(2000);
      done = sent && versa_read(sdr,w[i].reg,&v) && v == w[i].v;
    }
    if(!done){
      fprintf(stderr,"hl2: clock: %s: register 0x%02x did not take 0x%02x\n",what,w[i].reg,w[i].v);
      return false;
    }
  }
  for(int i = 0; i < n; i++){
    bool later = false;                 // only the last write of each register counts
    for(int j = i + 1; j < n; j++)
      later |= w[j].reg == w[i].reg;
    if(later)
      continue;
    uint8_t v = 0;
    if(!versa_read(sdr,w[i].reg,&v) || v != w[i].v){
      fprintf(stderr,"hl2: clock: %s: register 0x%02x reads 0x%02x, wrote 0x%02x\n",what,w[i].reg,v,w[i].v);
      return false;
    }
  }
  return true;
}

// output n's divider (1: the ADC, 2: CL2): a 12-bit integer and a 24-bit fraction
static int versa_divider(struct hl2 *sdr,struct wr *w,int out,double div){
  uint8_t const ri = out == 1 ? 0x2d : 0x3d, rf = out == 1 ? 0x22 : 0x32;
  unsigned const in = (unsigned)floor(div);
  uint32_t const fr = (uint32_t)llround((div - in) * 16777216.0);
  w[0] = (struct wr){ ri, (uint8_t)(in >> 4) };
  w[1] = (struct wr){ (uint8_t)(ri + 1), (uint8_t)((in & 0xf) << 4 | (sdr->base[ri + 1] & 0x0f)) };
  w[2] = (struct wr){ rf, (uint8_t)(fr >> 22) };
  w[3] = (struct wr){ (uint8_t)(rf + 1), (uint8_t)(fr >> 14) };
  w[4] = (struct wr){ (uint8_t)(rf + 2), (uint8_t)(fr >> 6) };
  w[5] = (struct wr){ (uint8_t)(rf + 3), (uint8_t)((fr & 0x3f) << 2 | (sdr->base[rf + 3] & 0x03)) };
  return 6;
}

static void save_baseline(struct hl2 *sdr){
  FILE *f = fopen(sdr->state_file,"w");
  if(f == NULL){
    fprintf(stderr,"hl2: clock: can't write %s: %s\n",sdr->state_file,strerror(errno));
    return;
  }
  fprintf(f,"# hl2 (radiod): the Versa clock chip's registers on the crystal (reg value, hex)\n");
  for(size_t i = 0; i < NVERSA; i++)
    fprintf(f,"%02x %02x\n",Versa_regs[i],sdr->base[Versa_regs[i]]);
  fclose(f);
}

static bool load_baseline(struct hl2 *sdr){
  FILE *f = fopen(sdr->state_file,"r");
  if(f == NULL)
    return false;
  bool seen[256] = { false };
  uint8_t b[256];
  memcpy(b,sdr->base,sizeof b);
  char line[128];
  while(fgets(line,sizeof line,f) != NULL){
    unsigned r,v;
    if(line[0] != '#' && sscanf(line,"%x %x",&r,&v) == 2 && r < 256){
      b[r] = (uint8_t)v;
      seen[r] = true;
    }
  }
  fclose(f);
  for(size_t i = 0; i < NVERSA; i++)
    if(!seen[Versa_regs[i]])
      return false;
  memcpy(sdr->base,b,sizeof b);
  fprintf(stderr,"hl2: clock: using the crystal settings saved in %s\n",sdr->state_file);
  return true;
}

static bool clock_set_out(struct hl2 *sdr,enum ref_out out){
  struct wr w[16];
  int n = 0;
  if(out == OUT_OFF){
    w[n++] = (struct wr){ 0x63, sdr->base[0x63] };
    w[n++] = (struct wr){ 0x31, sdr->base[0x31] };
    w[n++] = (struct wr){ 0x62, sdr->base[0x62] };
  } else {
    // CMOS 3.3 V, divider 2 from the VCO (hermeslite.py enable_cl2_61p44() / the 10 MHz output)
    double const vco = sdr->cur_in == REF_10M ? 2880e6 : 2611.2e6;
    struct wr d[6];
    versa_divider(sdr,d,2,vco / 2 / (out == OUT_10M ? 10e6 : 76.8e6));
    w[n++] = (struct wr){ 0x62, 0x3b };
    w[n++] = (struct wr){ 0x2c, 0x00 };
    w[n++] = (struct wr){ 0x31, 0x81 };
    for(int i = 0; i < 6; i++)
      w[n++] = d[i];
    w[n++] = (struct wr){ 0x63, 0x01 };
  }
  sdr->cur_out = out;                   // (from here on: a failure part way must be undone)
  if(!versa_seq(sdr,w,n,"CL2"))
    return false;
  if(out == OUT_76M)
    command(sdr,0x39,0x08,NULL);        // the gateware's Versa sync reset: CL2 in step with CL1
  return true;
}

static bool clock_set_in(struct hl2 *sdr,enum ref_in in){
  struct wr w[24];
  int n = 0;
  if(sdr->cur_in != REF_CRYSTAL && in != sdr->cur_in){
    // back to the crystal: the multiplier first (the VCO goes low, never over its 2900 MHz), then divider 1, then
    // the input
    for(uint8_t r = 0x17; r <= 0x1b; r++)
      w[n++] = (struct wr){ r, sdr->base[r] };
    uint8_t const div1[] = { 0x2d, 0x2e, 0x22, 0x23, 0x24, 0x25 };
    for(size_t i = 0; i < sizeof div1; i++)
      w[n++] = (struct wr){ div1[i], sdr->base[div1[i]] };
    w[n++] = (struct wr){ 0x10, 0xc4 };
    w[n++] = (struct wr){ 0x21, sdr->base[0x21] };
    w[n++] = (struct wr){ 0x13, sdr->base[0x13] };
    w[n++] = (struct wr){ 0x10, sdr->base[0x10] };
    if(!versa_seq(sdr,w,n,"crystal"))
      return false;
    sdr->cur_in = REF_CRYSTAL;
    n = 0;
  }
  if(in == sdr->cur_in)
    return true;
  if(in == REF_10M){
    // hermeslite.py enable_cl1_cl2_10mhz(): CL1 in, divider 1 = 18.75, multiplier 288 (its low byte first)
    struct wr d[6];
    versa_divider(sdr,d,1,18.75);
    w[n++] = (struct wr){ 0x10, 0xc0 };
    w[n++] = (struct wr){ 0x13, 0x03 };
    w[n++] = (struct wr){ 0x10, 0x40 };
    for(int i = 0; i < 6; i++)
      w[n++] = d[i];
    w[n++] = (struct wr){ 0x19, 0x00 };
    w[n++] = (struct wr){ 0x1a, 0x00 };
    w[n++] = (struct wr){ 0x1b, 0x00 };
    w[n++] = (struct wr){ 0x18, 0x00 };
    w[n++] = (struct wr){ 0x17, 0x12 };
  } else if(in == REF_76M){
    // hermeslite.py enable_cl1_pll1(): multiplier 34, CL1 in
    w[n++] = (struct wr){ 0x17, 0x02 };
    w[n++] = (struct wr){ 0x18, 0x20 };
    w[n++] = (struct wr){ 0x10, 0xc0 };
    w[n++] = (struct wr){ 0x13, 0x03 };
    w[n++] = (struct wr){ 0x10, 0x40 };
  }
  sdr->cur_in = in;                     // (from here on: a failure part way must be undone by going back to the crystal)
  return versa_seq(sdr,w,n,ref_in_name(in));
}

static void rate_reset(struct hl2 *sdr);

static bool clock_restore(struct hl2 *sdr,char const *why){
  fprintf(stderr,"hl2: clock: back to the crystal (%s)\n",why);
  bool ok = sdr->cur_out == OUT_OFF || clock_set_out(sdr,OUT_OFF);
  ok = clock_set_in(sdr,REF_CRYSTAL) && ok;
  if(!ok){                              // whatever state it was in: the whole baseline
    struct wr w[NVERSA + 2];
    int n = 0;
    w[n++] = (struct wr){ 0x10, 0xc4 };
    for(size_t i = 0; i < NVERSA; i++)
      if(Versa_regs[i] != 0x10)
        w[n++] = (struct wr){ Versa_regs[i], sdr->base[Versa_regs[i]] };
    w[n++] = (struct wr){ 0x10, sdr->base[0x10] };
    ok = versa_seq(sdr,w,n,"crystal (all registers)");
    if(ok){
      sdr->cur_in = REF_CRYSTAL;
      sdr->cur_out = OUT_OFF;
    }
  }
  rate_reset(sdr);
  return ok;
}

// reads the chip: keeps its crystal settings as the baseline, or goes back to them
static bool clock_init(struct hl2 *sdr){
  uint8_t now[256] = { 0 };
  for(size_t i = 0; i < NVERSA; i++){
    sdr->base[Versa_regs[i]] = Versa_factory[i];
    if(!versa_read(sdr,Versa_regs[i],&now[Versa_regs[i]])){
      fprintf(stderr,"hl2: clock: can't read the clock chip (I2C)\n");
      return false;
    }
  }
  bool const crystal = now[0x10] == 0x80 && now[0x13] == 0x00 && now[0x17] == 0x04 && now[0x18] == 0x40 &&
    now[0x2d] == 0x01 && (now[0x2e] & 0xf0) == 0x10 && now[0x22] == 0;
  if(crystal){
    for(size_t i = 0; i < NVERSA; i++)
      sdr->base[Versa_regs[i]] = now[Versa_regs[i]];
    if(now[0x63])                       // (CL2 left on: the baseline is off)
      sdr->base[0x31] = 0x00;
    sdr->base[0x63] = 0x00;
    save_baseline(sdr);
    sdr->cur_in = REF_CRYSTAL;
    sdr->cur_out = now[0x63] ? OUT_76M : OUT_OFF;    // (whatever it is, it gets set)
    sdr->base_valid = true;
    return true;
  }
  if(!load_baseline(sdr))
    fprintf(stderr,"hl2: clock: the chip is not in its crystal settings and no saved baseline exists: "
            "using the HL2's defaults\n");
  sdr->base_valid = true;
  sdr->cur_in = now[0x17] == 0x12 ? REF_10M : REF_76M;
  sdr->cur_out = now[0x63] ? OUT_76M : OUT_OFF;
  return clock_restore(sdr,"found the clock chip off its crystal settings");
}

static void clock_fail(struct hl2 *sdr,double now,char const *why){
  fprintf(stderr,"hl2: clock: %s %s\n",ref_in_name(sdr->ref_in),why);
  clock_restore(sdr,"the external reference failed");
  if(sdr->ref_out != OUT_OFF)
    clock_set_out(sdr,sdr->ref_out);    // (CL2 from the crystal meanwhile)
  sdr->clk_state = CLK_FAILED;
  sdr->clk_retry = now + sdr->clk_backoff;
  fprintf(stderr,"hl2: clock: retrying in %.0f s\n",sdr->clk_backoff);
  sdr->clk_backoff = fmin(sdr->clk_backoff * 2,1800);
}

// sets the configured input and output (at start, and when retrying)
static void clock_apply(struct hl2 *sdr,double now){
  if(sdr->ref_in == sdr->cur_in && sdr->ref_out == sdr->cur_out && sdr->clk_state != CLK_FAILED)
    return;
  fprintf(stderr,"hl2: clock: input %s, CL2 output %s\n",ref_in_name(sdr->ref_in),ref_out_name(sdr->ref_out));
  enum ref_in const was = sdr->cur_in;
  bool ok = true;
  if(sdr->cur_out != OUT_OFF && sdr->ref_in != sdr->cur_in)
    ok = clock_set_out(sdr,OUT_OFF);    // (its divider follows the VCO)
  ok = ok && clock_set_in(sdr,sdr->ref_in);
  if(ok && sdr->cur_out != sdr->ref_out)
    ok = clock_set_out(sdr,sdr->ref_out);
  if(!ok){
    clock_fail(sdr,now,"(the clock chip's registers did not take the settings)");
    return;
  }
  if(sdr->ref_in != was)
    rate_reset(sdr);
  sdr->clk_state = sdr->ref_in == REF_CRYSTAL ? CLK_IDLE : CLK_VERIFY;
  sdr->clk_apply = now;
}

static double rate_recent(struct hl2 *sdr,double span_s);

// every second: an external reference must give 76.8 MHz (300 ppm) a few seconds after the switch, and keep it
static void clock_supervise(struct hl2 *sdr,double now,double data_age){
  if(sdr->clk_state == CLK_FAILED){
    if(now >= sdr->clk_retry){
      sdr->clk_state = CLK_IDLE;
      clock_apply(sdr,now);
    }
    return;
  }
  if(sdr->clk_state != CLK_VERIFY && sdr->clk_state != CLK_LOCKED)
    return;
  if(data_age > 3 && now - sdr->clk_apply > 3){
    clock_fail(sdr,now,"stopped the radio's data (no ADC clock?)");
    return;
  }
  if(now - sdr->clk_check >= 10){
    // the gateware's own lost-clock fallback rewrites the chip to the crystal (0x10 = 0x80, 0x13 = 0x00,
    // multiplier 68). From 76.8 MHz on CL1 its divider 17 still gives 76.8 MHz, so the rate check can't see it.
    sdr->clk_check = now;
    uint8_t r10 = 0, r13 = 0, r17 = 0;
    if(versa_read(sdr,0x10,&r10) && versa_read(sdr,0x13,&r13) && versa_read(sdr,0x17,&r17) &&
       !(r10 == 0x40 && r13 == 0x03 && r17 == (sdr->cur_in == REF_10M ? 0x12 : 0x02))){
      char why[96];
      snprintf(why,sizeof why,"was dropped by the clock chip (0x10 %02x, 0x13 %02x, 0x17 %02x: %s)",r10,r13,r17,
               r13 == 0x00 ? "the gateware's lost-clock fallback" : "unexpected settings");
      clock_fail(sdr,now,why);
      return;
    }
  }
  if(sdr->clk_state == CLK_VERIFY){
    if(now - sdr->clk_apply < 7)
      return;
    double const r = rate_recent(sdr,5);
    if(r <= 0){
      if(now - sdr->clk_apply > 20)
        clock_fail(sdr,now,"could not be checked (no data from the radio)");
      return;
    }
    sdr->clk_ppm = (r / ADC_HZ - 1) * 1e6;
    if(fabs(sdr->clk_ppm) > 300){
      char why[96];
      snprintf(why,sizeof why,"gives an ADC clock of %.6f MHz",r / 1e6);
      clock_fail(sdr,now,why);
      return;
    }
    sdr->clk_state = CLK_LOCKED;
    sdr->clk_backoff = 60;
    fprintf(stderr,"hl2: clock: %s locked (%+.1f ppm against the host's clock)\n",ref_in_name(sdr->cur_in),
            sdr->clk_ppm);
    return;
  }
  double const r = rate_recent(sdr,10);
  if(r > 0){
    sdr->clk_ppm = (r / ADC_HZ - 1) * 1e6;
    if(fabs(sdr->clk_ppm) > 500){
      char why[96];
      snprintf(why,sizeof why,"lost? the ADC clock reads %.6f MHz",r / 1e6);
      clock_fail(sdr,now,why);
    }
  }
}

// ---------------------------------------------------------------------------------------------------- clock rate
// The least-delayed datagram of each second gives a (tick, arrival) pair; a least-squares line through them, after
// dropping the late ones, gives the ADC clock's rate against the host's (NTP- or GPS-disciplined) clock.
static void rate_reset(struct hl2 *sdr){
  pthread_mutex_lock(&sdr->rate_mutex);
  sdr->nrate = 0;
  sdr->rate0 = 0;
  sdr->rate_have = false;
  pthread_mutex_unlock(&sdr->rate_mutex);
}

// (processing thread) one datagram
static inline void rate_note(struct hl2 *sdr,uint64_t tick,int64_t arrival_ns){
  int64_t const sec = arrival_ns / 1000000000LL;
  double const off = (double)arrival_ns - (double)tick * (1e9 / ADC_HZ);
  if(sdr->rate_have && sec == sdr->rate_sec){
    if(off < sdr->rate_off){
      sdr->rate_off = off;
      sdr->rate_tick = tick;
      sdr->rate_ns = arrival_ns;
    }
    return;
  }
  if(sdr->rate_have){
    pthread_mutex_lock(&sdr->rate_mutex);
    int const k = (sdr->rate0 + sdr->nrate) % RATE_POINTS;
    sdr->rate_pt[k].tick = sdr->rate_tick;
    sdr->rate_pt[k].ns = sdr->rate_ns;
    if(sdr->nrate < RATE_POINTS)
      sdr->nrate++;
    else
      sdr->rate0 = (sdr->rate0 + 1) % RATE_POINTS;
    pthread_mutex_unlock(&sdr->rate_mutex);
  }
  sdr->rate_have = true;
  sdr->rate_sec = sec;
  sdr->rate_off = off;
  sdr->rate_tick = tick;
  sdr->rate_ns = arrival_ns;
}

// the ADC clock's rate over the last span_s seconds (0: all kept), Hz; 0 when not known
static double rate_recent(struct hl2 *sdr,double span_s){
  static int64_t t[RATE_POINTS];
  static double x[RATE_POINTS], y[RATE_POINTS];   // (control thread only)
  pthread_mutex_lock(&sdr->rate_mutex);
  int n = 0;
  int64_t const last = sdr->nrate ? sdr->rate_pt[(sdr->rate0 + sdr->nrate - 1) % RATE_POINTS].ns : 0;
  uint64_t tick0 = 0;
  int64_t ns0 = 0;
  for(int i = 0; i < sdr->nrate; i++){
    int const k = (sdr->rate0 + i) % RATE_POINTS;
    if(span_s > 0 && last - sdr->rate_pt[k].ns > (int64_t)(span_s * 1e9))
      continue;
    if(n == 0){
      tick0 = sdr->rate_pt[k].tick;
      ns0 = sdr->rate_pt[k].ns;
    }
    x[n] = (double)(sdr->rate_pt[k].tick - tick0) / ADC_HZ;      // s, by the ADC clock
    t[n] = sdr->rate_pt[k].ns - ns0;
    n++;
  }
  pthread_mutex_unlock(&sdr->rate_mutex);
  if(n < 4)
    return 0;
  bool use[RATE_POINTS];
  for(int i = 0; i < n; i++){
    y[i] = t[i] * 1e-9;                                           // s, by the host's clock
    use[i] = true;
  }
  double a = 0,b = 1;
  for(int pass = 0; pass < 2; pass++){
    double sx = 0,sy = 0,sxx = 0,sxy = 0;
    int m = 0;
    for(int i = 0; i < n; i++)
      if(use[i]){
        sx += x[i]; sy += y[i]; sxx += x[i] * x[i]; sxy += x[i] * y[i]; m++;
      }
    double const d = m * sxx - sx * sx;
    if(m < 4 || d <= 0)
      return 0;
    b = (m * sxy - sx * sy) / d;
    a = (sy - b * sx) / m;
    // drop the late ones (more than 200 us above the line): network or scheduling delay
    for(int i = 0; i < n; i++)
      use[i] = y[i] - (a + b * x[i]) < 200e-6;
  }
  if(x[n - 1] - x[0] < 0.8 * fmin(span_s > 0 ? span_s : 1e9,4))
    return 0;
  return ADC_HZ / b;                    // ticks per host second
}

// ---------------------------------------------------------------------------------------------------- AGC
static double peak_dbfs(unsigned pk){
  return 20 * log10((pk < 1 ? 1 : pk) / 2047.0);
}

static int cmp_double(void const *a,void const *b){
  double const x = *(double const *)a, y = *(double const *)b;
  return x < y ? -1 : x > y;
}
static double percentile(double *v,int n,double q){
  if(n == 0)
    return -200;
  qsort(v,n,sizeof *v,cmp_double);
  int k = (int)floor(q * (n - 1) + 0.5);
  return v[k];
}

static int agc_change(struct agc *a,int ng,char const *why){
  if(ng < a->min_db)
    ng = a->min_db;
  if(ng > a->max_db)
    ng = a->max_db;
  if(ng != a->gain)
    fprintf(stderr,"hl2: AGC: LNA %d -> %d dB: %s\n",a->gain,ng,why);
  return ng;
}

static void agc_applied(struct agc *a,int db,double now){
  if(db != a->gain)
    a->t_change = now;
  a->gain = db;
}

// every 100 ms: the gain to use from now on
static int agc_step(struct agc *a,struct agc_block const *b,double now){
  if(now >= a->ceil_until && a->ceiling != 99){
    fprintf(stderr,"hl2: AGC: ceiling %d dB lapsed\n",a->ceiling);
    a->ceiling = 99;
  }
  if(now - a->ceil_until > 2 * a->ceil_t)
    a->ceil_t = 0;                      // a quiet spell: the next ceiling starts short again
  if(!a->on || b->windows == 0)
    return a->gain;
  if(now - a->t_change < 0.15)
    return a->gain;                     // (the block that straddles a change mixes two gains)

  // history, input-referred
  int const k = (a->hist0 + a->nhist) % AGC_HIST;
  a->hist[k].t = now;
  a->hist[k].in_db = peak_dbfs(b->peak) - a->gain;
  a->hist[k].clip = b->clip_windows > 0;
  if(a->nhist < AGC_HIST)
    a->nhist++;
  else
    a->hist0 = (a->hist0 + 1) % AGC_HIST;
  if(b->clip_windows)
    a->last_clip = now;

  // clipped blocks: over the last 10 s at this gain, and over the raise's window
  int clip10 = 0, clipr = 0;
  for(int i = 0; i < a->nhist; i++){
    int const j = (a->hist0 + i) % AGC_HIST;
    if(!a->hist[j].clip)
      continue;
    double const age = now - a->hist[j].t;
    if(age <= 10 && a->hist[j].t > a->t_change)
      clip10++;
    if(age <= AGC_RAISE_S)
      clipr++;
  }

  // the block peaks over the last 30 s (input-referred)
  static double v[AGC_HIST];
  int n30 = 0;
  for(int i = 0; i < a->nhist; i++){
    int const j = (a->hist0 + i) % AGC_HIST;
    if(now - a->hist[j].t <= 30)
      v[n30++] = a->hist[j].in_db;
  }
  double const lvl90 = n30 >= 30 ? percentile(v,n30,0.9) + a->gain : 0;

  // too much clipping. Clipping counts against the budget only when the band itself is near full scale (its 90th
  // percentile within 8 dB of the target); with the band well under that, the clips are impulses (static crashes),
  // which a lower gain would not stop.
  int const sev_n = b->windows / 5 > 2 ? b->windows / 5 : 2;
  bool const severe = b->clip_windows >= sev_n;
  bool const over = clip10 > AGC_CLIP_BUDGET && lvl90 >= a->target - 8;
  if((severe || over) && now - a->t_attack >= 0.5){
    if(a->gain <= a->min_db){
      if(!a->warned_min)
        fprintf(stderr,"hl2: AGC: clipping at the lowest gain allowed (%d dB)\n",a->min_db);
      a->warned_min = true;
      return a->gain;
    }
    a->warned_min = false;
    int ceil = a->gain - 1;
    if(now - a->t_increase < 60 && a->gain_before_increase < ceil)
      ceil = a->gain_before_increase;   // that raise was a mistake
    bool const again = now < a->ceil_until + a->ceil_t;
    a->ceil_t = again && a->ceil_t > 0 ? fmin(2 * a->ceil_t,120) : 30;
    a->ceiling = now < a->ceil_until && a->ceiling < ceil ? a->ceiling : ceil;
    a->ceil_until = now + a->ceil_t;
    a->t_attack = now;
    char why[160];
    if(severe)
      snprintf(why,sizeof why,"heavy clipping (%d of %d windows, %u samples); ceiling %d dB for %.0f s",
               b->clip_windows,b->windows,b->clip_samples,a->ceiling,a->ceil_t);
    else
      snprintf(why,sizeof why,"clipping in %d blocks within 10 s; ceiling %d dB for %.0f s",clip10,a->ceiling,
               a->ceil_t);
    return agc_change(a,a->gain - (severe ? 12 : 3),why);
  }

  // pre-empt: most of the blocks close to full scale
  if(now - a->t_change >= 3 && now - a->t_attack >= 3){
    int n = 0;
    for(int i = 0; i < a->nhist; i++){
      int const j = (a->hist0 + i) % AGC_HIST;
      if(now - a->hist[j].t <= 3)
        v[n++] = a->hist[j].in_db + a->gain;
    }
    if(n >= 20){
      double const p50 = percentile(v,n,0.5);
      if(p50 > a->high && a->gain > a->min_db){
        a->t_attack = now;
        char why[96];
        snprintf(why,sizeof why,"peaks near full scale (%.1f dBFS, median over 3 s)",p50);
        return agc_change(a,a->gain - 3,why);
      }
    }
  }

  // raise: straight to the gain that brings the loudest blocks (the 99.5th percentile over the last 10 s,
  // input-referred, so it holds across changes) to agc-target, just under full scale: the ADC then clips only
  // occasionally
  if(now - a->t_change >= 2 && now - a->t_attack >= 2 && clipr <= AGC_CLIP_BUDGET){
    int n = 0;
    for(int i = 0; i < a->nhist; i++){
      int const j = (a->hist0 + i) % AGC_HIST;
      if(now - a->hist[j].t <= AGC_RAISE_S)
        v[n++] = a->hist[j].in_db;
    }
    if(n >= 30){
      double const top = percentile(v,n,AGC_TOP_Q) + a->gain;
      if(top < a->low){
        int lim = a->max_db;
        if(now < a->ceil_until && a->ceiling < lim){
          // the ceiling keeps the gain off the signals that clipped while they are about: above it only as far as
          // the loudest block of the last 10 s stays under agc-target
          double mx = v[0];
          for(int i = 1; i < n; i++)
            mx = fmax(mx,v[i]);
          int const clear = (int)floor(a->target - mx);
          lim = clear > a->ceiling ? clear : a->ceiling;
          if(lim > a->max_db)
            lim = a->max_db;
        }
        int const ng = a->gain + (int)floor(a->target - top);
        if(ng > a->gain && lim > a->gain){
          a->t_increase = now;
          a->gain_before_increase = a->gain;
          char why[128];
          snprintf(why,sizeof why,"level low (loudest blocks %.1f dBFS over %.0f s)",top,n * 0.1);
          return agc_change(a,ng < lim ? ng : lim,why);
        }
      }
    }
  }
  return a->gain;
}

// (processing thread) a new ADC status word, or a status window closed (window: the ADC tick crossed a multiple of
// 2^16). Windows are counted from the ticks, not from the status words: two windows in a row with the same peak and
// no clipping carry the same word. Clipped samples come from the word's running count, so none are missed.
static void meter_add(struct hl2 *sdr,uint32_t stat,bool window){
  unsigned const tot = stat >> 16, pk = stat & 0x7ff;
  pthread_mutex_lock(&sdr->meter_mutex);
  unsigned const d = sdr->meter_have ? (tot - sdr->meter_last_tot) & 0xffff : 0;
  sdr->meter_have = true;
  sdr->meter_last_tot = tot;
  if(window)
    sdr->meter.windows++;
  if(pk > sdr->meter.peak)
    sdr->meter.peak = pk;
  sdr->meter.clip_samples += d;
  if(d){
    sdr->meter.clip_windows++;
    sdr->clip_total += d;
  }
  if(pk > sdr->blk_peak)
    sdr->blk_peak = pk;
  pthread_mutex_unlock(&sdr->meter_mutex);
}

// ---------------------------------------------------------------------------------------------------- scaling
// wire sample -> radiod's input: the wire carries round(x 2^g / 2^(12-B)) of the 12-bit ADC sample x, and radiod
// wants A/D units times scale_AD() (which takes out the LNA gain and gaincal)
static void update_scale(struct hl2 *sdr){
  double const wire = ldexp(1.0,12 - sdr->bits - sdr->wbgain);
  atomic_store(&sdr->scale,(float)(scale_AD(sdr->frontend) * wire));
  sdr->wire_power = wire * wire;
}

// (agc_mutex held)
static void apply_gain(struct hl2 *sdr,int db,double now){
  if(set_lna(sdr,db)){
    agc_applied(&sdr->agc,db,now);
    sdr->frontend->rf_gain = db;
    update_scale(sdr);
  }
}

// ---------------------------------------------------------------------------------------------------- receive
#ifdef __linux__
static void *rx_thread(void *arg){
  struct hl2 * const sdr = arg;
  pthread_setname("hl2_rx");
  realtime(2 + HL2_PRIO);
  struct mmsghdr msgs[BATCH];
  struct iovec iov[BATCH];
  char cbuf[BATCH][64];
  static uint8_t scratch[BATCH][SLOT_BYTES];
  while(atomic_load(&sdr->state) == RUNNING || atomic_load(&sdr->state) == STARTING){
    uint64_t const head = atomic_load_explicit(&sdr->ring_head,memory_order_relaxed);
    uint64_t const tail = atomic_load_explicit(&sdr->ring_tail,memory_order_acquire);
    uint64_t const freeslots = RING_SLOTS - (head - tail);
    // contiguous free slots from head (the ring doesn't wrap inside a batch)
    uint64_t const to_end = RING_SLOTS - (head & (RING_SLOTS - 1));
    int n = (int)(freeslots < BATCH ? freeslots : BATCH);
    if((uint64_t)n > to_end)
      n = (int)to_end;
    bool const full = n == 0;
    if(full)
      n = BATCH;                        // drain into scratch: those are lost
    for(int i = 0; i < n; i++){
      iov[i].iov_base = full ? scratch[i] : sdr->ring + ((head + i) & (RING_SLOTS - 1)) * SLOT_BYTES;
      iov[i].iov_len = SLOT_BYTES;
      memset(&msgs[i].msg_hdr,0,sizeof msgs[i].msg_hdr);
      msgs[i].msg_hdr.msg_iov = &iov[i];
      msgs[i].msg_hdr.msg_iovlen = 1;
      msgs[i].msg_hdr.msg_control = cbuf[i];
      msgs[i].msg_hdr.msg_controllen = sizeof cbuf[i];
    }
    struct timespec timeout = { 0, 200000000 };
    int const got = recvmmsg(sdr->data_fd,msgs,n,MSG_WAITFORONE,&timeout);
    if(got <= 0){
      if(got < 0 && errno != EAGAIN && errno != EINTR && errno != EWOULDBLOCK)
        msleep(10);
      continue;
    }
    int64_t const now = real_ns();
    if(full){
      atomic_fetch_add(&sdr->ring_full,got);
      continue;
    }
    for(int i = 0; i < got; i++){
      uint64_t const k = (head + i) & (RING_SLOTS - 1);
      int64_t ns = now;
      for(struct cmsghdr *c = CMSG_FIRSTHDR(&msgs[i].msg_hdr); c != NULL; c = CMSG_NXTHDR(&msgs[i].msg_hdr,c))
        if(c->cmsg_level == SOL_SOCKET && c->cmsg_type == SO_TIMESTAMPNS){
          struct timespec ts;
          memcpy(&ts,CMSG_DATA(c),sizeof ts);
          ns = (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
        }
      sdr->ring_len[k] = (uint16_t)(msgs[i].msg_len > SLOT_BYTES ? 0 : msgs[i].msg_len);
      sdr->ring_ns[k] = ns;
    }
    atomic_store_explicit(&sdr->ring_head,head + got,memory_order_release);
    // Let some datagrams collect: without this it wakes for every few, tens of thousands of times a second. The kernel
    // stamps each as it arrives, so their times stay right. After a full read, straight on.
    if(got < BATCH)
      usleep(COLLECT_US);
  }
  return NULL;
}
#else
// (macOS, for testing: one datagram per call)
static void *rx_thread(void *arg){
  struct hl2 * const sdr = arg;
  pthread_setname("hl2_rx");
  realtime(2 + HL2_PRIO);
  static uint8_t scratch[SLOT_BYTES];
  while(atomic_load(&sdr->state) == RUNNING || atomic_load(&sdr->state) == STARTING){
    uint64_t const head = atomic_load_explicit(&sdr->ring_head,memory_order_relaxed);
    uint64_t const tail = atomic_load_explicit(&sdr->ring_tail,memory_order_acquire);
    bool const full = head - tail >= RING_SLOTS;
    uint64_t const k = head & (RING_SLOTS - 1);
    struct iovec iov = { full ? scratch : sdr->ring + k * SLOT_BYTES, SLOT_BYTES };
    char cbuf[64];
    struct msghdr m = { 0 };
    m.msg_iov = &iov;
    m.msg_iovlen = 1;
    m.msg_control = cbuf;
    m.msg_controllen = sizeof cbuf;
    ssize_t const got = recvmsg(sdr->data_fd,&m,0);
    if(got <= 0)
      continue;
    if(full){
      atomic_fetch_add(&sdr->ring_full,1);
      continue;
    }
    int64_t ns = real_ns();
    for(struct cmsghdr *c = CMSG_FIRSTHDR(&m); c != NULL; c = CMSG_NXTHDR(&m,c))
      if(c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_TIMESTAMP){
        struct timeval tv;
        memcpy(&tv,CMSG_DATA(c),sizeof tv);
        ns = (int64_t)tv.tv_sec * 1000000000LL + tv.tv_usec * 1000LL;
      }
    sdr->ring_len[k] = (uint16_t)(got > SLOT_BYTES ? 0 : got);
    sdr->ring_ns[k] = ns;
    atomic_store_explicit(&sdr->ring_head,head + 1,memory_order_release);
  }
  return NULL;
}
#endif

// ---------------------------------------------------------------------------------------------------- processing
// The ADC's DC offset. The AD9866 sits off zero by an amount that grows with the LNA gain (on one radio: -13 of
// +-2048 at -12 dB, -164 at +48 dB, steady over time), which would be a spike at 0 Hz up to 20 dB above the band and
// most of the input power on a quiet input. It is taken out of the samples and the power: the running mean of the
// blocks' means (one per datagram, so nothing per sample but a subtraction), with a time constant of DC_ALPHA^-1
// blocks (~14 ms), so it follows the LNA's changes at once. Clips are still counted on the raw samples: the ADC's
// range is what it is.
#define DC_ALPHA (1.0 / 1024)

// unpacks one block of B-bit samples (MSB first in little-endian 32-bit words) into out[], less `off` (the DC offset
// times scale), adding their energy and sum (raw, wire units)
static inline __attribute__((always_inline))
int unpack(float * restrict out,uint8_t const * restrict p,int nw,int const B,float scale,float off,uint64_t *energy,
           int64_t *sum){
  uint64_t acc = 0;                     // valid bits at the top
  int nb = 0, k = 0, clips = 0;
  int32_t const mx = (1 << (B - 1)) - 1, mn = -(1 << (B - 1));
  uint64_t e = 0;
  int64_t sm = 0;
  for(int i = 0; i < nw; i++){
    acc |= (uint64_t)le32(p + 4 * i) << (32 - nb);
    nb += 32;
    while(nb >= B){
      int32_t const s = (int32_t)((int64_t)acc >> (64 - B));
      acc <<= B;
      nb -= B;
      e += (uint64_t)((int64_t)s * s);
      sm += s;
      clips += (s >= mx) | (s <= mn);
      out[k++] = (float)s * scale - off;
    }
  }
  *energy += e;
  *sum += sm;
  return clips;
}

static int unpack_any(float *out,uint8_t const *p,int nw,int B,float scale,float off,uint64_t *energy,int64_t *sum){
  switch(B){
  case 12: return unpack(out,p,nw,12,scale,off,energy,sum);
  case 11: return unpack(out,p,nw,11,scale,off,energy,sum);
  case 10: return unpack(out,p,nw,10,scale,off,energy,sum);
  default: return unpack(out,p,nw,8,scale,off,energy,sum);
  }
}

// (processing thread) one block's n samples into out[], less the DC offset (DC_ALPHA), which it then follows; *ac:
// their energy without it (wire units^2). Returns the clipped samples.
static int samples_in(struct hl2 *sdr,float *out,uint8_t const *p,int nw,int n,double *ac){
  uint64_t energy = 0;
  int64_t sum = 0;
  float const scale = atomic_load_explicit(&sdr->scale,memory_order_relaxed);
  double const dc = sdr->dc;
  int const clips = unpack_any(out,p,nw,sdr->bits,scale,(float)(dc * scale),&energy,&sum);
  double const mean = (double)sum / n;
  if(!sdr->have_dc){
    sdr->dc = mean;
    sdr->have_dc = true;
  } else
    sdr->dc += DC_ALPHA * (mean - sdr->dc);
  *ac = fmax(0,(double)energy - 2 * dc * (double)sum + (double)n * dc * dc);   // sum (s - dc)^2
  return clips;
}

// count zeros into radiod's input (lost blocks): keeps every later sample at its right time
static void write_zeros(struct frontend *frontend,uint64_t count){
  while(count > 0){
    int const n = count > 65536 ? 65536 : (int)count;
    memset(frontend->in.input_write_pointer.r,0,n * sizeof(float));
    write_rfilter(&frontend->in,NULL,n);
    frontend->samples += n;
    count -= n;
  }
}

static void log_limited(uint64_t *logged,uint64_t count,char const *fmt,...) __attribute__((format(printf,3,4)));
static void log_limited(uint64_t *logged,uint64_t count,char const *fmt,...){
  // the first few, then every 10th, 100th, ...
  if(count <= 5 || (count % 10 == 0 && count <= 100) || count % 1000 == 0){
    va_list ap;
    va_start(ap,fmt);
    vfprintf(stderr,fmt,ap);
    va_end(ap);
  }
  *logged = count;
}

// one datagram from the radio
static void process(struct hl2 *sdr,uint8_t const *d,int n,int64_t arrival_ns){
  struct frontend * const frontend = sdr->frontend;
  if(n >= 0x24 && d[0] == 0xef && d[1] == 0xfe){
    // a discovery reply: while it streams, the radio answers a discovery to port 1024 here
    struct reply r;
    if(parse_reply(d,n,&r))
      sdr->temperature = r.temperature;
    return;
  }
  // KOD1 header, HLW1 frame
  if(n < 36 || memcmp(d,"KOD1",4) != 0 || memcmp(d + 12,"HLW1",4) != 0){
    if(n >= 16 && memcmp(d,"KOD1",4) == 0 && memcmp(d + 12,"KOW2",4) == 0)
      return;                           // (DDC data from before the switch to wideband)
    uint64_t const c = atomic_fetch_add(&sdr->bad,1) + 1;
    log_limited(&sdr->bad_logged,c,"hl2: not a wideband datagram (%d bytes; %" PRIu64 " so far)\n",n,c);
    return;
  }
  int const bits = d[26], flags = d[27];
  uint32_t const nw = le32(d + 32);
  if(bits != sdr->bits || nw != (uint32_t)sdr->block_words || n != 36 + 4 * (int)nw || !(flags & 2) ||
     (d[10] | d[11] << 8) != 24 + 4 * (int)nw){
    uint64_t const c = atomic_fetch_add(&sdr->bad,1) + 1;
    log_limited(&sdr->bad_logged,c,"hl2: malformed wideband datagram (%d bytes, %d bits, %u words; %" PRIu64
                " so far)\n",n,bits,nw,c);
    return;
  }
  uint64_t const t48 = (uint64_t)le32(d + 20) | (uint64_t)(d[24] | d[25] << 8) << 32;
  if(flags & 1)
    atomic_fetch_add(&sdr->radio_drops,1);

  // where this block goes: the ticks say how many samples are missing
  uint64_t const bs = (uint64_t)sdr->block_samples;
  uint64_t tick;
  if(!sdr->have_tick){
    tick = t48;
    sdr->have_tick = true;
    sdr->discontinuity = true;
  } else {
    int64_t const delta = (int64_t)((t48 - sdr->next_tick) << 16) >> 16;    // (48-bit wrap)
    tick = sdr->next_tick + (uint64_t)delta;
    if(delta < 0 && delta > -(int64_t)(10 * ADC_HZ)){
      atomic_fetch_add(&sdr->stale,1);  // a block from the past (duplicated, reordered): already filled
      return;
    }
    if(delta != 0){
      bool const plausible = delta > 0 && delta <= (int64_t)ADC_HZ && (uint64_t)delta % bs == 0;
      if(!plausible){
        // a damaged header, or the radio restarted: believe it only when the next block follows on from it
        uint64_t const cand_after = t48 + bs;
        if(sdr->have_cand && ((sdr->cand_next ^ t48) & 0xffffffffffffULL) == 0){
          fprintf(stderr,"hl2: the radio's sample count jumped by %+" PRId64 " samples: restarting the stream "
                  "timing\n",delta);
          atomic_fetch_add(&sdr->resyncs,1);
          sdr->discontinuity = true;
          sdr->have_cand = false;
          tick = t48;
          rate_reset(sdr);
        } else {
          sdr->have_cand = true;
          sdr->cand_next = cand_after & 0xffffffffffffULL;
          atomic_fetch_add(&sdr->bad,1);
          return;
        }
      } else {
        uint64_t const g = atomic_fetch_add(&sdr->gaps,1) + 1;
        atomic_fetch_add(&sdr->lost_samples,(uint64_t)delta);
        log_limited(&sdr->gaps_logged,g,"hl2: %" PRId64 " samples (%.2f ms) lost%s, filled with zeros (%" PRIu64
                    " gaps so far)\n",delta,delta / ADC_HZ * 1e3,(flags & 1) ? " in the radio (its buffer was full)"
                    : "",g);
        write_zeros(frontend,(uint64_t)delta);
      }
    }
  }
  sdr->have_cand = false;
  sdr->next_tick = tick + bs;

  // the samples
  double ac;
  int const clips = samples_in(sdr,frontend->in.input_write_pointer.r,d + 36,(int)nw,(int)bs,&ac);
  if(clips){
    frontend->overranges += clips;
    frontend->samp_since_over = 0;
  } else
    frontend->samp_since_over += bs;
  frontend->if_power += sdr->power_smooth * (ac * sdr->wire_power / bs - frontend->if_power);
  frontend->samples += bs;
  write_rfilter(&frontend->in,NULL,(int)bs);

  // the ADC status, the capture time, the clock rate
  uint32_t const st = le32(d + 16);
  bool const window = ((tick + bs) >> 16) != (tick >> 16);     // a status window closed within this block
  if(st != sdr->last_stat || window){
    sdr->last_stat = st;
    meter_add(sdr,st,window);
  }
  // this block's last sample was taken (bs - 1) / samprate before ...; capture_note() wants arrival and the count
  if(capture_note != NULL)
    capture_note(frontend,arrival_ns - (int64_t)sdr->latency_ns,frontend->samples,sdr->discontinuity);
  sdr->discontinuity = false;
  rate_note(sdr,tick + bs,arrival_ns);
  atomic_store(&sdr->last_rx_mono,mono_ns());
}

static void *proc_thread(void *arg){
  struct hl2 * const sdr = arg;
  pthread_setname("proc_hl2");
  realtime(2 + HL2_PRIO);
  stick_core();
  while(atomic_load(&sdr->state) == RUNNING || atomic_load(&sdr->state) == STARTING){
    uint64_t const tail = atomic_load_explicit(&sdr->ring_tail,memory_order_relaxed);
    uint64_t const head = atomic_load_explicit(&sdr->ring_head,memory_order_acquire);
    if(head == tail){
      usleep(200);
      continue;
    }
    for(uint64_t i = tail; i != head; i++){
      uint64_t const k = i & (RING_SLOTS - 1);
      process(sdr,sdr->ring + k * SLOT_BYTES,sdr->ring_len[k],sdr->ring_ns[k]);
    }
    atomic_fetch_add(&sdr->datagrams,head - tail);
    atomic_store_explicit(&sdr->ring_tail,head,memory_order_release);
  }
  return NULL;
}

// ---------------------------------------------------------------------------------------------------- control
// (re)starts the stream: stop, wideband on, LNA, start (the start from the data socket makes it the destination)
static bool stream_start(struct hl2 *sdr){
  run_cmd(sdr,false);
  msleep(50);
  bool ok = set_wideband(sdr,true);
  pthread_mutex_lock(&sdr->agc_mutex);
  ok = ok && set_lna(sdr,sdr->agc.gain);
  pthread_mutex_unlock(&sdr->agc_mutex);
  if(!ok)
    return false;
  filter_apply(sdr);                    // (again after a restart: the radio may have been power cycled)
  sdr->have_tick = false;               // (the processing thread: a new stream; harmless if it races a datagram)
  sdr->have_dc = false;
  run_cmd(sdr,true);
  keepalive(sdr);
  return true;
}

static void stream_stop(struct hl2 *sdr){
  run_cmd(sdr,false);
  msleep(20);
  set_wideband(sdr,false);
}

static void *ctl_thread(void *arg){
  struct hl2 * const sdr = arg;
  pthread_setname("hl2_ctl");
  double t_sec = mono(), t_status = t_sec, t_summary = t_sec, t_restart = 0, restart_wait = 1;
  unsigned n_sec = 0;
  uint64_t last_gaps = 0, last_lost = 0, last_drops = 0, last_dg = 0, last_bad = 0, last_full = 0;
  while(atomic_load(&sdr->state) == RUNNING || atomic_load(&sdr->state) == STARTING){
    msleep(100);
    double const now = mono();

    // the ADC status: AGC
    pthread_mutex_lock(&sdr->meter_mutex);
    struct agc_block const b = sdr->meter;
    memset(&sdr->meter,0,sizeof sdr->meter);
    unsigned const bp = sdr->blk_peak;
    sdr->blk_peak = 0;
    pthread_mutex_unlock(&sdr->meter_mutex);
    sdr->peaks[sdr->npeaks++ % 10] = bp;
    if(b.windows){
      sdr->sum_blocks++;
      sdr->sum_hot += b.peak >= ADC_75;
      sdr->sum_clip += b.clip_windows > 0;
      sdr->sum_clip_samples += b.clip_samples;
    }
    pthread_mutex_lock(&sdr->agc_mutex);
    int const g = agc_step(&sdr->agc,&b,now);
    if(g != sdr->agc.gain)
      apply_gain(sdr,g,now);
    sdr->frontend->rf_agc = sdr->agc.on;
    int const lna = sdr->agc.gain;
    bool const agc_on = sdr->agc.on;
    pthread_mutex_unlock(&sdr->agc_mutex);

    if(now - t_sec < 1)
      continue;
    t_sec = now;

    // once a second: keepalive, data watchdog, clock supervision; every 10 s the temperature
    keepalive(sdr);
    if(++n_sec % 10 == 0)
      query_status(sdr);
    double const age = (mono_ns() - atomic_load(&sdr->last_rx_mono)) * 1e-9;
    if(age > 3 && now >= t_restart){
      fprintf(stderr,"hl2: no data from the radio for %.0f s: restarting the stream\n",age);
      atomic_fetch_add(&sdr->restarts,1);
      if(stream_start(sdr)){              // (its commands' replies say whether the radio is there)
        restart_wait = 1;
      } else {
        fprintf(stderr,"hl2: the radio does not answer (retrying in %.0f s)\n",restart_wait * 5);
        restart_wait = fmin(restart_wait * 2,12);
      }
      t_restart = now + 5 * restart_wait;
    }
    clock_supervise(sdr,now,age);

    // every 10 minutes: the ADC's level, as the radio's LEDs show it (D4: 75 % of full scale, D5: clipping)
    if(now - t_summary >= 600){
      t_summary = now;
      if(sdr->sum_blocks)
        fprintf(stderr,"hl2: ADC over 10 min: 75 %% in %.1f %% of the 100 ms blocks, clipping in %u (%" PRIu64
                " samples); LNA %d dB (%s)\n",100.0 * sdr->sum_hot / sdr->sum_blocks,sdr->sum_clip,
                sdr->sum_clip_samples,lna,agc_on ? "AGC" : "fixed");
      sdr->sum_blocks = sdr->sum_hot = sdr->sum_clip = 0;
      sdr->sum_clip_samples = 0;
    }

    // every minute: the filter relays, and a status line (when verbose, or when something went wrong)
    if(now - t_status >= 60){
      double const dt = now - t_status;
      t_status = now;
      filter_check(sdr);
      uint64_t const dg = atomic_load(&sdr->datagrams), gaps = atomic_load(&sdr->gaps),
        lost = atomic_load(&sdr->lost_samples), drops = atomic_load(&sdr->radio_drops),
        bad = atomic_load(&sdr->bad), full = atomic_load(&sdr->ring_full);
      bool const trouble = gaps != last_gaps || bad != last_bad || full != last_full;
      if(Verbose || trouble){
        unsigned pk = 0;
        for(int i = 0; i < 10; i++)
          if(sdr->peaks[i] > pk)
            pk = (unsigned)sdr->peaks[i];
        double const rate = rate_recent(sdr,0);
        char ratebuf[64] = "measuring";
        if(rate > 0)
          snprintf(ratebuf,sizeof ratebuf,"%+.2f ppm",(rate / ADC_HZ - 1) * 1e6);
        fprintf(stderr,"hl2: %.0f datagrams/s, %" PRIu64 " gaps (%.3f ms lost), %" PRIu64 " dropped in the radio, %"
                PRIu64 " malformed, %" PRIu64 " lost to a full ring; ADC peak %.1f dBFS, LNA %d dB (%s); "
                "%.1f C; ADC clock %s (%s)\n",
                (dg - last_dg) / dt,gaps - last_gaps,(lost - last_lost) / ADC_HZ * 1e3,drops - last_drops,
                bad - last_bad,full - last_full,peak_dbfs(pk),lna,agc_on ? "AGC" : "fixed",
                sdr->temperature,ratebuf,ref_in_name(sdr->cur_in));
      }
      last_dg = dg; last_gaps = gaps; last_lost = lost; last_drops = drops; last_bad = bad; last_full = full;
    }
  }
  return NULL;
}

// ---------------------------------------------------------------------------------------------------- sockets
static int udp_socket(int rcvbuf){
  int const fd = socket(AF_INET,SOCK_DGRAM,0);
  if(fd < 0)
    return -1;
  if(rcvbuf > 0){
#ifdef SO_RCVBUFFORCE
    if(setsockopt(fd,SOL_SOCKET,SO_RCVBUFFORCE,&rcvbuf,sizeof rcvbuf) < 0)
#endif
      for(int sz = rcvbuf; sz >= (1 << 20); sz /= 2)
        if(setsockopt(fd,SOL_SOCKET,SO_RCVBUF,&sz,sizeof sz) == 0)
          break;
    int on = 1;
#ifdef SO_TIMESTAMPNS
    setsockopt(fd,SOL_SOCKET,SO_TIMESTAMPNS,&on,sizeof on);
#else
    setsockopt(fd,SOL_SOCKET,SO_TIMESTAMP,&on,sizeof on);
#endif
  }
  struct sockaddr_in a = { 0 };
  a.sin_family = AF_INET;
  a.sin_addr.s_addr = htonl(INADDR_ANY);
  if(bind(fd,(struct sockaddr *)&a,sizeof a) < 0){
    close(fd);
    return -1;
  }
  return fd;
}

// finds the radio: the configured address, or the first HL2 that answers a broadcast
static bool find_radio(struct hl2 *sdr,struct reply *r){
  sdr->addr.sin_family = AF_INET;
  sdr->addr.sin_port = htons(1024);
  if(sdr->host[0] == '\0'){
    int on = 1;
    setsockopt(sdr->ctl_fd,SOL_SOCKET,SO_BROADCAST,&on,sizeof on);
    uint8_t pkt[63] = { 0xef, 0xfe, 0x02 };
    struct sockaddr_in b = sdr->addr;
    b.sin_addr.s_addr = htonl(INADDR_BROADCAST);
    for(int attempt = 0; attempt < 3; attempt++){
      sendto(sdr->ctl_fd,pkt,sizeof pkt,0,(struct sockaddr *)&b,sizeof b);
      double const end = mono() + 1.0;
      while(mono() < end){
        struct pollfd p = { sdr->ctl_fd, POLLIN, 0 };
        if(poll(&p,1,100) <= 0)
          continue;
        uint8_t d[128];
        struct sockaddr_in src;
        socklen_t sl = sizeof src;
        ssize_t const k = recvfrom(sdr->ctl_fd,d,sizeof d,0,(struct sockaddr *)&src,&sl);
        if(k > 0 && parse_reply(d,k,r)){
          sdr->addr.sin_addr = src.sin_addr;
          return true;
        }
      }
    }
    fprintf(stderr,"hl2: no HL2 answered a broadcast discovery (set address = in [%s])\n","hl2");
    return false;
  }
  struct addrinfo hints = { 0 }, *ai = NULL;
  hints.ai_family = AF_INET;
  hints.ai_socktype = SOCK_DGRAM;
  if(getaddrinfo(sdr->host,NULL,&hints,&ai) != 0 || ai == NULL){
    fprintf(stderr,"hl2: can't resolve %s\n",sdr->host);
    return false;
  }
  sdr->addr.sin_addr = ((struct sockaddr_in *)ai->ai_addr)->sin_addr;
  freeaddrinfo(ai);
  for(int attempt = 0; attempt < 5; attempt++){
    if(discover(sdr,r))
      return true;
    msleep(500);
  }
  fprintf(stderr,"hl2: no reply from %s (is it powered, on this network, and not streaming to other software?)\n",
          sdr->host);
  return false;
}

// ---------------------------------------------------------------------------------------------------- entry points
int hl2_setup(struct frontend * const frontend,dictionary const * const dictionary,char const * const section){
  assert(dictionary != NULL);
  {
    char const *device = config_getstring(dictionary,section,"device",section);
    if(strcasecmp(device,"hl2") != 0)
      return -1;
  }
  config_validate_section(stderr,dictionary,section,Hl2_keys,NULL);
  struct hl2 * const sdr = calloc(1,sizeof *sdr);
  assert(sdr != NULL);
  sdr->frontend = frontend;
  frontend->context = sdr;
  Hl2 = sdr;
  pthread_mutex_init(&sdr->cmd_mutex,NULL);
  pthread_mutex_init(&sdr->meter_mutex,NULL);
  pthread_mutex_init(&sdr->rate_mutex,NULL);
  pthread_mutex_init(&sdr->agc_mutex,NULL);

  // ---- configuration
  strlcpy(sdr->host,config_getstring(dictionary,section,"address",""),sizeof sdr->host);
  sdr->bits = config_getint(dictionary,section,"bits",12);
  if(sdr->bits != 8 && sdr->bits != 10 && sdr->bits != 11 && sdr->bits != 12){
    fprintf(stderr,"hl2: bits = %d: must be 8, 10, 11 or 12; using 12\n",sdr->bits);
    sdr->bits = 12;
  }
  sdr->wbgain = config_getint(dictionary,section,"wbgain",0);
  if(sdr->wbgain < 0 || sdr->wbgain > 7){
    fprintf(stderr,"hl2: wbgain = %d: must be 0..7; using 0\n",sdr->wbgain);
    sdr->wbgain = 0;
  }
  if(sdr->bits == 12)
    sdr->wbgain = 0;                    // (no room above 12 bits)
  sdr->block_samples = sdr->bits == 12 ? 896 : 1024;
  sdr->block_words = sdr->block_samples * sdr->bits / 32;
  sdr->latency_ns = config_getdouble(dictionary,section,"latency",25e-6) * 1e9;
  {
    // the crystal's true frequency (calibration), as UberSDR's calibration writes the RX888's (27 MHz there):
    // the ADC clock is twice it, and radiod's sample rate follows, so every channel's frequency comes out right
    sdr->ppm = 0;
    char const *p = config_getstring(dictionary,section,"reference",NULL);
    if(p != NULL){
      double const ref = parse_frequency(p,false);
      if(!(fabs(ref / XTAL_HZ - 1) <= 200e-6))
        fprintf(stderr,"hl2: reference = %s ignored: the HL2's crystal is 38.4 MHz (give its true frequency in Hz)\n",
                p);
      else
        sdr->ppm = (ref / XTAL_HZ - 1) * 1e6;
    }
  }
  sdr->rcvbuf_mb = config_getint(dictionary,section,"rcvbuf",64);
  {
    char const *p = config_getstring(dictionary,section,"filter","none");
    int const f = parse_filter(p);
    if(f < 0){
      fprintf(stderr,"hl2: filter = %s: give none, hpf, lpf160, lpf80, lpf60, lpf30, lpf17, lpf12, a band (160m..10m, "
              "120m..11m) or a number 0..0x7f, joined by +\n",p);
      return -1;
    }
    sdr->filter = (uint8_t)f;
  }
  sdr->ref_keep = config_getboolean(dictionary,section,"ref-keep",false);
  {
    char const *p = config_getstring(dictionary,section,"ref-in","crystal");
    if(strcasecmp(p,"10m") == 0 || strcmp(p,"10") == 0 || strcasecmp(p,"10mhz") == 0)
      sdr->ref_in = REF_10M;
    else if(strcasecmp(p,"76.8m") == 0 || strcmp(p,"76.8") == 0)
      sdr->ref_in = REF_76M;
    else if(strcasecmp(p,"crystal") == 0 || strcasecmp(p,"off") == 0 || strcasecmp(p,"internal") == 0)
      sdr->ref_in = REF_CRYSTAL;
    else {
      fprintf(stderr,"hl2: ref-in = %s: must be crystal, 10m or 76.8m\n",p);
      return -1;
    }
    p = config_getstring(dictionary,section,"ref-out","off");
    if(strcasecmp(p,"10m") == 0 || strcmp(p,"10") == 0)
      sdr->ref_out = OUT_10M;
    else if(strcasecmp(p,"76.8m") == 0 || strcmp(p,"76.8") == 0)
      sdr->ref_out = OUT_76M;
    else if(strcasecmp(p,"off") == 0)
      sdr->ref_out = OUT_OFF;
    else {
      fprintf(stderr,"hl2: ref-out = %s: must be off, 10m or 76.8m\n",p);
      return -1;
    }
  }
  {
    char const *dir = config_getstring(dictionary,section,"state-dir","/var/lib/ka9q-radio");
    snprintf(sdr->state_file,sizeof sdr->state_file,"%s/hl2-versa.txt",dir);   // (MAC added below)
  }
  {
    char const *p = config_getstring(dictionary,section,"samprate",NULL);
    if(p != NULL && fabs(parse_frequency(p,false) - ADC_HZ) > 1)
      fprintf(stderr,"hl2: samprate = %s ignored: the HL2's sample rate is 76.8 MHz\n",p);
  }

  // ---- the radio
  sdr->ctl_fd = udp_socket(0);
  sdr->data_fd = udp_socket(sdr->rcvbuf_mb << 20);
  if(sdr->ctl_fd < 0 || sdr->data_fd < 0){
    fprintf(stderr,"hl2: socket: %s\n",strerror(errno));
    return -1;
  }
  {
    int got = 0;
    socklen_t gl = sizeof got;
    getsockopt(sdr->data_fd,SOL_SOCKET,SO_RCVBUF,&got,&gl);
    if(got < (8 << 20))
      fprintf(stderr,"hl2: the data socket's receive buffer is only %d kB (raise net.core.rmem_max, or run with "
              "CAP_NET_ADMIN)\n",got >> 10);
  }
  struct reply r;
  if(!find_radio(sdr,&r))
    return -1;
  if(r.receivers != 15 || r.gw_minor < 200){
    fprintf(stderr,"hl2: %s runs gateware %d.%d with %d receivers: this driver needs the kiwi-offload gateware "
            "(hermeslite2 firmware/hl2b5up_ko.rbf; hl2tool flash)\n",inet_ntoa(sdr->addr.sin_addr),r.gw_major,
            r.gw_minor,r.receivers);
    return -1;
  }
  memcpy(sdr->mac,r.mac,6);
  sdr->gw_major = r.gw_major;
  sdr->gw_minor = r.gw_minor;
  sdr->receivers = r.receivers;
  sdr->temperature = r.temperature;
  if(r.type == 3){
    fprintf(stderr,"hl2: the radio is streaming (to another program, or a radiod that went away): stopping it\n");
    run_cmd(sdr,false);
    msleep(100);
  }
  {
    char *dot = strrchr(sdr->state_file,'.');
    if(dot != NULL)
      snprintf(dot,sizeof sdr->state_file - (size_t)(dot - sdr->state_file),"-%02x%02x%02x%02x%02x%02x.txt",
               r.mac[0],r.mac[1],r.mac[2],r.mac[3],r.mac[4],r.mac[5]);
  }

  // ---- gain
  frontend->rf_level_cal = config_getdouble(dictionary,section,"gaincal",DEFAULT_GAINCAL);
  {
    double const gain = config_getdouble(dictionary,section,"gain",9999);
    bool const fixed = gain != 9999;
    struct agc * const a = &sdr->agc;
    a->min_db = config_getint(dictionary,section,"agc-min",-12);
    a->max_db = config_getint(dictionary,section,"agc-max",48);
    if(a->min_db < -12) a->min_db = -12;
    if(a->max_db > 48) a->max_db = 48;
    if(a->max_db < a->min_db) a->max_db = a->min_db;
    a->target = config_getdouble(dictionary,section,"agc-target",-0.5);
    a->low = config_getdouble(dictionary,section,"agc-low",-1.5);
    a->high = config_getdouble(dictionary,section,"agc-high",-0.3);
    a->on = config_getboolean(dictionary,section,"agc",!fixed);
    a->gain = fixed ? (int)lrint(gain) : DEFAULT_LNA;
    if(a->gain < -12) a->gain = -12;
    if(a->gain > 48) a->gain = 48;
    a->ceiling = 99;
    a->t_change = a->t_attack = a->t_increase = a->last_clip = a->ceil_until = -1e9;
    frontend->rf_gain = a->gain;
    frontend->rf_agc = a->on;
  }
  frontend->rf_atten = 0;

  // ---- what radiod gets
  frontend->samprate = ADC_HZ * (1 + sdr->ppm * 1e-6);
  frontend->isreal = true;
  frontend->bitspersample = 12;
  frontend->frequency = 0;
  frontend->min_IF = MIN_IF;
  frontend->max_IF = NYQUIST * frontend->samprate;
  frontend->direct_conversion = false;
  {
    char const *p = config_getstring(dictionary,section,"description",NULL);
    if(p != NULL)
      strlcpy(frontend->description,p,sizeof frontend->description);
  }
  sdr->power_smooth = -expm1(-(sdr->block_samples / ADC_HZ) / PTC);

  // ---- the clock chip
  clock_init(sdr);                      // (the reference is switched in hl2_startup)

  // ---- buffers
  sdr->ring = malloc((size_t)RING_SLOTS * SLOT_BYTES);
  sdr->ring_len = calloc(RING_SLOTS,sizeof *sdr->ring_len);
  sdr->ring_ns = calloc(RING_SLOTS,sizeof *sdr->ring_ns);
  assert(sdr->ring != NULL && sdr->ring_len != NULL && sdr->ring_ns != NULL);
  sdr->clk_backoff = 60;

  double const wire_mbps = (36 + 4.0 * sdr->block_words + 42) * 8 * ADC_HZ / sdr->block_samples / 1e6;
  char ftext[128];
  fprintf(stderr,"hl2: %s (MAC %02x:%02x:%02x:%02x:%02x:%02x), gateware %d.%d; wideband %d bits%s (~%.0f Mbit/s on "
          "the wire), %.6f MHz real (%+.3f ppm); LNA %s %d dB, gain cal %.1f dBm; clock %s, CL2 %s; filter %s\n",
          inet_ntoa(sdr->addr.sin_addr),r.mac[0],r.mac[1],r.mac[2],r.mac[3],r.mac[4],r.mac[5],r.gw_major,r.gw_minor,
          sdr->bits,sdr->wbgain ? " (digital gain)" : "",wire_mbps,frontend->samprate / 1e6,sdr->ppm,
          sdr->agc.on ? "AGC from" : "fixed",sdr->agc.gain,frontend->rf_level_cal,ref_in_name(sdr->ref_in),
          ref_out_name(sdr->ref_out),filter_text(sdr->filter,ftext,sizeof ftext));
  if(sdr->bits == 12)
    fprintf(stderr,"hl2: 12 bits nearly fills gigabit Ethernet: the link from the radio must carry nothing else "
            "(bits = 11 leaves ~13 %% headroom)\n");
  return 0;
}

int hl2_startup(struct frontend * const frontend){
  struct hl2 * const sdr = (struct hl2 *)frontend->context;
  int s = STOPPED;
  if(!atomic_compare_exchange_strong(&sdr->state,&s,STARTING))
    return 0;
  update_scale(sdr);                    // (scale_AD needs the filter set up)
  atomic_store(&sdr->last_rx_mono,mono_ns());
  sdr->have_tick = false;
  sdr->have_cand = false;
  if(sdr->clk_state != CLK_FAILED)
    clock_apply(sdr,mono());
  pthread_create(&sdr->proc_thread,NULL,proc_thread,sdr);
  pthread_create(&sdr->rx_thread,NULL,rx_thread,sdr);
  if(!stream_start(sdr))
    fprintf(stderr,"hl2: the radio did not take the wideband settings; retrying\n");
  atomic_store(&sdr->state,RUNNING);
  pthread_create(&sdr->ctl_thread,NULL,ctl_thread,sdr);
  fprintf(stderr,"hl2 running\n");
  return 0;
}

// radiod calls this when the last channel goes (and from its signal handler): the stream stops, the threads end, and
// the clock chip goes back to the crystal; hl2_startup() starts it all again
int hl2_shutdown(struct frontend * const frontend){
  struct hl2 * const sdr = (struct hl2 *)frontend->context;
  if(sdr == NULL)
    return 0;
  int s = RUNNING;
  if(!atomic_compare_exchange_strong(&sdr->state,&s,STOPPING))
    return 0;
  pthread_join(sdr->ctl_thread,NULL);
  pthread_join(sdr->rx_thread,NULL);
  pthread_join(sdr->proc_thread,NULL);
  stream_stop(sdr);
  if(!sdr->ref_keep && sdr->base_valid && (sdr->cur_in != REF_CRYSTAL || sdr->cur_out != OUT_OFF))
    clock_restore(sdr,"radiod stopping the front end");
  atomic_store(&sdr->state,STOPPED);
  fprintf(stderr,"hl2 stopped\n");
  return 0;
}

// the sample rate is fixed and the whole band is always there: nothing to tune
double hl2_tune(struct frontend * const frontend,double const freq){
  (void)freq;
  return frontend->frequency;
}

// a gain command (RF_GAIN): the LNA, -12..48 dB; turns the AGC off. (radiod's command thread: the AGC runs in the
// control thread, hence agc_mutex)
float hl2_gain(struct frontend * const frontend,float const gain){
  struct hl2 * const sdr = (struct hl2 *)frontend->context;
  pthread_mutex_lock(&sdr->agc_mutex);
  if(sdr->agc.on)
    fprintf(stderr,"hl2: manual gain setting, turning off the AGC\n");
  sdr->agc.on = false;
  frontend->rf_agc = false;
  apply_gain(sdr,(int)lrintf(gain),mono());
  float const g = frontend->rf_gain;
  pthread_mutex_unlock(&sdr->agc_mutex);
  return g;
}
