#!/usr/bin/env bash
# The copied receiver against the original, on Linux x86-64 (g++, make, curl, node, cargo, Docker): the original as it is
# at the commit CHANGES names, built as its release is; src/ here built the same way; and this folder's WebAssembly,
# whole and with Emscripten's checks of memory, stack and assertions, and natively with GCC's. The same audio through
# each: what they print and, where the maths is the same one, every stage's bits (the original's JS8_TRACE) must be equal.
#
#   web/js8/check.sh TREE          TREE: a clone of the receiver project (its recordings are used where they are)
#     JS8_BUILD                    as for build.sh
#     JS8_CASES='snr normal|talk'  only the cases that match
#     JS8_JOBS=8                   that many at a time
#     JS8_WAVS=FOLDER              also these 12 kHz recordings, each from the start of a minute
# Hours for all of it. A line a case; "DIFF" is a difference, and the last line counts them.
set -euo pipefail
TREE="$(cd "${1:?the receiver project’s folder}" && pwd)"
cd "$(dirname "$0")"
HERE="$PWD"
export JS8_BUILD="${JS8_BUILD:-$HERE/build}"
export JS8_WORDS="${JS8_WORDS:-$HERE/../../server/crates/js8/data/words.txt}"
B="$JS8_BUILD"; K="$B/check"; mkdir -p "$K"/{orig,cli,o,c,s,w,run}
./changes.sh "$TREE" -q
git -C "$TREE" archive "$(awk '/^commit /{print $2}' CHANGES)" src vendor/eigen tests/data/js8 | tar -x -C "$K/orig"
# (its command line by itself: beside its own headers it would be built with them, not with those here)
cp "$K"/orig/src/{js8_oracle.h,js8_oracle.cpp,js8_decode.cpp} "$K/cli/"

# ---- built ----
cp js8.wasm "$K/kept.wasm"
./build.sh >"$K/build.log" 2>&1; JS8_SAFE=1 ./build.sh >>"$K/build.log" 2>&1
# (and with plain FFTs, whose bits are the original's: the last build, for its wisdom to be the one that's used below)
JS8_PLAIN=1 ./build.sh >>"$K/build.log" 2>&1
cmp -s js8.wasm "$K/kept.wasm" && echo "js8.wasm: built again, the same bytes" || echo "js8.wasm: DIFF, built again it isn't the one that was here"
if [ ! -f "$K/fftw/lib/libfftw3f.a" ]; then # (FFTW with its SIMD, as the release has it, and without, as here)
  for v in simd plain; do
    rm -rf "$K/fs" && mkdir "$K/fs" && tar -xzf "$B/fftw-3.3.10.tar.gz" -C "$K/fs" --strip-components 1
    o="--enable-sse2 --enable-avx2"; d="$K/fftw-simd"; [ $v = simd ] || { o=; d="$K/fftw"; }
    (cd "$K/fs" && ./configure -q --prefix="$d" --enable-float $o --disable-fortran --disable-doc CFLAGS="-O3 -march=x86-64 -ffp-contract=off" >/dev/null && make -j8 >/dev/null 2>&1 && make install >/dev/null)
  done
fi
cd "$K"
N="-std=gnu++17 -ffp-contract=off -DSKIMMER_NO_NN -w"; O="-O3 -DNDEBUG -march=x86-64-v3"; P="-O3 -DNDEBUG -march=x86-64 -mtune=generic"
IO="-Iorig/src -Iorig/vendor/eigen -Ifftw/include"; IC="-I$HERE/port -I$HERE/src -Iorig/vendor/eigen -Ifftw/include"
own="js8_bp js8_simd js8_stream js8_text js8_assembler ft8_maths ft8_ldpc"; pids=
g() { g++ $N "$@" & pids="$pids $!"; }
for f in $own js8_jsc_data fft fft_wisdom sysinfo wsprd_osd js8_oracle js8_decode; do g $O $IO -c orig/src/$f.cpp -o o/$f.o; done
g $P $IO -c orig/src/js8_decoder.cpp -o o/js8_decoder.o
g $O $IC -c "$B/words.cpp" -o words.o; g $O -fno-builtin -c "$HERE/port/libm.cpp" -I"$HERE/src" -o libm.o; g $O -c "$HERE/port/twiddle.cpp" -o twiddle.o
g $O -Icli $IO -c "$HERE/check_seq.cpp" -o oseq.o
for v in c s; do
  q="$O"; r="$P"; [ $v = c ] || { q="-O1 -g -march=x86-64-v3 -fsanitize=address,undefined"; r="-O1 -g -fsanitize=address,undefined"; }
  for f in $own; do g $q $IC -c "$HERE/src/$f.cpp" -o $v/$f.o; done
  g $r $IC -c "$HERE/src/js8_decoder.cpp" -o $v/js8_decoder.o
  for f in js8_oracle js8_decode; do g $q $IC -c cli/$f.cpp -o $v/x_$f.o; done
  g $q -Icli $IC -c "$HERE/check_seq.cpp" -o $v/x_seq.o
  g $q $IC -I"$B" -DHL2JS8_WISDOM -c "$HERE/check_rx.cpp" -o $v/y_check.o; g $q $IC -I"$B" -DHL2JS8_WISDOM -c "$HERE/hl2js8_rx.cpp" -o $v/y_glue.o
