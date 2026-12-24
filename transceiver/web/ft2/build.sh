#!/usr/bin/env bash
# The FT2 receiver for the page, beside this script: ft2.mjs and ft2.wasm, from ft2_wasm.cpp and src/ (Decodium's FT2
# decoder: see CHANGES). They're kept in the repository: a build of the page needs no Emscripten (scripts/build-ft2.mjs
# checks their SHA-256 sums and copies them into public/ft2/, which the page's build and so the server's binary
# carry). Run again only to change them, then put the sums (printed) in scripts/build-ft2.mjs, and run
# the page's tests.
#
#   web/ft2/build.sh      needs Docker (the pinned emscripten/emsdk image, so every build is the same), or, with
#                         FT2_NO_DOCKER=1, Emscripten on the PATH
#   FT2_CHECK=1 ...       a build in build/check that stops at a bad access or a full stack, for running the
#                         comparisons once: slow, never shipped
#
# FFTW (single precision) is fetched, checked and built the first time, into FT2_BUILD (default: build/ here,
# git-ignored).
set -euo pipefail
cd "$(dirname "$0")"
HERE="$PWD"
IMAGE=emscripten/emsdk:6.0.13
if [ -z "${FT2_NO_DOCKER:-}" ]; then
  exec docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e FT2_NO_DOCKER=1 -e "JOBS=${JOBS:-3}" \
    -e "FT2_CHECK=${FT2_CHECK:-}" -v "$HERE:/ft2" -w /ft2 "$IMAGE" bash build.sh
fi
B="${FT2_BUILD:-$HERE/build}"
JOBS="${JOBS:-3}"
FFTW_VERSION=3.3.10
FFTW_SHA256=56c932549852cddcfafdab3820b0200c7742675be92179e59e6215b340e26467
SIMD=(-msimd128 -msse2)
OUT="$HERE"
O="$B/obj"
EXTRA=()
if [ -n "${FT2_CHECK:-}" ]; then
  OUT="$B/check"
  O="$B/obj-check"
  EXTRA=(-sSAFE_HEAP=1 -sSTACK_OVERFLOW_CHECK=2 -sASSERTIONS=2)
fi
mkdir -p "$O" "$OUT"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

if [ ! -f "$B/fftw/lib/libfftw3f.a" ]; then
  curl -sSfL -o "$B/fftw.tar.gz" "https://www.fftw.org/fftw-$FFTW_VERSION.tar.gz"
  [ "$(sha "$B/fftw.tar.gz" | cut -d' ' -f1)" = "$FFTW_SHA256" ] || { echo "fftw: not the tarball pinned here" >&2; exit 1; }
  rm -rf "$B/fftw-src" && mkdir "$B/fftw-src"
  tar -xzf "$B/fftw.tar.gz" -C "$B/fftw-src" --strip-components 1
  (cd "$B/fftw-src" &&
    emconfigure ./configure -q --prefix="$B/fftw" --enable-float --disable-shared --enable-static --disable-fortran \
      --disable-doc --disable-threads ${FFTW_OPTS:---enable-generic-simd128} CFLAGS="-O3 ${SIMD[*]}" >/dev/null &&
    emmake make -j"$JOBS" >/dev/null && emmake make install >/dev/null)
  rm -rf "$B/fftw-src"
fi

# The same as the program's x86-64 release builds: no fused multiply-add, plain complex products
# (-fcx-limited-range), and the LDPC decoder's SSE2 backend. The paths in the module relative: none of the machine's
# in it.
CFLAGS=(-std=gnu++17 -O3 "${SIMD[@]}" -ffp-contract=off -fcx-limited-range -fwasm-exceptions -DNDEBUG -w
  -Icompat -Isrc -Isrc/src/core -Isrc/Detector -Isrc/Modulator "-I$B/fftw/include" -include compat/wsjtx_config.h
  -DDECODIUM_SUPERLDPC_SSE2_BUILT=1 -DSUPERLDPC_HAVE_GATE_WEIGHTS=1 "-ffile-prefix-map=$HERE/=")
objs=()
for f in ft2_wasm.cpp src/Detector/*.cpp src/Detector/superldpc/decodium_{dispatch,bridge_sse2}.cpp \
  src/Modulator/FtxMessageEncoder.cpp src/lib/crc14.cpp; do
  o="$O/$(basename "${f%.cpp}").o"
  objs+=("$o")
  while [ "$(jobs -rp | wc -l)" -ge "$JOBS" ]; do sleep 0.1; done
  em++ "${CFLAGS[@]}" -c "$f" -o "$o" &
done
emcc -O3 -w -c src/lib/superfox/qpc/nhash2.c -o "$O/nhash2.o"
objs+=("$O/nhash2.o")
wait
em++ "${objs[@]}" -O3 "${SIMD[@]}" -fwasm-exceptions "${EXTRA[@]}" "$B/fftw/lib/libfftw3f.a" -lembind \
  -sMODULARIZE=1 -sEXPORT_ES6=1 -sENVIRONMENT=web,worker,node -sEXPORT_NAME=createFt2 -sALLOW_MEMORY_GROWTH=1 \
  -sSTACK_SIZE=16MB ${FT2_LINK:-} -o "$OUT/ft2.mjs"
chmod 644 "$OUT/ft2.wasm"
sha "$OUT/ft2.mjs" "$OUT/ft2.wasm"
