# Transmit protocol for the kiwi-offload TX gateware

Status: built and simulated; tested on a radio into a dummy load (I/Q bursts, scheduled starts, CW bursts, the
PureSignal pair, VNA, loopback). This file is the contract between the gateware and its clients.

**Writing a client?** Start with [`../PROTOCOL.md`](../PROTOCOL.md): receive and transmit from the beginning, with example code.

The receive side is the existing protocol (`../README.md`: Control, Stream format), unchanged, except that:

- the DDC count is a build parameter (10 here), reported in discovery;
- the continuous wideband mode (`0x32`, `HLW1`) is left out: don't write `0x32` (with [0] clear it restarts every DDC);
- full-band snapshots (below) are added to the same stream, in kiwi-offload's snapshot format.

Nothing here is HPSDR-compatible, nor meant to be.

All multi-byte fields are little-endian, as in the RX stream. "Tick" is the ADC clock, 76.8 MHz, 48 bits, as in
markers and `HLW1`.

## Discovery

The reply is unchanged except:

| Byte | Value |
|---|---|
| `0x13` | DDC count (10) |
| `0x15` | gateware minor version, ≥ 200 (kiwi-offload family) |
| `0x16` | capabilities: bit 0 = transmit (this protocol); bit 1 = `0x36`'s maximum key-down has 12 bits (to 4095 s); other bits 0. A client transmits only if bit 0 is set. |
| `0x24` | `0xD1` at 74.203: diagnostics in `0x25`..`0x27`; `0xD2` from 74.204: and `0x28`..`0x2A` (earlier builds: 0) |
| `0x25` | [7:4] Ethernet PLL lock losses; [3:0] AD9866 PLL lock losses |
| `0x26` | [7:4] Ethernet clock speed changes (10/100 ↔ 1000); [3:0] link drops |
| `0x27` | [7:4] TX gain (`0x09` drive) writes that waited for the AD9866's SPI; [3:0] AD9866 start-up sequences |
| `0x28`..`0x2A` | u24, big-endian, Gray-coded (binary: each bit XOR all the bits above it): the AD9866 clock pin's cycles in 2²⁰ cycles of the Ethernet PHY's 125 MHz (its own crystal), measured every 8.4 ms: MHz = n × 125 / 2²⁰ (76.8 MHz: 644,245; one count is 1.6 ppm, the two crystals' tolerances aside) |

The diagnostics count from the gateware's start (power-up, a restart or a flash) and stop at 15. They are counted on the AD9866's 76.8 MHz clock pin itself, so
they keep counting through either PLL losing lock. A normal start-up gives: one or two Ethernet PLL lock losses or
none (the PHY's clock can change as it starts), at most one speed change, no AD9866 PLL losses after the first lock,
one AD9866 start-up sequence. Anything more points at a clock disturbance while running. A host that switches the
radio's clock source (the Versa's CL1 input) gives one AD9866 PLL lock loss and one more start-up sequence.

From 74.204 the gateware's start-up puts the Versa back on its crystal before anything else (stock didn't: a radio
restarted or flashed while a host had it on CL1 ran its ADC clock at a wrong rate, 15 to 18 MHz measured, until it
was powered off), so it always starts on its crystal; a host sets CL1 again when it opens the radio.

## Commands (port 1025, `EF FE 05 7F <addr << 1> d3 d2 d1 d0`, one reply each)

Stock commands that keep their stock meaning:

