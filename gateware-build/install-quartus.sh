#!/bin/sh
# Runs on the build host. Installs Quartus Prime Lite 20.1.1 + Cyclone IV support into
# ~/intelFPGA_lite/20.1 (about 9.4 GB), using the hl2-quartus:20.1 image.
# Needs QuartusLiteSetup-20.1.1.720-linux.run and cyclone-20.1.1.720.qdz in ~/quartus-installer.
# --accept_eula 1 accepts Intel's licence: only run this once the user has agreed to it.
set -e
cd ~/quartus-installer
for f in QuartusLiteSetup-20.1.1.720-linux.run cyclone-20.1.1.720.qdz; do
  [ -f "$f" ] || { echo "missing ~/quartus-installer/$f" >&2; exit 1; }
done
sha1sum -c <<EOF
49012e487889041962575c1cde81863457c105f5  QuartusLiteSetup-20.1.1.720-linux.run
5447aa416749edf5bae5f68dcc734c43e8db6a67  cyclone-20.1.1.720.qdz
EOF
chmod +x QuartusLiteSetup-20.1.1.720-linux.run
mkdir -p ~/intelFPGA_lite
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp \
  -v ~/quartus-installer:/inst -v ~/intelFPGA_lite:/opt/intelFPGA_lite hl2-quartus:20.1 \
  /inst/QuartusLiteSetup-20.1.1.720-linux.run --mode unattended --unattendedmodeui none \
  --accept_eula 1 --installdir /opt/intelFPGA_lite/20.1
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v ~/intelFPGA_lite:/opt/intelFPGA_lite \
  hl2-quartus:20.1 quartus_sh --version | grep Version
ls -d ~/intelFPGA_lite/20.1/quartus/common/devinfo/cycloneive >/dev/null && echo "Cyclone IV E support: installed"
