#!/usr/bin/env bash
# The files CHANGES says are copied, against the ones they were copied from: the difference has to be the one CHANGES
# ends with, or this fails. (--write: put it there.)
#
#   web/fst4/check-source.sh TREE [--write]     TREE: a checkout that has the commit CHANGES names
set -euo pipefail
cd "$(dirname "$0")"
MARK='==== the difference (check-source.sh) ===='
commit=$(sed -nE 's/^(.* )?commit ([0-9a-f]{40}):$/\2/p' CHANGES)
[ -n "$commit" ] || { echo "CHANGES names no commit" >&2; exit 1; }
files=$(sed -nE '1,/^Changed in them/s/^  (src\/[^ ]+)$/\1/p' CHANGES)
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
for f in $files; do
  git -C "$1" show "$commit:$f" >"$T/file" # (fails if it isn't there)
  diff -u --label "a/$f" --label "b/$f" "$T/file" "$f" >>"$T/diff" || true
done
if [ "${2:-}" = --write ]; then
  sed "/^$MARK\$/,\$d" CHANGES >"$T/changes"
  { cat "$T/changes"; echo "$MARK"; cat "$T/diff"; } >CHANGES
fi
sed "1,/^$MARK\$/d" CHANGES | diff - "$T/diff" &&
  echo "$(echo "$files" | wc -w | tr -d ' ') files as at $commit but for what CHANGES says"
