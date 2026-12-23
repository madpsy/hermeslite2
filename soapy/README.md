# SoapySDR driver for the Hermes-Lite 2

Use a Hermes-Lite 2 as a receiver in any program that supports [SoapySDR](https://github.com/pothosware/SoapySDR). The
driver talks to the radio over the network by itself: `hl2relay` doesn't have to run. It only receives.

The radio needs this repository's gateware (the stock one isn't supported):

| Gateware | Receivers | To install it |
|---|---|---|
| `ko` (receive only) | 15 of up to 768 kHz, or one of up to the whole 0–38.4 MHz | `hl2tool flash --latest` |
| `kotx` (with a transmitter) | 10 of up to 768 kHz. The transmitter is locked out | `hl2tool flash --latest kotx` |

## Build

It needs CMake 3.16, a C++17 compiler and SoapySDR (Debian, Ubuntu: `sudo apt install cmake g++ libsoapysdr-dev
soapysdr-tools`; macOS: `brew install cmake soapysdr`). From the top of the repository, on the computer that will use it:

    cmake -S soapy -B build/soapy
    cmake --build build/soapy
    sudo cmake --install build/soapy

With Homebrew's SoapySDR, add `-DCMAKE_INSTALL_PREFIX=$(brew --prefix)` to the first command, and the last needs no
`sudo`. To try the driver without installing it, set `SOAPY_SDR_PLUGIN_PATH=$PWD/build/soapy` instead.

## Use

Find the radios on this network, and see what one can do:

    SoapySDRUtil --find="driver=hermeslite2"
    SoapySDRUtil --probe="driver=hermeslite2,address=192.168.1.50"

**Receive the whole of 0–38.4 MHz at once** (`ko` gateware, gigabit network), showing the rate as it runs:

    SoapySDRUtil --args="driver=hermeslite2,wide_bits=12" --rate=38.4e6 --channels=0 --direction=RX

Or one 768 kHz receiver, with either gateware:

    SoapySDRUtil --args="driver=hermeslite2" --rate=768e3 --channels=0 --direction=RX

In a program, the whole band is receiver 0 at a rate of 38.4 MHz; its centre is always 19.2 MHz.

In other programs, choose the radio from the SoapySDR devices or give `driver=hermeslite2` as the device string, with
any of these after it, separated by commas:

| Argument | |
|---|---|
| `address` | the radio's address, when it isn't found by itself |
| `serial` | its MAC address, to choose between several |
| `gain` | a fixed LNA gain in dB, instead of the automatic one |
| `agc_max` | the automatic gain's limit, dB (48) |
| `bits` | bits a sample on the network up to 768 kHz: 8, 10, 12, 14 or 16 (16) |
| `wide_bits` | the same above 768 kHz: 8, 10, 11 or 12 (11) |
| `ppm` | the radio's clock error |
| `ref_in` | clock source: `crystal`, `10m` (10 MHz on CL1) or `76.8m` (another Hermes-Lite 2 on CL1) |
| `ref_out` | clock output on CL2: `off`, `10m` or `76.8m` |
| `ref_keep` | `1`: leave the clock as set when the program closes |
| `takeover` | `1`: take a radio that another program is using |

## What it can do

- **Rates up to 768 kHz**: 768 kHz divided by 1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 16 or 20. Each receiver has its own rate
  and frequency (0–38.4 MHz). The middle 80 % is flat and free of aliases.
- **Rates above** (`ko`, receiver 0 only, no others at the same time): 1.2, 2.4, 4.8, 9.6, 19.2 and 38.4 MHz. The last is
  the whole band, its centre fixed at 19.2 MHz.
- **Several receivers in one stream**, lined up to within a sample, or in streams of their own.
- **Formats** `CF32` and `CS16`, with a time for every read, exact to the sample.
- **Gain** (`LNA`, −12 to 48 dB, shared by all receivers): automatic until a program sets one.
- **Losses** are replaced by zeros, so timing doesn't slip.
- **Sensors**: temperature, ADC peak and clipping, AGC, clock, measured ADC rate, datagrams lost and damaged.

A radio serves one program at a time. If that program crashes, the radio stops by itself after about 4 s.

## Network and processor

| | Network, about | Raspberry Pi 5, of one core |
|---|---|---|
| One receiver at 768 kHz, 16 bits | 27 Mbit/s | |
| 15 receivers at 768 kHz, 16 bits | 400 Mbit/s | 9 % |
| Any rate above 768 kHz | 630 (8 bits) to 990 Mbit/s (12 bits) | 42 to 53 % |

What the program does with the samples comes on top. The rates above 768 kHz need a gigabit link with nothing else on
it; USB network adapters may not keep up. On Linux, give fast streams a larger socket buffer, or samples may be lost:

    sudo sysctl -w net.core.rmem_max=67108864       # (a file in /etc/sysctl.d keeps it)

## Tests

`sh soapy/test/run.sh build/soapy` (Linux) runs the driver against a simulated radio. `build/soapy/driver_test bench
ADDRESS RECEIVERS SECONDS [BITS] [RATE]` measures losses and processor use on a real one.

GPL v3 or later, Copyright (c) 2026 madpsy.
