#!/bin/sh
# Runs on the build host. Usage: build-ko.sh [project | path/to/project] [--clean]
# Compiles the kiwi-offload gateware of this repo (its gateware/ directory, copied to $KO_SRC, default ~/ko-gw)
# for one project: a name under gateware/project/ (default hl2b5up_ko: 15 DDCs + wideband), or a path relative to
# gateware/ (tx/project/hl2b5up_kotx: the build with transmit). Writes <project>/build/hermeslite.rbf and prints a
# result summary.
set -e
P=hl2b5up_ko
CLEAN=0
for a in "$@"; do
  case "$a" in
    --clean) CLEAN=1 ;;
    -*) echo "unknown option $a" >&2; exit 2 ;;
    *) P=$a ;;
  esac
done
SRC=${KO_SRC:-$HOME/ko-gw}
HERE=$(cd "$(dirname "$0")" && pwd)
case $P in */*) PD=$P ;; *) PD=project/$P ;; esac      # a path: relative to gateware/ (e.g. tx/project/hl2b5up_kotx)
DIR=$SRC/$PD
P=$(basename "$PD")
[ -f "$DIR/hermeslite.qpf" ] || { echo "no such project: $DIR" >&2; exit 2; }
[ $CLEAN = 1 ] && rm -rf "$DIR/build" "$DIR/db" "$DIR/incremental_db"
LOG=$HERE/build-$P.log
echo "Building $P  (log: $LOG)"
START=$(date +%s)
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp \
  -v ~/intelFPGA_lite:/opt/intelFPGA_lite -v $SRC:/work hl2-quartus:20.1 \
  sh -c "cd $PD && quartus_sh --flow compile hermeslite -c hermeslite" > "$LOG" 2>&1 || {
    echo "BUILD FAILED after $(( $(date +%s) - START )) s. Errors:"; grep -E "^Error" "$LOG" | head -15; exit 1; }
echo "Build OK in $(( $(date +%s) - START )) s"
grep -E "Full Compilation was successful" "$LOG"
grep -E "Total logic elements|Total registers|Total memory bits|Embedded Multiplier" "$DIR/build/hermeslite.fit.summary"
grep -B1 -A1 "Slack : -" "$DIR/build/hermeslite.sta.summary" | grep -E "Type|Slack" || echo "Timing: all constraints met"
sha256sum "$DIR/build/hermeslite.rbf"
