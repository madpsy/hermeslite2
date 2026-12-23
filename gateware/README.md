# Receive-only kiwi-offload gateware for the Hermes-Lite 2

**Writing a client?** [`PROTOCOL.md`](PROTOCOL.md) is the full protocol for this build and the one with a transmitter:
discovery, commands, the streams, transmit, with example code.

Gateware for the HL2 (board ID 5, Cyclone IV EP4CE22) that turns it into a 15-receiver or full-band receiver
that sends **kiwi-offload stream data** instead of the HPSDR protocol. It is receive-only, like the stock `cicrx`
variant, and keeps the HL2's discovery, network flashing (`hl2tool`) and EEPROM MAC/IP settings.

Two modes, switched at run time:

| Mode | Output | Rate on the wire |
|---|---|---|
| **DDC** | 15 independent receivers, each 768 kHz / R2 (R2 = 1..20: 768 kHz down to 38.4 kHz), 8/10/12/14/16-bit block floating point, in kiwi-offload's group format | up to 425 Mbit/s (all 15 at 768 kHz, 16 bits) |
| **Wideband** | the ADC's own samples: 76.8 MS/s real, 0–38.4 MHz with no digital filter, 8/10/11/12 bits | 12 bits (the ADC's full resolution): ~946 Mbit/s of UDP payload, ~991 Mbit/s on the wire; 11 bits: ~866 Mbit/s |

Every DDC is the same: any of them can run at any rate. Every datagram also carries the ADC's status: its peak and
the samples clipped in each 0.85 ms window, with the window's ADC tick. A host can use these for gain control and
for timing.

A second build with a transmitter, 10 receivers and full-band snapshots in place of the wideband mode is in
[`tx/`](tx/README.md).

To use it with kiwi-offload hosts (krec and the others), run [`hl2relay`](../src/hl2relay/README.md) on a computer
near the radio. It serves the radio as a KiwiSDR's kbridge does, and adds an AGC, UTC timestamps and the external
clock reference.

## Results on hardware

Tested on an HL2 with gigabit Ethernet to a Mac, using `tools/kotest.py`:

- 15 DDCs at 768 kS/s, 16 bits: 4 s, 141,238 datagrams, **no loss** (every sample, no group dropped in the radio).
- FT8 on ten bands at once (one DDC each, 38.4 kS/s), decoded with WSJT-X's `jt9`: 65 and 59 decodes per slot on
  40 m, 43/46 on 80 m, and decodes on 160, 60, 30, 20, 17 and 15 m, with DT ≈ 0.1 s.
- Wideband at 12 bits: 10 s, 859,136 blocks at 946 Mbit/s of payload, no loss in the radio, the network or the
  host. This is ~99 % of gigabit Ethernet, so the link to the receiving computer must carry nothing else of note;
  any loss is reported (flags, tick gaps, sequence numbers). 11 bits leaves ~13 % headroom.
- Wideband at 11 bits: 2.27 M blocks over 30 s at 866 Mbit/s, none dropped in the radio. The 40 m FT8 slot
  extracted from it gave 49 decodes.
- Through `hl2relay` with krec: ten HF bands at 16 bits (107.5 Mbit/s) for 3 minutes, no group dropped in the
  radio; a 40 m recording gave 222 FT8 decodes, DT ≈ 0.1 s.
- The ADC status: clipping counted when it happened and not otherwise; the peak follows the LNA gain.

## Resources and timing (Quartus Prime Lite 20.1.1)

| | `hl2b5up_ko` | stock 74.2 `hl2b5up_cicrx` |
|---|---|---|
| Logic elements | 21,757 / 22,320 (97 %) | 21,645 (97 %) |
| M9K | 51 / 66 | |
| 9-bit multipliers | 80 / 132 | |
| 76.8 MHz (slow 85 °C) | +0.104 ns | met |
| 153.6 MHz (slow 85 °C) | +0.260 ns | −0.470 ns |
| `clock_txoutputfast` | −0.257 ns | −0.257 ns |

