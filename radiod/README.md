# hl2: a radiod driver for the Hermes-Lite 2

`hl2.c` is a front end driver for [ka9q-radio](https://github.com/ka9q/ka9q-radio)'s `radiod`, the receiver
behind UberSDR. It uses the HL2 running this repository's kiwi-offload gateware (`firmware/hl2b5up_ko.rbf`)
in wideband mode: the AD9866's own samples, 76.8 MS/s real, 0 to about 36 MHz. That is the same kind of
stream radiod gets from an RX888 over USB, here over Ethernet. radiod does all the channel processing, so
no bridge program is needed: radiod loads `hl2.so` like any other driver.

The driver:

- receives the radio's `HLW1` blocks and writes the samples into radiod's input filter;
- fills lost blocks with exactly the right number of zeros, from the ADC tick in each block, so later
  samples keep their timing;
- gives radiod a capture time for its samples (UberSDR's `capture_note()`, when radiod has it);
- controls the LNA with an AGC that runs the ADC hot, as the HL2 is meant to be run, or sets a fixed gain;
- can lock the ADC clock to a 10 MHz reference or another HL2 on CL1 and drive CL2 at 10 or 76.8 MHz, checking
  the lock from the tick rate (see [Clock reference](#clock-reference-cl1-and-cl2));
- sets the relays of an N2ADR filter board, if one is fitted: usually its receive high-pass filter, which keeps
  medium wave out of the ADC (see [Filter board](#filter-board-n2adr));
- keeps the radio's watchdog fed, so the radio stops by itself a few seconds after radiod goes away;
- restarts the stream if the radio stops sending.

## Configuration

```ini
[global]
hardware = hl2
fft-threads = 3          # 76.8 MS/s is a big FFT: see "CPU" below

[hl2]
device = hl2
samprate = 76800000      # fixed; UberSDR reads it to work out the receiver's span
address = 169.254.63.21  # default: the first HL2 that answers a broadcast discovery
bits = 12
```

| key | default | |
|---|---|---|
| `address` | discovery | the radio's name or address. Give it when anything else on the network answers HL2 discovery (UberSDR's own HPSDR emulator does). |
| `bits` | 12 | 12, 11, 10 or 8 bits a sample. 12 bits is about 975 Mbit/s on the wire, so the radio needs a gigabit link of its own; 11 bits is about 890 Mbit/s. |
| `wbgain` | 0 | 0..7: digital gain ×2^g before the samples are cut to fewer than 12 bits |
| `gain` | AGC from 20 | a fixed LNA gain, −12..48 dB; turns the AGC off |
| `agc` | on | the LNA's gain control (off when `gain` is given) |
| `agc-min`, `agc-max` | −12, 48 | its range, dB |
| `agc-target`, `agc-low`, `agc-high` | −0.5, −1.5, −0.3 | its levels, dBFS (see [AGC](#agc)) |
| `gaincal` | 0 | dBm at the antenna that gives 0 dBFS at 0 dB gain |
| `ref-in` | crystal | `crystal`, `10m` (10 MHz on CL1) or `76.8m` (another HL2's CL2 on CL1) |
| `ref-out` | off | the CL2 output: `off`, `10m` (for other equipment) or `76.8m` (for another HL2's CL1) |
| `filter` | none | the [N2ADR filter board](#filter-board-n2adr): `none`, `hpf`, a low-pass filter (`lpf160` … `lpf10`), a band (`160m` … `10m`, `120m` … `11m`) or a number, joined by `+` |
| `ref-keep` | no | leave the clock chip on the reference when radiod stops |
| `reference` | 38400000 | the crystal's true frequency in Hz, like the RX888's `reference` (27 MHz there; UberSDR's calibration writes it). The sample rate follows it, so every channel's frequency is right. |
| `latency` | 25e-6 | seconds of fixed delay (the radio's pipeline, the network) taken off capture times |
| `rcvbuf` | 64 | the data socket's receive buffer, MB |
| `state-dir` | /var/lib/ka9q-radio | where the clock chip's crystal settings are kept |
| `description` | | |

Without an external reference the crystal is typically a few ppm off. The driver measures the ADC clock
against the host's clock (best when the host is NTP- or GPS-disciplined) and prints it in its status line every
minute with `-v` (`ADC clock +0.27 ppm`); give that, or a calibration against a known signal, as `reference`:
+0.27 ppm is `reference = 38400010`. With `ref-in = 10m` leave it at 38400000. With `ref-in = 76.8m` give
the `reference` of the radio whose CL2 feeds CL1, since this radio's clock is then that radio's crystal.

### Clock reference: CL1 and CL2

The ADC's 76.8 MHz clock comes from the HL2's Versa 5P49V5923 clock chip. The chip's PLL runs a VCO from its
reference, and each output divides the VCO down: an output is VCO ÷ (2 × its divider), where a divider has a
whole part and a fine fraction. A whole-number divider gives the cleanest clock; a fractional one adds a little
jitter and can add small spurs.

**CL1, the input (`ref-in`)** replaces the 38.4 MHz crystal as the chip's reference:

| `ref-in` | What goes on CL1 | VCO | ADC divider |
|---|---|---|---|
| `crystal` | nothing | 38.4 × 68 = 2611.2 MHz | 17 |
| `10m` | a 10 MHz reference, such as a GPSDO | 10 × 288 = 2880 MHz | 18.75 |
| `76.8m` | another HL2's CL2 at 76.8 MHz | 76.8 × 34 = 2611.2 MHz | 17 |

**CL2, the output (`ref-out`)** is a 3.3 V CMOS clock from the same VCO, through its own divider. It is
therefore locked to whatever the ADC runs from: the crystal, or the reference on CL1. The PLL makes it afresh;
it is not a copy of the signal on CL1. It carries one frequency at a time, and the two settings are for different
jobs:

- **`76.8m` is for another HL2.** It is this radio's ADC clock, for the next radio's CL1 with `ref-in = 76.8m`.
  Every step is a whole number (CL2 ÷17 here; ×34 and ÷17 in the next radio), so the link adds no
  fractional-divider jitter. The gateware also restarts the chip's dividers together, so CL2 keeps a fixed
  phase to this radio's own ADC clock. The next radio can pass 76.8 MHz on from its own CL2 in turn.
- **`10m` is for other equipment.** 10 MHz is the reference input that most test and radio gear takes:
  signal generators, spectrum analysers, frequency counters, transverters, other SDRs. Behind `ref-in = 10m`
  it is exactly ÷144, so it passes the GPSDO's accuracy on. On the crystal it is ÷130.56 and only as accurate as
  the crystal: `reference` corrects radiod's arithmetic, not the clock itself.

A 10 MHz CL2 can also feed another HL2 (`ref-in = 10m` there), and the two radios are locked just the same. But
that route goes through fractional dividers (÷130.56 out of a radio on its crystal; ÷18.75 to the next radio's
ADC), so for HL2 to HL2 use 76.8 MHz. If other equipment needs 10 MHz as well, feed it from the GPSDO or a
distribution amplifier, not from the CL2 that is already carrying 76.8 MHz.

Radios linked this way share one clock: their sample rates are identical and a signal shows up at the same
frequency on all of them. They are not sample-aligned. Each radio starts its stream on its own, and its PLL locks
with a fixed phase that need not be the same from one start to the next. Direction finding, beamforming and
other coherent uses still have to calibrate the phase between radios, for example with a test signal fed to all
of them.

The chip could make other frequencies on CL2, from about 320 kHz (350 kHz behind a 10 MHz reference) upward;
the driver offers these two. Nothing below that, such as 1 PPS, can come from CL2: take it from the GPSDO.

Only use `ref-in = 10m` or `76.8m` with a reference connected. The chip doesn't report whether its PLL has
locked, so the driver checks the ADC clock against the host's: if it is not 76.8 MHz within 300 ppm a few seconds
after the switch, or drifts away later, the driver goes back to the crystal and retries later (after 1 minute,
doubling up to 30). It also reads the chip's input registers back every 10 s. The gateware has its own fallback
for a lost reference, which puts the chip back on the crystal. From `76.8m` that still gives 76.8 MHz, so only the
registers show it; from `10m` it leaves a 69.6 MHz ADC clock, as it does not restore the ADC divider. Either way
the driver then restores the crystal settings properly, CL2 included, and retries later.

### Filter board (N2ADR)

The N2ADR filter board, which sits on the HL2's I/O header, has seven relays, switched by an MCP23008 I/O expander
on the HL2's second I2C bus (address 0x20). The gateware drives them from bits 17–23 of command 0x00, the
"open collector outputs", pins 1 to 7:

| pin | bit | value | relay |
|---|---|---|---|
| 1 | 17 | 0x01 | low-pass 160 m |
| 2 | 18 | 0x02 | low-pass 80 m |
| 3 | 19 | 0x04 | low-pass 60/40 m |
| 4 | 20 | 0x08 | low-pass 30/20 m |
| 5 | 21 | 0x10 | low-pass 17/15 m |
| 6 | 22 | 0x20 | low-pass 12/10 m |
| 7 | 23 | 0x40 | receive high-pass, from about 3 MHz (the factory test wants 1.9 MHz 14 dB below 3.5 MHz) |

With no relay on, every low-pass filter is bypassed and the high-pass filter is out: the whole 0–36 MHz span
reaches the ADC. The low-pass filters are in the transmit path too, so on receive they are a band filter for one
band at most: with one switched in, the wideband stream still covers 0–36 MHz but the spectrum above that band
is cut. For a wideband receiver the useful one is the **high-pass filter alone (`filter = hpf`)**. It takes out
the medium-wave broadcast band and the strong signals below 2 MHz, which otherwise use up much of the ADC's
range, and so lets the AGC run the LNA hotter for the bands above. It also takes out 160 m.

`filter` takes names and numbers, joined by `+`, commas or spaces, and ORs them together:

| `filter` | pins | |
|---|---|---|
| `none` (also `off`, `bypass`) | – | everything through: the default |
| `hpf` | 7 | high-pass only |
| `lpf160`, `lpf80`, `lpf60` = `lpf40`, `lpf30` = `lpf20`, `lpf17` = `lpf15`, `lpf12` = `lpf10` | 1–6 | that low-pass filter only |
| `160m` | 1 | the usual N2ADR receive setting for each band on an HL2: the band's low-pass filter, and the high-pass filter on every band but 160 m |
| `80m` | 2 + 7 | |
| `60m`, `40m` | 3 + 7 | |
| `30m`, `20m` | 4 + 7 | |
| `17m`, `15m` | 5 + 7 | |
| `12m`, `10m` | 6 + 7 | |
| `120m`, `90m`, `61m`, `49m`, `41m`, `31m`, `25m`, `22m`, `19m`, `16m`, `14m`, `13m`, `11m` | 7 | the broadcast bands: the high-pass filter alone |
| `0x41`, `lpf160 + hpf`, … | | any combination. Two low-pass filters are in series, so only the lower one counts. |

The driver sets the relays when the stream starts (and again after a restart, in case the radio was power cycled)
and reads the expander back to check. If nothing answers at 0x20 it logs that no filter board was found and
leaves it. Once a minute it reads the relays again and sets them back if something else (another program, a
radio that restarted) has changed them. The gateware writes the expander only when command 0x00's bits change, so
the driver writes the expander's registers directly if they don't read back as set. The rest of command 0x00 stays 0:
its other bits would put band volts on the fan output, stop the power supply's sync clock, or set the expander's
eighth output, which the board doesn't use.

The filter is set once, from the configuration: radiod has no command for it, and every channel shares the one
wideband stream, so it can't follow the band a listener tunes to.

### AGC

The AGC runs the ADC the way the HL2 is meant to be run: as hot as it safely goes, so that the weak signals on the
quiet upper bands sit above the ADC's own noise. The radio's D4 LED (75 % of full scale) is lit much of the time and
D5 (clipping) flashes only occasionally. The radio reports the ADC's peak and clipped samples for every 0.85 ms
window; the AGC looks at them in 100 ms blocks:

- **Raise:** when the loudest blocks (the 99.5th percentile of the block peaks over the last 10 s) are below
  `agc-low`, it goes straight to the gain that brings them to `agc-target`, just under full scale. It decides again
  2 s after any change, so it reaches its gain within seconds of starting.
- **Clipping:** up to 2 blocks with clipping in 10 s are tolerated. More than that takes 3 dB off, if the band
  itself is near full scale. When the band is well under it, the clips are static crashes, which a lower gain would
  not stop. A block with 20 % of its windows clipping takes 12 dB off at once (a strong local signal).
- **Ceiling:** after a cut for clipping, the gain stays at least 1 dB under the gain that clipped for 30 s, doubling
  up to 2 minutes if it clips again. It only keeps the gain off signals that are still there: a raise goes past it as
  far as every block of the last 10 s stays under `agc-target`, so when the band goes quieter the gain comes back
  within seconds.
- **Pre-empt:** when the median of the block peaks over 3 s is above `agc-high`, it takes 3 dB off.

Every 10 minutes the driver logs how often the ADC reached 75 % and clipped, as the LEDs would have shown it.

A radiod gain command (RF_GAIN) sets the LNA and turns the AGC off, as with the RX888. Changes in the file
take effect when radiod restarts.

### DC offset

The AD9866 sits a little off zero, by an amount that grows with the LNA gain: on one radio −13 of ±2048 at
−12 dB and −164 (−22 dBFS) at +48 dB. Left in, it would be a spike at 0 Hz in the spectrum, and with no antenna
most of the input power that radiod reports. The driver takes it out of the samples before radiod sees them: a
running mean of each datagram's mean, with a time constant of about 14 ms, so it follows the AGC's gain changes
within a few tens of milliseconds. The AGC still works from the radio's own peak and clip counts, which include
the offset, because the ADC really does clip that much sooner on one side.

## Network

The radio sends nearly a gigabit per second at 12 bits, so it should have a port of its own: a second NIC
in the radiod host, or a switch port carrying nothing else. Without a DHCP server on that link the HL2
gives itself 169.254.x.y from the last two bytes of its MAC (`hl2tool info` shows the MAC), or use
`hl2tool ip set` for a fixed address. The host's port needs an address on the same subnet.

radiod has to see the radio's datagrams directly: run its container with host networking (or macvlan), not
through Docker's address translation. The driver asks for a 64 MB socket buffer, which needs
`net.core.rmem_max` raised or CAP_NET_ADMIN (a privileged container has it).

At about 85,700 packets a second, a NIC with a small receive ring loses packets whenever the kernel is a few
milliseconds late emptying it: an RTL8125's 256 slots last 3 ms. `ethtool -S` shows that as `rx_missed`, and
the driver reports a gap, filled with zeros. Keep the port's interrupt off radiod's cores, and drain it in its
own kernel thread at real-time priority, so nothing else on that core can delay it:

    echo 7 > /proc/irq/<the port's IRQ>/smp_affinity_list
    echo 1 > /sys/class/net/<port>/threaded
    chrt -f -p 50 $(pgrep "^napi/<port>")

## CPU

At 76.8 MS/s radiod's forward FFT is 1,920,000 points (`rof1920000`) every 20 ms. Without FFTW wisdom for
that size an RK3588 takes about 45 ms for one, so it needs `fft-threads = 3`. Generate wisdom for
`rof1920000` (UberSDR's `generate_wisdom.sh`) to bring that down. The driver's own threads take about half a
core on the RK3588: `hl2_rx` receiving, `proc_hl2` unpacking.

## Building

The driver is compiled against the radiod that loads it, because it uses radiod's structures directly.
Copy `hl2.c` into ka9q-radio's `src/` (after any patches) and run `make -C src hl2.so`, then install
`hl2.so` next to the other drivers (`/usr/local/lib/ka9q-radio/`). ubersdr-radiod's Dockerfile does this,
fetching `hl2.c` from this repository at the commit in its `HL2_REF`.

## Tested

On a Rock 5 ITX (RK3588) with the HL2 on its second gigabit port, with ka9q-radio 2026.08.20 and 486fca36
(October 2026) and ubersdr-radiod's patches, running UberSDR: 12 bits, 85,714 blocks a second, no gaps.

GPL v3 or later, Copyright (c) 2026 madpsy.