| Addr | Field | Notes |
|---|---|---|
| `0x00` | [23:17] OC pins 1–7 (the RX code); [13] GP7, RX antenna; [11] band volts instead of the fan | While keyed, a change is held until key-off. |
| `0x01` | TX frequency in Hz | Drives the serial `FA` output and band volts only. Not the NCO. |
| `0x09` | [31:28] drive; [23] VNA (below); [20] ATU tune; [19] PA enable; [18] T/R disable; [17] keep 0 | From 74.203 the drive (the AD9866's TX gain, over its SPI) is never lost: one that comes while the SPI is busy is written when it is free (stock dropped it, and having taken it, never wrote it). The TX gain is written in the AD9866's start-up sequence too, at 0 (the lowest) until a drive comes, or the drive in force if the sequence runs again. |
| `0x0a` | LNA gain, receive | Written while keyed: waits for key-off if `0x0e` [15] is set, else acts at once. |
| `0x0e` | TX-time LNA gain: [15] use it, [14] 1, [13:8] dB + 12 | Applied at key-on, removed at key-off. |
| `0x10` | the key jack's CW hang, ms: [31:24] = hang >> 2, [17:16] = hang & 3 (stock) | 0 |
| `0x17` | [6:0] pre-fill ms (immediate bursts) | |
| `0x3c`/`0x3d` | I2C, as stock | |

New commands:

| Addr | Field | Default |
|---|---|---|
| `0x33` | TX phase increment, f / 76.8 MHz × 2^32 | 0 |
| `0x34` | TX control: [0] TX allowed; [1] clear faults (write 1); [2] key jack enabled (CW, below); [3] loopback (TX DSP runs, T/R, PA and the AD9866's TX held off; every receiver and the snapshots see the DAC samples in place of the ADC's); [4] tune carrier on; [5] CW: stock's linear ramp in place of the raised cosine; [6] PTT output (the amplifier key, `pa_exttr`) held off (otherwise it follows T/R, as stock; it's off in loopback either way); [11:8] PureSignal pair n: from key-down to key-up the mixer of DDCs 2n and 2n+1 takes the DAC samples in place of the ADC's (15: none; stock: DDCs 1 and 3); [31:16] tune carrier amplitude (65535 = full scale) | all 0: TX not allowed |
| `0x35` | TX sequencing: [6:0] TX OC code; [7] GP7 during TX; [15:8] relay settle ms (T/R after it); [23:16] `rf_delay` ms (RF after it, ≥ settle); [31:24] `ptt_out_delay` ms (RX code after T/R off) | 0, 0, 10, 30, 20 |
| `0x36` | TX limits: [7:0] watchdog, ×10 ms; [15:8] maximum key-down, s (its low 8 bits); [27:16] reflected-power trip, the raw 12-bit reading; [31:28] maximum key-down, its high 4 bits (with capability bit 1; 0 as before: up to 255 s) | 200 (2 s), 120 s, (to be set from bench measurements) |
| `0x37` | [15:0] hold ms after the last sample, before T/R off | 15 |
| `0x18` | VNA scan: [15:0] points (0: no scan, the host steps `0x33`); [31:16] dwell per point, units of 256 ticks (3.33 µs) | 0 |
| `0x19` | VNA scan step, a phase increment (added per point, mod 2^32) | 0 |
| `0x1a` | VNA scan start: point 0 at the next tick whose low 32 bits are this; writing it arms the scan | |
| `0x38` | full-band snapshots: [0] enable; [23:8] period, in units of 1,024 ticks (13.33 µs): 750 = 10 ms, 100 a second (the target rate); 0 = the next as soon as the last has gone | 0 (off) |

`0x34` TX allowed = 0 at power-up and after any radio restart. Writing `0x34` with [0] = 0 aborts a burst (ramped).
Values out of range are clamped, not refused.

## Full-band snapshots (in the `KOW2` stream)

Every period, 16,384 consecutive raw ADC samples (76.8 MS/s: 0–38.4 MHz, 213 µs) are captured and sent as 16-word
groups among the DDCs' groups, with the lowest priority: only when no DDC group, marker or SYNC is waiting and the
radio's stream FIFO is at most a quarter full (the next capture waits until the last has gone). The groups are paced,
one at most every 1,024 ticks (13.3 µs), so a snapshot takes 7.3 ms to send and the stream stays evenly spread
instead of bursting at line rate, which small buffers on the way (USB Ethernet adapters, switches) drop. So the
period has a floor of about 7.3 ms (about 137 a second, with period 0). The host computes
the spectrum (a 16,384-point real FFT: 8,192 bins of 4.69 kHz). As kiwi-offload's raw snapshots, plus a header:

