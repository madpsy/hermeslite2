#!/usr/bin/env bash
# The files CHANGES says are copied, against the ones they were copied from.
#
#   web/fst4/check-source.sh TREE     a checkout that has the commit CHANGES names
set -euo pipefail
cd "$(dirname "$0")"
commit=$(sed -nE 's/^(.* )?commit ([0-9a-f]{40}):$/\2/p' CHANGES)
[ -n "$commit" ] || { echo "CHANGES names no commit" >&2; exit 1; }
files=$(sed -nE '1,/^Changed in them/s/^  (src\/[^ ]+)$/\1/p' CHANGES)
for f in $files; do
  git -C "$1" show "$commit:$f" | diff -u --label "$commit:$f" --label "$f" - "$f"
done
echo "$(echo "$files" | wc -w | tr -d ' ') files as at $commit"
