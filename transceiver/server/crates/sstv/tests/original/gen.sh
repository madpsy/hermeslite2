#!/bin/sh
# Makes expected.txt: every case in ../original.rs run through SSTV Next's own code.
#   SSTV_NEXT      an SSTV Next checkout (default ~/repos/SSTV-Next)
#   SSTV_TEST_WAV  a real recording to add (optional; the test then needs it set too)
# The harness is built without fused multiply-adds, as Rust never fuses them, so the two give the same bits.
set -e
here=$(cd "$(dirname "$0")" && pwd)
src=${SSTV_NEXT:-$HOME/repos/SSTV-Next}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
files=""
for f in modes wav image demod tones rx tx fskid imgio combine; do files="$files $src/$f.c"; done
cc -std=c11 -D_DEFAULT_SOURCE -I"$src" -I"$src/third_party" -O2 -ffp-contract=off -w -o "$work/harness" "$here/harness.c" $files -lm
for f in drm_common drm_tx drm_rx mot rsfile jp2; do files="$files $src/$f.c"; done
cc -std=c11 -D_DEFAULT_SOURCE -I"$src" -I"$src/third_party" -O2 -ffp-contract=off -w -o "$work/harness_live" "$here/harness_live.c" $files -lm -lpthread
SSTV_CASES="$work" cargo test -q -p sstv --test original -- --ignored --exact write_cases >/dev/null
tab=$(printf '\t')
: > "$work/expected.txt"
while IFS="$tab" read -r key args; do
    # shellcheck disable=SC2086
    case $args in
    live\ *) out=$(SSTV_LIVE_SUMMARY=1 "$work/harness_live" ${args#live }) ;;
    *) out=$("$work/harness" $args | awk 'NR > 1 { printf " | " } { printf "%s", $0 }') ;;
    esac
    printf '%s\t%s\n' "$key" "$out" >> "$work/expected.txt"
done < "$work/cases.txt"
cp "$work/expected.txt" "$here/expected.txt"
wc -l "$here/expected.txt"
