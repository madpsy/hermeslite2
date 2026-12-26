# hermeslite2

**Website: [hl2trx.com](https://hl2trx.com/)** has more about the `hl2trx` transceiver, with screenshots, diagrams,
downloads and how to install it. Its [RX only page](https://hl2trx.com/rx-only) covers the receive-only gateware: what
it does, how to flash it and the programs it works with.

Tools and gateware for the [Hermes-Lite 2](https://github.com/softerhardware/Hermes-Lite2) (HL2):

| | |
|---|---|
| [`hl2tool`](#hl2tool) | flashes HL2 gateware over the network and sets the radio's MAC address and fixed IP |
| [`gateware/`](gateware/README.md) | a receive-only gateware variant: 15 independent DDCs or the raw 76.8 MS/s ADC stream, in [kiwi-offload](#kiwi-offload-gateware-and-hl2relay)'s stream format |
| [`gateware/tx/`](gateware/tx/README.md) | the same with a transmitter: 10 DDCs, full-band snapshots, scheduled I/Q and CW, PureSignal and VNA, with its own protocol |
| [`gateware/PROTOCOL.md`](gateware/PROTOCOL.md) | **the protocol, for writing your own client**: receive and transmit, with example code |
| [`hl2relay`](src/hl2relay/README.md) | serves a radio running that gateware to kiwi-offload hosts such as krec, with an LNA AGC, UTC timestamps and the external clock reference |
| [`transceiver/`](transceiver/README.md) | `hl2trx`, a transceiver for one or more radios running the transmit gateware: a server with its web client built in (SSB, AM, FM, CW, FT8/FT4, WSPR, RTTY; PureSignal) |
| [`transceiver/desktop/`](transceiver/desktop/README.md) | "hl2trx client", the transceiver's pages in windows of their own on macOS, Windows and Linux |
| [`packet-client/`](packet-client/README.md) | `hl2trx-packet`, a packet radio TNC without a browser: it decodes packet on an `hl2trx` server's receiver, and packet programs connect to the server's KISS port |
| [`radiod/`](radiod/README.md) | a [ka9q-radio](https://github.com/ka9q/ka9q-radio) front end driver: `radiod` (and so UberSDR) uses the radio's wideband stream directly, as it does an RX888 |
| [`soapy/`](soapy/README.md) | a [SoapySDR](https://github.com/pothosware/SoapySDR) driver: the radio's 10 or 15 receivers, or its whole 0–38.4 MHz, in any program that uses SoapySDR (receive only), with nothing else running |
| [`gateware-build/`](gateware-build/README.md) | a Docker build environment for Quartus Prime Lite 20.1.1 that reproduces the official `.rbf` files byte for byte |
| `firmware/` | gateware images: the stock 74.2 `cicrx` variant and the two kiwi-offload builds |
| [`scripts/release.sh`](#making-a-release) | builds and publishes a GitHub release with all of the above |

## Download

Each [release](https://github.com/madpsy/hermeslite2/releases) has `hl2tool` and `hl2relay` for macOS (universal) and
Linux (x86_64, arm64), `hl2tool` on its own for Windows, macOS and Linux, the transceiver `hl2trx` for macOS, Linux
and Windows (installers: `hl2trx-server-*`; the program alone: the archives), its desktop app (`hl2trx-client-*`), the
packet TNC without a browser (`hl2trx-packet-*`), the gateware images and `SHA256SUMS`. The release `latest` always has the newest files, at fixed URLs:

    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2tool.exe
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2tool_macos
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2tool_amd64
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2tool_arm64
    https://github.com/madpsy/hermeslite2/releases/download/latest/hermeslite2-macos-universal.tar.gz
    https://github.com/madpsy/hermeslite2/releases/download/latest/hermeslite2-linux-x86_64.tar.gz
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-macos-universal.dmg
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-windows-x86_64.exe
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-linux-x86_64.deb
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-linux-arm64.deb
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-macos-universal.zip
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-linux-x86_64.tar.gz
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-windows-x86_64.zip
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-client-macos-arm64.dmg
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-client-windows-x86_64.exe
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-client-linux-x86_64.deb
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-macos-universal.zip
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-linux-x86_64.tar.gz
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-linux-arm64.tar.gz
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-windows-x86_64.zip
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2b5up_ko.rbf
    https://github.com/madpsy/hermeslite2/releases/download/latest/hl2b5up_kotx.rbf

`hl2tool --version`, `hl2relay --version` and `hl2trx --version` show which release a binary is from. `hl2tool flash --latest`
downloads and flashes the newest gateware itself.

## Build

    cmake -S . -B build && cmake --build build

This builds `build/hl2tool` and `build/hl2relay`. It needs a C++17 compiler and CMake 3.16 or later, and builds on
macOS and Linux. For Windows, `scripts/build-windows.sh` builds `build/hl2tool.exe` with MinGW-w64 in Docker, here or
on another machine (`--host`); `hl2relay` doesn't run on Windows. The gateware is built separately, with Quartus: see
[`gateware-build/`](gateware-build/README.md).

## hl2tool

A command-line tool for Windows (10 or later), macOS and Linux that flashes HL2 gateware and sets the radio's MAC
address and fixed IP over the network. On Windows, write `.\hl2tool` for `build/hl2tool` below. It uses the same UDP
protocol as SparkSDR, Quisk and `hermeslite.py`.

    build/hl2tool info                                   # radio details (default IP 192.168.9.67)
    build/hl2tool discover                               # find all HL2s by broadcast
    build/hl2tool flash firmware/hl2b5up_cicrx.rbf       # erase, program, wait for restart
    build/hl2tool flash --latest                         # the kiwi-offload image from the newest release
    build/hl2tool flash --latest kotx                    # ...the kiwi-offload image with transmit
    build/hl2tool flash --latest cicrx                   # ...or the stock 74.2 image
    build/hl2tool config                                 # MAC/IP in use + stored in EEPROM
    build/hl2tool mac set 3f:16 --reboot                 # MAC becomes 00:1c:c0:a2:3f:16
    build/hl2tool mac disable --reboot                   # back to default 00:1c:c0:a2:13:dd
    build/hl2tool ip set 192.168.9.200 --reboot          # always use this IP
    build/hl2tool ip set 192.168.9.200 --dhcp-first      # use it only if DHCP fails (15 s)
    build/hl2tool ip disable --reboot                    # back to DHCP, stored IP cleared
    build/hl2tool reboot

`flash --latest` downloads the image (`ko`, the default, `kotx`, `cicrx`, or any `.rbf` the release has) from the newest
[release](https://github.com/madpsy/hermeslite2/releases) with `curl`, checks it against the release's
`SHA256SUMS`, and then flashes it as from a file.

Use `-i ADDR` for another radio and `-y` to skip the confirmation prompt. MAC/IP changes are stored in the EEPROM
and only take effect when the radio restarts; `--reboot` restarts it and checks the result.

Notes:

- Flashing needs the radio idle. Close SparkSDR or any other SDR software first: while the radio is streaming to
  them it doesn't even answer discovery.
- Flashing writes the application image (flash 0x100000+); the factory image at 0x000000 is never touched. Once
  programming starts the radio only accepts the rest of the image, so if an update fails partway, power-cycle it.
  The incomplete image fails its check and the HL2 starts its factory gateware, which can be flashed again.
- Powering up with both CW key contacts (tip and ring) grounded, like holding both paddles, forces the factory
  gateware and makes the gateware ignore the EEPROM IP/MAC settings. Use it to recover from a bad image or an
  unreachable static IP.
- Only the last two MAC bytes can change. EEPROM (MCP4662) layout: reg 0x06 config (0x80 static IP, 0x40 alternate
  MAC, 0x20 DHCP first), 0x08–0x0B static IP, 0x0C/0x0D MAC bytes. The HL2 has no netmask or gateway setting.
- Gateware built without the extended responder (for example 72.x cicrx) carries out EEPROM writes but never
  answers. There the tool can't read the EEPROM, so it checks the result from the discovery reply after a restart.
- Two radios with the same gateware can blink their left-hand LED at different rates. That isn't a fault. While a
  radio isn't streaming, the gateware blinks that LED at a rate set by the board's Ethernet chip, which it detects at
  startup: boards with a KSZ9021 blink at twice the rate of those with the later KSZ9031. Stock gateware does the
  same. Once something streams from the radio, the LED stays on.

## kiwi-offload gateware and hl2relay

The gateware in [`gateware/`](gateware/README.md) turns the HL2 into a receive-only, 15-receiver or full-band
receiver. Instead of the HPSDR protocol it sends kiwi-offload stream data, the format of the KiwiSDR's offload
receivers. It has two modes:

- **DDC**: 15 independent receivers, each at 768 kHz / R2 (R2 = 1..20, so 768 kHz down to 38.4 kHz), 8 to 16 bits.
  Ten HF bands at 16 bits take about 107 Mbit/s.
- **Wideband**: the ADC's own samples, 76.8 MS/s real, 0–38.4 MHz, 8 to 12 bits. At 12 bits that is about 990
  Mbit/s, which nearly fills gigabit Ethernet.

Every datagram also carries the ADC's peak and clip count, so a host can control the gain. The gateware keeps
the HL2's discovery, network flashing (`hl2tool`) and EEPROM MAC/IP settings.

[`hl2relay`](src/hl2relay/README.md) runs on a computer near the radio and makes it look like a KiwiSDR's
`kbridge` to kiwi-offload hosts (krec, the HPSDR bridge, anything built on `ko-proto`). It adds what the radio
doesn't do itself:

- an AGC for the LNA that avoids flapping;
- a tick-to-UTC time map, so recordings are timestamped (FT8 decodes with DT ≈ 0.1 s);
- the external clock reference: 10 MHz, or another HL2's 76.8 MHz, on CL1;
- the CL2 clock output: 76.8 MHz for another HL2's CL1, 10 MHz for other equipment;
- checking of every datagram, because the HL2 sends UDP without a checksum;
- with `--stdout`, the whole 0–38.4 MHz band as raw 16-bit samples on standard output, for any program that reads a
  pipe.

Quick start:

    build/hl2tool flash firmware/hl2b5up_ko.rbf    # then `hl2tool info` shows 74.201, 15 receivers
    build/hl2relay -r 192.168.9.67                       # serves hosts on port 9073
    build/hl2relay -r 192.168.9.67 --stdout | ...        # or 0-38.4 MHz as 16-bit samples on stdout
    krec record --kiwi 127.0.0.1 --bands "40 m,20 m" --secs 60 --dir rec

`gateware/tools/kotest.py` tests the radio directly, without the relay. To go back to the stock gateware, flash
`firmware/hl2b5up_cicrx.rbf`.

The same gateware's wideband stream can also feed ka9q-radio's `radiod` directly, with no relay: see
[`radiod/`](radiod/README.md). radiod loads `hl2.so` like any other front end driver and gets 0–36 MHz, as from
an RX888. UberSDR needs only to accept the HL2's sample rate. The driver also runs the LNA's AGC, can lock the
ADC clock to a 10 MHz reference or another HL2, and sets an N2ADR filter board's relays from radiod's config
(`filter = hpf` switches in its receive high-pass filter, which keeps medium wave out of the ADC).

[`gateware/tx/`](gateware/tx/README.md) is a second build of the same gateware with a transmitter. It has 10
receivers and full-band snapshots instead of the wideband mode, and transmits I/Q or CW at 48 kS/s, started at once
or at a given ADC tick. It also has PureSignal feedback, a VNA mode and the stock transmitter's relay sequencing and
protection. Its transmit protocol is its own ([`protocol.md`](gateware/tx/protocol.md)): HPSDR software can't
drive it. `hl2tool info` shows which of the two builds a radio runs.

Known issue: once, switching the radio to 12-bit wideband several times in quick succession left it answering
ping but nothing else until it was power-cycled. The cause has not been found yet.

## Gateware images

| File | |
|---|---|
| `firmware/hl2b5up_cicrx.rbf` | the 20231230 (74.2) stable cicrx variant from softerhardware/Hermes-Lite2, SHA-256 `bce22597dfc063dd434a67de6ddd0390b4c8582a6bf6a5376e4e15c1c065917f` |
| `firmware/archive/20201212_72p8/hl2b5up_cicrx.rbf` | the earlier 72.8 cicrx release |
| `firmware/hl2b5up_ko.rbf` | the kiwi-offload gateware (74.201) built from `gateware/`, SHA-256 `dc9d425f431433483f8efb47082ef19b99a0d6964de31cf551475b195087286c` |
| `firmware/hl2b5up_kotx.rbf` | the kiwi-offload gateware with transmit (74.201) built from `gateware/tx/`, SHA-256 `e0841fd6f786267d67177bb35514b5e734fdf70aa7d370045bb5df4c1ccdd585` |

## Building the gateware from source

[`gateware-build/`](gateware-build/README.md) has a Dockerfile and scripts that compile the HL2 gateware with
Quartus Prime Lite 20.1.1 on an x86_64 Linux host. Built from an official release, the result matches the
official `.rbf` byte for byte. Its `build-ko.sh` builds this repo's kiwi-offload gateware (`build-ko.sh
tx/project/hl2b5up_kotx` the transmit build).

## Making a release

    scripts/release.sh 0.2.0 --linux-host HOST [--notes notes.md] [--dry-run]

The script runs on a Mac with a clean `main` that matches `origin/main`. It builds both programs from a clean export:
natively for macOS, and in an Ubuntu 20.04 container for Linux, on `HOST` over SSH or in the local Docker. It then
tags `v0.2.0`, publishes the release with the binaries, `firmware/*.rbf` and checksums, and moves `latest` to it.
`--dry-run` builds and shows the release notes without publishing anything.

The transceiver (`transceiver/package/package.sh`), its desktop app (`transceiver/desktop/package.sh`) and
`hl2trx-packet` (`packet-client/package.sh`) are part of every release; the script runs all three. What's for macOS is signed and notarised, the desktop app's disk images too, and a
release stops if anything isn't. The desktop app has a version of its own, in `transceiver/desktop/package.json` and
`package-lock.json`, to be raised whenever that folder changes (the script checks); unchanged, the last release's files
are used again.

## Licence

The kiwi-offload gateware (both builds), `hl2relay`, the radiod driver and their tools are GPL v3 or later, Copyright (c) 2026 madpsy. The stream
format follows kiwi-offload (GPL v3). The files under `gateware/hl2/` and the stock images in `firmware/` are from
the Hermes-Lite 2 project (GPL v2 or later).