The only violation is the RGMII output constraint. The official release has the same one. The build is
`firmware/hl2b5up_ko.rbf` (SHA-256 `dc9d425f…087286c`).

Known issue: once, switching to 12-bit wideband for the third time in quick succession left the radio answering
ping but nothing on UDP, even a stop command, until a power cycle. The cause has not been found yet.

## Signal path

```
ADC (12 bits, 76.8 MHz)
  -> 8 x mix2 (HL2's mixer, two NCO channels each: DDCs 0..14)
  -> per DDC: first CIC stage, N = 4, decimate by 50 (integrators at full rate)
  -> 8 CIC engines (two DDCs each, time-shared): first-stage combs, second stage N = 4, R2 = 1..20
  -> scaler (per-DDC shift, round, saturate)
  -> 4 FIR copies, 40 taps, decimate by 2 (CIC droop compensated, flat to 80 % of the output band)
  -> packer (kiwi-offload groups, markers, SYNCs) -> 2048-word FIFO -> UDP
wideband: ADC -> scale to B bits -> bit-packed blocks -> the same FIFO -> UDP
```

The DDC filter is flat (0.15 dB ripple) over the inner 80 % of each output band, ±0.4 × the output rate, with
−84 dB stopband, as in kiwi-offload. The outer 20 % is the transition band. Wideband mode has no filter, so its
usable range is set only by the HL2's analogue anti-alias filter.

## Control

(In short; [`PROTOCOL.md`](PROTOCOL.md) has all of it.)

The HL2's command path is unchanged: commands can go in HPSDR EP2 frames or, simpler, as port-1025 packets
`EF FE 05 7F <addr << 1> d3 d2 d1 d0`. `EF FE 04 01` to port 1024 starts streaming (`EF FE 04 81` also turns
off the watchdog), and `EF FE 04 00` stops it. The data goes to the address and port the start packet came from.

| Address | Data |
|---|---|
| `0x0a` | LNA gain, as stock HL2: `0x40 | (dB + 12)`, dB = −12..48 |
| `0x20 + n` | NCO frequency of DDC n (0..14): f / 76.8 MHz × 2^32 |
| `0x31` | `{ddc[31:28], shift[12:8], r2[4:0]}`. R2 = 1..20, and the scaler shift `ceil(4·log2 R2)` gives unity gain. Send before `0x30`. |
| `0x30` | `{ddc[31:28], cfg[24:0]}`, the kiwi-offload config word: R = 50·R2 in `cfg[8:0]` + `cfg[24]`, mantissa code `cfg[21:19]` (0: 12, 1: 10, 2: 8, 3: 14, 4: 16 bits), enable `cfg[22]`. Restarts the DDC; a marker follows. |
| `0x32` | `[0]` wideband mode, `[2:1]` bits (0: 11, 1: 10, 2: 8, 3: 12), `[6:4]` gain ×2^g |

As in the stock gateware, the host sets the LNA gain. The gateware has no AGC of its own, but the ADC status in
every datagram gives a host what it needs for one. `hl2relay` has one. On the test antenna, medium-wave broadcast
(0.8–1.1 MHz) dominated the ADC: at +20 dB it peaked at ~50–70 % of full scale, and at +36 dB it overloaded.
A medium-wave high-pass filter would allow more gain for HF.

## Stream format

Datagrams from port 1024, all little-endian:

