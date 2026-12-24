#!/usr/bin/env bash
# Every difference between src/ and the original it was copied from, made again (CHANGES says what each is and why):
#   web/js8/changes.sh TREE [-q]     TREE: a clone of the receiver project; -q: only whether they're the ones CHANGES has
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
TREE="${1:?the receiver project’s folder}"
COMMIT="$(awk '/^commit /{print $2}' "$HERE/CHANGES")"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
mkdir "$T/a" && cp -R "$HERE/src" "$T/b"
for f in "$HERE"/src/*; do git -C "$TREE" show "$COMMIT:src/$(basename "$f")" > "$T/a/$(basename "$f")"; done
# (git's own diff: the same lines on any system)
(cd "$T" && git -c core.abbrev=40 diff --no-index --no-color --no-ext-diff --diff-algorithm=myers a b > diff || true)
[ "${2:-}" = -q ] || cat "$T/diff"
sum="$(openssl dgst -sha256 "$T/diff" | awk '{print $NF}')"
if [ "$sum" = "$(awk '/^diff /{print $2}' "$HERE/CHANGES")" ]; then echo "as CHANGES says" >&2; else
  echo "not the differences CHANGES describes: it is $sum" >&2; exit 1; fi
