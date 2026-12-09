# Building the HL2 gateware

Scripts to compile the Hermes-Lite 2 FPGA gateware
([softerhardware/Hermes-Lite2](https://github.com/softerhardware/Hermes-Lite2)) with
**Intel Quartus Prime Lite 20.1.1**, the version the project's `.qsf` files record, inside
Docker on an x86_64 Linux machine. Quartus doesn't run on macOS, so on a Mac use a Linux build host
over SSH.

Built from an unmodified release commit, the result matches the official `.rbf` byte for byte. For
example, 74.2 `hl2b5up_cicrx` built from commit `883a338` has SHA-256
`bce22597dfc063dd434a67de6ddd0390b4c8582a6bf6a5376e4e15c1c065917f`, the same as
`firmware/hl2b5up_cicrx.rbf`.

| File | Purpose |
|---|---|
| `status.sh` | Shows which setup steps are already done |
| `Dockerfile` | Ubuntu 20.04 runtime image for Quartus 20.1 (`hl2-quartus:20.1`), with the crash fix |
| `install-quartus.sh` | Checks the installer checksums, then does an unattended install into `~/intelFPGA_lite/20.1` |
| `build.sh [variant] [--clean]` | Compiles a variant and prints resource use, timing and the `.rbf` SHA-256 |
| `build-ko.sh [project] [--clean]` | Compiles this repo's kiwi-offload gateware (`gateware/`, copied to `~/ko-gw`): `hl2b5up_ko`, or `tx/project/hl2b5up_kotx` for the build with transmit |

The paths below assume the scripts are copied to `~/hl2-build` and the source is cloned to
`~/Hermes-Lite2` on the build host. Set `HL2_SRC` to use another source location.

## 1. Set up the build host

```sh
scp gateware-build/* buildhost:hl2-build/
ssh buildhost
cd ~/hl2-build && chmod +x *.sh && ./status.sh
docker build -t hl2-quartus:20.1 .
git clone https://github.com/softerhardware/Hermes-Lite2.git ~/Hermes-Lite2
```

## 2. Get the Quartus installers

Download these two files from Altera's
[Quartus Prime Lite 20.1.1 for Linux](https://www.altera.com/downloads/fpga-development-tools/quartus-prime-lite-edition-design-software-version-20-1-1-linux)
page, under "Individual Files". You need to sign in with a free MyAltera account and accept the
licence. Command-line downloads are refused (403).

| File | Size (bytes) | SHA-1 |
|---|---|---|
| `QuartusLiteSetup-20.1.1.720-linux.run` | 2,076,895,005 | `49012e487889041962575c1cde81863457c105f5` |
| `cyclone-20.1.1.720.qdz` (Cyclone IV support) | 488,608,433 | `5447aa416749edf5bae5f68dcc734c43e8db6a67` |

Copy both to `~/quartus-installer/` on the build host.

## 3. Install Quartus

```sh
~/hl2-build/install-quartus.sh     # passes --accept_eula 1: the licence accepted when downloading
```

The install takes about 9.4 GB. Afterwards you can delete `~/quartus-installer`.

## 4. Build

```sh
cd ~/Hermes-Lite2 && git checkout 883a338          # e.g. the 74.2 release; the commit is in the
                                                    # bitfiles folder name 20231230_74p2_883a338
~/hl2-build/build.sh hl2b5up_cicrx --clean          # about 4 min on 24 cores
```

The output is `~/Hermes-Lite2/gateware/variants/<variant>/build/hermeslite.rbf`. Board 5 variants
are `hl2b5up_main` (4 RX + TX) and `hl2b5up_cicrx` (10 RX, no TX); see `gateware/variants/` for the
rest. Use `--clean` after changing commits.

To compare with the official release:

```sh
cd ~/Hermes-Lite2 && cmp gateware/variants/hl2b5up_cicrx/build/hermeslite.rbf \
  <(git show master:gateware/bitfiles/stable/20231230_74p2_883a338/variants/hl2b5up_cicrx/hl2b5up_cicrx.rbf)
```

Expected for 74.2 `hl2b5up_cicrx`, and the same in the official build: about 192 warnings,
"Timing requirements not met" at the slow 85 °C corner (`clock_153p6MHz` −0.470 ns,
`clock_txoutputfast` −0.257 ns), and 97% of logic elements used.

## 5. Flash

Copy the `.rbf` back and **rename it** so the name says which board it's for (`hl2tool` checks
this), then flash:

```sh
scp buildhost:Hermes-Lite2/gateware/variants/hl2b5up_cicrx/build/hermeslite.rbf firmware/hl2b5up_cicrx-mybuild.rbf
build/hl2tool flash firmware/hl2b5up_cicrx-mybuild.rbf
```

## Troubleshooting

- **`realloc(): invalid pointer`** and "quartus_map ended unexpectedly" (which wrongly blames
  memory): Quartus 20.1 replaces malloc with a TBB proxy, then loads `libudev` with
  `RTLD_DEEPBIND`, which frees TBB memory with libc's realloc. The image preloads
  `libudev.so.1` to avoid this; make sure that `ENV LD_PRELOAD` line is still in the `Dockerfile`.
- **`ldd` shows many `libccl_*.so => not found`:** normal. The Quartus wrapper sets the library
  path itself.
- **A release build doesn't match the official file:** stale `db/` (rebuild with `--clean`), the
  wrong commit, or local changes in the source tree.
