#!/bin/sh
# Release packages of the transceiver: the web client built, then the server with the client inside it, one archive
# per platform in transceiver/package/out/, and one installer, hl2trx-server-VERSION-PLATFORM: macOS's disk image
# (macos-app.sh), Linux's .deb (build-deb.sh) and Windows' setup program (windows-server.nsi).
#
#   ./package.sh macos            macOS universal (arm64 + x86_64), on a Mac; with PACKAGE_MACOS_SIGN=1, as a release
#                                 does, signed and notarised (scripts/macos-sign.sh)
#   ./package.sh linux windows    Linux x86_64 and arm64, Windows x86_64: in Docker on an x86_64 Linux host,
#                                 here or over SSH (BUILD_HOST=host, default arecibo)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/.." && pwd)
out="$here/out"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$top/server/Cargo.toml" | head -1)
host=${BUILD_HOST:-arecibo}
mkdir -p "$out"

web() {
    echo "== web client"
    (cd "$top/web" && npm ci --silent && npm run -s build)
}

docs() { # the files that go in every archive (Linux's: its installer too)
    cp "$top/README.md" "$1/"
    case $1 in *-linux-*) cp "$here/install-linux.sh" "$1/" ;; esac
}

macos() {
    echo "== macOS universal"
    # One oldest macOS for every part of the binary: Rust would say 11.0 (Apple silicon) and 10.12 (Intel) by itself,
    # while the C it carries (SQLite, Opus, RADE: cc and CMake) would be built for the SDK's own version.
    (cd "$top/server" &&
        export MACOSX_DEPLOYMENT_TARGET=11.0 &&
        export CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols &&
        cargo build --release -p server -p tray --bin hl2trx --bin hl2trx-server --target aarch64-apple-darwin &&
        cargo build --release -p server -p tray --bin hl2trx --bin hl2trx-server --target x86_64-apple-darwin)
    d="$out/hl2trx-$version-macos-universal"
    rm -rf "$d" && mkdir -p "$d"
    a="$out/hl2trx-server-$version-macos-universal"
    rm -rf "$a" && mkdir -p "$a"
    for p in hl2trx hl2trx-server; do
        lipo -create -output "$a/$p" \
            "$top/server/target/aarch64-apple-darwin/release/$p" "$top/server/target/x86_64-apple-darwin/release/$p" || exit 1
    done
    cp "$a/hl2trx" "$d/"
    # (before it's zipped: the signature is in the file. set -e doesn't hold in a function called in a condition)
    if [ -n "${PACKAGE_MACOS_SIGN:-}" ]; then "$top/../scripts/macos-sign.sh" "$d/hl2trx" || exit 1; fi
    docs "$d"
    (cd "$out" && rm -f "$(basename "$d").zip" && zip -qr "$(basename "$d").zip" "$(basename "$d")")
    lipo -info "$d/hl2trx"
    "$here/macos-app.sh" "$a" "$version" "$a.dmg" || exit 1
    rm -rf "$a"
    # (the build left behind: tens of GB in time, and it rebuilds in minutes)
    rm -rf "$top/server/target/aarch64-apple-darwin" "$top/server/target/x86_64-apple-darwin"
}

docker_builds() { # $@: linux, windows; runs where Docker is (this machine or $host)
    targets=""
    for p in "$@"; do
        case $p in
            linux) targets="$targets x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu" ;;
            windows) targets="$targets x86_64-pc-windows-gnu" ;;
        esac
    done
    if command -v docker >/dev/null 2>&1 && [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ]; then
        src=$top
    else
        echo "== copying the source to $host"
        # (By content, not times: a file changed here lands newer than the build host's cached build of it.)
        rsync -rlp --checksum --delete --exclude target --exclude node_modules --exclude package/out --exclude package/.cache "$top/" "$host:hl2trx-build/"
        ssh "$host" "cd hl2trx-build/package && sh package.sh --in-docker $targets"
        # (PACKAGE_KEEP_REMOTE=1: they stay on the host, in hl2trx-build/package/out, e.g. to be published from there)
        [ -z "${PACKAGE_KEEP_REMOTE:-}" ] || return 0
        # (only this version's archives, unpacked here: the host's out/ holds every build, unpacked too)
        mkdir -p "$out"
        rsync -a --include "hl2trx-server-$version-*.deb" --include "hl2trx-server-$version-*.exe" --exclude '*' "$host:hl2trx-build/package/out/" "$out/"
        rsync -a "$host:hl2trx-build/package/out/hl2trx-$version-*.tar.gz" "$host:hl2trx-build/package/out/hl2trx-$version-*.zip" "$out/"
        for t in $targets; do
            case $t in
                x86_64-unknown-linux-gnu) a=linux-x86_64.tar.gz ;;
                aarch64-unknown-linux-gnu) a=linux-arm64.tar.gz ;;
                x86_64-pc-windows-gnu) a=windows-x86_64.zip ;;
            esac
            rm -rf "$out/hl2trx-$version-${a%%.*}"
            case $a in
                *.zip) (cd "$out" && unzip -q "hl2trx-$version-$a") ;;
                *) (cd "$out" && tar -xzf "hl2trx-$version-$a") ;;
            esac
        done
        return
    fi
    sh "$here/package.sh" --in-docker $targets
}

