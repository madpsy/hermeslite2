#!/usr/bin/env bash
# Builds and publishes a GitHub release of this repository: hl2tool and hl2relay for macOS (universal) and Linux
# (x86_64), the gateware images in firmware/, and SHA256SUMS.
#
#   scripts/release.sh VERSION [--linux-host HOST] [--notes FILE] [--dry-run]
#
# VERSION is like 0.2.0 (or v0.2.0). The script
#   1. checks that the tree is clean, on main and the same as origin/main, and that the tag is new;
#   2. builds from a clean export of HEAD: macOS natively (arm64 + x86_64), Linux in an Ubuntu 20.04 container
#      (glibc 2.31, libstdc++ linked in, so the binaries run on most distributions). The container runs on HOST over
#      SSH when --linux-host is given (any x86_64 machine with Docker), else in the local Docker (emulated on Apple
#      silicon: slower);
#   3. tags HEAD vVERSION, pushes the tag and creates the release "vVERSION" with the assets, marked latest;
#   4. moves the tag "latest" to the same commit and recreates the release "latest" with the same assets, so that
#      https://github.com/OWNER/REPO/releases/download/latest/ASSET always gets the newest.
# The asset names carry no version (the programs print it with --version), so those URLs never change.
#
# --notes FILE: text to put at the top of the release notes (the assets, checksums and the commits since the last
# release follow). --dry-run: build and package only; print what would be published, change nothing.
#
# Needs: git, cmake, a C++17 compiler, gh (logged in), Docker (locally or on HOST), shasum or sha256sum.
#
# Copyright (c) 2026 madpsy. GPL v3 or later.
set -euo pipefail

die() { echo "release: $*" >&2; exit 1; }
say() { echo "release: $*" >&2; }

