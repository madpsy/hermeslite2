#!/usr/bin/env bash
# The JS8 receiver for the page, beside this script: js8.mjs and js8.wasm from hl2js8_rx.cpp and the receiver project's
# JS8 decoder (src/, JS8Call's own without Qt; every difference from the original: CHANGES), with FFTW 3.3.10 (single
# precision, no SIMD of its own, its twiddle factors as glibc makes them) and Eigen 3.4.0, both fetched. The plans FFTW
# makes are worked out here and compiled in (wisdom.cpp): a browser would take seconds over them. They're kept in the
# repository: a build of the page needs no Emscripten. Run again only to change them, then put their SHA-256 sums
# (printed) in scripts/fetch-ft.mjs.
#
#   web/js8/build.sh        needs Emscripten (made with 6.0.13), node and curl; or Docker (Emscripten's own image)
#     JS8_BUILD             where it's built (build/ beside this, not kept)
#     JS8_WORDS             the word list, if this folder is somewhere by itself
#     JS8_SAFE=1            into JS8_BUILD only, with Emscripten's checks of memory, stack and assertions (slow)
set -euo pipefail
cd "$(dirname "$0")"
HERE="$PWD"
WORDS="${JS8_WORDS:-$HERE/../../server/crates/js8/data/words.txt}"
B="${JS8_BUILD:-$HERE/build}"
IMAGE="${EMSDK_IMAGE:-emscripten/emsdk:6.0.13}"
mkdir -p "$B"
if ! command -v emcc >/dev/null; then
  command -v docker >/dev/null || { echo "Emscripten or Docker is needed" >&2; exit 1; }
  [ "$WORDS" = "$B/words.txt" ] || cp "$WORDS" "$B/words.txt"
  exec docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e EM_CACHE="$B/cache" -e JS8_WORDS="$B/words.txt" \
    -e JS8_BUILD="$B" -e JS8_SAFE="${JS8_SAFE:-}" -e JS8_PLAIN="${JS8_PLAIN:-}" -e JS8_MEASURE="${JS8_MEASURE:-}" -v "$HERE:$HERE" -v "$B:$B" -w "$HERE" "$IMAGE" bash "$HERE/build.sh"
fi

# Its FFTs in WebAssembly's SIMD, by plans measured once (port/plans.wisdom; JS8_MEASURE=1 makes wisdom.cjs to measure
# them again): a last bit from the original's. Or plain ones, planned as the original does, for check.sh to compare
# every bit (JS8_PLAIN=1).
FFTW="$B/fftw-simd" FFTW_OPT=--enable-generic-simd128 FFTW_C="-O3 -msimd128"
if [ -n "${JS8_PLAIN:-}" ]; then FFTW="$B/fftw" FFTW_OPT= FFTW_C=-O3; fi
if [ -n "${JS8_MEASURE:-}" ]; then FFTW="$B/fftw-measure"; fi
if [ ! -f "$FFTW/lib/libfftw3f.a" ]; then
  T="$B/fftw-3.3.10.tar.gz"
  [ -f "$T" ] || curl -sSfL -o "$T" https://www.fftw.org/fftw-3.3.10.tar.gz
  [ "$(openssl dgst -sha256 "$T" | awk '{print $NF}')" = 56c932549852cddcfafdab3820b0200c7742675be92179e59e6215b340e26467 ]
  rm -rf "$B/fftw-src" && mkdir "$B/fftw-src" && tar -xzf "$T" -C "$B/fftw-src" --strip-components 1
  [ -z "${JS8_MEASURE:-}" ] || cp port/ticks.h "$B/fftw-src/kernel/cycle.h"
  (cd "$B/fftw-src" && emconfigure ./configure -q --prefix="$FFTW" --enable-float --disable-shared --enable-static \
    --disable-fortran --disable-doc --disable-threads $FFTW_OPT CFLAGS="$FFTW_C" >/dev/null && emmake make -j8 >/dev/null && emmake make install >/dev/null
    # its twiddle factors from port/twiddle.cpp's sin and cos
    emcc -O3 -DHAVE_CONFIG_H -I. -Dsin=hl2js8_sin -Dcos=hl2js8_cos -c kernel/trig.c -o trig.o && emar r "$FFTW/lib/libfftw3f.a" trig.o)
  rm -rf "$B/fftw-src"
fi
if [ ! -d "$B/eigen/Eigen" ]; then
  T="$B/eigen-3.4.0.tar.gz"
  [ -f "$T" ] || curl -sSfL -o "$T" https://gitlab.com/libeigen/eigen/-/archive/3.4.0/eigen-3.4.0.tar.gz
  [ "$(openssl dgst -sha256 "$T" | awk '{print $NF}')" = 8586084f71f9bde545ee7fa6d00288b264a2b7ac3607b974e54d13e7162c1c72 ]
  mkdir -p "$B/eigen" && tar -xzf "$T" -C "$B/eigen" --strip-components 1 eigen-3.4.0/Eigen
