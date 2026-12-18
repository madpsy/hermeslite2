#!/usr/bin/env bash
# The vendored RADE transmitter: fetches the pinned sources and rebuilds vendor/ from them, with the encoder's weights
# as a blob and Opus's symbols' renames (c/opus_rename.h). Run again only to move a pin (then run the tests: the
# golden vectors in tests/data/ come from `update.sh vectors`, which also needs cmake to build the pinned library the
# way its own build does).
#
#   vendor/update.sh            the sources, the weights, the renames
#   vendor/update.sh vectors    and the golden test vectors, V1's and V2's (needs cmake and network for the reference
#                               build)
#
# Needs git, curl, a C and a C++ compiler, nm. Nothing here runs when the crate builds: build.rs compiles what's in
# vendor/ and c/.
set -euo pipefail
cd "$(dirname "$0")"
# On 64-bit ARM only: the renames must cover Opus's NEON kernels (built on such CPUs), and the golden vectors are
# compared bit for bit there (tests/golden.rs).
case "$(uname -m)" in arm64|aarch64) ;; *) echo "update.sh: run this on a 64-bit ARM machine (a Mac with Apple silicon, a Pi)" >&2; exit 1 ;; esac
VENDOR="$PWD"
CRATE="$(dirname "$VENDOR")"

# The pins. rade_c: FreeDV's C library of RADE (BSD-2), at the tag FreeDV's own pipeline builds: V1 and V2. Opus: the
# release rade_c builds against, checked as rade_c checks it. freedv-backend: FreeDV's pipeline, for its callsign coding
# (rade_text, BSD-2): V1's (in the end-of-over frame) from its main branch, V2's (streamed in the data bit of every
# frame) from its radev2-dev branch, which FreeDV 3.0 builds with (not released yet: move the pin when it is). The two
# share their function names, and the V2 branch's replaced V1's: both are vendored, V2's renamed (c/text_v2_rename.h).
RADE_C_REPO=https://github.com/freedv/rade_c
RADE_C_TAG=v2.0.0
RADE_C_COMMIT=9d7a950dd6139d3a054a57a98aa19fae52471f6c
OPUS_VERSION=1.6.1
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
FREEDV_REPO=https://github.com/freedv/freedv-backend
FREEDV_COMMIT=31f8227f6c2f34bcd88e850ae29e1f52b4024409
FREEDV_V2_BRANCH=radev2-dev
FREEDV_V2_COMMIT=95af3aa11f12cf84f1c44817588e28ecd783dd12

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

# fetch REPO COMMIT DIR: the commit's tree in DIR
fetch() {
  git init -q "$3"
  git -C "$3" fetch -q --depth 1 "$1" "$2"
  git -C "$3" checkout -q FETCH_HEAD
  [ "$(git -C "$3" rev-parse HEAD)" = "$2" ] || { echo "update.sh: $1 is not at $2" >&2; exit 1; }
}

echo "rade_c $RADE_C_TAG ($RADE_C_COMMIT)"
fetch "$RADE_C_REPO" "$RADE_C_COMMIT" "$TMP/rade_c"
[ "$(git -C "$TMP/rade_c" ls-remote --tags "$RADE_C_REPO" "refs/tags/$RADE_C_TAG" | cut -f1)" = "$RADE_C_COMMIT" ] \
  || { echo "update.sh: tag $RADE_C_TAG isn't $RADE_C_COMMIT" >&2; exit 1; }
echo "opus $OPUS_VERSION"
curl -sSfL -o "$TMP/opus.tar.gz" "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz"
[ "$(sha256 "$TMP/opus.tar.gz")" = "$OPUS_SHA256" ] || { echo "update.sh: opus-$OPUS_VERSION.tar.gz: wrong SHA-256" >&2; exit 1; }
tar -xzf "$TMP/opus.tar.gz" -C "$TMP"
OPUS="$TMP/opus-$OPUS_VERSION"
echo "freedv-backend $FREEDV_COMMIT"
fetch "$FREEDV_REPO" "$FREEDV_COMMIT" "$TMP/freedv"
echo "freedv-backend $FREEDV_V2_BRANCH $FREEDV_V2_COMMIT"
fetch "$FREEDV_REPO" "$FREEDV_V2_COMMIT" "$TMP/freedv_v2"

rm -rf rade_c opus freedv freedv_v2 weights
mkdir -p rade_c/src opus/celt/x86 opus/dnn opus/include freedv/src/pipeline freedv/src/util freedv_v2/src/pipeline \
  freedv_v2/src/util weights

