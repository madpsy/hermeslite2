#!/usr/bin/env bash
# The RADE receivers for the page, beside this script: V1's rade.mjs and rade.wasm from hl2rade_rx.c, V2's rade2.mjs
# and rade2.wasm from hl2rade_rx_v2.c (the same functions), each from the pinned rade_c (the commit in
# server/crates/rade/vendor/PINS, the transmitter's), with the Opus and freedv-backend files the transmitter vendors
# (server/crates/rade/vendor/: V1's callsign coding in freedv/, V2's in freedv_v2/). They're kept in the repository: a
# build of the page needs no Emscripten. Run again only to change them, then put their SHA-256 sums (printed) in
# scripts/fetch-ft.mjs.
#
#   web/rade/build.sh            needs git and Emscripten (made with 7.0.2)
#   web/rade/build.sh vectors    and the test vectors in testdata/ (needs cmake, curl and a C++ compiler too): the
#                                pinned library built by its own CMake build, decoding as FreeDV does (reference.cpp,
#                                reference_v2.cpp)
#     RADE_C_TREE                a checkout of rade_c to use, at that commit, rather than fetch it
set -euo pipefail
cd "$(dirname "$0")"
HERE="$PWD"
CRATE="$HERE/../../server/crates/rade"
VENDOR="$CRATE/vendor"
RADE_C_REPO=$(awk '$1 == "rade_c" {print $2}' "$VENDOR/PINS")
RADE_C_COMMIT=$(awk '$1 == "rade_c" {print $4}' "$VENDOR/PINS")
OPUS_URL=$(awk '$1 == "opus" {print $2}' "$VENDOR/PINS")
OPUS_SHA256=$(awk '$1 == "opus" {print $4}' "$VENDOR/PINS")
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

if [ -n "${RADE_C_TREE:-}" ]; then
  git -C "$RADE_C_TREE" archive "$RADE_C_COMMIT" | (mkdir -p "$TMP/rade_c" && tar -x -C "$TMP/rade_c")
else
  git init -q "$TMP/rade_c"
  git -C "$TMP/rade_c" fetch -q --depth 1 "$RADE_C_REPO" "$RADE_C_COMMIT"
  git -C "$TMP/rade_c" checkout -q FETCH_HEAD
