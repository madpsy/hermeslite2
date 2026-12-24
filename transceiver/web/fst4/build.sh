#!/usr/bin/env bash
# The FST4 and FST4W decoders for the page, beside this script: fst4.mjs and fst4.wasm, from src/ (CHANGES says where
# it's from), hl2fst4.cpp and FFTW. They're kept in the repository: a build of the page needs no Emscripten. Run again
# only to change them, then put their SHA-256 sums (printed) in scripts/build-fst4.mjs.
#
#   web/fst4/build.sh [DIR]     needs curl and Emscripten (made with emsdk 4.0.10, as the FT8 and WSPR decoders are:
#                               docker run --rm -v "$PWD:/w" -w /w emscripten/emsdk:4.0.10 web/fst4/build.sh);
#                               DIR keeps FFTW between builds. With FST4_FLAGS set (more flags for em++, to test with),
#                               the two files are left in DIR.
set -euo pipefail
cd "$(dirname "$0")"
here=$PWD
work=${1:-}
[ -n "$work" ] || { work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; }
mkdir -p "$work"
work=$(cd "$work" && pwd)

fftw=$work/fftw
if [ ! -f "$fftw/lib/libfftw3f.a" ]; then
  tgz=$work/fftw-3.3.10.tar.gz
  [ -f "$tgz" ] || curl -sSLf -o "$tgz" https://www.fftw.org/fftw-3.3.10.tar.gz
  echo "56c932549852cddcfafdab3820b0200c7742675be92179e59e6215b340e26467  $tgz" | sha256sum -c - >/dev/null
  mkdir -p "$work/src" && tar xzf "$tgz" -C "$work/src" --strip-components=1
  (cd "$work/src" &&
    emconfigure ./configure -q --prefix="$fftw" --enable-float --disable-shared --enable-static --disable-fortran \
      --disable-doc --disable-threads CFLAGS="-O3" >/dev/null && emmake make -j4 >/dev/null && emmake make install >/dev/null)
fi

# (no fused multiply-adds, as the decoders are built everywhere: they'd change the results' last digits)
flags=(-std=c++17 -O3 -msimd128 -ffp-contract=off -fwasm-exceptions -DNDEBUG -Isrc -I"$fftw/include" -ffile-prefix-map="$here/"=)
em++ "${flags[@]}" ${FST4_FLAGS:-} src/*.cpp hl2fst4.cpp "$fftw/lib/libfftw3f.a" -o "$work/fst4.mjs" \
  -sMODULARIZE -sEXPORT_ES6 -sEXPORT_NAME=createFst4 -sENVIRONMENT=web,worker,node -sALLOW_MEMORY_GROWTH \
  -sSTACK_SIZE=4MB -sFILESYSTEM=0 -sEXPORTED_RUNTIME_METHODS=HEAPF32,HEAPU8 \
  -sEXPORTED_FUNCTIONS=_fst4_new,_fst4_free,_fst4_samples,_fst4_text,_fst4_out,_fst4_decode,_fst4w_decode,_fst4w_save,_fst4w_load
[ -n "${FST4_FLAGS:-}" ] && exit 0
cp "$work/fst4.mjs" "$work/fst4.wasm" .
chmod 644 fst4.mjs fst4.wasm
sha256sum fst4.mjs fst4.wasm