VERSION= LINUX_HOST= NOTES= DRY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --linux-host) LINUX_HOST=${2:?--linux-host needs a host}; shift 2 ;;
        --notes) NOTES=${2:?--notes needs a file}; shift 2 ;;
        --dry-run) DRY=1; shift ;;
        -h|--help) sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) die "unknown option $1" ;;
        *) [ -z "$VERSION" ] || die "one version only"; VERSION=${1#v}; shift ;;
    esac
done
[ -n "$VERSION" ] || die "usage: scripts/release.sh VERSION [--linux-host HOST] [--notes FILE] [--dry-run]"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || die "version must look like 1.2.3: $VERSION"
TAG=v$VERSION
[ -z "$NOTES" ] || [ -f "$NOTES" ] || die "no such notes file: $NOTES"

cd "$(git rev-parse --show-toplevel)"
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# ---------------------------------------------------------------------------------------------------- checks
command -v gh >/dev/null || die "gh (GitHub CLI) not found"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (gh auth login)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || die "uncommitted changes: commit or stash them first"
[ "$(git branch --show-current)" = main ] || die "not on main"
git fetch -q origin main --tags
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "HEAD is not origin/main: push or pull first"
git rev-parse -q --verify "refs/tags/$TAG" >/dev/null && die "tag $TAG exists already"
git ls-remote --exit-code --tags origin "refs/tags/$TAG" >/dev/null 2>&1 && die "tag $TAG exists on origin already"
ls firmware/*.rbf >/dev/null 2>&1 || die "no gateware images in firmware/"
[ "$(uname -s)" = Darwin ] || die "the macOS binaries are built natively: run this on a Mac"
if [ -z "$LINUX_HOST" ]; then command -v docker >/dev/null || die "no local Docker: give --linux-host HOST"; fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/hl2release.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
OUT=$WORK/assets
mkdir -p "$OUT" "$WORK/src"
git archive HEAD | tar -x -C "$WORK/src"
say "building $TAG from $(git rev-parse --short HEAD) in $WORK"

package() {     # package DIR-WITH-BINARIES PLATFORM
    local d=$WORK/pkg-$2/hermeslite2-$VERSION-$2
    mkdir -p "$d"
    cp "$1/hl2tool" "$1/hl2relay" "$d/"
    cp README.md "$d/README.md"
    cp src/hl2relay/README.md "$d/hl2relay-README.md"
    # (no macOS extended attributes or ._ files: GNU tar warns about them)
    COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -czf "$OUT/hermeslite2-$2.tar.gz" -C "$WORK/pkg-$2" \
        "hermeslite2-$VERSION-$2"
}

# ---------------------------------------------------------------------------------------------------- macOS
say "macOS: universal build"
cmake -S "$WORK/src" -B "$WORK/mac" -DCMAKE_BUILD_TYPE=Release -DHL2_VERSION="$VERSION" \
    -DCMAKE_OSX_ARCHITECTURES="arm64;x86_64" -DCMAKE_OSX_DEPLOYMENT_TARGET=11.0 >/dev/null
cmake --build "$WORK/mac" -j 8 >/dev/null
for p in hl2tool hl2relay; do
    archs=$(lipo -archs "$WORK/mac/$p")
    [[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || die "$p is not universal: $archs"
    [ "$("$WORK/mac/$p" --version)" = "$p $VERSION" ] || die "$p reports the wrong version"
done
package "$WORK/mac" macos-universal

# ---------------------------------------------------------------------------------------------------- Linux
# (the build's log goes to stderr; stdout carries only the tar of the two binaries)
LINUX_BUILD="docker run --rm -i --platform linux/amd64 ubuntu:20.04 sh -c '
set -e
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >&2 && apt-get install -y -qq --no-install-recommends g++ make cmake >&2
mkdir /s && cd /s && tar -xf -
cmake -S . -B b -DCMAKE_BUILD_TYPE=Release -DHL2_VERSION=$VERSION \
  -DCMAKE_EXE_LINKER_FLAGS=\"-static-libstdc++ -static-libgcc\" >&2
cmake --build b -j 8 >&2
b/hl2tool --version >&2 && b/hl2relay --version >&2
tar -cf - -C b hl2tool hl2relay'"
mkdir -p "$WORK/linux"
if [ -n "$LINUX_HOST" ]; then
    say "Linux: building on $LINUX_HOST (Ubuntu 20.04 container)"
    tar -cf - -C "$WORK/src" . | ssh "$LINUX_HOST" "$LINUX_BUILD" 2>"$WORK/linux.log" | tar -xf - -C "$WORK/linux" ||
        { tail -20 "$WORK/linux.log" >&2; die "Linux build failed"; }
else
    say "Linux: building in the local Docker (Ubuntu 20.04 container)"
    tar -cf - -C "$WORK/src" . | sh -c "$LINUX_BUILD" 2>"$WORK/linux.log" | tar -xf - -C "$WORK/linux" ||
        { tail -20 "$WORK/linux.log" >&2; die "Linux build failed"; }
fi
for p in hl2tool hl2relay; do
    [ -x "$WORK/linux/$p" ] || die "Linux build gave no $p"
    grep -q "^$p $VERSION\$" "$WORK/linux.log" || die "Linux $p reports the wrong version"
    file "$WORK/linux/$p" | grep -q "ELF 64-bit.*x86-64" || die "Linux $p is not an x86-64 ELF"
done
package "$WORK/linux" linux-x86_64

# ---------------------------------------------------------------------------------------------------- gateware
cp firmware/*.rbf "$OUT/"
(cd "$OUT" && sha256 * > SHA256SUMS)

# ---------------------------------------------------------------------------------------------------- notes
PREV=$(git tag --list 'v*' --sort=-v:refname | head -1)
{
    if [ -n "$NOTES" ]; then cat "$NOTES"; echo; fi
    echo "## Assets"
    echo
    echo "| File | |"
    echo "|---|---|"
    echo "| \`hermeslite2-macos-universal.tar.gz\` | \`hl2tool\` and \`hl2relay\` for macOS 11+ (Apple silicon and Intel) |"
    echo "| \`hermeslite2-linux-x86_64.tar.gz\` | \`hl2tool\` and \`hl2relay\` for Linux x86_64 (glibc 2.31+) |"
    for f in firmware/*.rbf; do
        b=$(basename "$f")
        case "$b" in
            hl2b5up_ko*) d="the receive-only kiwi-offload gateware (see [gateware/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/gateware/README.md)); flash with \`hl2tool flash $b\`" ;;
            hl2b5up_cicrx*) d="the stock Hermes-Lite 2 74.2 cicrx gateware, to go back to it" ;;
            *) d="gateware image" ;;
        esac
        echo "| \`$b\` | $d |"
    done
    echo "| \`SHA256SUMS\` | checksums of the above |"
    echo
    echo "The same files are always at the release \`latest\`: \`releases/download/latest/<file>\`."
    echo
    echo '```'
    cat "$OUT/SHA256SUMS"
    echo '```'
    echo
    if [ -n "$PREV" ]; then echo "## Changes since $PREV"; else echo "## Changes"; fi
    echo
    git log --no-merges --format='- %s (%h)' ${PREV:+"$PREV"..}HEAD
} > "$WORK/notes.md"

say "assets:"
(cd "$OUT" && ls -l | tail -n +2) >&2
if [ "$DRY" = 1 ]; then
    say "dry run: would tag $TAG and latest at $(git rev-parse --short HEAD) and publish these notes:"
    cat "$WORK/notes.md"
    exit 0
fi

# ---------------------------------------------------------------------------------------------------- publish
git tag -a "$TAG" -m "hermeslite2 $TAG"
git push -q origin "refs/tags/$TAG"
gh release create "$TAG" "$OUT"/* --verify-tag --latest --title "hermeslite2 $TAG" --notes-file "$WORK/notes.md"
say "published $TAG"

# the moving "latest": its old release goes (its files are in their versioned release too), the tag moves
if gh release view latest >/dev/null 2>&1; then gh release delete latest --yes; fi
git tag -f -a latest -m "hermeslite2 latest ($TAG)" >/dev/null
git push -q -f origin refs/tags/latest
{
    echo "The newest release, currently **$TAG**: the same files as [$TAG](../$TAG)."
    echo "This release and its tag move with every new version."
    echo
    cat "$WORK/notes.md"
} > "$WORK/notes-latest.md"
gh release create latest "$OUT"/* --verify-tag --latest=false --title "latest ($TAG)" --notes-file "$WORK/notes-latest.md"
say "published latest -> $TAG"
gh release view "$TAG" --json url -q .url
