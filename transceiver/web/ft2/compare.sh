#!/usr/bin/env bash
# What src/ changes of the program it's from: its sources fetched at the commit pinned here, and the difference from
# src/ shown (but for line ends: some of its files have CR LF). It has to be the one CHANGES ends with, or this fails. (--write: put it there.)
#
#   web/ft2/compare.sh [--write]      needs git; DECODIUM=<a checkout of the commit> saves fetching it
set -euo pipefail
cd "$(dirname "$0")"
URL=https://github.com/iu8lmc/Decodium-4.0-Core-Shannon
COMMIT=dff682c7decb98882f2eac1846067a2c54b3099a # v1.0.1053, 2026-12-23
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
D="${DECODIUM:-}"
if [ -z "$D" ]; then
  D="$T/clone"
  git init -q "$D"
  git -C "$D" fetch -q --depth 1 --filter=blob:none "$URL" "$COMMIT"
  git -C "$D" checkout -q FETCH_HEAD
fi
[ "$(git -C "$D" rev-parse HEAD)" = "$COMMIT" ] || { echo "not the commit src/ is from" >&2; exit 1; }
mkdir "$T/a"
(cd src && find . -type f) | while read -r f; do
  mkdir -p "$T/a/$(dirname "$f")"
  cp "$D/$f" "$T/a/$f"
done
ln -s "$PWD/src" "$T/b"
(cd "$T" && diff -ru --strip-trailing-cr a b/ | sed -E '/^diff /d; s#^\+\+\+ b//#+++ b/#; /^(---|\+\+\+) /s/[[:space:]][0-9]{4}-.*//') >"$T/diff" || true
MARK='==== the difference (compare.sh) ===='
if [ "${1:-}" = --write ]; then
  sed "/^$MARK\$/,\$d" CHANGES >"$T/changes"
  { cat "$T/changes"; echo "$MARK"; cat "$T/diff"; } >CHANGES
fi
sed "1,/^$MARK\$/d" CHANGES | diff - "$T/diff" && echo "src/ is the original but for what CHANGES says ($(find src -type f | wc -l | tr -d ' ') files)"
