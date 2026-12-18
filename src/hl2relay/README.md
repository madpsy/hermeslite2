# hl2relay

Serves a Hermes-Lite 2 running the kiwi-offload gateware (`gateware/`) to kiwi-offload hosts such as krec, the
HPSDR bridge or anything built on `ko-proto`. To a host it looks like a KiwiSDR's `kbridge`. Or, with `--stdout`,
it serves no host and writes the radio's whole 0–38.4 MHz band to standard output as raw 16-bit samples, for any
program that reads samples from a pipe. It also does what the radio can't do by itself:

- an **automatic gain control** for the AD9866's LNA, driven by the radio's ADC peak and clip counts;
- a **time map** from the radio's 76.8 MHz ADC tick to UTC, sent to hosts as `KOT1` frames, so their recordings
  are timestamped (FT8 decodes with DT ≈ 0.1 s);
- the **external clock reference** (10 MHz or another HL2's 76.8 MHz on CL1) and the **CL2 clock output**, with
  supervision and fallback to the crystal;
- **stream checking**: every radio datagram is validated before it is used or forwarded.

```
host (krec, ...) --TCP 9073: KOQ1 requests--> hl2relay --port 1025 commands--> HL2
host <--UDP 9073: KOD1 {KOW2 | KOS1 | KOT1 | HLW1}-- hl2relay <--UDP: KOW2 / HLW1-- HL2

--stdout:   program <--stdin: s16 samples, 76.8 MS/s real-- hl2relay <--UDP: HLW1-- HL2
```

## Build and run

    cmake -S . -B build && cmake --build build
    build/hl2relay -r 192.168.9.67

Then point the host at the relay as if it were a Kiwi: `krec plan --kiwi 127.0.0.1 ...`, `krec record --kiwi
127.0.0.1 ...`. The relay runs on Linux (`recvmmsg`) and macOS. It serves one host at a time.

Or, with no host at all, the whole 0–38.4 MHz band on standard output, for any program that reads samples from a
pipe (see [Standard output](#standard-output)):

    build/hl2relay -r 192.168.9.67 --stdout | some-sdr-program

Options (`hl2relay --help` lists them all):

| | |
|---|---|
| `-r ADDR` | the radio (default: the first that answers a broadcast discovery) |
| `-p N`, `--bind ADDR` | the hosts' port (default 9073) and address |
| `--lna DB` | a fixed LNA gain, −12..48 dB: no AGC |
| `--agc-start`, `--agc-min`, `--agc-max` | the AGC's first gain and its range (defaults 20, −12, 48 dB) |
| `--agc-target`, `--agc-low`, `--agc-high` | the AGC's levels (defaults −0.5, −1.5, −0.3 dBFS) |
| `--agc-align S` | AGC gain increases only just after UTC multiples of S seconds (15: between FT8 slots) |
| `--ref-in crystal\|10m\|76.8m` | the ADC clock's reference |
| `--ref-out off\|10m\|76.8m` | the CL2 output: 10 MHz for other equipment, 76.8 MHz for another HL2's CL1 |
| `--ref-keep` | leave the clock chip as it is at exit (default: back to the crystal) |
| `--ppm X` | the ADC clock's error, applied to the DDC frequencies |
| `--latency-us US` | the network's fixed delay, taken off the time map (default 25) |
| `--no-pilot` | no pilot DDC while the host has no slices |
| `--stdout` | no hosts: the raw ADC stream on standard output as 16-bit samples |
| `--wb-bits N`, `--wb-gain G` | its bits from the radio (12, 11, 10, 8; default 12) and digital gain ×2^G (0..7, 0 at 12 bits) |
| `-v` | debug log |
| `hl2relay -r ADDR clock` | prints the clock chip's registers (read only) |

The log gives a status line every minute: datagram rate, losses, corrupt datagrams, groups the radio dropped,
temperature, ADC peak and clips, LNA and AGC state, time map, clock source. The `KIWI-OFFLOAD-INF` info JSON
has the same in its `hl2` object.

## What hosts get

- **Slices.** A slice gets a DDC: the one it already has, or else the lowest free one. Its rate is the lowest of
  768 kHz / R2 (R2 = 1..20, so R = 50..1000) whose flat 80 % covers the requested width. Usable widths go up to
  614.4 kHz; wider requests are refused. Bits: 8, 10, 12, 14 or 16 (block floating point). Each change sends a
  `KOS1` whose `rel` matches the marker that the radio sends for it, as kbridge does.
- **Epochs.** At start the relay reads every DDC's release epoch from its markers (the census: all DDCs on for a
  moment). From then on it counts them and checks each new marker against its count. A wrong guess is followed by
  a corrected `KOS1`.
- **Time.** `KOT1` frames once a second when the host asks for them (op 9), with source 1 (the system clock).
- **Refused:** DDC snapshots (op 3), the attenuator (op 6; use op 64), borrowed slices (op 7). The waterfall and
  view ops are accepted and ignored.
- **Extensions** (requests that kbridge refuses):

  | op | | fields |
  |---|---|---|
  | 64 | LNA gain, AGC off | `width_hz` = dB, −12..48 |
  | 65 | AGC on/off | `width_hz` ≠ 0: on; `center_hz` > 0: its upper gain limit in dB |
  | 66 | wideband | `width_hz` = 8, 10, 11 or 12 bits, or 0 for off; `gain` = 0..7 (×2^g). Refused while there are slices. The raw 76.8 MS/s ADC stream comes as `HLW1` frames (layout in `wire.h`). |

  Each extension request is answered with a `KOS1` frame with `ddc` = 255, carrying the outcome as text.

The radio's `KOW2` frames are forwarded unchanged except for the datagram number and bytes 20..27. In those
bytes the gateware puts its ADC status; they are rewritten to kiwi-offload's nch/decim/flags/out_gain (15, 0, 0, 0).

## Standard output

With `--stdout` the relay serves no hosts. It puts the radio in wideband mode from the start and writes the ADC's
own samples to standard output:

| | |
|---|---|
| samples | real, not I/Q: one value per sample, covering 0 to 38.4 MHz |
| rate | 76.8 MS/s (the ADC clock; its measured rate is in the status line's time map) |
| format | signed 16-bit little-endian, no header: 153.6 MB/s |
| scale | the ADC's full scale is ±32768 whatever `--wb-bits` is: a sample's 8 to 12 bits are the top bits |

A program that takes raw samples from a pipe or stdin reads it as real (not complex) `s16` at 76.8 MHz, the way an
RX-888 is read when it direct-samples HF.

The radio sends 896-sample blocks (1024 below 12 bits), each with the ADC tick of its first sample. The relay
places every block by its tick: a block lost on the way, dropped by the radio (its buffer full) or dropped by the
stream checks is written as zeros, so every later sample stays at its right time. Duplicated and late blocks are
dropped. A jump in the tick count (the radio restarted) is believed once the next block follows on from it.

The relay never waits for the reader. Its buffer holds about 0.87 s. When it is full, the samples that don't fit
are written as zeros once there is room again. If the reader falls more than a second behind, the missing time is
left out and the stream's timing starts afresh. The status line counts all of these: samples lost on the way, the
gaps, samples the reader had no room for, and restarts. When the reader closes the pipe, the relay stops the radio
and exits. Standard output must not be a terminal.

The samples are unpacked with NEON on arm64 and with SSE4.1 on x86 when the CPU has it (one byte shuffle, a shift
and a mask for eight samples), straight into the buffer. On a Raspberry Pi 5 the relay takes about 27 % of a core
at 12 bits, nearly all of it the kernel receiving the datagrams and writing the pipe; unpacking 76.8 MS/s takes
about 2 %.

The AGC, the time map and the clock reference work as they do for hosts: every block carries the ADC's peak and
clip count. The samples are not scaled for the LNA, so each gain change is a step in their level. `--lna` gives a
fixed gain, and `--agc-align 15` keeps the raises between FT8 slots. The samples are not corrected for DC either.

12 bits takes about 975 Mbit/s on the wire: the gigabit link from the radio must carry nothing else. `--wb-bits 11`
leaves about 13 % headroom. The radio's data socket needs a large receive buffer to ride out the moments the
receive thread is late: Linux caps the relay's 64 MB request at `net.core.rmem_max` (often 208 kB, about 3.5 ms
of the stream), and the relay warns when it gets less than 8 MB. Raise it (`sysctl -w net.core.rmem_max=67108864`,
or a file in `/etc/sysctl.d`) or give the relay `CAP_NET_ADMIN`. Below 12 bits, `--wb-gain` multiplies the samples
by 2^G before the low bits are cut, for weak signals on a quiet band. The output is 16-bit at any width.

## AGC

The radio reports the ADC peak and the clipped-sample count for every 0.85 ms window. The AGC runs the ADC the way
the HL2 is meant to be run: as hot as it safely goes, so that the weak signals on the quiet upper bands sit above
the ADC's own noise. The radio's D4 LED (75 % of full scale) is lit much of the time and D5 (clipping) flashes only
occasionally. It looks at the windows in 100 ms blocks:

- **Raise**: when the loudest blocks (the 99.5th percentile of the block peaks over the last 10 s) are below
  `--agc-low` (−1.5 dBFS), it goes straight to the gain that brings them to `--agc-target` (−0.5 dBFS). It decides
  again 2 s after any change, so it reaches its gain within seconds. With `--agc-align`, only just after the UTC
  boundary.
- **Clipping**: up to 2 blocks with clipping in 10 s are tolerated. More than that takes 3 dB off, if the band
  itself is near full scale. When the band is well under it, the clips are static crashes, which a lower gain would
  not stop. A block with 20 % of its windows clipping takes 12 dB off at once (a strong local signal).
- **Ceiling**: after a cut for clipping, the gain stays at least 1 dB under the gain that clipped for 30 s. If a
  raise clipped within a minute, the gain before that raise becomes the ceiling. Clipping again while the ceiling
  holds, or soon after it lapses, doubles its time, up to 2 minutes. It only keeps the gain off signals that are still
  there: a raise goes past it as far as every block of the last 10 s stays under the target, so when the band goes
  quieter the gain comes back within seconds.
- **Pre-empt**: the median of the block peaks over 3 s above `--agc-high` (−0.3 dBFS): −3 dB.

The history is kept input-referred (peak minus gain), so it stays valid across gain changes.
While the host has no slices, a pilot DDC (DDC 14, 38.4 kS/s, 8 bits, not forwarded) keeps the status windows
coming, so the AGC and the time map run all the time.

## Time map

Every datagram carries the tick at which its ADC status window ended. The relay pairs these with the kernel's
receive timestamps and keeps the least-delayed pair per second. Over the last 10 minutes it fits ticks to UTC by
least squares, after rejecting late outliers. This gives the ADC clock's real rate, which is also how the clock
reference is checked. Hosts get the map in `KOT1` frames, along with the filter delay: a sample's tick is about
`2Rk − 20R` (see `gateware/tools/kodelay.py`; accurate to a few µs). Residuals are 3–5 µs rms with one slice
and up to ~30 µs rms at 100 Mbit/s, against a system clock that is only as good as NTP keeps it.

## Clock reference

The HL2's 76.8 MHz ADC clock comes from its Versa 5P49V5923 clock chip, normally running from a 38.4 MHz crystal.
The relay programs the chip over the radio's I2C command. The chip's PLL runs a VCO from its reference, and each
output divides the VCO down: an output is VCO ÷ (2 × its divider), where a divider has a whole part and a fine
fraction. A whole-number divider gives the cleanest clock; a fractional one adds a little jitter and can add
small spurs.

**CL1, the input (`--ref-in`)** replaces the crystal as the chip's reference:

| `--ref-in` | What goes on CL1 | VCO | ADC divider |
|---|---|---|---|
| `crystal` | nothing | 38.4 × 68 = 2611.2 MHz | 17 |
| `10m` | a 10 MHz reference, such as a GPSDO | 10 × 288 = 2880 MHz | 18.75 |
| `76.8m` | another HL2's CL2 at 76.8 MHz | 76.8 × 34 = 2611.2 MHz | 17 |

`10m` is the register sequence of `hermeslite.py`'s `enable_cl1_cl2_10mhz()`; the stock gateware has no command
for it.

**CL2, the output (`--ref-out`)** is a 3.3 V CMOS clock from the same VCO, through its own divider. It is
therefore locked to whatever the ADC runs from: the crystal, or the reference on CL1. The PLL makes it afresh;
it is not a copy of the signal on CL1. It carries one frequency at a time, and the two settings are for different
jobs:

- **`76.8m` is for another HL2.** It is this radio's ADC clock, for the next radio's CL1 with `--ref-in 76.8m`.
  Every step is a whole number (CL2 ÷17 here; ×34 and ÷17 in the next radio), so the link adds no
  fractional-divider jitter. The gateware also restarts the chip's dividers together, so CL2 keeps a fixed
  phase to this radio's own ADC clock. The next radio can pass 76.8 MHz on from its own CL2 in turn.
- **`10m` is for other equipment.** 10 MHz is the reference input that most test and radio gear takes:
  signal generators, spectrum analysers, frequency counters, transverters, other SDRs. Behind `--ref-in 10m`
  it is exactly ÷144, so it passes the GPSDO's accuracy on. On the crystal it is ÷130.56 and only as accurate as
  the crystal: `--ppm` corrects the relay's arithmetic, not the clock itself.

A 10 MHz CL2 can also feed another HL2 (`--ref-in 10m` there), and the two radios are locked just the same. But
that route goes through fractional dividers (÷130.56 out of a radio on its crystal; ÷18.75 to the next radio's
ADC), so for HL2 to HL2 use 76.8 MHz. If other equipment needs 10 MHz as well, feed it from the GPSDO or a
distribution amplifier, not from the CL2 that is already carrying 76.8 MHz.

Radios linked this way share one clock: their sample rates are identical and a signal shows up at the same
frequency on all of them. They are not sample-aligned. Each radio starts its stream on its own, and its PLL locks
with a fixed phase that need not be the same from one start to the next. Direction finding, beamforming and
other coherent uses still have to calibrate the phase between radios, for example with a test signal fed to all
of them. A radio on `--ref-in 76.8m` has the first radio's clock error, so give it the first radio's `--ppm`.

The chip could make other frequencies on CL2, from about 320 kHz (350 kHz behind a 10 MHz reference) upward;
the relay offers these two. Nothing below that, such as 1 PPS, can come from CL2: take it from the GPSDO.

The chip doesn't report whether its PLL has locked to CL1, so the relay checks the ADC tick rate against the
host's clock. A few seconds after a switch the rate must be 76.8 MHz within 300 ppm, and it must stay there.
If not (no reference connected, the wrong frequency, or the reference lost later), the relay puts back the
crystal settings and retries later (after 1 minute, doubling up to 30). The crystal settings are the registers
as read before any change, kept in `~/.local/state/hl2relay/versa-<MAC>.txt`. The stock gateware's own lost-clock
fallback restores the crystal but not the output divider: with the 10 MHz settings that would leave a 69.6 MHz ADC
clock, which the rate check catches. From `76.8m` the fallback still gives 76.8 MHz, so the relay also reads the
chip's input registers back every 10 s; if they are no longer on CL1 it restores the crystal settings properly,
CL2 included, and retries later.

Only switch to an external reference with one connected. `hl2relay clock` shows the chip's registers without
changing them.

## Stream checking

The HL2 sends UDP without a checksum, as the stock gateware does. Anything that changes a datagram's bytes on the
way therefore goes undetected by the operating system. One such case was seen in testing: a USB-C dock with
DisplayLink video, whose Ethernet port occasionally replaced ~200 bytes of a datagram with what looked like pixel
data (about one datagram a minute at 100 Mbit/s). The relay checks every `KOW2` datagram before using it:

- its length and word index;
- each data group's exponent within its DDC's mantissa width, and its padding bits zero;
- the zero words of markers and SYNCs, and each SYNC's epoch.

A wideband (`HLW1`) datagram is checked for its length, its bits per sample and its block size. Its samples carry
nothing that could be checked.

A datagram that fails is dropped: the host sees a lost datagram and recovers at the next SYNC. Nothing from it
reaches the time map, the AGC or the epoch tracking. The first one each minute is logged. The relay also counts
the groups the radio itself dropped (FIFO full), from the SYNCs.

## Tested

On an HL2 with gigabit Ethernet to a Mac:
- krec through the relay, ten HF bands at 16 bits: 107.5 Mbit/s, 3 minutes, no loss in the radio.
- 40 m FT8 from a krec recording: 222 decodes, DT ≈ 0.1 s.
- Wideband through the relay, at 8 bits (10 s) and at 12 bits (5 s, ~989 Mbit/s on the wire): every block.
- The extension ops, and epochs that stay right across a wideband period.
- `--stdout` against a simulated radio, at 12 and 8 bits: every sample at its place; lost, damaged and duplicated
  blocks handled; the relay stops when the reader closes the pipe. `build/hl2relay_tests` (`ctest`) tests the
  unpacking (SIMD against scalar, every width and length), the block placement and the buffer, on arm64 (NEON) and
  x86 (SSE4.1).
- `--stdout` from the HL2 to a Mac at 11 bits, through a USB-C dock: 46 of 9 million datagrams lost in 2 minutes
  (one gap of 0.6 ms, filled with zeros), none corrupted; the AGC and the time map running; a clean stop when the
  reader closed the pipe. To a Raspberry Pi 5 at 12 bits:
  datagrams lost with the default 208 kB socket buffer (see [Standard output](#standard-output)).
- Builds without warnings on macOS (clang) and Linux (GCC 15).

## Files

| | |
|---|---|
| `main.cpp` | options |
| `relay.*` | the host side, slices, epochs, the pilot, the receive thread, stream checks |
| `radio.*` | the radio's command channel and discovery |
| `agc.*` | the ADC meter and the AGC |
| `timemap.*` | the tick → UTC fit |
| `refclock.*` | the Versa clock chip: reference input, CL2 output, supervision |
| `stdout.*` | `--stdout`: the wideband stream as 16-bit samples, the block placement, the buffer and its writer |
| `unpack.*` | wideband samples to int16: NEON, SSE4.1 and scalar |
| `tests.cpp` | unit tests for `stdout.*` and `unpack.*` (`HL2_BENCH=1` also times the unpacking) |
| `wire.h` | the kiwi-offload frames and requests |
| `util.*` | log, clocks, formatting |

GPL v3 or later, Copyright (c) 2026 madpsy. The protocol is kiwi-offload's (GPL v3).