done
for p in $pids; do wait "$p"; done
# (glibc 2.39's float maths where this system's differs, as the WebAssembly has it: bits can be compared then)
F=fftw/lib/libfftw3f.a; lib="words.o libm.o $F -lpthread"; rest="$(ls o/*.o | grep -v js8_decode.o)"
g++ o/*.o fftw-simd/lib/libfftw3f.a -lpthread -o orig-release
g++ o/*.o libm.o $F -lpthread -o orig-same
g++ $rest oseq.o libm.o $F -lpthread -o orig-seq
for v in c s; do
  san=; [ $v = c ] || san=-fsanitize=address,undefined
  m="$(ls $v/js8_*.o $v/ft8_*.o)"
  g++ $san $m $v/x_js8_oracle.o $v/x_js8_decode.o $lib -o $v-decode; g++ $san $m $v/x_js8_oracle.o $v/x_seq.o $lib -o $v-seq; g++ $san $m $v/y_*.o $lib -o $v-rx
done
echo 'Module.preRun = [() => Object.assign(ENV, process.env)];' > w/pre.js
cat > w/build.sh <<'W'
set -e
F="-std=c++17 -O3 -ffp-contract=off -fwasm-exceptions -DNDEBUG -w -I$HERE/port -I$HERE/src -I$B/eigen -I$B/fftw/include"
cd "$B/check/w"
for f in js8_oracle js8_decode; do em++ $F -c ../cli/$f.cpp -o x_$f.o & done
em++ $F -I../cli -c "$HERE/check_seq.cpp" -o x_seq.o & em++ $F -c "$HERE/check_rx.cpp" -o y_check.o & em++ $F -I"$B" -DHL2JS8_WISDOM -c "$HERE/hl2js8_rx.cpp" -o y_glue.o & wait
m="$(ls $B/o/*.o | grep -v 'js8_decoder_w\|wisdom.o\|hl2js8_rx') $B/fftw/lib/libfftw3f.a"
L="-O3 -fwasm-exceptions -sALLOW_MEMORY_GROWTH -sSTACK_SIZE=4MB -sNODERAWFS -sENVIRONMENT=node -sEXIT_RUNTIME --pre-js pre.js"
# (kept: with the FFTs of the module kept here, a last bit away: only what it decodes is compared)
em++ ${m/$B\/fftw\//$B/fftw-simd/} x_js8_oracle.o x_js8_decode.o $L -o kept-decode.cjs
for v in w safe; do
  s=; [ $v = w ] || s="-sSAFE_HEAP=1 -sSTACK_OVERFLOW_CHECK=2 -sASSERTIONS=2"
  em++ $m x_js8_oracle.o x_js8_decode.o $L $s -o $v-decode.cjs; em++ $m x_js8_oracle.o x_seq.o $L $s -o $v-seq.cjs; em++ $m y_check.o y_glue.o $L $s -o $v-rx.cjs
done
W
export HERE B
if command -v emcc >/dev/null; then bash w/build.sh; else
  docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e EM_CACHE="$B/cache" -e HERE -e B -v "$HERE:$HERE" -v "$B:$B" "${EMSDK_IMAGE:-emscripten/emsdk:6.0.13}" bash "$K/w/build.sh"; fi
(cd "$HERE/../../server" && cargo build -q --release -p js8 --example js8air)
G="${CARGO_TARGET_DIR:-$HERE/../../server/target}/release/examples/js8air"; cp "$G" js8air

# ---- compared ----
: > log
out() { echo "$*" | tee -a log; }
export -f out
same() { cmp -s "$1" "$2" && echo same || echo DIFF; }; export -f same
wavs=orig/tests/data/js8
# 1. the receiver project's recordings and its assembly scenarios, against its own golden outputs
python3 -c "import wave; w = wave.open('silence.wav', 'wb'); w.setparams((1, 2, 12000, 0, 'NONE', None)); w.writeframes(bytes(1800000))"
for p in ./orig-release ./orig-same ./c-decode ./s-decode "node w/w-decode.cjs" "node w/safe-decode.cjs" "node w/kept-decode.cjs"; do
  ok=0; bad=
  t() { local want=$1; shift; if $p "$@" 2>run/err | cmp -s - "$want"; then ok=$((ok + 1)); else bad="$bad ${want##*/}"; fi; }
  for w in $wavs/*.wav; do
    n=${w%.wav}; t "$n.ref.txt" "$w"; t "$n.asm.txt" --assemble "$w"
    # (the sync statistics are FFTW's with SIMD, a last bit away)
    [ "$p" != ./orig-release ] || [ ! -f "$n.sync.ref.txt" ] || t "$n.sync.ref.txt" --sync-stats "$w"
    for a in "$n".*.asm.txt; do c=${a#"$n".}; t "$a" --assemble --mycall "${c%.asm.txt}" "$w"; done
  done
  t $wavs/js8-silence.ref.txt --utc 2026-10-08T12:00:07.300 silence.wav
  for s in $wavs/asm/*.script; do
    n=${s%.script}; t "$n.asm.txt" --script "$s"
    for a in "$n".*.asm.txt; do c=${a#"$n".}; t "$a" --script "$s" --mycall "${c%.asm.txt}"; done
  done
  out "golden outputs, $p: $ok the same${bad:+, DIFF$bad}"
done
# 2. recordings, and the cases js8air makes: every stage's bits
cases() {
  for v in -23 -22 -21 -20 -19 -18 -17 -16; do echo "snr normal $v 40"; echo "snr slow $((v - 3)) 30"; echo "snr fast $((v + 2)) 45"; echo "snr turbo $((v + 5)) 60"; done
  for v in -20 -19 -18; do echo "fsk normal $v 40"; done
  for s in normal fast turbo slow; do
    echo "snr $s 0 8"; echo "snr $s 20 8"
    for v in -40 -30 -20 -15 -10 0 10 15 20 30 40; do echo "clock $s $v 6"; done
    for v in 20 60 100 150 200 2700 2900 3000 3200 4900; do echo "edge $s $v 12"; done
    for v in 1 2 4 8; do echo "drift $s $v 12"; done
    for v in 1 5 10; do echo "fade $s $v 20"; done
    for v in 0 3 6 12; do echo "pair $s $v 15"; done
    for v in 10 25 50; do echo "near $s $v 15"; done
    for v in 10 20; do echo "clip $s $v 8"; done
    for v in 100 500; do echo "dc $s $v 10"; done
    for v in 30 100 400; do echo "loud $s $v 15"; done
  done
  for v in 6 15 30; do echo "crowd all $v 10"; done
  echo "talk all 8 60"; echo "talk all 20 40"
  for i in 1 2 3 4 5 6; do echo "noise all $i 120"; done
}
one() {
  n=run/$1_$2_$3; u="--utc 2026-10-08T00:00:00"; o=
  if [ "$1" = wav ]; then cp "$2" $n.wav; u="$u --pad 20"; else
    ./js8air "$1" "$2" "$3" "$4" $(($(echo "$1$2$3" | cksum | cut -d' ' -f1) % 1000000 + 7)) $n; fi
  ./orig-release $u $n.wav > $n.release 2>/dev/null
  r() { t=$1; shift; JS8_TRACE=$n.$t.t "$@" $u $n.wav > $n.$t.o 2>$n.$t.e; }
  r orig ./orig-same; r copy ./c-decode; r wasm node w/w-decode.cjs; r safe node w/safe-decode.cjs; r kept node w/kept-decode.cjs; UBSAN_OPTIONS=halt_on_error=1 r checked ./s-decode
  for t in copy wasm safe checked; do o="$o, $t $(same $n.orig.o $n.$t.o) $(same $n.orig.t $n.$t.t)"; done
  # (a last bit away in its spectra: a decode's quality can be a sixtieth more or less, as the release's own can, and one
  # at the very edge read a run sooner or later; the frames it accepts are the same)
  for t in orig kept; do grep ACCEPT $n.$t.o | grep -o 'data="[^"]*"' | sort > $n.$t.q || true; done
  o="$o, kept $(same $n.orig.q $n.kept.q)"
  s=; [ "$1" = wav ] || s=": $(./js8air score $n.txt $n.release $n.wasm.o)"
  out "$1 $2 $3 ($(wc -l < $n.orig.t) stages)$o$s"
  rm -f $n.*
}
export -f one
only() { grep -E "^(${JS8_CASES:-.*})" || true; }
{ [ -z "${JS8_WAVS:-}" ] || for w in "$JS8_WAVS"/*.wav; do echo "wav $w $(basename "$w" .wav) 0"; done; cases; } | only | xargs -P "${JS8_JOBS:-8}" -L1 bash -c 'one "$@"' _
# 3. Ultra by itself, which the original's schedule hasn't
for c in "snr -13 60" "snr -12 60" "snr -11 60" "clock 10 15" "edge 150 15" "drift 8 15" "fade 8 30" "pair 6 30" "loud 400 30" "crowd 8 15" "noise 1 300"; do echo "ultra $c"; done | only | while read -r _ k v m; do
  ./js8air "$k" ultra "$v" "$m" 5 run/u; o=
  ./orig-seq 16 run/u.wav > run/u.orig; ./c-seq 16 run/u.wav > run/u.c; node w/w-seq.cjs 16 run/u.wav > run/u.w; node w/safe-seq.cjs 16 run/u.wav > run/u.safe 2>run/err; ./s-seq 16 run/u.wav > run/u.s 2>run/u.e
  for t in c w safe s; do o="$o, $t $(same run/u.orig run/u.$t)"; done
  out "ultra $k $v, $(grep -c '^D ' run/u.orig) decodes$o"
done
# 4. one decoder over everything, and a new one for each period
if [ -n "$(echo used | only)" ]; then
  L=; for c in "talk all 12 3" "crowd all 15 2" "snr slow -21 4" "loud fast 100 6" "clip turbo 20 10" "noise all 9 2" "snr normal -18 8"; do
    set -- $c; ./js8air "$1" "$2" "$3" "$4" 78 "run/used_$1_$2"; L="$L run/used_$1_$2.wav"; done
  ./orig-seq 31 $L > run/u1; node w/w-seq.cjs 31 $L > run/u2; ./c-seq 31 --fresh $L > run/u3
  out "one decoder for all, $(grep -c '^D ' run/u1) decodes: WebAssembly $(same run/u1 run/u2), a new one each period $(same run/u1 run/u3)"
  # 5. as the page drives it, for 40 minutes: audio lost, the clock stepped, retuned, other speeds, a new call, opened again
  ./js8air talk all 10 40 77 run/long
  printf '%s\n' "100 lose 3" "200.5 lose 0.3" "260 clock 40" "300 clock -45" "333 clock 700" "400 clock -900" "450 lose 25" "520 clock 30000" "600 clock -30000" \
    "640 dial 14078000" "700 listen 31" "800 listen 1" "860 listen 15" "900 station W9XYZ EN61 @SOTA @JS8" "950 fresh" "1000 dial 7078000" > run/script
  : > run/plain
  for s in plain script; do
    ./c-rx run/long.wav run/$s > run/r1; node w/w-rx.cjs run/long.wav run/$s > run/r2; node w/safe-rx.cjs run/long.wav run/$s > run/r3 2>run/err; ./s-rx run/long.wav run/$s > run/r4 2>run/err
    out "40 minutes ($s), $(wc -l < run/r1) lines: WebAssembly $(same run/r1 run/r2), with checks $(same run/r1 run/r3), GCC's checks $(same run/r1 run/r4)"
  done
fi
# 6. the page's test: its golden output, as the original gives it now (with the plain FFTW: SIMD's last bits move a
# frame's quality by a sixtieth here and there)
O="--utc 2026-10-08T00:00:00 --nfb 3200 --no-startup-hold"; node "$HERE/testdata/band.mjs" band.wav
{ ./orig-same $O band.wav | grep -P "^EV\tDecoded.*ACCEPT"; ./orig-same $O --assemble --mycall K1ABC band.wav | grep -P "^DIRECTED\t"; } | node "$HERE/testdata/golden.mjs" > golden.txt
out "testdata/golden.txt: $(same golden.txt "$HERE/testdata/golden.txt")"
bad=$(grep -c DIFF log || true)
echo "$(wc -l < log) lines, $bad with a difference (all in $K/log)"
[ "$bad" = 0 ]
