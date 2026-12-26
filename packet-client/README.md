# hl2trx-packet

A packet radio TNC without a browser. It connects to an [`hl2trx`](../transceiver/README.md) server, takes a receiver
there, decodes the packet on it, and is the modem behind the server's KISS port. Packet programs (a mailbox, a node, an
APRS client) connect to that port and use it as they would a hardware TNC on the network.

It does what the page's Packet window does with *TX* on, with the same decoder. Nothing is shown but a log. It has no
sound devices, and needs no change to the server.

    packet program  <-- KISS over TCP, port 8100 -->  hl2trx server  <-- radio
                                                        ^
                                                        |  audio, frames heard, "channel in use"
                                                        v
                                                    hl2trx-packet

The programs connect to the **server**, not to this. It can run on the server's computer or any other.

## Download

Each [release](https://github.com/madpsy/hermeslite2/releases/latest) has it, one program with nothing else to install:

| | |
|---|---|
| [`hl2trx-packet-linux-x86_64.tar.gz`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-linux-x86_64.tar.gz), [`-linux-arm64.tar.gz`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-linux-arm64.tar.gz) | Ubuntu 22.04, Debian 12, Raspberry Pi OS (64-bit) bookworm, or later; with its [service](#as-a-service) |
| [`hl2trx-packet-macos-universal.zip`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-macos-universal.zip) | macOS 11 or later, Apple silicon and Intel |
| [`hl2trx-packet-windows-x86_64.zip`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-packet-windows-x86_64.zip) | Windows 10 or later. Run it in a terminal: `hl2trx-packet.exe --session Home --band 40eu` |

It needs `hl2trx` 0.21 or later on the server.

## Use

On the server's own computer, as its session "Home", listening to Europe's 40 m network:

    hl2trx-packet --session Home --band 40eu

That looks for the server at `http://127.0.0.1:8073`, where hl2trx listens unless it was told otherwise. If its options
have another `--listen`, say so: `--server http://127.0.0.1` for port 80.

From another computer, with the server's password in a file:

    curl -k -o ca.crt https://hl2trx.local:8443/ca.crt
    openssl x509 -in ca.crt -noout -fingerprint -sha256     # as the server prints it on starting?
    hl2trx-packet --server https://hl2trx.local:8443 --ca ca.crt --password-file password.txt \
        --session Home --band 40eu

It says where it is, then what it hears:

    2026-12-26 13:20:01  AFSK 300 on Shack, 7.04945 MHz USB, centred on 850 Hz, IL2P+CRC sent and received
    2026-12-26 13:20:01  KISS TNC: programs connect to hl2trx.local port 8100 (receive only)

Then point the packet program at the server's address, port 8100, as "KISS over TCP".

`hl2trx-packet --help` has every option. The ones that matter most:

| | |
|---|---|
| `--session` | the session of hl2trx to run as, needed: [Which radio](#which-radio-and-sharing-it-with-a-browser). Without it, the server's are listed |
| `--band` | `80`, `40eu`, `40us`, `30` or `20`: a packet frequency, with its sideband, centre and error correction |
| `--freq`, `--mode`, `--centre` | a dial frequency of your own in MHz, `usb`, `lsb` or `fm`, and where the signal is in the audio, Hz |
| `--modem` | one of the 20 modems: `--list-modems` |
| `--il2p` | `off`, `receive` (beside plain AX.25), `both` (sent in IL2P, both received) or `only` |
| `--il2p-crc` | IL2P with its CRC; `--il2p-crc=false` where a band or setup has it on |
| `--fx25` | `off`, `receive` or `both` |
| `--setup` | a modem and its error correction together: `afsk300`, `afsk300-il2p`, `bpsk300-il2p`, `bpsk1200-il2p`, `qpsk2400-il2p` |
| `--bandwidth` | the receiver's, Hz, about the signal: 600 for AFSK 300 keeps strong stations beside it from turning the gain down. In FM, both sides of the carrier. Without it, 100 to 3300 Hz of audio |
| `--hpf`, `--band-filter` | the radio's own receive filters, if it has a filter board: the high-pass, and a band's low-pass, `auto` (the frequency's), `160`, `80`, `60-40`, `30-20`, `17-15` or `12-10`. Without them, neither is switched in |
| `--transmit --drive N` | programs may transmit, at this drive (0 to 15) |
| `--verbose` | print everything it sees: each frame's bytes too, every step of those sent, and the channel in use and clear. Without it each frame is one line; with `--quiet`, none |
| `--txdelay`, `--txtail`, `--slottime`, `--persist` | the transmitter's timing, until a program sets its own over KISS |

An option given by itself wins over what `--band` or `--setup` would set, and `--setup` over `--band`. Only the centre
stays the band's, where the modem fits there, as that's where its stations are; `--centre` moves it.

    hl2trx-packet --session Home --band 40eu --modem bpsk300 --centre 1500
    hl2trx-packet --session Home --freq 14.1033 --mode usb --modem afsk300 --centre 1700 --il2p both --il2p-crc

The server keeps the receive filters with the radio, so what they were is put back when this is stopped (not if it's
killed). If the session's page is open, this leaves them as the page has them unless `--hpf` or `--band-filter` is
given. What's transmitted always goes through its band's own filter.

## Transmitting

**Without `--transmit` nothing is sent**, whatever a program asks or a page switches on: the server isn't given a
frequency to send on.

With it, a program's frames go out when the channel is clear: any program that can reach the server's KISS port can key
the radio. KISS has no password, so keep port 8100 to a network you trust. This switches on the server's "programs may
transmit" if it was off, and off again when it's stopped.

`--drive` sets the power as the page's drive does. The transmitter's limits set on the server still hold.

## Which radio, and sharing it with a browser

It runs as one of the server's sessions, the one given with `--session`. Without that it lists them and stops. If there
are none yet, open hl2trx in a browser and create one: it asks for a name, your callsign and your locator. A name with
spaces goes in quotes: `--session "Field day"`.

It uses the radio the session has. If it has none, it takes the first that's free, or the one given with `--radio` (its
number, name, address or MAC address). It never takes a radio from another session: it waits till that lets go.

A browser may be open on the same session, before or after this starts: they share the radio, each with receivers of its
own. When this stops, the radio stays the session's for a minute, as when a page is closed.

If a decoder in the page is given *TX*, it becomes the TNC, and this one takes over again when that one lets go.
`--take` makes it take over once, at the start.

## When something goes away

It connects again by itself, however long it takes: when the network or the server goes, the radio is lost, or no audio
comes for a minute. The first tries are a second or two apart, later ones 15 seconds apart.

When only this went, the server keeps the radio and the KISS port for a minute: programs stay connected if it's back by
then, and have to connect again if not. Nothing is sent meanwhile.

It gives up, with exit status 2, only for what trying again wouldn't mend, the first time it reaches the server: a wrong
option, password or certificate, no session or no such one, or a radio that may only receive with `--transmit`.

## As a service

On Linux with systemd, in the folder unpacked from the release:

    sudo install -m 755 hl2trx-packet /usr/local/bin/
    sudo install -m 600 hl2trx-packet.conf /etc/
    sudo install -m 644 hl2trx-packet.service /etc/systemd/system/
    sudoedit /etc/hl2trx-packet.conf
    sudo systemctl daemon-reload
    sudo systemctl enable --now hl2trx-packet
    journalctl -fu hl2trx-packet

The file has the same options as the command line, a line each, without the dashes. `--config FILE` reads one by hand.
Files it names must be readable by any user, as the service has one of its own; the password can go in the file itself.

## Build

It needs [Rust](https://rustup.rs), a C compiler and CMake. From this directory:

    cargo build --release       # target/release/hl2trx-packet
    cargo test

`./package.sh macos`, `./package.sh linux windows` make the archives of a release in `dist/` (the last two in Docker on
an x86_64 Linux host, `BUILD_HOST`). `scripts/release.sh` runs it for each release.

The decoder is [`packet`](../transceiver/server/crates/packet), which the page has too, as WebAssembly: a change there
reaches both, once each is built again.
