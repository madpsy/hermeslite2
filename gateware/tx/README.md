# kiwi-offload gateware with transmit for the Hermes-Lite 2

A variant of the receive-only kiwi-offload gateware ([`../README.md`](../README.md)) that adds a transmitter. It
keeps the receive protocol, with 10 receivers instead of 15, and adds a transmit protocol of its own. It is not
HPSDR-compatible and doesn't try to be; a client has to speak [`protocol.md`](protocol.md).

Board ID 5 (Cyclone IV EP4CE22), gateware 74.201. Discovery reports 10 receivers and sets capability bit 0
(transmit), which `hl2tool info` shows as "kiwi-offload, receive and transmit". The image is
`firmware/hl2b5up_kotx.rbf`:

    build/hl2tool flash --latest kotx          # from the newest release
    build/hl2tool flash firmware/hl2b5up_kotx.rbf

## What it does

Receive:

- 10 independent DDCs, each 768 kHz / R2 (R2 = 1..20), 8 to 16 bits, in kiwi-offload's group format: the same
  stream and commands as the receive-only build.
- Full-band snapshots in the same stream: 16,384 consecutive ADC samples (0–38.4 MHz), up to 100 a second, for a
  waterfall of the whole band. They are paced out over 7.3 ms each, so the stream never bursts at line rate. The continuous wideband mode is left out: it needs the whole gigabit link.

Transmit:

- **I/Q** at 48 kS/s (`HLT1` datagrams), upsampled to the DAC. A burst starts at once or at a given ADC tick,
  the same clock the receive samples are stamped with, so a transmission can start to the sample, e.g. on an FT8
  slot. The radio reports the actual key-on and key-off ticks.
- **CW**: key bits in the same datagrams, scheduled like I/Q, or the key jack and PTT input. These have stock's
  timing: delay before RF and hang time.
  The envelope is a raised cosine, 4.13 ms each way, for narrower key clicks than stock's linear ramp. The linear
  ramp can be selected instead.
- **PureSignal**: from key-down to key-up, the mixers of a chosen pair of DDCs take the DAC samples in place of
  the ADC's.
- **VNA**: DDC 0 locked to the transmit NCO, its phase reset with each frequency change, so the phase between
  them repeats. The host steps the frequency, or the gateware steps it through a scan.
- **`HLS1` status**, about 133 a second while streaming:
  - state, faults, key-on/key-off ticks, buffer level;
  - forward and reflected power, PA current, temperature;
  - the ATU's state, the key and PTT inputs.

Everything around the transmitter that the stock build does:

- relay sequencing (OC outputs, GP7, T/R, PA bias) with settle times;
- TX-time LNA gain, drive level;
- the ATU (`exttuner`), serial `FA` output, band volts;
- the CL1/CL2 clock reference;
- the I2C bus for the I/O board and N2ADR filter board.

Protection doesn't depend on the host:

- TX is off at power-up;
- a watchdog ramps down if the host goes quiet;
- reflected power, over-temperature, the TX inhibit input, a key-down limit, an ATU fail and an underrun lasting
  200 ms all ramp down and latch a fault. A shorter underrun (the host held up for a moment, as a busy computer
  can be) fades the signal out and back in without unkeying.

## Results on hardware

On an HL2 into a dummy load, from a Mac over gigabit Ethernet:

- 10 DDCs at 768 kS/s, 16 bits, with snapshots at 100 a second (about 320 Mbit/s), during 3 s transmissions: no lost
  datagrams in 14 runs, through a USB Ethernet dock that dropped some in most runs before the snapshots were paced.
- A scheduled burst keyed exactly at its start tick plus the fixed delay. A 1 kHz audio tone came out 1 kHz
  above the carrier.
- CW at 20 wpm: elements of 179.8 ms and 59.9 ms against 180 and 60 ms sent.
- PureSignal: the chosen pair carried the DAC reference while the other DDCs received normally.
- VNA: the transmitter-to-DDC phase repeated within 0.11° at each frequency, host-stepped and in the gateware's
  own scan.
- Forward and reflected power, PA current and temperature update during transmission, with the PA on.

## Resources and timing (Quartus Prime Lite 20.1.1)

| | `hl2b5up_kotx` |
|---|---|
| Logic elements | 21,645 / 22,320 (97 %) |
| M9K | 64 / 66 |
| 9-bit multipliers | 87 / 132 |
| Worst setup slack (slow 85 °C) | +0.211 ns (fitter seed 5) |
| `clock_txoutputfast` | −0.257 ns, as stock (the RGMII output constraint) |

The chip is nearly full, so timing depends on the fitter seed. After any change, build seeds 1–7 and pin one that
meets timing (the project's `SEED`).

## Layout

| Path | |
|---|---|
| `protocol.md` | the transmit protocol: commands, `HLT1`, `HLS1`, CW, VNA, snapshots, sequencing, safety |
| `rtl/` | the receive modules of `../rtl/` (10 DDCs); the transmitter: `ko_txin.v` (`HLT1` in), `ko_txring.v` (the sample ring), `ko_tx.v` (scheduling, sequencing, CW, VNA, `HLS1`), `ko_firint.v`, `ko_cicint.v`, `ko_mixtx.v` (the upsampler and mixer); `ko_s1.v` (the snapshots), `ko_slowadc.v` and `ko_extamp.v` (smaller copies of stock modules); `control.v` and `hermeslite_core.v`, stock copies with the changes listed at their top |
| `project/hl2b5up_kotx/` | the Quartus project |

It shares `../hl2/` (the stock HL2 74.2 sources) with the receive-only build, which it doesn't change.

## Build

With the build host set up as in [`../../gateware-build/`](../../gateware-build/README.md):

```sh
rsync -a --exclude build --exclude db --exclude incremental_db gateware/ buildhost:ko-gw/
ssh buildhost '~/hl2-build/build-ko.sh tx/project/hl2b5up_kotx --clean'     # about 6 min
scp buildhost:ko-gw/tx/project/hl2b5up_kotx/build/hermeslite.rbf firmware/hl2b5up_kotx-mybuild.rbf
```

## Licence

The new files are GPL v3 or later, Copyright (c) 2026 madpsy. The files under `../hl2/` and the stock copies in
`rtl/` are from the Hermes-Lite 2 project (GPL v2 or later).
