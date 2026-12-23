#!/bin/sh
# run.sh BUILDDIR: the driver's tests against fake radios on this computer (Linux: each has a loopback address of its
# own, so they run side by side). About half a minute. Uses UDP ports 1024, 1025 and 1999. For a build with
# -fsanitize, set HL2_TEST_SLOW=30.
set -u
# in a network of its own, where those ports are free, if the system allows it
if [ -z "${HL2_TEST_NET:-}" ] && unshare -rn true 2>/dev/null; then
    export HL2_TEST_NET=1
    exec unshare -rn sh -c 'ip link set lo up && exec sh "$0" "$@"' "$0" "$@"
fi
B=$(cd "${1:?the build folder}" && pwd) || exit 1
L=$(mktemp -d) || exit 1
export SOAPY_SDR_PLUGIN_PATH="$B" XDG_STATE_HOME="$L"
"$B/ddcstream_test" || exit 1
w=
for d in quick 2 4 8 16 32 64; do "$B/wideband_test" $d >"$L/w$d.txt" 2>&1 & w="$w $!"; done     # (waited for below)
pids= ; n=10
start() {   # name of the test, then the radio's options
    t=$1; shift
    n=$((n + 1))
    "$B/fakeradio" --ip 127.0.7.$n --tone ${TONE:-10.01e6:0.5} "$@" & pids="$pids $!"
    sleep 0.3
    kill -0 $! 2>/dev/null || { echo "the fake radio can't start (are its ports in use?)"; kill $pids 2>/dev/null; exit 1; }
    ( "$B/driver_test" fake 127.0.7.$n "$t" >"$L/$n.log" 2>&1; echo $? >"$L/$n.rc" ) & tests="$tests $!"
}
tests=
start finding
start finding --receivers 10 --tx
start rates
start rates --tick 0xfffff0000000           # (the 48-bit tick count wraps after 3.5 s)
start widths --receivers 10 --tx
start several
start others
start others --receivers 10 --tx
start faults
start gain
start busy --slow ${HL2_TEST_SLOW:-2}
TONE=19.25e6:0.5
# (a checked build is too slow for these: they need the real rate)
[ -n "${HL2_TEST_SLOW:-}" ] || { start wide; start wide --tick 0xfffffff00000; }
wait $tests
for p in $w; do wait $p || touch "$L/bad"; done
cat "$L"/w*.txt
kill $pids
cat "$L"/*.log
{ [ -e "$L/bad" ] || grep -qv '^0$' "$L"/*.rc; } && { echo "FAILED"; rm -rf "$L"; exit 1; }
rm -rf "$L"
echo "all passed"
