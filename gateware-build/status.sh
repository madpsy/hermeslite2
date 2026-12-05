#!/bin/sh
# Runs on the build host. Reports which setup steps are already done, so you can skip them.
SRC=${HL2_SRC:-$HOME/Hermes-Lite2}
HERE=$(cd "$(dirname "$0")" && pwd)
ok() { printf '  [ok]      %s\n' "$1"; }
no() { printf '  [MISSING] %s\n' "$1"; }
echo "Build host: $(uname -m), $(df -h ~ | awk 'NR==2{print $4" free"}')"
command -v docker >/dev/null && ok "docker" || no "docker"
docker image inspect hl2-quartus:20.1 >/dev/null 2>&1 && ok "image hl2-quartus:20.1" || no "image hl2-quartus:20.1 (docker build)"
[ -x ~/intelFPGA_lite/20.1/quartus/bin/quartus_sh ] && ok "Quartus 20.1 at ~/intelFPGA_lite/20.1" || no "Quartus install (needs installers + install-quartus.sh)"
[ -d ~/intelFPGA_lite/20.1/quartus/common/devinfo/cycloneive ] && ok "Cyclone IV E device support" || no "Cyclone IV E device support (cyclone-20.1.1.720.qdz)"
for f in QuartusLiteSetup-20.1.1.720-linux.run cyclone-20.1.1.720.qdz; do
  [ -f ~/quartus-installer/$f ] && ok "installer file $f" || printf '  [-]       installer file %s (only needed to install)\n' "$f"
done
if [ -d "$SRC/.git" ]; then
  ok "source $SRC at $(git -C "$SRC" log -1 --format='%h %ad %s' --date=short)"
else
  no "source $SRC (git clone https://github.com/softerhardware/Hermes-Lite2.git)"
fi
for s in build.sh install-quartus.sh; do [ -x "$HERE/$s" ] && ok "$HERE/$s" || no "$HERE/$s"; done
