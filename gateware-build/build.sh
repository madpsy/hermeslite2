#!/bin/sh
# Runs on the build host. Usage: build.sh [variant] [--clean]
# Compiles $HL2_SRC/gateware/variants/<variant> (default source ~/Hermes-Lite2, variant
# hl2b5up_cicrx) at whatever commit is checked out, writes build/hermeslite.rbf, and prints
# a result summary.
# --clean removes earlier build output first (needed after switching commits).
set -e
V=hl2b5up_cicrx
CLEAN=0
for a in "$@"; do
  case "$a" in
    --clean) CLEAN=1 ;;
    -*) echo "unknown option $a" >&2; exit 2 ;;
    *) V=$a ;;
  esac
done
SRC=${HL2_SRC:-$HOME/Hermes-Lite2}
HERE=$(cd "$(dirname "$0")" && pwd)
DIR=$SRC/gateware/variants/$V
[ -f "$DIR/hermeslite.qpf" ] || { echo "no such variant: $DIR" >&2; exit 2; }
[ $CLEAN = 1 ] && rm -rf "$DIR/build" "$DIR/db" "$DIR/incremental_db"
LOG=$HERE/build-$V.log
echo "Building $V at $(git -C $SRC log -1 --format='%h %s')  (log: $LOG)"
START=$(date +%s)
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp \
  -v ~/intelFPGA_lite:/opt/intelFPGA_lite -v $SRC:/work hl2-quartus:20.1 \
  sh -c "cd gateware/variants/$V && quartus_sh --flow compile hermeslite -c hermeslite" > "$LOG" 2>&1 || {
    echo "BUILD FAILED after $(( $(date +%s) - START )) s. Errors:"; grep -E "^Error" "$LOG" | head -15; exit 1; }
echo "Build OK in $(( $(date +%s) - START )) s"
grep -E "Full Compilation was successful" "$LOG"
grep -E "Total logic elements|Total memory bits" "$DIR/build/hermeslite.fit.summary"
grep -B1 -A1 "Slack : -" "$DIR/build/hermeslite.sta.summary" | grep -E "Type|Slack" || echo "Timing: all constraints met"
sha256sum "$DIR/build/hermeslite.rbf"