# rade_c: the V1 and V2 transmitters and the speech analysis, as they are.
U="$TMP/rade_c/src"
cp "$TMP/rade_c/LICENSE" rade_c/
for f in rade_speech.c rade_speech.h rade_tx.c rade_tx.h rade_enc.c rade_enc.h rade_enc_data.h rade_ofdm.c rade_ofdm.h \
  rade_dsp.c rade_dsp.h rade_bpf.c rade_bpf.h rade_core.h rade_constants.h rade_api.h \
  rade_tx_v2.c rade_tx_v2.h rade_enc_v2.c rade_enc_v2.h rade_enc_v2_data.h rade_v2_ofdm.c rade_v2_ofdm.h \
  rade_v2_constants.h rade_v2_core.h; do
  cp "$U/$f" rade_c/src/
done
# rade_enc_data.c is 25 MB of generated arrays: here as the blob (below) and its init function, the file with the arrays
# taken out (everything from the first array's guard to the guard of the init function).
{ sed -n '1,/^#ifndef USE_WEIGHTS_FILE/p' "$U/rade_enc_data.c" | sed '$d'
  echo '/* (the arrays are in weights/rade_v1_enc.bin: vendor/update.sh) */'
  echo
  sed -n '/^#ifndef DUMP_BINARY_WEIGHTS/,$p' "$U/rade_enc_data.c"; } > rade_c/src/rade_enc_init.c
grep -q '^int init_radeenc' rade_c/src/rade_enc_init.c || { echo "update.sh: no init_radeenc in rade_enc_data.c" >&2; exit 1; }
# The same for V2's encoder (rade_enc_v2_data.c, 23 MB): its arrays guarded block by block, its init function after.
{ sed -n '1,/^#ifndef USE_WEIGHTS_FILE/p' "$U/rade_enc_v2_data.c" | sed '$d'
  echo '/* (the arrays are in weights/rade_v2_enc.bin: vendor/update.sh) */'
  echo
  sed -n '/^#ifndef DUMP_BINARY_WEIGHTS/,$p' "$U/rade_enc_v2_data.c"; } > rade_c/src/rade_enc_v2_init.c
grep -q '^int init_radeencv2' rade_c/src/rade_enc_v2_init.c || { echo "update.sh: no init_radeencv2 in rade_enc_v2_data.c" >&2; exit 1; }

# Opus: the parts the speech analysis and the encoder's network use, and every header of the directories they're in.
cp "$OPUS/COPYING" opus/
OPUS_C="dnn/lpcnet_enc.c dnn/lpcnet_tables.c dnn/nnet.c dnn/nnet_default.c dnn/freq.c dnn/pitchdnn.c dnn/pitchdnn_data.c
  dnn/fargan.c dnn/fargan_data.c dnn/burg.c dnn/parse_lpcnet_weights.c celt/celt_lpc.c celt/pitch.c celt/kiss_fft.c
  celt/mathops.c celt/entcode.c"
# On 64-bit ARM, Opus's NEON kernels too (build.rs adds them there), as Opus's own build for that CPU has them.
OPUS_C_AARCH64="celt/arm/celt_neon_intr.c celt/arm/pitch_neon_intr.c dnn/arm/nnet_neon.c"
mkdir -p opus/celt/arm opus/dnn/arm
for f in $OPUS_C $OPUS_C_AARCH64; do cp "$OPUS/$f" "opus/$f"; done
cp "$OPUS"/celt/arm/*.h opus/celt/arm/
cp "$OPUS"/dnn/arm/*.h opus/dnn/arm/
cp "$OPUS"/celt/*.h opus/celt/
cp "$OPUS"/celt/x86/*.h opus/celt/x86/
mkdir -p opus/dnn/x86 && cp "$OPUS"/dnn/x86/*.h opus/dnn/x86/
cp "$OPUS"/dnn/*.h opus/dnn/
cp "$OPUS"/include/*.h opus/include/
# rade_c's one change to Opus (its cmake/PatchOpus.cmake): the networks' scratch buffer for convolutions made big enough
# for RADE's layers. Done the same way: the one #define replaced.
[ "$(grep -c '^#define MAX_CONV_INPUTS_ALL ' opus/dnn/nnet.c)" = 1 ] || { echo "update.sh: nnet.c: not one MAX_CONV_INPUTS_ALL" >&2; exit 1; }
sed -i.orig 's|^#define MAX_CONV_INPUTS_ALL .*|/* Raised for RADE V2'"'"'s decoder, whose conv layers need up to 1792 inputs. */\
#define MAX_CONV_INPUTS_ALL 2048|' opus/dnn/nnet.c && rm opus/dnn/nnet.c.orig
grep -A1 'Raised for RADE' "$TMP/rade_c/cmake/PatchOpus.cmake" >/dev/null || { echo "update.sh: rade_c's PatchOpus.cmake changed: check the patch above" >&2; exit 1; }

