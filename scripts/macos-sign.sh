#!/bin/sh
# Signs macOS programs with the Developer ID certificate and has Apple notarise them, so that Gatekeeper lets a
# downloaded copy run.
#
#   scripts/macos-sign.sh PROGRAM...    sign each in place, then submit them all and wait for Apple's verdict
#   scripts/macos-sign.sh --check       only check that this Mac can: the certificate, and Apple's sign-in
#   scripts/macos-sign.sh --verify PROGRAM...   check that each is signed by a Developer ID and notarised (asks Apple)
#
# A bare program has nowhere to staple its ticket: a Mac asks Apple for it, online, the first time the program runs.
# A file named hl2trx gets macos-entitlements.plist (there: why); the others need none.
#
# Needs a "Developer ID Application" certificate in the keychain (or MACOS_SIGN_ID), and for Apple an Apple ID and an
# app-specific password: the files APPLE_ID_FILE (default ~/keys/apple-id) and APPLE_APP_PASSWORD_FILE (default
# ~/keys/app.password). Neither is printed.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "macos-sign: $*" >&2; exit 1; }
tickets=https://api.apple-cloudkit.com/database/1/com.apple.gk.ticket-delivery/production/public/records/lookup

if [ "${1:-}" = --verify ]; then
    shift
    [ $# -gt 0 ] || die "--verify needs a program"
    for f in "$@"; do
        codesign --verify --strict "$f" || die "$f: its signature doesn't verify"
        codesign -dvv "$f" 2>&1 | grep -q '^Authority=Developer ID Application: ' || die "$f: not signed with a Developer ID"
        # Asked of Apple's ticket service, as a user's Mac does, for each architecture. (Not codesign's
        # --check-notarization or spctl: this Mac can go on saying "no" for some minutes after Apple's yes.)
        for a in $(lipo -archs "$f"); do
            h=$(codesign -dvvv --arch "$a" "$f" 2>&1 | sed -n 's/^CDHash=//p')
            [ -n "$h" ] || die "$f ($a): no code hash"
            n=0
            until curl -fsS -m 15 -H 'Content-Type: application/json' -d "{\"records\":[{\"recordName\":\"2/2/$h\"}]}" \
                "$tickets" 2>/dev/null | grep -q '"signedTicket"'; do
                n=$((n + 1))
                [ $n -lt 10 ] || die "$f ($a): Apple has no notarisation ticket for it"
                sleep 6
            done
        done
        echo "macos-sign: $(basename "$f"): signed and notarised" >&2
    done
    exit 0
fi

id=${MACOS_SIGN_ID:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: .*\)"$/\1/p' | head -1)}
[ -n "$id" ] || die "no Developer ID Application certificate in the keychain"
team=$(printf '%s\n' "$id" | sed -n 's/.*(\([A-Z0-9]\{10\}\))$/\1/p')
[ -n "$team" ] || die "no team in the certificate's name: $id"
idf=${APPLE_ID_FILE:-$HOME/keys/apple-id} pwf=${APPLE_APP_PASSWORD_FILE:-$HOME/keys/app.password}
[ -s "$idf" ] && [ -s "$pwf" ] || die "needs the Apple ID in $idf and its app-specific password in $pwf"
notary() { c=$1; shift; xcrun notarytool "$c" "$@" --apple-id "$(tr -d '\r\n' < "$idf")" --team-id "$team" --password "$(tr -d '\r\n' < "$pwf")"; }

if [ "${1:-}" = --check ]; then
    notary history >/dev/null 2>&1 || die "Apple refused the sign-in (the Apple ID, its app-specific password or team $team)"
    echo "macos-sign: ready (team $team)"
    exit 0
fi
[ $# -gt 0 ] || die "usage: scripts/macos-sign.sh PROGRAM... | --check | --verify PROGRAM..."

work=$(mktemp -d "${TMPDIR:-/tmp}/macos-sign.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/programs"
for f in "$@"; do
    [ -f "$f" ] || die "no such file: $f"
    n=$(basename "$f")
    [ ! -e "$work/programs/$n" ] || die "two programs named $n"
    if [ "$n" = hl2trx ]; then set -- --entitlements "$here/macos-entitlements.plist"; else set --; fi
    codesign --force --timestamp --options runtime --identifier "com.hl2trx.$n" "$@" --sign "$id" "$f"
    codesign --verify --strict "$f" || die "$n: its signature doesn't verify"
    cp "$f" "$work/programs/"
done

ditto -c -k "$work/programs" "$work/programs.zip"
echo "macos-sign: signed; waiting for Apple to notarise (usually a few minutes)" >&2
r=$(notary submit "$work/programs.zip" --wait --timeout 30m --output-format json) || true
status=$(printf '%s' "$r" | sed -n 's/.*"status" *: *"\([^"]*\)".*/\1/p')
sub=$(printf '%s' "$r" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')
if [ "$status" != Accepted ]; then
    [ -z "$sub" ] || notary log "$sub" >&2 || true
    die "not notarised: ${status:-no answer from Apple}"
fi
echo "macos-sign: notarised ($sub)" >&2
# (The hardened runtime mustn't have broken it.)
for f in "$work"/programs/*; do
    "$f" --version >/dev/null || die "$(basename "$f"): doesn't run once signed"
done