in_docker() { # on the Linux host: build the image, then each target in it (crates downloaded kept in package/.cache)
    docker build -q -t hl2trx-package "$here" >/dev/null
    # (earlier versions' packages go: they are in the releases, and they'd only pile up here)
    find "$out" -maxdepth 1 -name 'hl2trx-*' ! -name "hl2trx-$version-*" ! -name "hl2trx-server-$version-*" -exec rm -rf {} +
    mkdir -p "$here/.cache/cargo" "$here/.cache/target"
    for t in "$@"; do
        echo "== $t"
        case $t in
            x86_64-unknown-linux-gnu) name=linux-x86_64 exe=hl2trx ;;
            aarch64-unknown-linux-gnu) name=linux-arm64 exe=hl2trx ;;
            x86_64-pc-windows-gnu) name=windows-x86_64 exe=hl2trx.exe ;;
        esac
        docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
            -e CARGO_PROFILE_RELEASE_DEBUG=false -e CARGO_PROFILE_RELEASE_STRIP=symbols \
            -v "$top:/src" -v "$here/.cache:/cache" \
            hl2trx-package cargo build --release -p server --bin hl2trx --target "$t"
        s="hl2trx-server-$version-$name"
        d="$out/hl2trx-$version-$name"
        rm -rf "$d" && mkdir -p "$d"
        cp "$here/.cache/target/$t/release/$exe" "$d/"
        docs "$d"
        if [ "$name" = windows-x86_64 ]; then
            (cd "$out" && rm -f "$(basename "$d").zip" && zip -qr "$(basename "$d").zip" "$(basename "$d")")
            tray=/src/server/crates/tray/assets/hl2trx.ico
            docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
                -e CARGO_PROFILE_RELEASE_DEBUG=false -e CARGO_PROFILE_RELEASE_STRIP=symbols \
                -v "$top:/src" -v "$here/.cache:/cache" \
                hl2trx-package sh -ec "cargo build --release -p tray --target $t
                    makensis -V2 -DVERSION=$version -DFROM=/cache/target/$t/release -DICON=$tray -DREADME=/src/README.md \
                        -DOUT=/src/package/out/$s.exe /src/package/windows-server.nsi"
        else
            (cd "$out" && tar -czf "$(basename "$d").tar.gz" "$(basename "$d")")
            docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$top:/src" hl2trx-package \
                sh /src/package/build-deb.sh "/src/package/out/$(basename "$d")/$exe" \
                "$([ "$name" = linux-arm64 ] && echo arm64 || echo amd64)" "$version" "/src/package/out/$s.deb"
        fi
        file "$d/$exe" 2>/dev/null || true
    done
    # (the build left behind, not the crates downloaded: tens of GB in time, and it rebuilds in minutes)
    rm -rf "$here/.cache/target"
}

if [ "${1:-}" = --in-docker ]; then
    shift
    mkdir -p "$out"
    in_docker "$@"
    exit 0
fi
[ $# -gt 0 ] || set -- macos
web
others=""
for p in "$@"; do
    case $p in
        macos) macos ;;
        linux | windows) others="$others $p" ;;
        *) echo "unknown platform: $p (macos, linux, windows)" >&2; exit 1 ;;
    esac
done
[ -z "$others" ] || docker_builds $others
ls -la "$out"