# freedv-backend: the callsign coding (the LDPC code it uses, its encoder and decoder).
cp "$TMP/freedv/LICENSE" freedv/
for f in rade_text.cpp rade_text.h ldpc_encode.cpp ldpc_encode.h ldpc_decode.cpp ldpc_decode.h HRA_56_56.h; do
  cp "$TMP/freedv/src/pipeline/$f" freedv/src/pipeline/
done
cp "$TMP/freedv/src/util/audio_spin_mutex.h" freedv/src/util/
# The V2 branch's: its callsign coding, the LDPC code as it has it (a BPSK decoder now), its spin mutex.
cp "$TMP/freedv_v2/LICENSE" freedv_v2/
for f in rade_text.cpp rade_text.h ldpc_code.h ldpc_encode.cpp ldpc_encode.h ldpc_decode.cpp ldpc_decode.h HRA_56_56.h; do
  cp "$TMP/freedv_v2/src/pipeline/$f" freedv_v2/src/pipeline/
done
cp "$TMP/freedv_v2/src/util/audio_spin_mutex.h" freedv_v2/src/util/
# rade_text.cpp includes its logger by a relative path: ours is here in its place, logging nothing.
mkdir -p freedv/src/util/logging
cat > freedv/src/util/logging/ulog.h <<'EOF'
/* hl2trx's, not freedv-backend's: rade_text.cpp's logger (it includes it by this path), logging nothing. */
#ifndef HL2RADE_ULOG_H
#define HL2RADE_ULOG_H
#define log_trace(...) ((void)0)
#define log_debug(...) ((void)0)
#define log_info(...) ((void)0)
#define log_warn(...) ((void)0)
#define log_error(...) ((void)0)
#define log_fatal(...) ((void)0)
#endif
EOF
mkdir -p freedv_v2/src/util/logging && cp freedv/src/util/logging/ulog.h freedv_v2/src/util/logging/

# The encoder's weights as Opus's weights blob (what parse_weights() reads): every array of rade_enc_data.c, in order.
cat > "$TMP/dump.c" <<'EOF'
/* Writes a list of weight arrays as Opus's weights blob: Opus's write_weights() (dnn/write_lpcnet_weights.c, BSD). */
#include <stdio.h>
#include <string.h>
#include "nnet.h"
extern const WeightArray ARRAYS[];
int main(int argc, char **argv) {
  FILE *f = fopen(argv[1], "wb");
  unsigned char zeros[WEIGHT_BLOCK_SIZE] = {0};
  if (!f) return 1;
  for (const WeightArray *a = ARRAYS; a->name != NULL; a++) {
    WeightHead h;
    memset(&h, 0, sizeof(h));
    if (strlen(a->name) >= sizeof(h.name) - 1) { fprintf(stderr, "name %s too long\n", a->name); return 1; }
    memcpy(h.head, "DNNw", 4);
    h.version = WEIGHT_BLOB_VERSION;
    h.type = a->type;
    h.size = a->size;
    h.block_size = (h.size + WEIGHT_BLOCK_SIZE - 1) / WEIGHT_BLOCK_SIZE * WEIGHT_BLOCK_SIZE;
    strncpy(h.name, a->name, sizeof(h.name) - 1);
    fwrite(&h, 1, WEIGHT_BLOCK_SIZE, f);
    fwrite(a->data, 1, h.size, f);
    fwrite(zeros, 1, h.block_size - h.size, f);
  }
  return fclose(f) != 0;
}
EOF
INC="-I$CRATE/c -I$VENDOR/rade_c/src -I$VENDOR/opus/dnn -I$VENDOR/opus/celt -I$VENDOR/opus/include"
cc -O1 -w -DHAVE_CONFIG_H -DDUMP_BINARY_WEIGHTS -DARRAYS=radeenc_arrays $INC "$U/rade_enc_data.c" "$TMP/dump.c" -o "$TMP/dump"
"$TMP/dump" weights/rade_v1_enc.bin
echo "weights/rade_v1_enc.bin: $(wc -c < weights/rade_v1_enc.bin) bytes"
cc -O1 -w -DHAVE_CONFIG_H -DDUMP_BINARY_WEIGHTS -DARRAYS=radeencv2_arrays $INC "$U/rade_enc_v2_data.c" "$TMP/dump.c" -o "$TMP/dump2"
"$TMP/dump2" weights/rade_v2_enc.bin
echo "weights/rade_v2_enc.bin: $(wc -c < weights/rade_v2_enc.bin) bytes"

