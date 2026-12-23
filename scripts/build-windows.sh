#!/bin/sh
# Builds hl2tool.exe for Windows x86_64 (10 or later): one program, nothing to install beside it. It is compiled with
# MinGW-w64 in a Debian container, on HOST over SSH with --host (any x86_64 or arm64 machine with Docker), else in the
# local Docker. hl2relay isn't built for Windows.
#
#   scripts/build-windows.sh [--host HOST] [--version X.Y.Z] [-o FILE]
#
# FILE is build/hl2tool.exe unless given. scripts/release.sh runs this for each release.
#
# Copyright (c) 2026 madpsy. GPL v3 or later.
set -eu
die() { echo "build-windows: $*" >&2; exit 1; }

HOST='' VERSION=dev OUT=''
while [ $# -gt 0 ]; do
    case "$1" in
        --host) HOST=${2:?--host needs a host}; shift 2 ;;
        --version) VERSION=${2:?--version needs a version}; shift 2 ;;
        -o) OUT=${2:?-o needs a file}; shift 2 ;;
        -h|--help) sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown argument $1 (see --help)" ;;
    esac
done
case "$VERSION" in *[!0-9A-Za-z.-]*) die "bad version $VERSION" ;; esac
case "$OUT" in '' | /*) ;; *) OUT=$PWD/$OUT ;; esac
cd "$(dirname "$0")/.."
[ -n "$OUT" ] || OUT=$PWD/build/hl2tool.exe
mkdir -p "$(dirname "$OUT")"

# (the container's log goes to stderr; stdout carries only the program)
BUILD="docker run --rm -i debian:bookworm-slim sh -c '
set -e
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >&2
apt-get install -y -qq --no-install-recommends g++-mingw-w64-x86-64-posix cmake make >&2
mkdir /s && cd /s && tar -xf -
cmake -S . -B b -DCMAKE_BUILD_TYPE=Release -DHL2_VERSION=$VERSION -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++-posix -DCMAKE_RC_COMPILER=x86_64-w64-mingw32-windres >&2
cmake --build b >&2
x86_64-w64-mingw32-objdump -p b/hl2tool.exe | grep \"DLL Name\" >&2
cat b/hl2tool.exe'"

LOG=$(mktemp "${TMPDIR:-/tmp}/build-windows.XXXXXX")
trap 'rm -f "$LOG" "$OUT.new"' EXIT
export COPYFILE_DISABLE=1       # (macOS: no ._ files in the tar)
if [ -n "$HOST" ]; then
    tar -cf - CMakeLists.txt src | ssh "$HOST" "$BUILD" >"$OUT.new" 2>"$LOG" || { tail -30 "$LOG" >&2; die "the build on $HOST failed"; }
else
    command -v docker >/dev/null || die "no local Docker: give --host HOST"
    tar -cf - CMakeLists.txt src | sh -c "$BUILD" >"$OUT.new" 2>"$LOG" || { tail -30 "$LOG" >&2; die "the build failed"; }
fi
grep -E 'warning:' "$LOG" >&2 || true
file "$OUT.new" | grep -q 'PE32+ executable.*x86-64' || die "what was built is not a Windows x86_64 program"
# only what every Windows has: a compiler's own DLL would have to come with it
bad=$(sed -n 's/.*DLL Name: //p' "$LOG" | grep -viE '^(kernel32|msvcrt|ws2_32|iphlpapi|advapi32|user32|shell32)\.dll$' || true)
[ -z "$bad" ] || die "it needs other DLLs: $bad"
LC_ALL=C grep -aqF "$VERSION" "$OUT.new" || die "what was built doesn't have version $VERSION in it"
mv "$OUT.new" "$OUT"
echo "build-windows: $OUT, hl2tool $VERSION" >&2