fi

# As the receiver project builds them: no contraction; the kernels written in vector lanes with WebAssembly's; and the
# decoder with SSE2 (Emscripten's, over the same lanes), for its Eigen's sums to be in the order they are on x86-64.
# (Eigen, unmodified: port/wasm has the empty header it asks for; told of a newer GCC it takes the intrinsics for min and
# max, not x86's instructions; and its one empty __asm__, a hint to GCC's register allocator, is left out.)
SSE2="-msimd128 -msse2 -fgnuc-version=15.0.0 -D__asm__(...)= -I$HERE/port/wasm"
FLAGS="-std=c++17 -O3 -ffp-contract=off -fwasm-exceptions -DNDEBUG -ffile-prefix-map=$HERE/=web/js8/ -I$HERE/port -I$HERE/src -I$FFTW/include -I$B/eigen"
LINK="-O3 -fwasm-exceptions -sALLOW_MEMORY_GROWTH -sSTACK_SIZE=4MB"
O="$B/o"
if [ -n "${JS8_SAFE:-}" ]; then LINK="$LINK -sSAFE_HEAP=1 -sSTACK_OVERFLOW_CHECK=2 -sASSERTIONS=2"; O="$B/o-safe"; fi
mkdir -p "$O"
[ -f "$O/words.o" ] || { node words.mjs "$WORDS" "$B/words.cpp"; em++ $FLAGS -c "$B/words.cpp" -o "$O/words.o"; }
objs="$O/words.o $O/libm.o $O/twiddle.o"
pids=
em++ $FLAGS -fno-builtin -c port/libm.cpp -o "$O/libm.o" & pids="$pids $!"
em++ $FLAGS -c port/twiddle.cpp -o "$O/twiddle.o" & pids="$pids $!"
for f in js8_decoder js8_bp js8_simd js8_stream js8_text js8_assembler ft8_maths ft8_ldpc; do
  simd=; case $f in js8_bp|js8_simd|ft8_maths) simd=-msimd128;; js8_decoder) simd="$SSE2";; esac
  em++ $FLAGS $simd -c "src/$f.cpp" -o "$O/$f.o" & pids="$pids $!"
  objs="$objs $O/$f.o"
done
em++ $FLAGS $SSE2 -DHL2JS8_MAKE_WISDOM ${JS8_MEASURE:+-DJS8_PLANS=FFTW_PATIENT} -c src/js8_decoder.cpp -o "$O/js8_decoder_w.o" & pids="$pids $!"
em++ $FLAGS -c wisdom.cpp -o "$O/wisdom.o" & pids="$pids $!"
for p in $pids; do wait "$p"; done
W="$HERE/port/plans.wisdom"
if [ -n "${JS8_PLAIN:-}${JS8_MEASURE:-}" ]; then
  em++ ${objs/js8_decoder.o/js8_decoder_w.o} "$O/wisdom.o" "$FFTW/lib/libfftw3f.a" $LINK -sENVIRONMENT=node -sNODERAWFS -o "$B/wisdom.cjs"
  if [ -n "${JS8_MEASURE:-}" ]; then
    echo "On a computer doing nothing else: for s in 1 2 4 8 16; do node --no-liftoff $B/wisdom.cjs \$s > \$s.w; done"
    echo "node $B/wisdom.cjs merge 1.w 2.w 4.w 8.w 16.w > $W"
    exit 0
  fi
  W="$B/plain.wisdom"; node "$B/wisdom.cjs" > "$W"
fi
{ echo 'static const char JS8_WISDOM[] = R"wisdom('; cat "$W"; echo ')wisdom";'; } > "$B/js8_wisdom.h"
em++ $FLAGS -DHL2JS8_WISDOM -I"$B" -c hl2js8_rx.cpp -o "$O/hl2js8_rx.o"
F=_hl2js8_
out="$B/js8"; [ -z "${JS8_PLAIN:-}" ] || out="$B/plain/js8"; [ -z "${JS8_SAFE:-}" ] || out="$B/safe/js8"; mkdir -p "$(dirname "$out")"
em++ $objs "$O/hl2js8_rx.o" "$FFTW/lib/libfftw3f.a" $LINK -o "$out.mjs" \
  -sMODULARIZE -sEXPORT_ES6 -sEXPORT_NAME=createJs8 -sENVIRONMENT=web,worker,node -sFILESYSTEM=0 \
  -sEXPORTED_FUNCTIONS="${F}prepare,${F}open,${F}close,${F}listen,${F}station,${F}in,${F}push,${F}take,${F}encode" \
  -sEXPORTED_RUNTIME_METHODS=HEAP16,HEAPU8,UTF8ToString,ccall
[ -z "${JS8_SAFE:-}${JS8_PLAIN:-}" ] || exit 0
cp "$out.mjs" "$out.wasm" .
chmod 644 js8.mjs js8.wasm
ls -l js8.mjs js8.wasm
openssl dgst -sha256 js8.mjs js8.wasm
