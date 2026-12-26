#!/usr/bin/env bash
# Builds and publishes a GitHub release of this repository: hl2tool and hl2relay for macOS (universal) and Linux
# (x86_64 and arm64), hl2tool on its own for Windows (hl2tool.exe), macOS (hl2tool_macos) and Linux (hl2tool_amd64,
# hl2tool_arm64: what UberSDR's installer fetches),
# the transceiver (hl2trx, its web client inside) for macOS, Linux x86_64 and arm64 and Windows x86_64, as archives and
# as installers (hl2trx server: a disk image for macOS, a setup program for Windows, .deb for Linux), its desktop
# app (hl2trx client: disk images for macOS, an installer for Windows, .deb and AppImage for Linux), the packet TNC
# without a browser (hl2trx-packet: archives for macOS, Linux x86_64 and arm64 and Windows x86_64), the gateware
# images in firmware/, and SHA256SUMS.
#
#   scripts/release.sh VERSION [--linux-host HOST] [--notes FILE] [--dry-run]
#
# VERSION is like 0.2.0 (or v0.2.0). The script
#   1. checks that the tree is clean, on main and the same as origin/main, and that the tag is new;
#   2. builds from a clean export of HEAD: macOS natively (arm64 + x86_64), Linux x86_64 and arm64 in Ubuntu 20.04
#      containers (glibc 2.31, libstdc++ linked in, so the binaries run on most distributions). The containers run on
#      HOST over SSH when --linux-host is given (any machine with Docker that can run both architectures, natively or
#      with QEMU), else in the local Docker (emulated where the architecture differs: slower); hl2tool for Windows with
#      scripts/build-windows.sh, there too; the transceiver with
#      transceiver/package/package.sh: macOS here, Linux and Windows in Docker on HOST (an x86_64 Linux machine). The
#      macOS programs are signed with the Developer ID and notarised by Apple (scripts/macos-sign.sh), always: without
#      that macOS won't run a downloaded copy, so a release that can't be notarised isn't made;
#      the desktop app with transceiver/desktop/package.sh, likewise: macOS here (the app, and the disk image it's
#      in, signed, notarised and checked), Linux and Windows in Docker on HOST. It has its own version, in
#      transceiver/desktop/package.json, which must be raised when that folder has changed since the last release; when
#      it hasn't, the last release's files are published again;
#      hl2trx-packet with packet-client/package.sh, likewise, with the release's version;
#   3. tags HEAD vVERSION, pushes the tag and creates the release "vVERSION" with the assets, marked latest (the
#      assets are gathered on HOST and uploaded from there: what HOST built never comes back, and only what this
#      Mac built goes there, once);
#   4. moves the tag "latest" to the same commit and recreates the release "latest" with the same assets, so that
#      https://github.com/OWNER/REPO/releases/download/latest/ASSET always gets the newest.
# The asset names carry no version (the programs print it with --version), so those URLs never change.
#
# --notes FILE: text to put at the top of the release notes (the assets, checksums and the commits since the last
# release follow). --dry-run: build and package only; print what would be published, change nothing.
#
# Needs: git, cmake, a C++17 compiler, a Developer ID certificate and an Apple sign-in (scripts/macos-sign.sh), gh
# (logged in, here and on HOST), Docker (locally or on HOST), shasum or sha256sum; for the transceiver Rust (with the
# aarch64-apple-darwin, x86_64-apple-darwin and wasm32-unknown-unknown targets), Node 20+, zip, and --linux-host. The
# transceiver's version (transceiver/server/Cargo.toml) must be VERSION.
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
        -h|--help) sed -n '2,28p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) die "unknown option $1" ;;
        *) [ -z "$VERSION" ] || die "one version only"; VERSION=${1#v}; shift ;;
    esac
done
[ -n "$VERSION" ] || die "usage: scripts/release.sh VERSION [--linux-host HOST] [--notes FILE] [--dry-run]"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || die "version must look like 1.2.3: $VERSION"
TAG=v$VERSION
[ -z "$NOTES" ] || [ -f "$NOTES" ] || die "no such notes file: $NOTES"

cd "$(git rev-parse --show-toplevel)"
# (rustup's cargo, when the shell that runs this hasn't it in its PATH)
if ! command -v cargo >/dev/null && [ -x "$HOME/.cargo/bin/cargo" ]; then PATH=$HOME/.cargo/bin:$PATH; export PATH; fi
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# ---------------------------------------------------------------------------------------------------- checks
command -v gh >/dev/null || die "gh (GitHub CLI) not found"
gh auth status >/dev/null 2>&1 || die "gh is not logged in (gh auth login)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || die "uncommitted changes: commit or stash them first"
[ "$(git branch --show-current)" = main ] || die "not on main"
# ("latest" moves with every release, and git won't move a tag it has: forced, that one only)
git fetch -q origin '+refs/tags/latest:refs/tags/latest' 2>/dev/null || true
git fetch -q origin main --tags || die "couldn't fetch origin's main and tags (git fetch origin main --tags says why)"
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "HEAD is not origin/main: push or pull first"
git rev-parse -q --verify "refs/tags/$TAG" >/dev/null && die "tag $TAG exists already"
git ls-remote --exit-code --tags origin "refs/tags/$TAG" >/dev/null 2>&1 && die "tag $TAG exists on origin already"
ls firmware/*.rbf >/dev/null 2>&1 || die "no gateware images in firmware/"
# firmware/gateware.json: each image it lists must be the file it names (SHA-256), the transmit image's version must be
# the one its source reports, and a changed image must have a new version (hosts tell them apart by that alone)
command -v python3 >/dev/null || die "python3 not found (the gateware manifest's checks)"
PREV_TAG=$(git tag --list 'v*' --sort=-v:refname | head -1)
TX_MINOR=$(sed -n "s/^localparam *VERSION_MINOR = 8'd\([0-9]*\).*/\1/p" gateware/tx/rtl/hermeslite_core.v)
python3 - "$PREV_TAG" "74.$TX_MINOR" <<'PY' || die "firmware/gateware.json: see above"
import hashlib, json, subprocess, sys
prev, tx_version = sys.argv[1], sys.argv[2]
try:
    m = json.load(open('firmware/gateware.json'))
except Exception as e:
    sys.exit(f'release: firmware/gateware.json: {e}')
def old(path, tag):
    try:
        return subprocess.run(['git', 'show', f'{tag}:{path}'], check=True, capture_output=True).stdout
    except Exception:
        return None
prev_m = json.loads(old('firmware/gateware.json', prev) or b'{}') if prev else {}
prev_v = {e['name']: e.get('version') for e in prev_m.get('images', [])}
bad = []
for e in m.get('images', []):
    name, ver = e.get('name', ''), e.get('version', '')
    try:
        data = open(f'firmware/{name}', 'rb').read()
    except OSError:
        bad.append(f'{name}: listed, but not in firmware/'); continue
    if hashlib.sha256(data).hexdigest() != e.get('sha256'):
        bad.append(f'{name}: its sha256 there is not the file\'s')
    if name == 'hl2b5up_kotx.rbf' and ver != tx_version:
        bad.append(f'{name}: version {ver} there, but gateware/tx/rtl/hermeslite_core.v says {tx_version}')
    before = old(f'firmware/{name}', prev) if prev else None
    if before is not None and before != data and prev_v.get(name, '74.201') == ver:
        bad.append(f'{name}: changed since {prev}, but its version is still {ver}: raise it (and rebuild)')
if not any(e.get('name') == 'hl2b5up_kotx.rbf' for e in m.get('images', [])):
    bad.append('hl2b5up_kotx.rbf is not listed')
for b in bad:
    print(f'release: firmware/gateware.json: {b}', file=sys.stderr)
sys.exit(1 if bad else 0)
PY
[ "$(uname -s)" = Darwin ] || die "the macOS binaries are built natively: run this on a Mac"
scripts/macos-sign.sh --check >&2 || die "the macOS programs couldn't be signed and notarised (above)"
if [ -z "$LINUX_HOST" ]; then command -v docker >/dev/null || die "no local Docker: give --linux-host HOST"; fi
[ -n "$LINUX_HOST" ] || die "the transceiver's Linux and Windows builds need an x86_64 Linux host: give --linux-host HOST"
# HOST publishes: its Docker and its gh login are checked now, not once everything is built and the tag pushed
REPO=$(gh repo view --json nameWithOwner -q .nameWithOwner)
ssh -o ConnectTimeout=15 "$LINUX_HOST" "docker info >/dev/null 2>&1" || die "no SSH to $LINUX_HOST, or no Docker there"
[ "$(ssh "$LINUX_HOST" "gh api repos/$REPO -q .permissions.push" 2>/dev/null)" = true ] ||
    die "gh on $LINUX_HOST can't publish to $REPO (there: gh auth login -h github.com)"
for c in cargo npm zip; do command -v $c >/dev/null || die "$c not found (the transceiver's build)"; done
TRX_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' transceiver/server/Cargo.toml | head -1)
[ "$TRX_VERSION" = "$VERSION" ] || die "the transceiver is $TRX_VERSION (transceiver/server/Cargo.toml): make it $VERSION"
# (hl2trx-packet builds with the transceiver's crates: its Cargo.lock has their version)
(cd packet-client && cargo metadata --locked --format-version 1 >/dev/null 2>&1) ||
    die "packet-client/Cargo.lock isn't up to date: run cargo check in packet-client/, and commit it"

# The desktop app has a version of its own, raised only when it changes: people who have it are told of a newer one. One
# that hasn't changed since the last release is published again, the same files.
client_version() { sed -n 's/^  "version": "\(.*\)".*/\1/p' | head -1; }
CLIENT_VERSION=$(client_version < transceiver/desktop/package.json)
CLIENT_PREV=$([ -z "$PREV_TAG" ] || git show "$PREV_TAG:transceiver/desktop/package.json" 2>/dev/null | client_version || true)
[[ "$CLIENT_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "transceiver/desktop/package.json: no version"
[ "$(client_version < transceiver/desktop/package-lock.json)" = "$CLIENT_VERSION" ] || die "transceiver/desktop: package.json and package-lock.json have different versions"
CLIENT_CHANGED=1
if [ -n "$CLIENT_PREV" ] && git diff --quiet "$PREV_TAG" HEAD -- transceiver/desktop; then CLIENT_CHANGED=0; fi
[ $CLIENT_CHANGED = 0 ] || [ "$CLIENT_VERSION" != "$CLIENT_PREV" ] ||
    die "transceiver/desktop changed since $PREV_TAG, but its version is still $CLIENT_VERSION: raise it in package.json and package-lock.json"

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
say "macOS: signing and notarising hl2tool and hl2relay"
scripts/macos-sign.sh "$WORK/mac/hl2tool" "$WORK/mac/hl2relay" >&2 || die "hl2tool and hl2relay couldn't be notarised"
package "$WORK/mac" macos-universal
cp "$WORK/mac/hl2tool" "$OUT/hl2tool_macos"     # (on its own: the signed one)

# ---------------------------------------------------------------------------------------------------- Linux
# (the build's log goes to stderr; stdout carries only the tar of the two binaries)
linux_build() {     # linux_build DOCKER-PLATFORM PACKAGE-SUFFIX FILE-PATTERN
    local platform=$1 suffix=$2 pattern=$3 dir=$WORK/linux-$2 log=$WORK/linux-$2.log
    local build="docker run --rm -i --platform $platform ubuntu:20.04 sh -c '
set -e
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq >&2 && apt-get install -y -qq --no-install-recommends g++ make cmake >&2
mkdir /s && cd /s && tar -xf -
cmake -S . -B b -DCMAKE_BUILD_TYPE=Release -DHL2_VERSION=$VERSION \
  -DCMAKE_EXE_LINKER_FLAGS=\"-static-libstdc++ -static-libgcc\" >&2
cmake --build b -j 8 >&2
b/hl2tool --version >&2 && b/hl2relay --version >&2
tar -cf - -C b hl2tool hl2relay'"
    mkdir -p "$dir"
    if [ -n "$LINUX_HOST" ]; then
        say "Linux $suffix: building on $LINUX_HOST (Ubuntu 20.04 container, $platform)"
        tar -cf - -C "$WORK/src" . | ssh "$LINUX_HOST" "$build" 2>"$log" | tar -xf - -C "$dir" ||
            { tail -20 "$log" >&2; die "Linux $suffix build failed"; }
    else
        say "Linux $suffix: building in the local Docker (Ubuntu 20.04 container, $platform)"
        tar -cf - -C "$WORK/src" . | sh -c "$build" 2>"$log" | tar -xf - -C "$dir" ||
            { tail -20 "$log" >&2; die "Linux $suffix build failed"; }
    fi
    for p in hl2tool hl2relay; do
        [ -x "$dir/$p" ] || die "Linux $suffix build gave no $p"
        grep -q "^$p $VERSION\$" "$log" || die "Linux $suffix $p reports the wrong version"
        file "$dir/$p" | grep -q "ELF 64-bit.*$pattern" || die "Linux $suffix $p is not a $pattern ELF"
    done
    package "$dir" "linux-$suffix"
}
linux_build linux/amd64 x86_64 x86-64
linux_build linux/arm64 arm64 aarch64
# hl2tool on its own, named as UberSDR's installer fetches it (releases/download/latest/hl2tool_<arch>)
cp "$WORK/linux-x86_64/hl2tool" "$OUT/hl2tool_amd64"
cp "$WORK/linux-arm64/hl2tool" "$OUT/hl2tool_arm64"

# ---------------------------------------------------------------------------------------------------- Windows
say "Windows: hl2tool${LINUX_HOST:+ on $LINUX_HOST}"
"$WORK/src/scripts/build-windows.sh" ${LINUX_HOST:+--host "$LINUX_HOST"} --version "$VERSION" -o "$OUT/hl2tool.exe" ||
    die "hl2tool for Windows couldn't be built"

# ---------------------------------------------------------------------------------------------------- transceiver
# (package.sh builds the web client, then the server with the client inside it; archives in its package/out)
say "transceiver: macOS here, Linux and Windows on $LINUX_HOST"
(cd "$WORK/src/transceiver" && BUILD_HOST=$LINUX_HOST PACKAGE_KEEP_REMOTE=1 PACKAGE_MACOS_SIGN=1 sh package/package.sh macos linux windows) >&2 ||
    die "the transceiver's build failed"
TRX=$WORK/src/transceiver/package/out
archs=$(lipo -archs "$TRX/hl2trx-$VERSION-macos-universal/hl2trx")
[[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || die "hl2trx is not universal: $archs"
[ "$("$TRX/hl2trx-$VERSION-macos-universal/hl2trx" --version)" = "hl2trx $VERSION" ] || die "hl2trx reports the wrong version"
# (the others stay on HOST: checked there, and gathered with the rest in RA, where they're published from)
RT=hl2trx-build/package/out/hl2trx-$VERSION
RA=hl2release-$TAG
remote() { ssh "$LINUX_HOST" "$@"; }
remote "file $RT-linux-x86_64/hl2trx" | grep -q "ELF 64-bit.*x86-64" || die "hl2trx for Linux x86_64 is not one"
remote "file $RT-linux-arm64/hl2trx" | grep -q "ELF 64-bit.*aarch64" || die "hl2trx for Linux arm64 is not one"
remote "file $RT-windows-x86_64/hl2trx.exe" | grep -q "PE32+ executable.*x86-64" ||
    die "hl2trx.exe is not a Windows x86_64 executable"
RS=hl2trx-build/package/out/hl2trx-server-$VERSION
remote "file $RS-windows-x86_64.exe" | grep -q "PE32 executable.*Nullsoft" || die "the Windows setup program is not one"
for a in x86_64:amd64 arm64:arm64; do
    [ "$(remote "dpkg-deb -f $RS-linux-${a%:*}.deb Version Architecture" | tr '\n' ' ')" = "Version: $VERSION Architecture: ${a#*:} " ] ||
        die "the .deb for ${a%:*} is not one of $VERSION"
done
# (no version in the asset names, as the others)
remote "rm -rf $RA && mkdir $RA && cp $RS-linux-x86_64.deb $RA/hl2trx-server-linux-x86_64.deb &&
    cp $RS-linux-arm64.deb $RA/hl2trx-server-linux-arm64.deb && cp $RS-windows-x86_64.exe $RA/hl2trx-server-windows-x86_64.exe && cp $RT-linux-x86_64.tar.gz $RA/hl2trx-linux-x86_64.tar.gz &&
    cp $RT-linux-arm64.tar.gz $RA/hl2trx-linux-arm64.tar.gz && cp $RT-windows-x86_64.zip $RA/hl2trx-windows-x86_64.zip" ||
    die "couldn't gather the assets on $LINUX_HOST"
cp "$TRX/hl2trx-$VERSION-macos-universal.zip" "$OUT/hl2trx-macos-universal.zip"
cp "$TRX/hl2trx-server-$VERSION-macos-universal.dmg" "$OUT/hl2trx-server-macos-universal.dmg"
scripts/macos-sign.sh --verify-image "$OUT/hl2trx-server-macos-universal.dmg" >&2 || die "the server's disk image isn't notarised"
if [ $CLIENT_CHANGED = 1 ]; then
    say "desktop app $CLIENT_VERSION: macOS here, Linux and Windows on $LINUX_HOST"
    CLIENT=$WORK/src/transceiver/desktop
    BUILD_HOST=$LINUX_HOST KEEP_REMOTE=1 "$CLIENT/package.sh" linux windows > "$WORK/client-linux.log" 2>&1 & client_job=$!
    "$CLIENT/package.sh" macos > "$WORK/client-macos.log" 2>&1 || { tail -30 "$WORK/client-macos.log" >&2; die "the desktop app for macOS couldn't be built"; }
    wait $client_job || { tail -30 "$WORK/client-linux.log" >&2; die "the desktop app for Linux and Windows couldn't be built"; }
    cp "$CLIENT"/dist/out/hl2trx-client-macos-arm64.dmg "$OUT/"
    "$CLIENT/package.sh" --verify "$OUT"/hl2trx-client-macos-*.dmg >&2 || die "a macOS disk image to be published isn't notarised"
    printf '{"version": "%s"}\n' "$CLIENT_VERSION" > "$OUT/desktop.json"
    remote "cp hl2trx-client-build/dist/out/hl2trx-client-linux-{x86_64,arm64}.{AppImage,deb} \
        hl2trx-client-build/dist/out/hl2trx-client-windows-x86_64.exe $RA/ && rm -rf hl2trx-client-build" ||
        die "couldn't gather the desktop app on $LINUX_HOST"
else
    say "desktop app $CLIENT_VERSION: unchanged since $PREV_TAG, whose files are used again"
    remote "rm -rf $RA.client && mkdir $RA.client && cd $RA.client &&
        gh release download $PREV_TAG --repo $REPO -p 'hl2trx-client-*' -p desktop.json -p SHA256SUMS &&
        grep -E ' (hl2trx-client-.*|desktop\.json)\$' SHA256SUMS > sums && [ \$(wc -l < sums) = 7 ] && sha256sum -c --quiet sums &&
        rm sums SHA256SUMS && mv * ../$RA/ && cd .. && rmdir $RA.client" ||
        die "couldn't get the desktop app of $PREV_TAG on $LINUX_HOST"
fi
say "hl2trx-packet: macOS here, Linux and Windows on $LINUX_HOST"
PKT=$WORK/src/packet-client
BUILD_HOST=$LINUX_HOST PACKAGE_KEEP_REMOTE=1 "$PKT/package.sh" --version "$VERSION" linux windows > "$WORK/packet-linux.log" 2>&1 & packet_job=$!
PACKAGE_MACOS_SIGN=1 "$PKT/package.sh" --version "$VERSION" macos > "$WORK/packet-macos.log" 2>&1 ||
    { tail -30 "$WORK/packet-macos.log" >&2; die "hl2trx-packet for macOS couldn't be built"; }
wait $packet_job || { tail -30 "$WORK/packet-linux.log" >&2; die "hl2trx-packet for Linux and Windows couldn't be built"; }
archs=$(lipo -archs "$PKT/dist/hl2trx-packet-macos-universal/hl2trx-packet")
[[ "$archs" == *arm64* && "$archs" == *x86_64* ]] || die "hl2trx-packet is not universal: $archs"
cp "$PKT/dist/hl2trx-packet-macos-universal.zip" "$OUT/"
remote "cd hl2trx-packet-build/packet-client/dist && cp hl2trx-packet-linux-{x86_64,arm64}.tar.gz hl2trx-packet-windows-x86_64.zip ~/$RA/ &&
    cd && rm -rf hl2trx-packet-build/packet-client/dist" || die "couldn't gather hl2trx-packet on $LINUX_HOST"
# What will be published, unpacked as a user would: signed, and notarised as Apple says
mkdir -p "$WORK/check"
unzip -q "$OUT/hl2trx-macos-universal.zip" -d "$WORK/check" && unzip -q "$OUT/hl2trx-packet-macos-universal.zip" -d "$WORK/check" && tar -xzf "$OUT/hermeslite2-macos-universal.tar.gz" -C "$WORK/check" ||
    die "a macOS archive doesn't unpack"
scripts/macos-sign.sh --verify "$WORK/check/hl2trx-$VERSION-macos-universal/hl2trx" \
    "$WORK/check/hermeslite2-$VERSION-macos-universal/hl2tool" "$WORK/check/hermeslite2-$VERSION-macos-universal/hl2relay" \
    "$WORK/check/hl2trx-packet-macos-universal/hl2trx-packet" "$OUT/hl2tool_macos" >&2 || die "a macOS program to be published isn't notarised"

# ---------------------------------------------------------------------------------------------------- gateware
cp firmware/*.rbf firmware/gateware.json "$OUT/"
say "sending this Mac's assets to $LINUX_HOST"
rsync -a "$OUT/" "$LINUX_HOST:$RA/" || die "couldn't send the assets to $LINUX_HOST"
remote "cd $RA && rm -f SHA256SUMS && sha256sum * > SHA256SUMS && cat SHA256SUMS" > "$OUT/SHA256SUMS" ||
    die "couldn't sum the assets on $LINUX_HOST"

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
    echo "| \`hermeslite2-linux-arm64.tar.gz\` | \`hl2tool\` and \`hl2relay\` for Linux arm64, e.g. a Raspberry Pi or RK3588 (glibc 2.31+) |"
    echo "| \`hl2tool.exe\` | \`hl2tool\` alone for Windows x86_64 (10 or later) |"
    echo "| \`hl2tool_macos\` | \`hl2tool\` alone for macOS 11+ (Apple silicon and Intel) |"
    echo "| \`hl2tool_amd64\`, \`hl2tool_arm64\` | \`hl2tool\` alone for Linux x86_64 and arm64 (UberSDR's installer puts it in ~/ubersdr) |"
    echo "| \`hl2trx-server-macos-universal.dmg\` | the transceiver, \`hl2trx\` (server and web client in one), as an app in the menu bar, for macOS 11+ (Apple silicon and Intel); see [transceiver/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/transceiver/README.md) |"
    echo "| \`hl2trx-server-windows-x86_64.exe\` | the transceiver's installer for Windows x86_64 (10 or later): an icon by the clock |"
    echo "| \`hl2trx-server-linux-x86_64.deb\`, \`hl2trx-server-linux-arm64.deb\` | the transceiver as a service for Debian 12, Ubuntu 22.04 and Raspberry Pi OS (64-bit), or later |"
    echo "| \`hl2trx-macos-universal.zip\` | the transceiver's program on its own, for macOS 11+ |"
    echo "| \`hl2trx-linux-x86_64.tar.gz\`, \`hl2trx-linux-arm64.tar.gz\` | the program on its own for Linux x86_64 and arm64 (glibc 2.35+: Ubuntu 22.04, Debian 12, Raspberry Pi OS bookworm or later) |"
    echo "| \`hl2trx-windows-x86_64.zip\` | the program on its own for Windows x86_64 (10 or later) |"
    echo "| \`hl2trx-client-macos-arm64.dmg\` | \"hl2trx client\" $CLIENT_VERSION, the transceiver's pages in windows of their own, for macOS 13+ on Apple silicon; see [transceiver/desktop/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/transceiver/desktop/README.md) |"
    echo "| \`hl2trx-client-windows-x86_64.exe\` | hl2trx client for Windows x86_64 (10 or later): its installer |"
    echo "| \`hl2trx-client-linux-x86_64.deb\`, \`hl2trx-client-linux-arm64.deb\` | hl2trx client for Debian, Ubuntu and Raspberry Pi OS (64-bit) |"
    echo "| \`hl2trx-client-linux-x86_64.AppImage\`, \`hl2trx-client-linux-arm64.AppImage\` | hl2trx client for other Linux systems |"
    echo "| \`hl2trx-packet-macos-universal.zip\` | \`hl2trx-packet\`, a packet TNC on an hl2trx server without a browser, for macOS 11+ (Apple silicon and Intel); see [packet-client/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/packet-client/README.md) |"
    echo "| \`hl2trx-packet-linux-x86_64.tar.gz\`, \`hl2trx-packet-linux-arm64.tar.gz\` | \`hl2trx-packet\` for Linux x86_64 and arm64, with its service (glibc 2.34+: Ubuntu 22.04, Debian 12, Raspberry Pi OS bookworm or later) |"
    echo "| \`hl2trx-packet-windows-x86_64.zip\` | \`hl2trx-packet\` for Windows x86_64 (10 or later) |"
    for f in firmware/*.rbf; do
        b=$(basename "$f")
        case "$b" in
            hl2b5up_kotx*) d="gateware $(python3 -c 'import json; print(next(e["version"] for e in json.load(open("firmware/gateware.json"))["images"] if e["name"]=="hl2b5up_kotx.rbf"))'): the kiwi-offload gateware with transmit: 10 receivers, scheduled I/Q and CW, PureSignal, VNA (see [gateware/tx/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/gateware/tx/README.md)); flash with \`hl2tool flash --latest kotx\`" ;;
            hl2b5up_ko*) d="the receive-only kiwi-offload gateware (see [gateware/README.md](https://github.com/$(gh repo view --json nameWithOwner -q .nameWithOwner)/blob/$TAG/gateware/README.md)); flash with \`hl2tool flash $b\`" ;;
            hl2b5up_cicrx*) d="the stock Hermes-Lite 2 74.2 cicrx gateware, to go back to it" ;;
            *) d="gateware image" ;;
        esac
        echo "| \`$b\` | $d |"
    done
    echo "| \`gateware.json\` | the gateware images' versions, for hosts (hl2trx) to tell whether a radio is up to date |"
    echo "| \`desktop.json\` | hl2trx client's version, for it to tell whether there's a newer one |"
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

say "assets (on $LINUX_HOST, in ~/$RA):"
remote "cd $RA && ls -l | tail -n +2" >&2
if [ "$DRY" = 1 ]; then
    say "dry run: would tag $TAG and latest at $(git rev-parse --short HEAD) and publish these notes:"
    cat "$WORK/notes.md"
    exit 0
fi

# ---------------------------------------------------------------------------------------------------- publish
git tag -a "$TAG" -m "hermeslite2 $TAG"
git push -q origin "refs/tags/$TAG"
scp -q "$WORK/notes.md" "$LINUX_HOST:$RA.notes.md"
remote "cd $RA && gh release create $TAG * --repo $REPO --verify-tag --latest --title 'hermeslite2 $TAG' --notes-file ../$RA.notes.md" ||
    die "publishing $TAG from $LINUX_HOST failed"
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
scp -q "$WORK/notes-latest.md" "$LINUX_HOST:$RA.notes-latest.md"
remote "cd $RA && gh release create latest * --repo $REPO --verify-tag --latest=false --title 'latest ($TAG)' --notes-file ../$RA.notes-latest.md" ||
    die "publishing latest from $LINUX_HOST failed"
remote "rm -rf $RA $RA.notes.md $RA.notes-latest.md"
say "published latest -> $TAG"
gh release view "$TAG" --json url -q .url
