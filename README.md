# hl2tool

Command-line tool to flash Hermes-Lite 2 gateware and set its MAC address and fixed IP
over the network. It uses the same UDP protocol as SparkSDR, Quisk and `hermeslite.py`.

## Build

    cmake -S . -B build && cmake --build build

## Usage

    build/hl2tool info                                   # radio details (default IP 192.168.9.67)
    build/hl2tool discover                               # find all HL2s by broadcast
    build/hl2tool flash firmware/hl2b5up_cicrx.rbf       # erase, program, wait for restart
    build/hl2tool config                                 # MAC/IP in use + stored in EEPROM
    build/hl2tool mac set 3f:16 --reboot                 # MAC becomes 00:1c:c0:a2:3f:16
    build/hl2tool mac disable --reboot                   # back to default 00:1c:c0:a2:13:dd
    build/hl2tool ip set 192.168.9.200 --reboot          # always use this IP
    build/hl2tool ip set 192.168.9.200 --dhcp-first      # use it only if DHCP fails (15 s)
    build/hl2tool ip disable --reboot                    # back to DHCP, stored IP cleared
    build/hl2tool reboot

Use `-i ADDR` for another radio and `-y` to skip the confirmation prompt. MAC/IP changes
are stored in the EEPROM and only take effect when the radio restarts; `--reboot` restarts
it and checks the result.

## Receive-only kiwi-offload gateware and hl2relay

[`gateware/`](gateware/README.md) is a receive-only gateware variant for the HL2. It has 15 independent DDCs (up
to 768 kS/s each) or a full-band wideband stream (the ADC's raw 76.8 MS/s), sent in kiwi-offload's stream format.
[`src/hl2relay/`](src/hl2relay/README.md) serves a radio running it to kiwi-offload hosts such as krec. It adds an
LNA AGC, UTC timestamps, the external 10 MHz clock reference and the CL2 clock output. `cmake --build build` builds
both `hl2tool` and `hl2relay`.

## Building the gateware from source

`gateware-build/` has a Dockerfile and scripts that compile the HL2 gateware with Quartus Prime
Lite 20.1.1 on an x86_64 Linux host, reproducing the official `.rbf` files byte for byte. See
[gateware-build/README.md](gateware-build/README.md).

## Notes

- Flashing needs the radio idle. Close SparkSDR or any other SDR software first (the radio
  doesn't even answer discovery while it's streaming to them).
- Flashing writes the application image (flash 0x100000+); the factory image at 0x000000 is
  never touched. Once programming starts the radio only accepts the rest of the image, so if
  an update fails partway: power-cycle it. The incomplete image fails its check and the HL2
  starts its factory gateware, which can be flashed again.
- Powering up with both CW key contacts (tip and ring) grounded, like holding both paddles,
  forces the factory gateware and makes the gateware ignore the EEPROM IP/MAC settings. Use
  it to recover from a bad image or an unreachable static IP.
- Only the last two MAC bytes can change. EEPROM (MCP4662) layout: reg 0x06 config
  (0x80 static IP, 0x40 alternate MAC, 0x20 DHCP first), 0x08–0x0B static IP,
  0x0C/0x0D MAC bytes. The HL2 has no netmask or gateway setting.
- Gateware built without the extended responder (for example 72.x cicrx) carries out EEPROM
  writes but never answers. There the tool can't read the EEPROM, so it checks the result
  from the discovery reply after a restart.

`firmware/hl2b5up_cicrx.rbf` is the 20231230 (74.2) stable cicrx variant from
softerhardware/Hermes-Lite2, SHA-256 `bce22597dfc063dd434a67de6ddd0390b4c8582a6bf6a5376e4e15c1c065917f`.