# Opus's symbols renamed (hl2rade_...), so they can't meet the server's own Opus in the link: every global defined by the
# Opus files compiled as build.rs compiles them, and celt_fatal (Opus's, in a file not compiled here: c/hl2rade.c has it).
mkdir -p "$TMP/o"
for f in $OPUS_C $OPUS_C_AARCH64; do
  cc -c -O1 -w -DHAVE_CONFIG_H -I"$CRATE/c" -I"$VENDOR/opus/dnn" -I"$VENDOR/opus/celt" -I"$VENDOR/opus/include" \
    "opus/$f" -o "$TMP/o/$(basename "$f" .c).o"
done
if [ "$(uname)" = Darwin ]; then NM="nm -gU"; STRIP_US='s/^_//'; else NM="nm -g --defined-only"; STRIP_US='s/^//'; fi
{ echo '/* Opus'"'"'s symbols, renamed so they cannot meet the server'"'"'s own Opus in the link. Generated by vendor/update.sh. */'
  echo '#ifndef HL2RADE_OPUS_RENAME_H'
  echo '#define HL2RADE_OPUS_RENAME_H'
  { for o in "$TMP"/o/*.o; do $NM "$o" | awk '$2 ~ /^[TDRSBC]$/ {print $3}' | sed "$STRIP_US"; done; echo celt_fatal; } | sort -u \
    | awk '{printf "#define %s hl2rade_%s\n", $1, $1}'
  echo '#endif'; } > "$CRATE/c/opus_rename.h"
echo "c/opus_rename.h: $(grep -c '^#define .* hl2rade_' "$CRATE/c/opus_rename.h") symbols"

cat > PINS <<EOF
rade_c          $RADE_C_REPO $RADE_C_TAG $RADE_C_COMMIT
opus            https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz sha256 $OPUS_SHA256
freedv-backend  $FREEDV_REPO $FREEDV_COMMIT
freedv-backend  $FREEDV_REPO $FREEDV_V2_BRANCH $FREEDV_V2_COMMIT (V2's callsign coding: freedv_v2/)
EOF

[ "${1:-}" = vectors ] || exit 0

# The golden vectors: the pinned library built by its own CMake build (its Opus from the same tarball), and a
# program linked with it writing what its API makes of a fixed input.
echo "reference build"
# (Multiplies and adds never fused into one rounding, as build.rs builds it: then any compiler's output is the same.)
cmake -S "$TMP/rade_c" -B "$TMP/ref" -DCMAKE_BUILD_TYPE=Release -DOPUS_URL="$TMP/opus.tar.gz" \
  -DOPUS_URL_HASH="SHA256=$OPUS_SHA256" -DCMAKE_C_FLAGS=-ffp-contract=off -DCMAKE_CXX_FLAGS=-ffp-contract=off >"$TMP/ref.log" 2>&1 || { tail -20 "$TMP/ref.log"; exit 1; }
cmake --build "$TMP/ref" -j 8 --target rade_internal >"$TMP/refb.log" 2>&1 || { tail -40 "$TMP/refb.log"; exit 1; }
LIBS="$(find "$TMP/ref" -name librade_internal.a | head -1) $(find "$TMP/ref" -name libopus.a | head -1)"
c++ -O2 -std=c++17 -ffp-contract=off -w -I"$U" -I"$VENDOR/freedv/src/pipeline" -I"$CRATE/c/compat" -I"$VENDOR/freedv/src/util" \
  "$CRATE/tests/reference.cpp" "$VENDOR/freedv/src/pipeline/rade_text.cpp" \
  "$VENDOR/freedv/src/pipeline/ldpc_encode.cpp" "$VENDOR/freedv/src/pipeline/ldpc_decode.cpp" \
  $LIBS -lm -o "$TMP/reference"
mkdir -p "$CRATE/tests/data"
"$TMP/reference" "$CRATE/tests/data"
# V2: the same library, FreeDV's V2 callsign coding (its LDPC code is a header there).
c++ -O2 -std=c++17 -ffp-contract=off -w -I"$U" -I"$VENDOR/freedv_v2/src/pipeline" -I"$CRATE/c/compat" \
  -I"$VENDOR/freedv_v2/src/util" "$CRATE/tests/reference_v2.cpp" "$VENDOR/freedv_v2/src/pipeline/rade_text.cpp" \
  $LIBS -lm -o "$TMP/reference_v2"
"$TMP/reference_v2" "$CRATE/tests/data"
ls -l "$CRATE/tests/data"