fi
# (rade_c's sources and headers but its own FFT, kiss_fft.h, which only its tests use and which would hide Opus's)
# Opus's tarball, for what the transmitter doesn't vendor: the bandwidth extension (OSCE's BBWENet) and the SILK
# headers it includes.
curl -sSfL -o "$TMP/opus.tar.gz" "$OPUS_URL"
echo "$OPUS_SHA256  $TMP/opus.tar.gz" | shasum -a 256 -c - >/dev/null
mkdir -p "$TMP/opus" && tar -xzf "$TMP/opus.tar.gz" -C "$TMP/opus" --strip-components 1
OT="$TMP/opus"
R="$TMP/rade_src"
mkdir -p "$R"
cp "$TMP"/rade_c/src/*.c "$TMP"/rade_c/src/*.h "$R"/
rm -f "$R"/kiss_fft* "$R"/_kiss_fft_guts.h
O="$VENDOR/opus"
F="$VENDOR/freedv/src/pipeline"
F2="$VENDOR/freedv_v2/src/pipeline"

# The same Opus files as the transmitter (the speech front end holds both halves), the receiver's rade_c files and
# the callsign coding, all of it.
OPUS_C="dnn/lpcnet_enc.c dnn/lpcnet_tables.c dnn/nnet.c dnn/nnet_default.c dnn/freq.c dnn/pitchdnn.c
  dnn/pitchdnn_data.c dnn/fargan.c dnn/fargan_data.c dnn/burg.c dnn/parse_lpcnet_weights.c celt/celt_lpc.c
  celt/pitch.c celt/kiss_fft.c celt/mathops.c celt/entcode.c"
RADE_C="rade_rx.c rade_dec.c rade_dec_data.c rade_acq.c rade_ofdm.c rade_dsp.c rade_bpf.c"
# V2's receiver: its decoder (its weights compiled in, 39 MB of source), its sync network, its OFDM; the DSP and the
# band-pass filter V1's (rade_dsp.o, rade_bpf.o, built above).
RADE_C_V2="rade_rx_v2.c rade_dec_v2.c rade_dec_v2_data.c rade_sync.c rade_sync_data.c rade_v2_ofdm.c"
# (paths in the module, as Opus's assertions name their files, relative: none of this machine's in it, and the
# same module from every build)
TOP="$(cd "$HERE/../.." && pwd)"
MAPS="-ffile-prefix-map=$TOP/=transceiver/ -ffile-prefix-map=$HERE/../../=transceiver/ -ffile-prefix-map=$TMP/="
FLAGS="$MAPS -O3 -msimd128 -w -DHAVE_CONFIG_H -DIS_BUILDING_RADE_API=1 -I$HERE -I$CRATE/c -I$R -I$O/dnn -I$O/celt -I$O/include -I$O"
mkdir -p "$TMP/o"
objs=""
for f in $OPUS_C; do emcc $FLAGS -c "$O/$f" -o "$TMP/o/$(basename "$f" .c).o"; objs="$objs $TMP/o/$(basename "$f" .c).o"; done
# (what both modules link: Opus's parts, the bandwidth extension and the speech decoder, below)
common="$objs"
for f in $RADE_C; do emcc $FLAGS -c "$R/$f" -o "$TMP/o/$(basename "$f" .c).o"; objs="$objs $TMP/o/$(basename "$f" .c).o"; done
# The bandwidth extension, as FreeDV's Opus has it (configured with OSCE): BBWENet alone, LACE and NoLACE (the SILK
# decoder's enhancers) left out. rade_speech.c and the glue are built with it.
OSCE="-DENABLE_OSCE -DENABLE_OSCE_BWE -DDISABLE_LACE -DDISABLE_NOLACE -I$OT/silk -I$OT/silk/float"
for f in dnn/osce.c dnn/osce_features.c dnn/nndsp.c dnn/bbwenet_data.c; do
  emcc $FLAGS $OSCE -c "$OT/$f" -o "$TMP/o/$(basename "$f" .c).o"; objs="$objs $TMP/o/$(basename "$f" .c).o"
  common="$common $TMP/o/$(basename "$f" .c).o"
done
emcc $FLAGS $OSCE -c "$R/rade_speech.c" -o "$TMP/o/rade_speech.o"; objs="$objs $TMP/o/rade_speech.o"
common="$common $TMP/o/rade_speech.o"
emcc $FLAGS $OSCE -I"$F" -c hl2rade_rx.c -o "$TMP/o/hl2rade_rx.o"
for f in rade_text ldpc_encode ldpc_decode; do
  em++ $FLAGS -std=c++17 -fno-exceptions -fno-rtti -I"$F" -I"$CRATE/c/compat" -c "$F/$f.cpp" -o "$TMP/o/$f.o"
  objs="$objs $TMP/o/$f.o"
done

EXPORTS='_hl2rade_rx_open,_hl2rade_rx_close,_hl2rade_rx_in,_hl2rade_rx_out,_hl2rade_rx_in_max,_hl2rade_rx_nin,'
EXPORTS+='_hl2rade_rx_process,_hl2rade_rx_sync,_hl2rade_rx_snr,_hl2rade_rx_freq_offset,_hl2rade_rx_eoos,'
EXPORTS+='_hl2rade_rx_calls,_hl2rade_rx_callsign,_hl2rade_rx_reset'
em++ -O3 -msimd128 $objs "$TMP/o/hl2rade_rx.o" -o "$TMP/rade.mjs" \
  -sMODULARIZE -sEXPORT_ES6 -sEXPORT_NAME=createRade -sENVIRONMENT=web,worker,node \
  -sALLOW_MEMORY_GROWTH -sSTACK_SIZE=1MB -sFILESYSTEM=0 \
  -sEXPORTED_FUNCTIONS="$EXPORTS,_hl2rade_rx_set_bwe,_hl2rade_rx_out_rate" -sEXPORTED_RUNTIME_METHODS=HEAPF32,UTF8ToString

# V2's module: the same functions (hl2rade_rx_v2.c), and its mistune and clock offset.
mkdir -p "$TMP/o2"
objs2="$common $TMP/o/rade_dsp.o $TMP/o/rade_bpf.o"
for f in $RADE_C_V2; do emcc $FLAGS -c "$R/$f" -o "$TMP/o2/$(basename "$f" .c).o"; objs2="$objs2 $TMP/o2/$(basename "$f" .c).o"; done
emcc $FLAGS $OSCE -I"$F2" -c hl2rade_rx_v2.c -o "$TMP/o2/hl2rade_rx_v2.o"
em++ $FLAGS -std=c++17 -fno-exceptions -fno-rtti -I"$F2" -I"$CRATE/c/compat" -c "$F2/rade_text.cpp" -o "$TMP/o2/rade_text.o"
em++ -O3 -msimd128 $objs2 "$TMP/o2/rade_text.o" "$TMP/o2/hl2rade_rx_v2.o" -o "$TMP/rade2.mjs" \
  -sMODULARIZE -sEXPORT_ES6 -sEXPORT_NAME=createRade -sENVIRONMENT=web,worker,node \
  -sALLOW_MEMORY_GROWTH -sSTACK_SIZE=1MB -sFILESYSTEM=0 \
  -sEXPORTED_FUNCTIONS="$EXPORTS,_hl2rade_rx_set_bwe,_hl2rade_rx_out_rate,_hl2rade_rx_mistune,_hl2rade_rx_clock_ppm" \
  -sEXPORTED_RUNTIME_METHODS=HEAPF32,UTF8ToString

cp "$TMP/rade.mjs" "$TMP/rade.wasm" "$TMP/rade2.mjs" "$TMP/rade2.wasm" .
chmod 644 rade.mjs rade.wasm rade2.mjs rade2.wasm
ls -l rade.mjs rade.wasm rade2.mjs rade2.wasm
shasum -a 256 rade.mjs rade.wasm rade2.mjs rade2.wasm

[ "${1:-}" = vectors ] || exit 0

# The test vectors: the pinned library built by its own CMake build (its Opus from the tarball the pin names), and
# reference.cpp linked with it, decoding the transmitter's golden over (server/crates/rade/tests/data/modem.f32).
echo "reference build"
cmake -S "$TMP/rade_c" -B "$TMP/ref" -DCMAKE_BUILD_TYPE=Release -DOPUS_URL="$TMP/opus.tar.gz" \
  -DOPUS_URL_HASH="SHA256=$OPUS_SHA256" >"$TMP/ref.log" 2>&1 || { tail -20 "$TMP/ref.log"; exit 1; }
cmake --build "$TMP/ref" -j 8 --target rade_internal >"$TMP/refb.log" 2>&1 || { tail -40 "$TMP/refb.log"; exit 1; }
LIBS="$(find "$TMP/ref" -name librade_internal.a | head -1) $(find "$TMP/ref" -name libopus.a | head -1)"
c++ -O2 -std=c++17 -w -I"$TMP/rade_c/src" -I"$F" -I"$CRATE/c/compat" reference.cpp "$F/rade_text.cpp" "$F/ldpc_encode.cpp" \
  "$F/ldpc_decode.cpp" $LIBS -lm -o "$TMP/reference"
mkdir -p testdata
"$TMP/reference" "$CRATE/tests/data/modem.f32" testdata
# V2's: the same library, FreeDV's V2 callsign coding, an over it makes itself from the server's golden speech.
c++ -O2 -std=c++17 -w -I"$TMP/rade_c/src" -I"$F2" -I"$CRATE/c/compat" reference_v2.cpp "$F2/rade_text.cpp" $LIBS -lm \
  -o "$TMP/reference_v2"
"$TMP/reference_v2" "$CRATE/tests/data/speech.s16" testdata
ls -l testdata