| Group | Word 0 | Words 1..15 |
|---|---|---|
| header | `{4'hF, 4'h3, id[7:0], 16'd0}` | 1: `{16'd0, tick[47:32]}`; 2: `tick[31:0]`, the ADC tick of sample 0 (as markers' ticks); 3: number of samples; 4–15: 0 |
| chunk c | `{4'hF, 4'h1, id[7:0], c[15:0]}` (kiwi-offload's) | samples 30c … 30c + 29, two per word (even in [31:16], odd in [15:0]), 12-bit ADC values sign-extended to 16; zero past the end |

Tag 15 is never a DDC. Chunks come in order, after their header; a snapshot is complete with 547 chunks (16,384
samples). `id` counts snapshots (mod 256). Sample k was taken at tick `tick + k`. A snapshot overlapping a
transmission (`HLS1`'s key-on and key-off ticks) holds the transmitter's leakage. Size: 8,768 words (35 KB) a
snapshot: 100 a second (the intended rate) take 28 Mbit/s.

## `HLT1`: TX samples, host → radio port 1024

The data socket's port-1024 packets: `EF FE …` as now, plus `HLT1`. Only a datagram whose first byte is `EF` reaches
the stock protocol-1 parser. Up to v0.3.1 it saw every datagram and matched `EF FE xx` at any offset, so `HLT1`
samples could read as a run/stop (which re-armed the host watchdog: the stream stopped about 4 s later) or a flash
erase (`EF FE 03 02`); those builds must not be sent `HLT1`. Header 24 bytes:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `HLT1` |
| 4 | 4 | u32 datagram seq (increments per datagram, all bursts) |
| 8 | 4 | u32 sample index of the first sample within its burst |
| 12 | 6 | u48 start tick: the burst's first sample (flags bit 2) |
| 18 | 1 | u8 flags: bit 0 key; bit 1 last datagram of the burst; bit 2 start at tick; bit 4 abort; others 0 |
| 19 | 1 | u8 format: 0 = I/Q, s16 I then s16 Q; 1 = CW key bits, u32 per sample (bit 0 the key; CW, below) |
| 20 | 2 | u16 nsamples, 0..360 |
| 22 | 2 | u16 burst number (increments per burst) |
| 24 | 4 × nsamples | samples |

At most 24 + 1,440 = 1,464 bytes. 48,000 samples per ADC second: sample k of a burst goes to the DAC at
`start + 1600·k + L`, L the fixed TX latency of the build: the gateware's FIR takes sample k at `start + 1600·k`
exactly, and the 48 kHz chain's linear-phase filters put a step's half-way point at the DAC L = 104,870 ticks
(1.3655 ms) later (measured in simulation). Scale: |I + jQ| = 32,767 is the DAC's full scale
(a steady 32,767 gives 2,045 of 2,047); the filters' overshoot on fast steps (about 12 %) clips at the DAC.
Sideband, as stock (its CORDIC takes I and Q swapped): a positive baseband frequency f (I = cos, Q = sin) leaves
the DAC at the TX frequency (`0x33`) minus f; so upper sideband is sent as I = cos, Q = -sin. The chain is the
stock one's: the FIR and CIC are bit-exact, the mixer has stock's gain (0.10292 vs 0.10293) and sideband, a lower
rounding error, and clips where stock wraps (checked in simulation on the same I/Q).

Rules:

- A burst starts with sample index 0 and a new burst number. Datagrams of any other burst number than the current
  one are dropped (counted as late).
- Immediate burst (bit 2 clear): the radio keys when `0x17`'s pre-fill is buffered and the sequencing allows.
- Scheduled burst (bit 2 set): the first sample at the start tick exactly. If the sequencing cannot be done by then
  (relays, `rf_delay`), the burst is not keyed: fault "not settled", and its datagrams are dropped.
- A datagram whose index is ahead of the next expected: the gap is filled with zero samples, fault "gap". Behind:
  dropped, counted late.
- Last flag: after that datagram's last sample, the hold, T/R off, `ptt_out_delay`, the RX code.
- Underrun before the last flag (the ring empty: the host was held up): the last sample is held and faded out
  (~5 ms; a CW burst's key goes up), the radio stays keyed, and the samples fade back in (~5 ms) when they come,
  from where the reader stopped: everything after is late by the time the ring was empty, and a host keeping a
  timeline moves it by that much (sending what it missed would overfill the ring). Fault "underrun" latches. Empty
  for 200 ms: ramp down, unkey, as a stop.
- Samples of a burst the radio has ended itself (an underrun of 200 ms, a trip) that still come are dropped from
  the ring as they arrive, until the host aborts the burst or starts another.
- Abort (bit 4; nsamples may be 0): ramp down, unkey, whatever is queued.
- Key bit clear in a datagram of a running burst: treated as abort.

## `HLS1`: TX status, radio → host

Sent only while the receive stream runs, to the stream's destination (from port 1024): once per `HLT1` received, on
every state change, fault or input change, and every 100 ms while TX is allowed. 48 bytes:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `HLS1` |
| 4 | 4 | u32 seq of the last `HLT1` received |
| 8 | 2 | u16 current burst number |
| 10 | 2 | u16 FIFO level, samples |
| 12 | 1 | u8 state: 0 TX not allowed; 1 idle; 2 waiting (pre-fill or start tick); 3 sequencing (relays, `rf_delay`); 4 keyed; 5 ending (hold, `ptt_out_delay`); 6 tune; 7 key jack (CW or its hang, PTT) |
| 13 | 1 | u8 meant for the ATU's state (`exttuner`); not connected up to 74.204: always 0 |
| 14 | 2 | u16 faults, latched until `0x34` [1]: bit 0 underrun; 1 overflow; 2 gap; 3 late; 4 watchdog; 5 TX inhibit input; 6 over-temperature; 7 reflected power; 8 not settled; 9 key-down limit; 10 abort; 11 clock (74.204 on: the AD9866 PLL lost lock) |
| 16 | 6 | u48 tick now |
| 22 | 6 | u48 key-on tick (RF on) of the latest keying: I/Q, its first nonzero sample's FIR take + 30,000; CW, the envelope's first nonzero clock |
| 28 | 6 | u48 key-off tick (RF off): I/Q, its last nonzero sample's FIR take + 168,000; CW, the envelope's last nonzero clock + 64 (while keyed: so far) |
| 34 | 2 | u16 forward power, raw 12-bit (the slow ADC, read every 4 ms) |
| 36 | 2 | u16 reflected power, raw 12-bit |
| 38 | 2 | u16 temperature, raw 12-bit |
| 40 | 2 | u16 PA current, raw 12-bit |
| 42 | 2 | u16 samples zero-filled (wrapping count) |
| 44 | 2 | u16 datagrams dropped late (wrapping count) |
| 46 | 1 | u8 inputs: bit 0 key jack tip (key); bit 1 ring (PTT); bit 2 TX inhibit input (debounced, as stock) |
| 47 | 1 | u8 0 |

The key-on and key-off ticks let a receiver mark (not remove) the samples taken while transmitting. They hold the
DAC's output with margin: a full-scale sample's first effect at the DAC is 36,995 ticks after its take, its last
161,443 (simulation).

## CW

As stock (`radio.v`): the gateware makes the waveform. An envelope rises and falls in 4.13 ms (its position one step
per clock to stock's 0x4d800) and goes straight into the mixer as I (the FIR and CIC bypassed); its top is the
DAC's full scale. Its shape is a raised cosine, which keeps the key clicks' skirts under half as wide as stock's
linear ramp (at −80 dBc: about 2 kHz against 4.7 kHz); `0x34` [5] selects the linear ramp. Both cross half-way
at the same clock, so element lengths don't change. The frequency is `0x33`'s: CW is a carrier there.

- CW bursts: `HLT1` format 1, one u32 per 48 kHz sample, bit 0 the key (the MI0BOT HL2 client's `cwx`), bits 1–31
  ignored (its dot, dash and PTT bits included: the burst is the PTT). Sample k's key bit is taken at the sample's
  FIR take, `start + 1600·k` for a scheduled burst; the envelope starts moving at that clock. Underrun, abort or a
  stop: the key goes up (the envelope falls), then key-up as for I/Q. The host sends the hang as key-up samples.
- The key jack (`0x34` [2]; stock CW=1 wiring: tip = key, ring = PTT): stock's CWTX / CWHANG timing with our
  sequencing in front. A press starts the sequencing; RF follows `rf_delay` after the press (a press released
  before that is dropped, as stock). Every later key-down and key-up is delayed by the same `rf_delay` (stock: by
  the TX buffer latency), so element lengths are kept. After the last element, the hang (`0x10`), then key-up. The
  ring held: T/R on without RF while it is held, and key edges are not delayed (an external sequencer's PTT, as
  stock). Bursts that arrive meanwhile wait for key-up. Inputs are reported in `HLS1` byte 46 (the main stock build
  has no sidetone; the host makes one from those).

## VNA

`0x09` [23] (stock's bit): the PA bias and the internal T/R relay stay off (stock control.v), DDC 0's NCO runs on
the TX NCO's phase increment (its own frequency word is ignored), and both NCOs' phases are reset together
whenever the TX increment changes, so at each frequency the TX-to-DDC 0 phase is the same whatever came before
(stock resets them once, at VNA on). DDC 1 shares DDC 0's mixer: its phase restarts then too. The carrier is the
tune carrier (`0x34` [4], its amplitude).

- Host-stepped (`0x18` points = 0): the host writes `0x33` per point and averages DDC 0's samples.
- Gateware scan (stock's `vna_count`): `0x18`–`0x1a`. Point p (0 .. points − 1, then round again) is at
  `0x33 + p·step`, from tick `start + (r·points + p)·dwell·256` for round r. The host knows every sample's tick
  (markers) and averages each dwell after its own settling time; at DDC rates of 192 kS/s and up, dwells of
  ~100 µs or more (stock: 125 µs a point, 1,024 mixer samples summed).

## Sequencing (gateware)

Key-down, from the moment a burst begins (an immediate burst's first datagram; a scheduled one's start tick −
`rf_delay`; the key jack's press):

1. TX OC code and GP7 (`0x35`), TX-time LNA gain.
2. After the relay settle time: T/R (and the PA bias, if PA enabled).
3. At `rf_delay` after step 1, and (immediate bursts) once `0x17`'s pre-fill is buffered: RF (the first sample).

The ring holds 2,040 samples (42.5 ms): an immediate burst sent at the real-time rate has max(pre-fill, `rf_delay`)
of samples waiting when it keys, so keep both under ~35 ms. A scheduled burst's samples should arrive no more than
~35 ms before they play.

Key-up: last sample (or a ramp), the hold (`0x37`), T/R off, `ptt_out_delay`, RX code and RX LNA gain.

Relays never switch with RF present; an RX-code change while keyed waits for key-up.

## Safety (gateware, not configurable off)

- TX not allowed at power-up; watchdog (`0x36`): no packet from the host (a command or `HLT1`) for that long →
  TX not allowed, ramped unkey.
- Abort, maximum key-down, over-temperature (also with band volts), reflected power over the trip, the TX
  inhibit input, the AD9866 PLL losing lock (the ADC and DAC clock), an underrun lasting 200 ms: ramped unkey, fault latched. A shorter underrun fades out
  and back in, keyed (see `HLT1`'s rules), fault latched. A stop while a burst waits or sequences (before RF)
  drops it and latches its reason too; TX stays allowed, so a host must watch the faults, not only `0x34` [0].
- Reflected power trips on two slow-ADC sweeps in a row over `0x36`'s trip (4 to 8 ms). A sweep is used only if the
  MAX11613 acknowledged it, its channels aren't all near full scale, and its temperature is one a working board can
  have (under ~150 °C): corrupt sweeps (seen at key-on: 266 °C, near full-scale power and current) are dropped and
  the last good one stands, so they neither trip the protections nor reach the HLS1 readings.
- `exttuner` inhibits the AD9866's TX outside its RF window, as stock, and after a fail until `0x09` [20] is clear. That holds the
  RF off without unkeying, and latches no fault.
