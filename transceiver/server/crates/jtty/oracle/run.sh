#!/usr/bin/env bash
# Builds jtty_oracle.cpp against WSJT-X 3.3.0-beta13's own Release build and runs it on cases.txt, writing the
# answers to ../tests/data/oracle.txt. Run on the build host, which has the WSJT-X build (its CMake, in the image
# below) from the decoder's oracle: WSJTX_BUILD is that build's directory, WSJTX_SRC its unpacked source.
#
#   crates/jtty/oracle/run.sh [host]        (default host: arecibo; the source is copied there by rsync)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
host=${1:-arecibo}
remote=hl2trx-jtty-oracle
image=${WSJTX_IMAGE:-wsjtx-oracle:latest}
build=${WSJTX_BUILD:-work/rjtty-oracle-run/release}
src=${WSJTX_SRC:-work/rjtty-oracle-run/src/wsjtx-3.3.0-beta13}

rsync -a --delete "$here/" "$host:$remote/"
ssh "$host" "cd $remote && docker run --rm --network none -u \$(id -u):\$(id -g) \
    -v \$HOME/$build:/build:ro -v \$HOME/$src:/src:ro -v \$PWD:/o -w /o $image bash -c '
  set -e
  c++ -std=c++17 -O2 -I/src/lib/jtty -I/src -I/build jtty_oracle.cpp -o jtty_oracle \
    /build/libwsjt_fort.a /build/libwsjt_cxx.a -lfftw3f_threads -lfftw3f -lgfortran -lquadmath -lm -pthread -fopenmp
  ./jtty_oracle < cases.txt > oracle.txt'"
mkdir -p "$here/../tests/data"
scp -q "$host:$remote/oracle.txt" "$here/../tests/data/oracle.txt"
ssh "$host" "rm -rf $remote"
wc -l "$here/../tests/data/oracle.txt"
