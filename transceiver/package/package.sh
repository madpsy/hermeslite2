#!/bin/sh
# Release packages of the transceiver: the web client built, then the server with the client inside it, one archive
# per platform in transceiver/package/out/.
#
#   ./package.sh macos            macOS universal (arm64 + x86_64), on a Mac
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

docs() { # the files that go in every archive
    cp "$top/README.md" "$1/"
}

macos() {
    echo "== macOS universal"
    (cd "$top/server" &&
        export CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols &&
        cargo build --release -p server --bin hl2trx --target aarch64-apple-darwin &&
        cargo build --release -p server --bin hl2trx --target x86_64-apple-darwin)
    d="$out/hl2trx-$version-macos-universal"
    rm -rf "$d" && mkdir -p "$d"
    lipo -create -output "$d/hl2trx" \
        "$top/server/target/aarch64-apple-darwin/release/hl2trx" \
        "$top/server/target/x86_64-apple-darwin/release/hl2trx"
    docs "$d"
    (cd "$out" && rm -f "$(basename "$d").zip" && zip -qr "$(basename "$d").zip" "$(basename "$d")")
    lipo -info "$d/hl2trx"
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
        rsync -a --exclude '.*' "$host:hl2trx-build/package/out/" "$out/"
        return
    fi
    sh "$here/package.sh" --in-docker $targets
}

in_docker() { # on the Linux host: build the image, then each target in it (caches in package/.cache)
    docker build -q -t hl2trx-package "$here" >/dev/null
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
        d="$out/hl2trx-$version-$name"
        rm -rf "$d" && mkdir -p "$d"
        cp "$here/.cache/target/$t/release/$exe" "$d/"
        docs "$d"
        if [ "$name" = windows-x86_64 ]; then
            (cd "$out" && rm -f "$(basename "$d").zip" && zip -qr "$(basename "$d").zip" "$(basename "$d")")
        else
            (cd "$out" && tar -czf "$(basename "$d").tar.gz" "$(basename "$d")")
        fi
        file "$d/$exe" 2>/dev/null || true
    done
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