- `KOD1` header (12 bytes): magic, u32 datagram seq, u16 first frame offset (0), u16 payload length.
- DDC mode, `KOW2` frame (24 bytes): magic, u32 frame seq, u32 ADC status window, u32 ADC status, u32 rd_index
  (word index), u32 nwords. Then nwords 32-bit words: whole 16-word kiwi-offload groups, the same words
  kiwi-offload's `WB_PACK` produces: data groups, markers (`e = F`: tag, epoch, cfg, ADC tick at the release) and
  SYNCs (`e = E`: epoch, the DDC's next group number, before every 128th group). Where the status words are,
  kiwi-offload has u16 nch, decim, flags and out_gain; `hl2relay` rewrites them to those (15, 0, 0, 0).
- Wideband, `HLW1` frame (24 bytes): magic, u32 ADC status, u48 ADC tick of the first sample, u8 bits, u8 flags
  (bit 0: blocks dropped before this one; bit 1: real samples), u32 block seq, u32 nwords. Then the samples, B
  bits each, MSB first within each word (1024 samples a block, 896 at 12 bits).
- ADC status: `{u16 clipped samples (a wrapping count, at most 255 a window), 5 zero bits, u11 peak magnitude}` of
  the last complete 2^16-tick (0.85 ms) window. A clipped sample is one at −2048 or +2047. The status window word
  is the tick at which that window ended / 2^16.

The radio sends UDP without checksums, as the stock gateware does, so the receiver must check what it gets (the
group format makes most damage visible: see `hl2relay`).

## Layout

| Path | |
|---|---|
| `rtl/` | the new modules (`ko_*.v`) and `hermeslite_core.v` |
| `hl2/` | unmodified copies of the HL2 74.2 sources it uses (Ethernet, AD9866, mixers, control, flash) and board files |
| `project/hl2b5up_ko/` | Quartus project, 15 DDCs + wideband |
| `tx/` | the build with a transmitter ([`tx/README.md`](tx/README.md)) |
| `sim/` | Icarus Verilog testbenches: `sim/run.sh 0` (DDCs, two-tone input), `sim/run.sh 1` (wideband), `sim/run.sh 2` / `3` (impulses: the DDCs' delay, fitted by `tools/kodelay.py`), `sim/run_us.sh` (the UDP sender's datagrams, checked by `sim/check_us.py`) |
| `tools/firdesign.py` | designs the DDC FIR, writes `rtl/ko_fir_coefs.vh` |
| `tools/kodecode.py` | decodes the simulation's output words |
| `tools/kodelay.py` | fits a DDC sample's ADC tick (`2Rk + c0 + c1·R`) from the impulse simulations |
| `tools/kotest.py` | test client for the radio: `info`, `ddc`, `ft8`, `wb` |

## Build and flash

With the build host set up as in [`../gateware-build/`](../gateware-build/README.md):

```sh
rsync -a --exclude build --exclude db --exclude incremental_db gateware/ buildhost:ko-gw/
ssh buildhost '~/hl2-build/build-ko.sh hl2b5up_ko --clean'     # about 6 min
scp buildhost:ko-gw/project/hl2b5up_ko/build/hermeslite.rbf firmware/hl2b5up_ko-mybuild.rbf
build/hl2tool flash firmware/hl2b5up_ko-mybuild.rbf
```

After the restart, `hl2tool info` shows gateware 74.201 with 15 receivers. To go back, flash
`firmware/hl2b5up_cicrx.rbf`.

## Test client

```sh
tools/kotest.py info
tools/kotest.py ddc --lna 20 --secs 3 0:7.074:20:16 5:7.1:1:12        # n:MHz:R2:bits
tools/kotest.py ft8 --slots 2 --out ft8 3.573 7.074 14.074             # 12 kHz WAVs for jt9 -8
tools/kotest.py wb --bits 11 --secs 1                                  # rate, losses, ADC level, spectrum
tools/kotest.py wb --bits 11 --ft8 7.074 --out ft8                     # one FT8 slot from a wideband capture
```

`kotest.py` is written in Python and keeps up with the wideband stream only just. Over long captures it can lose
a few datagrams (0.007 % in a 30 s test), which it reports separately from drops in the radio. A full-rate
consumer should be written in C.

## Licence

The new files are GPL v3 or later, Copyright (c) 2026 madpsy. The stream format and packing sequence follow
kiwi-offload (GPL v3); the files under `hl2/` are from the Hermes-Lite 2 project (GPL v2 or later).
