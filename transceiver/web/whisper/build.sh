#!/usr/bin/env bash
# The speech recogniser on several threads: whisper-stt-mt.js and .wasm, beside this script, from the receiver project's recogniser
# and whisper.cpp, each at the commit its one-threaded build has (scripts/fetch-ft.mjs's WHISPER; the receiver project's
# clients/electron/whisper/build.sh), and threads.cpp. They're kept in the repository: a build of the page needs no
# Emscripten. Run again only to change them, then put their SHA-256 sums (printed) in scripts/fetch-ft.mjs, and the
# start of the .wasm's in src/engine/transcribe/wasm.ts (MT_VERSION).
#
#   web/whisper/build.sh            needs git, cmake and Emscripten (made with 7.0.2)
#     RXPROJ_TREE, WHISPER_CPP     checkouts to use, at those commits, rather than fetch them
set -euo pipefail
cd "$(dirname "$0")"
RXPROJ_COMMIT=5c56fbae79f8d1068b6af178a688cbadfc019b24
WHISPER_COMMIT=0c7be696371069e0baa2515ed7aa08d5a5473aa6
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# tree DIR COMMIT URL NAME: the commit's files in $TMP/NAME
tree() {
  local dir="$1"
  if [ -z "$dir" ]; then
    dir="$TMP/$4.git"
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "$3" "$2"
  fi
  mkdir -p "$TMP/$4"
  git -C "$dir" archive "$2" ${5:+"$5"} | tar -x -C "$TMP/$4"
}
tree "${RXPROJ_TREE:-}" "$RXPROJ_COMMIT" https://github.com/madpsy/ka9q_ubersdr rxproj clients/electron/whisper
tree "${WHISPER_CPP:-}" "$WHISPER_COMMIT" https://github.com/ggml-org/whisper.cpp whisper.cpp

emcmake cmake -S . -B "$TMP/out" -DCMAKE_BUILD_TYPE=Release \
  -DRXPROJ="$TMP/rxproj/clients/electron/whisper" -DWHISPER_CPP_DIR="$TMP/whisper.cpp" >"$TMP/log" 2>&1 || { tail -20 "$TMP/log"; exit 1; }
cmake --build "$TMP/out" -j 8 --target whisper-stt-mt >"$TMP/log" 2>&1 || { tail -40 "$TMP/log"; exit 1; }
cp "$TMP/out/whisper-stt-mt.js" "$TMP/out/whisper-stt-mt.wasm" .
chmod 644 whisper-stt-mt.*
shasum -a 256 whisper-stt-mt.js whisper-stt-mt.wasm
