# Hermes-Lite 2 kiwi-offload gateware: client protocol

How to write a program that receives from, and transmits with, a Hermes-Lite 2 running one of the two gateware images
in this repository. It covers everything a client sends and gets, on the wire, with worked examples.

| Image | Version | Receivers | Whole band | Transmit |
|---|---|---|---|---|
| `hl2b5up_ko.rbf` (receive only) | 74.201 | 15 | continuous, 76.8 MS/s ([wideband](#7-wideband-receive-only-image)) | no |
| `hl2b5up_kotx.rbf` (transmit) | 74.204 | 10 | [snapshots](#8-full-band-snapshots-transmit-image), up to about 137 a second | yes |

Both are for the Hermes-Lite 2 with board ID 5. **This isn't the HPSDR protocol**: discovery looks the same, but the
sample streams, and all of transmit, are different. Statements here describe these two versions; where the images
differ, the text says so.

Contents: [1 Overview](#1-overview) · [2 Network](#2-network) · [3 Discovery and replies](#3-discovery-and-replies) ·
[4 Commands](#4-commands) · [5 Starting and stopping](#5-starting-and-stopping) · [6 Receivers](#6-receivers) ·
[7 Wideband](#7-wideband-receive-only-image) · [8 Snapshots](#8-full-band-snapshots-transmit-image) ·
[9 ADC level and time](#9-adc-level-gain-and-time) · [10 Transmit](#10-transmit) ·
[11 `HLS1`](#11-hls1-transmit-status) · [12 Other transmit features](#12-other-transmit-features) ·
[13 Clock, I2C, EEPROM](#13-clock-reference-i2c-and-eeprom) · [14 Flashing](#14-flashing) ·
[15 Register table](#15-register-table) · [16 Example code](#16-example-code) ·
[17 Existing clients](#17-existing-clients)

## 1. Overview

A receiving client does this:

1. Find the radio: `EF FE 02` to UDP port 1024; it answers with a 60-byte reply.
2. Set the receivers up with commands (`EF FE 05 7F …` to port 1025), each answered.
3. Start the stream: `EF FE 04 81` to port 1024. Datagrams starting `KOD1` come back to the socket that sent it.
4. Stop: `EF FE 04 00` to port 1024.

A transmitting client also sends `HLT1` datagrams of samples to port 1024 and gets `HLS1` status datagrams on the same
socket as the receive stream.

Conventions in this document:

- **Byte order.** Packets that start `EF FE` are big-endian. Datagrams that start with four letters (`KOD1`, `HLT1`,
  `HLS1`) are little-endian.
- **Tick**: one cycle of the ADC clock, nominally 76.8 MHz. The tick counter is 48 bits and free-running (it wraps after
  42 days); it starts with the gateware, and nothing sets it.
- `[7:4]` means bits 7 down to 4; `{a, b}` means a's bits followed by b's, most significant first.
- Unused bits and bytes: send 0, ignore on receipt.
- "DDC n" is receiver n, counted from 0.

## 2. Network

- IPv4 and UDP. The radio listens on ports **1024** (discovery, run/stop, transmit samples, flashing) and **1025**
  (commands, and discovery too).
- The radio gets its address by DHCP. With no lease after about 15 seconds it takes its stored fixed address if it has
  one, or else 169.254.x.y, where x and y are the last two bytes of its MAC address. A fixed address can also be set
  to be used straight away ([EEPROM](#eeprom)).
- **The radio sends UDP without a checksum**, so neither your operating system nor the network tells you about a damaged
  payload. Check every datagram before using it; [6.6](#66-checking-a-datagram) says how.
- The largest datagrams are 1,444 bytes from the radio and 1,464 bytes to it: they fit a 1,500-byte MTU.
- Use gigabit Ethernet. [6.7](#67-data-rates) has the rates. Ask the operating system for a large receive buffer (the
  existing clients ask for 8 to 64 MB; on Linux raise `net.core.rmem_max`).
- There is no authentication: any host that can reach the radio can command it, stop it or transmit with it. Keep it on
  a network you trust.

## 3. Discovery and replies

Send `EF FE 02`, padded with zeros to at least 60 bytes, to port 1024, by broadcast or straight to the radio.

- While the radio is **idle**, the reply comes from port 1024 to the sender.
- While it is **streaming**, a reply to a request on port 1024 goes to the host that has the stream, not to you. Ask
  on port **1025** instead: that is always answered to the sender, from port 1025.

So a client that has the stream can get stray `EF FE` packets on its stream socket when others look for radios. Ignore
them.

The reply is 60 bytes. Commands ([4](#4-commands)) are answered with the same packet.

| Offset | Size | Field |
|---|---|---|
| 0x00 | 2 | `EF FE` |
| 0x02 | 1 | 2 idle; 3 streaming (also "erase complete", [14](#14-flashing)); 4 send the next flash block |
| 0x03 | 6 | MAC address |
| 0x09 | 1 | gateware version, major: 74 |
| 0x0A | 1 | 6: Hermes-Lite |
| 0x0B | 1 | stored settings in use: 0x80 fixed IP, 0x40 alternate MAC, 0x20 DHCP first |
| 0x0C | 1 | 0 |
| 0x0D | 4 | stored fixed IP address |
| 0x11 | 2 | stored alternate MAC, last two bytes |
| 0x13 | 1 | number of receivers: 15 or 10 |
| 0x14 | 1 | [5:0] board ID: 5. Mask off the top two bits |
| 0x15 | 1 | gateware version, minor. **200 or more: this gateware**; less: another one, which doesn't speak this protocol |
| 0x16 | 1 | capabilities: bit 0 transmit; bit 1 the key-down limit has 12 bits ([10.3](#103-setting-up)). Receive only: 0 |
| 0x17 | 4 | the command's answer, big-endian ([4](#4-commands)) |
| 0x1B | 1 | [7] key jack tip; [6] PTT; [5] PTT output; [4] internal T/R; [3] transmitting; [2:0] ignore |
| 0x1C | 2 | temperature, 12 bits, big-endian |
| 0x1E | 2 | forward power, 12 bits, big-endian |
| 0x20 | 2 | reflected power, 12 bits, big-endian |
| 0x22 | 2 | PA current, 12 bits, big-endian |
| 0x24 | 1 | 0xD2 (74.204): 0x25 to 0x2A hold diagnostics, below. 0 in the receive-only image |

°C = (raw × 3.26 / 4096 − 0.5) × 100. The others are converted in [11](#11-hls1-transmit-status). In the receive-only
image these four readings are renewed only while the radio is idle; during a stream they keep their last value.

Diagnostics in the transmit image: 0x25 [7:4] Ethernet PLL lock losses, [3:0] AD9866 PLL lock losses; 0x26 [7:4]
Ethernet speed changes, [3:0] link drops; 0x27 [7:4] drive writes that had to wait, [3:0] AD9866 start-ups. They count
from the gateware's start and stop at 15. 0x28 to 0x2A is a big-endian, Gray-coded count n of the ADC clock's cycles
in 2²⁰ cycles of the Ethernet chip's 125 MHz: the clock is n × 125 / 2²⁰ MHz.

Two radios can answer with one MAC address: many Hermes-Lites are shipped with 00:1C:C0:A2:13:DD. Tell them apart by IP
address, and have the user change one ([EEPROM](#eeprom)).

## 4. Commands

A command writes 32 bits to a 6-bit register address. Send it to port **1025**, to the radio's own address (not
broadcast):

    EF FE 05 7F  <address << 1>  <data, 4 bytes, big-endian>  then zeros to 60 bytes

The radio answers from port 1025 to the sender with the 60-byte packet of [3](#3-discovery-and-replies). At 0x17 it
has the data you sent, or what an I2C read returned.

- **One command at a time.** The answer doesn't say which command it is for. Send one, wait for its answer, then send
  the next. Throw away anything waiting in the socket before each command.
- **No answer means try again.** Besides packet loss, the radio doesn't answer a command that found its I2C bus or ADC
  control port busy. The existing clients wait 60 ms and try three times; allow about half a second for an EEPROM read.
- An answer means the command was taken. For an I2C write it comes *before* the transfer is done
  ([13](#13-clock-reference-i2c-and-eeprom)).
- Commands work whether or not the stream is running, and from any socket or host.
- Register contents last until the radio restarts. They are not reset by a stop or a start, and the last program's
  settings are still there when yours connects: set everything you depend on.

Example, LNA gain +20 dB (register 0x0A, data 0x60):

    EF FE 05 7F 14 00 00 00 60 00 00 …

## 5. Starting and stopping

To port 1024, padded with zeros to 60 bytes or more:

| Packet | |
|---|---|
| `EF FE 04 81` | start, with the stream watchdog off |
| `EF FE 04 01` | start, with the stream watchdog on |
| `EF FE 04 00` | stop |

**Where the stream goes.** To the address and port the start came from, from the radio's port 1024. That is fixed
while the radio streams: a start from another host then doesn't move it (though its watchdog bit is taken). To take a
radio over, stop it, then start it. Check first that byte 0x02 of the reply is 2 (idle), or ask the user.

**The stream watchdog.** With it on, the radio stops after about 4.3 seconds without a keepalive. The keepalive is
`EF FE 01 02` and a 32-bit sequence number (8 bytes are enough), to port 1024; the number's value isn't checked. Only
this packet counts: commands and `HLT1` don't. The existing clients that use it send one or more a second. With the
watchdog off, the radio streams until it is told to stop, or until your host answers a datagram with ICMP "port
unreachable", which most do when the program that had the socket has gone. A firewall can stop that answer.

Neither form does what the [transmit watchdog](#1010-protection) does. That one is separate, and always on.

**What a start does.** The datagram sequence number starts at 0, and every DDC is released together: each sends a marker
([6.4](#64-markers-and-syncs)), whether or not it is enabled.

**Losing the stream.** If nothing arrives for a few seconds, stop, set the receivers up again and start. Leave longer
between attempts if it doesn't help.

## 6. Receivers

### 6.1 What a DDC gives

Each DDC mixes the ADC's samples down from a frequency of its own and gives complex samples at **768 kHz / R2**, R2 =
1 to 20: 768, 384, 256, 192, 153.6, 128 … 38.4 kHz. All DDCs are alike and independent. The passband is flat to 0.15
dB within ±0.4 of the output rate (80 % of it); beyond that the filter falls off, and the stopband is −84 dB.

### 6.2 Setting one up

Write three registers, in this order:

| Register | Data |
|---|---|
| `0x20 + n` | tuning: round(f / 76,800,000 × 2³²) |
| `0x31` | [31:28] n; [12:8] shift; [4:0] R2 |
| `0x30` | [31:28] n; [24:0] the configuration word, below. **Restarts the DDC**: a marker follows |

*shift* = ceil(4 × log2 R2) keeps the gain within 6 dB of unity at every rate:

| R2 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 | 19 | 20 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| shift | 0 | 4 | 7 | 8 | 10 | 11 | 12 | 12 | 13 | 14 | 14 | 15 | 15 | 16 | 16 | 16 | 17 | 17 | 17 | 18 |

The exact gain relative to R2 = 1 is R2⁴ / 2^shift. It is 1 for R2 = 1, 2, 4, 8 and 16; for the others, divide by it if
you compare levels between rates.

The configuration word, with R = 50 × R2:

| Bits | |
|---|---|
| [8:0] | R, its low 9 bits |
| [21:19] | sample size: 0 = 12 bits, 1 = 10, 2 = 8, 3 = 14, 4 = 16 |
| [22] | enable |
| [24] | R's bit 9 (R2 = 11 and up) |

The others are 0. Example: DDC 0 at 7.074 MHz, 192 kHz (R2 = 4), 16 bits:

    0x20 = 0x17947AE1     EF FE 05 7F 40 17 94 7A E1
    0x31 = 0x00000804     EF FE 05 7F 62 00 00 08 04
    0x30 = 0x006000C8     EF FE 05 7F 60 00 60 00 C8

- To **retune**, write `0x20 + n` alone. The DDC doesn't restart and no marker comes; the change isn't marked in the
  samples.
- To **stop** a DDC, write `0x30` with enable 0.
- **Before the first start**, write `0x30` for every DDC, the unused ones too (enable 0), so that nothing of the last
  program's runs. A DDC never configured since the radio started has a configuration word of 0 in its marker.
- DDCs whose `0x30` writes come within 3.3 µs of each other restart together, which commands sent one at a time don't
  achieve. For several DDCs in step, configure them all, then start the stream: they are released on the same tick.
- If your client only receives and the radio has the transmit image, write `0x34` = `0x00000F00` first: transmit, tune
  carrier, key jack and PureSignal all off, whatever the last program left on.

### 6.3 The datagrams

Little-endian:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `KOD1` |
| 4 | 4 | datagram number: 0 at a start, then up by one with each |
| 8 | 2 | 0 |
| 10 | 2 | the datagram's length − 12 |
| 12 | 4 | `KOW2` |
| 16 | 4 | frame number |
| 20 | 4 | ADC status window ([9](#9-adc-level-gain-and-time)) |
| 24 | 4 | ADC status |
| 28 | 4 | word index: 32-bit words sent before this datagram's |
| 32 | 4 | number of words that follow: a multiple of 16, at most 352 |
| 36 | | the words, 32 bits each |

The words are **groups of 16**: 1 to 22 groups a datagram. The radio sends a datagram when it has 22 groups, or fewer
once some have waited about 0.26 ms.

In each group's first word, [31:28] is the **tag** and [27:24] the **type or exponent**, e:

| Tag | e | Group |
|---|---|---|
| 0 to 14: a DDC | 15 | marker |
| | 14 | SYNC |
| | 0 to 8 | samples |
| 15 | 3 | snapshot header ([8](#8-full-band-snapshots-transmit-image)) |
| | 1 | snapshot samples |

### 6.4 Markers and SYNCs

A **marker** says that a DDC has started afresh: after a start, or after a write to its `0x30`. Everything about the
samples that follow is in it, so take the rate and sample size from the marker, not from what you last wrote.

| Word | |
|---|---|
| 0 | {tag, 15, epoch[7:0], cfg[23:8]} |
| 1 | {cfg[7:0], 0000000, cfg[24], tick[47:32]} |
| 2 | tick[31:0] |
| 3 to 15 | 0 |

*cfg* is the word written to `0x30`. *epoch* counts that DDC's restarts, modulo 256. *tick* is the ADC tick at the
restart. The DDC's groups are numbered from 0 again.

A **SYNC** comes before the first group of samples after a marker, and again before every group whose number is a
multiple of 128:

| Word | |
|---|---|
| 0 | {tag, 14, epoch[7:0], number of the DDC's next group[15:0]} |
| 1 to 15 | 0 |

### 6.5 Samples

Take the 16 words of a group as one 512-bit string, word 0 first, each word's most significant bit first. (On the wire
each word's bytes are in little-endian order: read the words first, then join them.) After the 8 bits of tag and e
come S pairs of M-bit two's-complement numbers, then zeros:

| Sample size M | 8 | 10 | 12 | 14 | 16 |
|---|---|---|---|---|---|
| pairs S | 31 | 25 | 21 | 18 | 15 |
| largest e | 8 | 6 | 4 | 2 | 0 |

- **In each pair the imaginary part (Q) comes first, then the real part (I).** That way round, a signal above the DDC's
  frequency is at a positive frequency. Take them the other way round and the spectrum is mirrored.
- The value is the number × 2^e, and ±32,768 is full scale. The radio picks the smallest e that fits the group's largest
  value, so strong and weak signals both keep their resolution.

For 16 bits this is simple: pair k is the 32 bits that start 8 bits into word k.

### 6.6 Checking a datagram

Because there are no UDP checksums, throw away a datagram whole, and treat it as lost, unless:

- it starts `KOD1`, bytes 8 and 9 are 0, and the length at 10 is right;
- it goes on with `KOW2`, the number of words is a multiple of 16, and it matches the datagram's length;
- when its number follows on from the last one's, its word index is the last one's plus the last one's words;
- every tag is a DDC the radio has, or 15; every e is one in the table above, and no larger than its sample size allows;
- the parts of markers, SYNCs and sample groups that must be 0 are 0.

### 6.7 Data rates

On the wire, with all Ethernet overheads, when datagrams go out full: 28.3 Mbit/s for a DDC at 768 kHz and 16 bits,
23.6 at 14, 20.2 at 12, 17.0 at 10 and 13.7 at 8, and in proportion at lower rates. Fifteen DDCs at 768 kHz and 16
bits: 425 Mbit/s.

With little to send, datagrams go out part full, so a DDC on its own takes more. Measured at 16 bits:

| Rate, kHz | 768 | 384 | 192 | 96 | 48 | 38.4 |
|---|---|---|---|---|---|---|
| Mbit/s | 29.4 | 16.2 | 9.2 | 5.9 | 4.3 | 3.4 |
| datagrams/s | 3,658 | 3,658 | 3,200 | 3,200 | 3,200 | 2,560 |

### 6.8 Lost samples

Samples go missing in two ways: datagrams lost on the way (a gap in the datagram numbers), and groups that the radio
dropped because its buffer was full (no gap). The SYNCs show both. Keep, for each DDC, a count of its groups since its
marker. At a SYNC:

- **the same number**: nothing is missing;
- **the SYNC's is higher**: that many groups, of S samples each, are missing since the last SYNC. Put that many zeros
  in where the datagrams were lost, or just before the SYNC if none were;
- **lower, or another epoch**: you have missed a marker. Drop that DDC's samples until the next one.

Hold a DDC's samples until its next SYNC and you can put the zeros in before you use them. That is 2.5 ms at 768 kHz
and 16 bits, 50 ms at 38.4 kHz. From each SYNC on, sample n is then the DDC's nth again. With more than one loss
between two SYNCs the total is still right, but not how it divides between them, so the samples from the first loss to
the SYNC can be out of place.

The number is 16 bits and wraps: 65,536 groups are 1.28 seconds at 768 kHz and 16 bits. After a break of more than
half that, how much is missing can't be told from it. Restart the DDC (write its `0x30` again) for a new marker.

### 6.9 When a sample was taken

Sample n after a marker was at the antenna at tick

    marker tick + 2 × R × n − (975 × R2 + 53)

The last part is the filters' delay, 13 µs at 768 kHz and 255 µs at 38.4 kHz, found by simulating the gateware's own
filters. It is right to within a few ticks. DDCs at one rate released together have samples at the same ticks. To turn
ticks into UTC, see [9](#9-adc-level-gain-and-time).

## 7. Wideband (receive-only image)

The ADC's own samples: 76.8 MS/s, real, 0 to 38.4 MHz, with no digital filter. It takes the place of the DDCs while it
is on. The transmit image doesn't have it (a radio with capability bit 0 set): **don't write `0x32` there**, as it
restarts every DDC instead.

| Register | Data |
|---|---|
| `0x32` | [0] wideband on; [2:1] sample size: 0 = 11 bits, 1 = 10, 2 = 8, 3 = 12; [6:4] g: gain × 2^g |

`0x32` = 7 is 12 bits with no gain. Set it before or during a stream. Going back to `0x32` = 0 restarts every DDC with
a new marker. The frame numbers and indexes in both formats start at 0 again at a change; the datagram number doesn't.

| Offset | Size | Field |
|---|---|---|
| 0 | 12 | `KOD1` header, as in [6.3](#63-the-datagrams) |
| 12 | 4 | `HLW1` |
| 16 | 4 | ADC status ([9](#9-adc-level-gain-and-time)) |
| 20 | 6 | tick of the first sample |
| 26 | 1 | bits a sample, B |
| 27 | 1 | flags: bit 0, the radio dropped blocks just before this one; bit 1, real samples: always 1 |
| 28 | 4 | block number |
| 32 | 4 | number of words that follow |
| 36 | | the words |

| B | Samples | Words | Datagram | Blocks/s | UDP payload | On the wire |
|---|---|---|---|---|---|---|
| 12 | 896 | 336 | 1,380 bytes | 85,714 | 946 Mbit/s | 992 Mbit/s |
| 11 | 1,024 | 352 | 1,444 | 75,000 | 866 | 906 |
| 10 | 1,024 | 320 | 1,316 | 75,000 | 790 | 829 |
| 8 | 1,024 | 256 | 1,060 | 75,000 | 636 | 676 |

Samples are B-bit two's complement, packed end to end across the words, each word's most significant bit first. There
is no padding. A sample is round(x × 2^g / 2^(12 − B)), limited to B bits, with x the 12-bit ADC sample. At 12 bits
with g = 0 it is the ADC sample itself, and full scale is ±2,048.

**Place each block by its tick.** The next block's tick is this one's plus the number of samples. A larger step is
samples lost, on the way or in the radio: put zeros in their place. The block number counts blocks sent, not those the
radio dropped.

At 12 bits the link must carry nothing else, and the radio needs a network port to itself. 11 bits leaves some room.

## 8. Full-band snapshots (transmit image)

16,384 consecutive ADC samples, 0 to 38.4 MHz, taken at intervals, for a spectrum of the whole band. They come in the
`KOW2` stream among the DDCs' groups, whenever there is room.

| Register | Data |
|---|---|
| `0x38` | [0] on; [23:8] period in units of 1,024 ticks: 750 = 100 a second; 0 = as fast as they go, about 137 a second |

`0x38` = `0x0002EE01` turns on 100 a second, which adds about 30 Mbit/s. A snapshot is a header group, then 547 groups
of samples:

| Group | Word 0 | Words 1 to 15 |
|---|---|---|
| header | {15, 3, id[7:0], 0[15:0]} | 1: {0[15:0], tick[47:32]}; 2: tick[31:0], the first sample's; 3: 16,384; the rest 0 |
| samples | {15, 1, id[7:0], c[15:0]} | samples 30c to 30c + 29, two a word, the earlier in [31:16] |

Each sample is the 12-bit ADC value, sign-extended to 16 bits. c counts from 0 to 546; the last group has 4 samples,
then zeros. Sample k was taken at the header's tick + k. *id* counts snapshots, modulo 256. If a group is missing,
drop the snapshot.

A real FFT of all the samples gives 8,192 bins of 4.69 kHz.

## 9. ADC level, gain and time

**ADC status.** The radio measures the ADC in windows of 65,536 ticks (0.85 ms), and puts the last complete window's
result in every datagram:

| Bits | |
|---|---|
| [10:0] | the window's largest magnitude, 0 to 2,047 (full scale) |
| [15:11] | 0 |
| [31:16] | clipped samples, counted since the gateware started; it wraps. At most 255 are counted in a window |

In `KOW2` the ADC status window word is the tick at which that window ended, divided by 65,536. (In kiwi-offload's own
`KOW2` these two words hold something else.)

**LNA gain.** `0x0A` = `0x40 | (dB + 12)`, dB = −12 to 48. The radio has no AGC of its own: watch the peak and the
clip count and set the gain. The gain moves every level in the stream, so keep it in your calculation of signal
strength. [`hl2relay`](../src/hl2relay/README.md) describes an AGC that works.

**Ticks and UTC.** The radio doesn't know the time. A new status window goes out within microseconds of its end while
data flows, so the *earliest* arrivals, over a few seconds, of (arrival time − window × 65,536 / clock rate) give the
relation between ticks and your computer's clock, plus the network's fixed delay of some tens of microseconds. A
straight line through them also gives the ADC clock's true rate. Use the kernel's receive timestamps if you can
(`SO_TIMESTAMPNS`, `SO_TIMESTAMP`). [`timemap.h`](../src/hl2relay/timemap.h) does this.

**Frequency error.** The clock's error moves every frequency alike. To correct it, divide by the clock's true rate
instead of 76,800,000 in the tuning word.

## 10. Transmit

Transmit image only: reply byte 0x15 is 200 or more **and** byte 0x16 has bit 0 set. Never send `HLT1` to any other: the
receive-only image, like stock gateware, looks for an `EF` and then an `FE` anywhere in a datagram, and could take samples for
a command, even a flash erase.

> **Before you transmit**: test into a dummy load, with a short key-down limit. Use only the frequencies, power and
> modes your licence allows, with the right low-pass filter in circuit. The gateware doesn't check any of these.

### 10.1 How it works

You send I/Q samples at 48 kHz (or CW key bits) in `HLT1` datagrams. The radio buffers up to 2,040 samples (42.5 ms),
switches the relays, transmits, and switches back. One uninterrupted transmission is a **burst**. The radio reports
with `HLS1` ([11](#11-hls1-transmit-status)), on the same socket as the receive stream.

**The receive stream has to be running to transmit.** Without it the relays and the PA stay off and no `HLS1` is sent.
Stopping the stream in mid-burst cuts the relays at once, with no ramp: end the burst first.

### 10.2 Order of things

1. Start the receive stream (an enabled DDC isn't required).
2. Write the settings of [10.3](#103-setting-up).
3. Start the keepalive: one command at least every 100 ms, for as long as transmit is allowed.
4. Allow transmit: `0x34` = `0x00000F03`. **Wait for its answer**: samples that arrive before transmit is allowed are
   dropped, and the rest of that burst with them.
5. Send the burst, at the pace of [10.6](#106-pace).
6. When `HLS1` says idle again, write `0x34` = `0x00000F00`, if you have finished.

### 10.3 Setting up

| Register | Data | After a restart |
|---|---|---|
| `0x33` | transmit frequency: round(f / 76,800,000 × 2³²) | 0 |
| `0x01` | the same in Hz: only for the amplifier's serial `FA` output and band volts | 0 |
| `0x09` | [31:28] drive, 0 to 15; [19] PA on; [18] with the PA off, keep the internal T/R relay in receive; [23], [20]: [12](#12-other-transmit-features) | 0 |
| `0x35` | [6:0] OC outputs while transmitting; [7] GP7 while transmitting; [15:8] *settle*, ms; [23:16] *rf_delay*, ms; [31:24] *ptt_out_delay*, ms | 0, 0, 10, 30, 20 |
| `0x36` | [7:0] transmit watchdog, × 10 ms; {[31:28], [15:8]} longest key-down, s; [27:16] reflected-power trip, raw reading | 200, 120, 4,095 |
| `0x37` | hold after the last sample, ms (at least 5) | 15 |
| `0x17` | [6:0] pre-fill, ms | 20 |
| `0x0E` | LNA gain while transmitting: `0xC000 + ((dB + 12) << 8)`; 0: as in receive | 0 |
| `0x00` | [23:17] OC outputs in receive; [13] GP7 in receive | 0 |

- The key-down limit's high bits [31:28] count only with capability bit 1. Without it the limit is at most 255 s.
- **A key-down limit of 0 or a watchdog of 0 stops all transmission.** A reflected-power trip of 4,095 never trips.
- OC outputs drive a filter board's relays. On the N2ADR board: 0x01 160 m, 0x02 80 m, 0x04 60/40 m, 0x08 30/20 m,
  0x10 17/15 m, 0x20 12/10 m low-pass filters, and 0x40 the receive high-pass.
- A write to `0x00` while transmitting is kept, and takes effect after key-up.
- With `0x0E` [15] set, a new receive gain (`0x0A`) also waits for key-up. Without it, `0x0A` acts at once,
  transmitting or not.

What hl2trx uses: *settle* 10, *rf_delay* 30, *ptt_out_delay* 20, watchdog 50 (500 ms), hold 15, pre-fill 20, 8 dB of
LNA gain while transmitting.

### 10.4 Transmit control, `0x34`

| Bits | |
|---|---|
| [0] | transmit allowed. 0 ends a burst, with a ramp |
| [1] | 1: clear the faults |
| [2] | key jack on ([12](#12-other-transmit-features)) |
| [3] | loopback: everything runs, but relays, PA and DAC output stay off, and the receivers get the transmit samples instead of the ADC's. For tests without a signal |
| [4] | tune carrier on |
| [5] | CW: a linear ramp in place of the raised cosine |
| [6] | keep the PTT output off |
| [11:8] | PureSignal pair; **15: none** |
| [31:16] | tune carrier's level; 65,535 is full scale |

Each write sets all of them. Always give [11:8] its value: leaving it 0 chooses pair 0, not none. After a restart the
register is 0, except the pair, which is 15.

### 10.5 `HLT1`

To port 1024, from any socket (use the stream's). Little-endian:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `HLT1` |
| 4 | 4 | datagram number: any start, up by one with each. `HLS1` repeats it |
| 8 | 4 | index in the burst of this datagram's first sample. Just keep counting: the radio compares it modulo 2²⁴ |
| 12 | 6 | start tick, for a scheduled burst; else 0 |
| 18 | 1 | flags |
| 19 | 1 | format: 0 I/Q, 1 CW |
| 20 | 2 | number of samples, 0 to 360 |
| 22 | 2 | burst number |
| 24 | 4 each | the samples |

| Flag | |
|---|---|
| bit 0 (1) | key: set in every datagram |
| bit 1 (2) | the burst's last datagram |
| bit 2 (4) | scheduled: start at the start tick (in the burst's first datagram) |
| bit 4 (16) | abort: end the burst now, with a ramp. No samples needed |

An abort, or a datagram without the key flag, acts only on the current burst, and only before its last flag. After that,
stop it with `0x34` [0] = 0.

**I/Q samples** are s16 I, then s16 Q. |I + jQ| = 32,767 is the DAC's full scale. Leave some room for fast steps: the
filters overshoot by up to about 12 %, and what goes over is clipped.

> **The spectrum is turned over.** A positive frequency in your samples goes out *below* the transmit frequency. Send
> the **complex conjugate** (Q negated) of ordinary I/Q, in which upper sideband is at positive frequencies. A tone f
> above the transmit frequency is I = cos 2πft, Q = −sin 2πft. This is only for transmit; the receive samples are the
> right way round.

**CW samples** are one u32 for each 48 kHz sample: bit 0 is the key, the rest is ignored. The radio shapes each element
with a 4.13 ms raised cosine. The carrier is exactly on the transmit frequency, at the DAC's full scale.

A **burst** starts with index 0 and a burst number different from the last one. Add 1 for each new burst. In a burst:

- index = the next expected: normal;
- index higher: the samples between are sent as zeros, and fault *gap*;
- index lower, or another burst's number: the datagram is dropped and counted late, and fault *late*;
- no room in the buffer: the datagram is dropped, and fault *overflow*. The next one then makes a gap.

A new burst's first datagram while one is still open (no last flag yet) aborts the open one. After a last flag, the
next burst can be sent at once: one plays and one waits. If it comes before the hold ends, the relays stay in transmit
between them.

Example: the start of an immediate I/Q burst, datagram 1, burst 7, 360 samples, the first two (1000, 0) and (0, −1000):

    48 4C 54 31  01 00 00 00  00 00 00 00  00 00 00 00 00 00  01  00  68 01  07 00
    E8 03 00 00  00 00 18 FC  …

### 10.6 Pace

The radio plays 48,000 samples a second *by its own clock*. Send 360-sample datagrams 7.5 ms apart, keeping the buffer
about 1,440 samples (30 ms) full:

- Send the first four datagrams together, then one every 7.5 ms from a monotonic clock.
- Your clock and the radio's differ. In a long burst, watch the buffer level in `HLS1` and shift your timing slowly to
  hold it.
- Never send faster to catch up after a delay: the buffer holds 2,040 samples and the rest would be dropped.

**Running out.** If the buffer empties before the last flag, the radio fades the signal out over 5.3 ms, stays keyed,
and fades it back in when samples come (in CW, the key goes up): fault *underrun*. Go on from where you were; the
burst is now that much later. After 200 ms with nothing it ends the burst.

### 10.7 Timing of a burst

An **immediate** burst (no scheduled flag) begins when its first datagram arrives:

| Time | |
|---|---|
| 0 | OC outputs and GP7 to transmit; transmit LNA gain |
| *settle* | T/R relays, PTT output, and PA bias if the PA is on |
| *rf_delay*, once the pre-fill is in the buffer | the first sample |
| the last sample + hold | T/R relays, PA and PTT output off |
| + *ptt_out_delay* | OC outputs and LNA gain back to receive |

Keep the pre-fill and *rf_delay* under about 35 ms: the samples sent meanwhile have to fit the buffer.

A **scheduled** burst takes its first sample at its start tick exactly. The relays begin *rf_delay* + 1 ms before it.
The first datagram has to be there before that: send it about 10 ms before the relays begin, or earlier. Hold the
others until about 30 ms before the start tick, because everything that waits takes room in the buffer, then go on at
the normal pace. If the first comes too late, the burst isn't sent: fault *not settled*. Get the tick to aim for from
`HLS1`'s tick or from [9](#9-adc-level-gain-and-time).

**Delay to the DAC.** Sample k leaves the DAC at (first sample's tick) + 1,600 × k + 104,870 (1.37 ms), measured at
the half-way point of a step. CW's envelope starts moving at (first sample's tick) + 1,600 × k, and is half-way 2 ms
later.

### 10.8 Ending

- **Normally**: set the last flag on the final datagram.
- **At once**: write `0x34` with [0] = 0, or send an abort if the last flag hasn't gone yet. Either fades out over
  5.3 ms (CW: 4.13 ms).
- After the radio itself has ended a burst (a fault), stop sending. It drops what still comes of that burst.

### 10.9 Tune carrier

`0x34` with [0] and [4] set and a level in [31:16] gives a steady carrier on the transmit frequency, with the same
sequencing, until [4] or [0] is 0. No `HLT1` is needed, but the keepalive is. Example, a quarter of full scale:
`0x40000F11`. If the radio ends it (key-down limit, reflected power), write [4] = 0 before trying again.

### 10.10 Protection

The gateware does these by itself. Each fades the signal out, unkeys, and leaves a fault set:

| Cause | |
|---|---|
| transmit watchdog | no command and no `HLT1` for the time in `0x36`. **Transmit is then no longer allowed**: write `0x34` again |
| key-down limit | the time in `0x36` |
| reflected power | over the trip in two readings in a row (4 to 8 ms) |
| temperature | the board is over its limit |
| transmit inhibit input | grounded |
| ADC/DAC clock | it lost lock |
| underrun | 200 ms without samples |

Except after the watchdog, transmit stays allowed: a new burst will go out if the cause has gone. So **watch the
faults**, and stop sending when one of these appears.

Transmit is not allowed after a restart. The stream's keepalive ([5](#5-starting-and-stopping)) doesn't feed the
transmit watchdog; commands do.

## 11. `HLS1`: transmit status

48 bytes, from port 1024 to the stream's destination, only while the stream runs: for each `HLT1`, at every change of
state, faults or inputs, and every 100 ms while transmit is allowed. One can stand for several events that came
together. Little-endian:

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `HLS1` |
| 4 | 4 | number of the last `HLT1` received |
| 8 | 2 | current burst number |
| 10 | 2 | samples in the buffer |
| 12 | 1 | state |
| 13 | 1 | 0 |
| 14 | 2 | faults |
| 16 | 6 | tick now |
| 22 | 6 | key-on tick of the latest transmission |
| 28 | 6 | its key-off tick (while transmitting: so far) |
| 34 | 2 | forward power, raw 12 bits |
| 36 | 2 | reflected power, raw |
| 38 | 2 | temperature, raw |
| 40 | 2 | PA current, raw |
| 42 | 2 | samples filled with zeros in gaps, a wrapping count |
| 44 | 2 | datagrams dropped as late, a wrapping count |
| 46 | 1 | inputs: bit 0 key jack tip, bit 1 ring, bit 2 transmit inhibit |
| 47 | 1 | 0 |

| State | |
|---|---|
| 0 | transmit not allowed |
| 1 | idle |
| 2 | waiting, for the pre-fill or the start tick |
| 3 | switching: relays and *rf_delay* |
| 4 | transmitting a burst |
| 5 | ending: the hold and *ptt_out_delay* |
| 6 | tune carrier |
| 7 | keyed by the key jack |

| Fault bit | | What it means |
|---|---|---|
| 0 | underrun | the buffer emptied before the last flag |
| 1 | overflow | a datagram didn't fit |
| 2 | gap | samples missing; sent as zeros |
| 3 | late | a datagram dropped: old samples or another burst's |
| 4 | watchdog | the host went quiet |
| 5 | inhibit | the transmit inhibit input |
| 6 | temperature | too hot |
| 7 | reflected power | over the trip |
| 8 | not settled | a scheduled burst came too late |
| 9 | key-down limit | |
| 10 | abort | a burst was aborted |
| 11 | clock | the ADC/DAC clock lost lock |

Faults stay set until `0x34` [1] clears them. Clear them before each transmission, and take any you see as that
transmission's. Bits 12 to 15 are 0; ignore them if a later version uses them.

**Key-on and key-off ticks** enclose the time with a signal on the DAC, with some margin. Use them to mark received
samples that hold your own transmission.

**Conversions.** Temperature: [3](#3-discovery-and-replies). PA current in amperes: raw × 3.26 / 4096 / 50 / 0.04.
Forward and reflected power aren't linear, and vary between radios: hl2trx interpolates in the table of
[`power.rs`](../transceiver/server/crates/hl2/src/power.rs), which is for an N2ADR filter board and is right to within
some tens of per cent. The readings are renewed every 4 ms.

## 12. Other transmit features

**Key jack.** With `0x34` [2] set, the jack transmits CW with no host samples: tip = key, ring = PTT. The first
element comes *rf_delay* after the press, and all later ones are delayed alike. A press shorter than that is dropped.
`0x10` is the hang time in ms: [31:24] = ms >> 2, [17:16] = ms & 3. The ring keeps the radio in transmit while
grounded. The keepalive and transmit allowed are needed. There is no sidetone; both inputs are in `HLS1` whether the
jack is on or off.

**PureSignal.** With pair n in `0x34` [11:8], DDCs 2n and 2n + 1 get the transmitter's DAC samples in place of the
ADC's, from key-down to key-up. That is the reference. A DDC outside the pair, on the same frequency, gets the
amplifier's output through the ADC, at the gain of `0x0E`. Give both the same rate and start them together to have the
same ticks. For example pair 1: DDC 2 the reference, DDC 0 the output. The correction is up to you; `HLT1` carries the
corrected samples.

**External tuner (AH-4 type).** Set `0x09` [20] to start a tuning cycle, and send a carrier; clear it when done. The
gateware holds the DAC's output off except while the tuner wants a carrier and after it has finished. It isn't
reported: `HLS1` byte 13 is always 0 in 74.204 and a failure sets no fault, though the DAC's output stays off until
[20] is cleared. Watch the forward power.

**Network analyser.** With `0x09` [23] set, the PA and the internal T/R relay stay off, DDC 0 follows the transmit
frequency (its own is ignored), and both oscillators' phases are reset at each frequency change, so the phase between
them is repeatable. Transmit the tune carrier. Then either:

- step the frequency yourself: write `0x33` for each point and average DDC 0's samples; or
- let the gateware scan: `0x33` = the first frequency; `0x18` = [15:0] points, [31:16] time a point in units of 256
  ticks; `0x19` = the step, as a tuning word; then `0x1A` = the low 32 bits of the start tick, which arms it. Point p
  of round r begins at start + (r × points + p) × time × 256. It repeats until `0x09` [23] or the points are 0. Leave
  out the first part of each point while the filters settle, and use at least 192 kHz and 100 µs a point.

**Band volts.** `0x00` [11] makes the fan's output a band-voltage signal that follows `0x01`. The fan is then not
controlled.

## 13. Clock reference, I2C and EEPROM

### I2C

| Register | Bus |
|---|---|
| `0x3C` | 1: the clock chip (Versa, address 0x6A) |
| `0x3D` | 2: filter board, I/O board, EEPROM |

Data: write {0x06, 0x80 \| address, register, value}; read {0x07, 0x80 \| address, register, 0}. A read answers with
four bytes, the first in the answer's lowest byte.

- A write is answered *before* its transfer is done, and an I2C command that comes during a transfer is lost, though
  it is answered. Wait 2 ms after each write, and read back what matters.
- `0x00` uses bus 2 as well when it changes an output. The transmit image repeats it until it takes; in the
  receive-only image leave 2 ms around it.

### Clock reference

The clock chip can take its reference from the CL1 input (10 MHz, or 76.8 MHz from another Hermes-Lite 2), and send
either out on CL2. That is a sequence of register writes: take it from
[`clock.rs`](../transceiver/server/crates/hl2/src/clock.rs), which reads each one back and can return to the crystal.
The ADC clock comes from this chip, so ticks and frequencies jump and samples are lost while it changes. Write `0x39`
= 8 after turning CL2 on, to bring it in step.

74.204 goes back to the crystal at each restart. 74.201 doesn't do it completely: before restarting a radio that is on
CL1, put it back on the crystal, or its clock can run at a wrong rate until it is switched off and on.

### EEPROM

An MCP4662 on bus 2, address 0x2C. Register r is written at `r << 4` and read at `r << 4 | 0x0C`; the value read is in
bits [15:8] of the answer.

| r | |
|---|---|
| 0x06 | 0x80 use the fixed IP; 0x40 use the alternate MAC; 0x20 try DHCP before the fixed IP. Keep the other bits |
| 0x08 to 0x0B | fixed IP address |
| 0x0C, 0x0D | the alternate MAC's last two bytes; the rest is always 00:1C:C0:A2 |

Example: reading 0x06 is `0x3D` = `0x07AC6C00`; writing 0x40 to it is `0x3D` = `0x06AC6040`. Allow 50 ms after each
write, then read it back. The radio reads these only as it starts. There is no netmask or gateway to set.

`0x3A` = 1 restarts the radio, but only while it isn't streaming.

## 14. Flashing

[`hl2tool`](../README.md#hl2tool) and hl2trx do this; most clients needn't. The radio must be idle. All to port 1024:

1. `EF FE 03 02`, padded to 60 bytes: erase. It takes a few seconds, and is answered with a reply of type 3.
2. `EF FE 03 01`, the number of 256-byte blocks (32 bits, big-endian), then one block. Pad the last with 0xFF. Each is
   answered with a reply of type 4; wait for it before sending the next.
3. After the last block the radio restarts by itself. Find it again: its address may have changed.

The image is at most 1 MB. Check that it is a Cyclone IV image for this board before you erase. The answers go to
whoever last sent *anything* to port 1024, so another program looking for radios can take them: send 60 zero bytes to
port 1024 now and then to get them back. If it stops half-way, the radio has to be switched off and on; it then starts
its factory gateware, which this never touches, and can be flashed again.

## 15. Register table

RX: the receive-only image. TX: the transmit image. Registers not listed do nothing useful here: don't write them.

| Address | Image | |
|---|---|---|
| `0x00` | both | OC outputs, GP7, band volts |
| `0x01` | both | transmit frequency in Hz, for the serial output and band volts |
| `0x09` | TX | drive, PA, tuner, network analyser |
| `0x0A` | both | LNA gain |
| `0x0E` | TX | LNA gain while transmitting |
| `0x10` | TX | key jack hang time |
| `0x17` | TX | pre-fill |
| `0x18` to `0x1A` | TX | network analyser scan |
| `0x20` to `0x2E` | both | receivers' frequencies (`0x29` is the last in TX) |
| `0x30` | both | a receiver's configuration; restarts it |
| `0x31` | both | a receiver's rate and shift |
| `0x32` | RX | wideband |
| `0x33` | TX | transmit frequency |
| `0x34` | TX | transmit control |
| `0x35` | TX | relay sequence |
| `0x36` | TX | watchdog, key-down and reflected-power limits |
| `0x37` | TX | hold |
| `0x38` | TX | snapshots |
| `0x39` | both | [3:0] = 8: bring CL2 in step |
| `0x3A` | both | [0] = 1: restart |
| `0x3B` | both | raw write to the AD9866. For gateware tests: it can upset the radio until it restarts |
| `0x3C`, `0x3D` | both | I2C bus 1, bus 2 |

## 16. Example code

Python 3, standard library only. It is meant to be read: Python is too slow for more than a few receivers at a time.
First, talking to the radio:

```python
import math, socket, struct, time

def discover(sock, ip, port=1024):
    """The radio's 60-byte reply, or None. Use port 1025 if it may be streaming to someone."""
    sock.settimeout(0.5)
    sock.sendto(b'\xef\xfe\x02' + bytes(60), (ip, port))
    try:
        d, src = sock.recvfrom(2048)
    except socket.timeout:
        return None
    return d if len(d) >= 60 and d[:2] == b'\xef\xfe' else None

def command_packet(addr, data):
    return (b'\xef\xfe\x05\x7f' + bytes([addr << 1]) + struct.pack('>I', data)).ljust(60, b'\0')

def command(sock, ip, addr, data):
    """Write a register; returns the answer's 32 bits. `sock` is for commands only, not the stream's."""
    for _ in range(3):
        sock.setblocking(False)
        try:
            while True:
                sock.recv(2048)                 # old answers
        except BlockingIOError:
            pass
        sock.settimeout(0.06)
        sock.sendto(command_packet(addr, data), (ip, 1025))
        try:
            d = sock.recv(2048)
        except socket.timeout:
            continue
        if len(d) >= 60 and d[:2] == b'\xef\xfe':
            return struct.unpack_from('>I', d, 0x17)[0]
    raise TimeoutError(f'no answer to command 0x{addr:02x}')

def run_packet(on):
    return (b'\xef\xfe\x04' + (b'\x81' if on else b'\x00')).ljust(64, b'\0')

def tuning(hz, clock=76.8e6):
    return round(hz / clock * 2**32) & 0xffffffff

def ddc_registers(n, hz, r2, bits, enable=True):
    """The three writes that set receiver n up, in order."""
    shift = math.ceil(4 * math.log2(r2))
    r = 50 * r2
    code = {12: 0, 10: 1, 8: 2, 14: 3, 16: 4}[bits]
    cfg = (r & 0x1ff) | (r >> 9) << 24 | int(enable) << 22 | code << 19
    return [(0x20 + n, tuning(hz)), (0x31, n << 28 | shift << 8 | r2), (0x30, n << 28 | cfg)]
```

Reading the receivers. `samples[n]` collects receiver n's complex samples, with zeros where groups were lost:

```python
BITS = {0: 12, 1: 10, 2: 8, 3: 14, 4: 16}       # cfg[21:19]
PAIRS = {8: 31, 10: 25, 12: 21, 14: 18, 16: 15}

def signed(v, bits):
    return v - (1 << bits) if v >> (bits - 1) else v

def group_samples(words, bits):
    """One group of samples: complex numbers, full scale 1.0."""
    e = words[0] >> 24 & 15
    whole = int.from_bytes(struct.pack('>16I', *words), 'big')      # 512 bits, the first word's top bit first
    out = []
    at = 512 - 8                                                    # after the tag and e
    for _ in range(PAIRS[bits]):
        q = signed(whole >> (at - bits) & (1 << bits) - 1, bits) << e
        i = signed(whole >> (at - 2 * bits) & (1 << bits) - 1, bits) << e
        out.append(complex(i, q) / 32768)
        at -= 2 * bits
    return out

class Receiver:
    def __init__(self, cfg, epoch, tick):
        self.r2 = ((cfg & 0x1ff) | (cfg >> 24 & 1) << 9) // 50
        self.bits = BITS[cfg >> 19 & 7]
        self.epoch, self.tick = epoch, tick
        self.groups = 0                         # since the marker
        self.held, self.lost_at = [], None      # since the last SYNC; where datagrams were lost in it

class Decoder:
    def __init__(self):
        self.rx, self.samples = {}, {}
        self.seq = self.index = None
        self.lost = self.missing = self.bad = 0

    def good(self, d):
        if len(d) < 36 or d[:4] != b'KOD1' or d[12:16] != b'KOW2':
            return False
        zero, length = struct.unpack_from('<HH', d, 8)
        index, n = struct.unpack_from('<II', d, 28)
        follows = self.seq is not None and struct.unpack_from('<I', d, 4)[0] == (self.seq + 1) % 2**32
        return (zero == 0 and length == len(d) - 12 and n % 16 == 0 and len(d) == 36 + 4 * n
                and (not follows or self.index is None or index == self.index))

    def datagram(self, d):
        if not self.good(d):                    # (6.6 lists more that can be checked)
            self.bad += 1
            return
        seq, = struct.unpack_from('<I', d, 4)
        index, n = struct.unpack_from('<II', d, 28)
        if self.seq is not None and seq != (self.seq + 1) % 2**32:
            self.lost += (seq - self.seq - 1) % 2**32
            for r in self.rx.values():
                if r.lost_at is None:
                    r.lost_at = len(r.held)
        self.seq, self.index = seq, (index + n) % 2**32
        for at in range(36, len(d), 64):
            self.group(struct.unpack_from('<16I', d, at))

    def group(self, w):
        tag, e = w[0] >> 28, w[0] >> 24 & 15
        if tag == 15:
            return                              # a snapshot's (8)
        if e == 15:                             # marker
            cfg = (w[0] & 0xffff) << 8 | w[1] >> 24 | (w[1] >> 16 & 1) << 24
            self.rx.pop(tag, None)
            if cfg >> 22 & 1:                   # enabled
                self.rx[tag] = Receiver(cfg, w[0] >> 16 & 0xff, (w[1] & 0xffff) << 32 | w[2])
                self.samples[tag] = []
            return
        r = self.rx.get(tag)
        if r is None:
            return
        if e != 14:
            r.held += group_samples(w, r.bits)
            r.groups += 1
            return
        missing = ((w[0] & 0xffff) - r.groups) % 65536          # SYNC
        if w[0] >> 16 & 0xff != r.epoch or missing >= 32768:
            del self.rx[tag]                    # a marker was missed: wait for the next
            return
        if missing:
            at = len(r.held) if r.lost_at is None else r.lost_at
            r.held[at:at] = [0j] * (missing * PAIRS[r.bits])
            r.groups += missing
            self.missing += missing
        self.samples[tag] += r.held
        r.held, r.lost_at = [], None
```

A complete receiving session: receiver 0 on `hz`, `r2` and `bits`, for `secs` seconds:

```python
def receive(ip, hz, r2=20, bits=16, secs=2.0, lna_db=20):
    ctl = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    data = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    data.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 << 20)
    reply = discover(ctl, ip, 1025)
    if reply is None or reply[0x15] < 200:
        raise SystemExit('no radio with this gateware')
    if reply[2] != 2:
        raise SystemExit('the radio is streaming to another program')
    if reply[0x16] & 1:                         # the transmit image: transmit off, snapshots off
        command(ctl, ip, 0x34, 0x0f00)
        command(ctl, ip, 0x38, 0)
    else:                                       # receive only: not in wideband mode
        command(ctl, ip, 0x32, 0)
    for n in range(reply[0x13]):
        for addr, value in ddc_registers(n, hz, r2 if n == 0 else 20, bits, enable=n == 0):
            command(ctl, ip, addr, value)
    command(ctl, ip, 0x0a, 0x40 | lna_db + 12)
    got = []
    data.settimeout(0.5)
    data.sendto(run_packet(True), (ip, 1024))
    try:
        end = time.monotonic() + secs
        while time.monotonic() < end:
            got.append(data.recv(2048))
    finally:
        data.sendto(run_packet(False), (ip, 1024))
    dec = Decoder()
    for d in got:
        if d[:4] == b'KOD1':
            dec.datagram(d)
    return dec, got
```

Wideband samples, for `d` an `HLW1` datagram:

```python
def wideband(d):
    """(tick of the first sample, bits, [samples])"""
    tick = int.from_bytes(d[20:26], 'little')
    bits = d[26]
    n, = struct.unpack_from('<I', d, 32)
    words = struct.unpack_from(f'<{n}I', d, 36)
    whole = int.from_bytes(struct.pack(f'>{n}I', *words), 'big')
    count = 32 * n // bits
    return tick, bits, [signed(whole >> (32 * n - (k + 1) * bits) & (1 << bits) - 1, bits) for k in range(count)]
```

Transmit datagrams, and the status:

```python
KEY, LAST, SCHEDULED, ABORT = 1, 2, 4, 16

def hlt1(seq, burst, index, samples, flags=KEY, start_tick=0):
    """An I/Q datagram: up to 360 complex samples, 1.0 full scale, upper sideband at positive frequencies."""
    body = b''
    for z in samples:
        z = z.conjugate() * 32767               # turned over: see 10.5
        body += struct.pack('<hh', *(max(-32767, min(32767, round(v))) for v in (z.real, z.imag)))
    return (b'HLT1' + struct.pack('<II', seq, index) + start_tick.to_bytes(6, 'little')
            + struct.pack('<BBHH', flags, 0, len(samples), burst) + body)

def hlt1_cw(seq, burst, index, keys, flags=KEY, start_tick=0):
    """A CW datagram: up to 360 key states (True: down), one for each 48 kHz sample."""
    return (b'HLT1' + struct.pack('<II', seq, index) + start_tick.to_bytes(6, 'little')
            + struct.pack('<BBHH', flags, 1, len(keys), burst) + struct.pack(f'<{len(keys)}I', *map(int, keys)))

FAULTS = ['underrun', 'overflow', 'gap', 'late', 'watchdog', 'inhibit', 'temperature', 'reflected power',
          'not settled', 'key-down limit', 'abort', 'clock']

def hls1(d):
    if len(d) != 48 or d[:4] != b'HLS1':
        return None
    seq, burst, level, state, _, faults = struct.unpack_from('<IHHBBH', d, 4)
    now, on, off = (int.from_bytes(d[k:k + 6], 'little') for k in (16, 22, 28))
    forward, reflected, temperature, current, zeros, late = struct.unpack_from('<6H', d, 34)
    return dict(seq=seq, burst=burst, level=level, state=state, tick=now, key_on=on, key_off=off, forward=forward,
                reflected=reflected, celsius=(temperature * 3.26 / 4096 - 0.5) * 100,
                amps=current * 3.26 / 4096 / 50 / 0.04, zeros=zeros, late=late, inputs=d[46],
                faults=[name for k, name in enumerate(FAULTS) if faults >> k & 1])
```

The registers for a transmission, in order, with the values of [10.3](#103-setting-up). The last one allows transmit:
until then nothing can go out.

```python
def transmit_registers(hz, drive, pa, oc, max_seconds=60, reflected_trip=4095):
    return [
        (0x34, 0x0f02),                                         # not allowed; faults cleared; no PureSignal pair
        (0x33, tuning(hz)),
        (0x01, round(hz)),
        (0x35, 20 << 24 | 30 << 16 | 10 << 8 | oc),             # ptt_out_delay, rf_delay, settle; the OC outputs
        (0x36, (max_seconds >> 8) << 28 | reflected_trip << 16 | (max_seconds & 0xff) << 8 | 50),
        (0x09, drive << 28 | int(pa) << 19),
        (0x37, 15),
        (0x17, 20),
        (0x0e, 0xc000 | (8 + 12) << 8),                         # 8 dB of LNA gain while transmitting
        (0x34, 0x0f03),                                         # allowed
    ]
```

## 17. Existing clients

All in this repository, and all in use. Where this document is unclear, they and the gateware are the reference.

| | Language | Uses |
|---|---|---|
| [`tools/kotest.py`](tools/kotest.py) | Python | receivers and wideband: a test client, the shortest one |
| [`tx/tools/txtest.py`](tx/tools/txtest.py) | Python | transmit: I/Q, CW, scheduled bursts, PureSignal, snapshots |
| [`../soapy/`](../soapy/README.md) | C++ | receivers and wideband, on both images |
| [`../src/hl2relay/`](../src/hl2relay/README.md) | C++ | receivers and wideband, AGC, ticks to UTC, clock reference |
| [`../radiod/`](../radiod/README.md) | C | wideband, AGC, clock reference |
| [`../transceiver/server/crates/hl2/`](../transceiver/server/crates/hl2/src) | Rust | packets, stream decoder, clock reference, flashing, EEPROM |
| [`../transceiver/server/crates/engine/`](../transceiver/server/crates/engine/src) | Rust | transmit: `tx.rs` has the pacing, recovery and PureSignal |
| [`../src/hl2tool.cpp`](../src/hl2tool.cpp) | C++ | flashing and EEPROM |

In the gateware: `rtl/ko_radio.v` and `rtl/ko_pack.v` (receivers), `rtl/ko_wb.v` (wideband), `rtl/ko_us.v` (what the
radio sends), `tx/rtl/ko_txin.v` and `tx/rtl/ko_tx.v` (transmit), `hl2/rtl/dsopenhpsdr1.v` (what it receives).
[`tx/protocol.md`](tx/protocol.md) has more on how the transmitter works inside.
