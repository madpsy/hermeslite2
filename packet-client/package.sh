#!/bin/sh
# Release packages of hl2trx-packet: one archive per platform in packet-client/dist/, hl2trx-packet-PLATFORM, with the
# program, its README and, for Linux, its service. The names carry no version (the program prints it with --version).
#
#   ./package.sh [--version X.Y.Z] macos            macOS universal (arm64 + x86_64), on a Mac; with
#                                                   PACKAGE_MACOS_SIGN=1, as a release does, signed and notarised
#                                                   (scripts/macos-sign.sh)
#   ./package.sh [--version X.Y.Z] linux windows    Linux x86_64 and arm64, Windows x86_64: in Docker on an x86_64
#                                                   Linux host, here or over SSH (BUILD_HOST=host, default arecibo)
#
# The version is Cargo.toml's unless given: scripts/release.sh gives it the release's.
#
# Copyright (c) 2026 madpsy. GPL v3 or later.
set -eu
die() { echo "packet-client: $*" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/.." && pwd)
out=$here/dist
host=${BUILD_HOST:-arecibo}
remote=hl2trx-packet-build
name=hl2trx-packet
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
inside=''
while :; do
    case "${1:-}" in
        --version) version=${2:?--version needs a version}; shift 2 ;;
        --in-docker) inside=1; shift ;;
        -h | --help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) break ;;
    esac
done
case "$version" in '' | *[!0-9A-Za-z.+~-]*) die "bad version $version" ;; esac
export HL2_VERSION="$version"
[ $# -gt 0 ] || die "which: macos, linux, windows"
mkdir -p "$out"
# (rustup's cargo, when the shell that runs this hasn't it in its PATH)
if ! command -v cargo >/dev/null && [ -x "$HOME/.cargo/bin/cargo" ]; then PATH=$HOME/.cargo/bin:$PATH; export PATH; fi

pack() { # pack PROGRAM PLATFORM zip|tar.gz
    d=$name-$2
    rm -rf "${out:?}/$d" "${out:?}/$d.$3"
    mkdir -p "$out/$d"
    cp "$1" "$here/README.md" "$out/$d/"
    case $2 in linux-*) cp "$here/systemd/$name.service" "$here/systemd/$name.conf" "$out/$d/" ;; esac
    case $3 in
        zip) (cd "$out" && zip -qr "$d.zip" "$d") ;;
        *) (cd "$out" && tar -czf "$d.tar.gz" "$d") ;;
    esac
}

macos() {
    echo "== macOS universal"
    # (one oldest macOS for the Rust and the C in it)
    export MACOSX_DEPLOYMENT_TARGET=11.0
    for t in aarch64-apple-darwin x86_64-apple-darwin; do
        (cd "$here" && cargo build --release --locked --target $t) || die "the build for $t failed"
    done
    f=$here/target/$name
    lipo -create -output "$f" "$here/target/aarch64-apple-darwin/release/$name" "$here/target/x86_64-apple-darwin/release/$name" ||
        die "no universal program"
    # (before it's zipped: the signature is in the file)
    if [ -n "${PACKAGE_MACOS_SIGN:-}" ]; then "$top/scripts/macos-sign.sh" "$f" || die "it couldn't be notarised"; fi
    [ "$("$f" --version)" = "$name $version" ] || die "it reports the wrong version"
    pack "$f" macos-universal zip
    rm -rf "$f" "$here/target/aarch64-apple-darwin" "$here/target/x86_64-apple-darwin"
}

in_docker() { # each target in the transceiver's build image (the crates downloaded are kept in .cache)
    docker build -q -t hl2trx-package "$top/transceiver/package" >/dev/null
    mkdir -p "$here/.cache/cargo" "$here/.cache/target"
    for t in "$@"; do
        echo "== $t"
        exe=$name
        case $t in
            x86_64-unknown-linux-gnu) p=linux-x86_64 a=tar.gz what='ELF 64-bit.*x86-64' ;;
            aarch64-unknown-linux-gnu) p=linux-arm64 a=tar.gz what='ELF 64-bit.*aarch64' ;;
            x86_64-pc-windows-gnu) p=windows-x86_64 a=zip what='PE32+ executable.*x86-64' exe=$name.exe ;;
        esac
        docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
            -e HL2_VERSION -v "$top:/src:ro" -v "$here/.cache:/cache" -w /src/packet-client \
            hl2trx-package cargo build --release --locked --target "$t"
        f=$here/.cache/target/$t/release/$exe
        file "$f" | grep -q "$what" || die "$p: not what it should be: $(file "$f")"
        LC_ALL=C grep -aqF "$version" "$f" || die "$p: it hasn't version $version in it"
        pack "$f" "$p" "$a"
    done
    rm -rf "$here/.cache/target"
}

docker_builds() {
    targets=''
    for p in "$@"; do
        case $p in
            linux) targets="$targets x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu" ;;
            windows) targets="$targets x86_64-pc-windows-gnu" ;;
        esac
    done
    if command -v docker >/dev/null 2>&1 && [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ]; then
        in_docker $targets
        return
    fi
    echo "== copying the source to $host"
    # (by content, not times: a file changed here lands newer than the build host's cached build of it)
    ssh "$host" "mkdir -p $remote/transceiver"
    rsync -rlp --checksum --delete --exclude target --exclude dist --exclude .cache "$here/" "$host:$remote/packet-client/"
    rsync -rlp --checksum --delete --exclude target "$top/transceiver/server/" "$host:$remote/transceiver/server/"
    rsync -rlp --checksum --delete --exclude out --exclude .cache "$top/transceiver/package/" "$host:$remote/transceiver/package/"
    ssh "$host" "sh $remote/packet-client/package.sh --version '$version' --in-docker $targets"
    # (PACKAGE_KEEP_REMOTE=1: they stay there, in hl2trx-packet-build/packet-client/dist, to be published from there)
    [ -z "${PACKAGE_KEEP_REMOTE:-}" ] || return 0
    for t in $targets; do
        case $t in
            x86_64-unknown-linux-gnu) f=linux-x86_64.tar.gz ;;
            aarch64-unknown-linux-gnu) f=linux-arm64.tar.gz ;;
            *) f=windows-x86_64.zip ;;
        esac
        rsync -a "$host:$remote/packet-client/dist/$name-$f" "$out/"
    done
}

if [ -n "$inside" ]; then
    in_docker "$@"
    exit 0
fi
others=''
for p in "$@"; do
    case $p in
        macos) macos ;;
        linux | windows) others="$others $p" ;;
        *) die "unknown platform: $p (macos, linux, windows)" ;;
    esac
done
[ -z "$others" ] || docker_builds $others
ls -l "$out"
