#!/bin/bash
# The desktop app's downloads, in dist/out/:
#
#   ./package.sh macos            hl2trx-client-macos-{arm64,x86_64}.dmg, on a Mac, signed and notarised (the certificate
#                                 and the Apple ID as in scripts/macos-sign.sh); with UNSIGNED=1, neither, to try out
#   ./package.sh linux windows    hl2trx-client-linux-{x86_64,arm64}.{AppImage,deb}, hl2trx-client-windows-x86_64.exe:
#                                 in Docker on an x86_64 Linux host, here or over SSH (BUILD_HOST=host, default arecibo);
#                                 with KEEP_REMOTE=1 they're left there, in ~/hl2trx-client-build/dist/out
#
# Each is packed from a copy of its own, with the parts of its own system and processor (npm's --os and --cpu).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$here/dist/out
image=electronuserland/builder:wine
die() { echo "desktop: $*" >&2; exit 1; }

# A disk image signed, notarised and its ticket put in it (the app inside has its own already)
seal() { # seal CERTIFICATE DMG
    local r
    codesign --force --timestamp --sign "$1" "$2"
    r=$(xcrun notarytool submit "$2" --wait --timeout 30m --output-format json \
        --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD") || true
    [ "$(printf '%s' "$r" | sed -n 's/.*"status" *: *"\([^"]*\)".*/\1/p')" = Accepted ] || die "$(basename "$2"): not notarised"
    xcrun stapler staple -q "$2"
}

# What a Mac that downloads it will check: the image, then the app in it
verify() { # verify DMG
    local at ok=1
    xcrun stapler validate -q "$1" && spctl -a -t open --context context:primary-signature "$1" || die "$(basename "$1") isn't notarised"
    at=$(mktemp -d "${TMPDIR:-/tmp}/hl2trx-dmg.XXXXXX")
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$at" "$1" || die "$(basename "$1") doesn't open"
    codesign --verify --deep --strict "$at/hl2trx client.app" && xcrun stapler validate -q "$at/hl2trx client.app" &&
        spctl -a "$at/hl2trx client.app" || ok=0
    hdiutil detach -quiet "$at" && rmdir "$at"
    [ $ok = 1 ] || die "the app in $(basename "$1") isn't notarised"
    echo "desktop: $(basename "$1"): signed and notarised, and the app in it"
}

copy() { # copy DIR
    rm -rf "$1" && mkdir -p "$1"
    tar -cf - -C "$here" --exclude ./node_modules --exclude ./dist . | tar -xf - -C "$1"
}

pack() { # pack SYSTEM CPU BUILDER-ARGS...: in the present folder
    local os=$1 cpu=$2; shift 2
    npm ci --silent --no-audit --no-fund --ignore-scripts --os="$os" --cpu="$cpu" --libc=glibc
    [ -d "node_modules/@koromix/koffi-$os-$cpu" ] || die "no koffi for $os $cpu"
    DESKTOP_FOR=$os npx electron-builder --config builder.config.js "$@" "--$cpu" --publish never
    # (what reads the push-to-talk key is all there: electron-builder packs what it's told to, whole or not)
    local asar
    asar=$(find dist -name app.asar | head -1)
    rm -rf dist/check && npx asar extract "$asar" dist/check
    (cd dist/check && KOFFI="@koromix/koffi-$os-$cpu" node -e '
        const { createRequire } = require("node:module");
        const at = createRequire(createRequire(process.cwd() + "/main.js").resolve("koffi"));
        at.resolve("./src/koffi/index.cjs");
        at.resolve(process.env.KOFFI);
        if (process.env.KOFFI.endsWith(`${process.platform}-${process.arch}`)) require("./lib/keystate").codeOf("F12"), at("koffi");
    ') || die "the app for $os $cpu lacks a part of koffi"
    find "$(dirname "$asar")/app.asar.unpacked" -name koffi.node | grep -q . || die "the app for $os $cpu lacks koffi's program"
    rm -rf dist/check
}

macos() {
    [ "$(uname -s)" = Darwin ] || die "the macOS app is packed on a Mac"
    local id
    if [ -n "${UNSIGNED:-}" ]; then
        export CSC_IDENTITY_AUTO_DISCOVERY=false
    else
        local idf=${APPLE_ID_FILE:-$HOME/keys/apple-id} pwf=${APPLE_APP_PASSWORD_FILE:-$HOME/keys/app.password}
        id=${MACOS_SIGN_ID:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: .*\)"$/\1/p' | head -1)}
        [ -n "$id" ] || die "no Developer ID Application certificate in the keychain"
        [ -s "$idf" ] && [ -s "$pwf" ] || die "needs the Apple ID in $idf and its app-specific password in $pwf"
        export CSC_NAME=${id#Developer ID Application: }
        APPLE_TEAM_ID=$(printf '%s\n' "$id" | sed -n 's/.*(\([A-Z0-9]\{10\}\))$/\1/p')
        APPLE_ID=$(tr -d '\r\n' < "$idf")
        APPLE_APP_SPECIFIC_PASSWORD=$(tr -d '\r\n' < "$pwf")
        export APPLE_TEAM_ID APPLE_ID APPLE_APP_SPECIFIC_PASSWORD
    fi
    local pids=() cpu name failed=0
    # (work isn't local: the trap runs when the script ends, outside this function, where a local one is unset)
    work=$(mktemp -d "${TMPDIR:-/tmp}/hl2trx-client.XXXXXX")
    trap 'rm -rf "${work:?}"' EXIT
    for cpu in arm64 x64; do
        copy "$work/$cpu"
        # (the disk's name says which: both open side by side otherwise look the same)
        name="hl2trx client"; [ $cpu = arm64 ] || name="hl2trx client (Intel)"
        (cd "$work/$cpu" && export CLIENT_DISK="$name" && pack darwin $cpu --mac dmg) > "$work/$cpu.log" 2>&1 &
        pids+=($!)
    done
    for p in "${pids[@]}"; do wait "$p" || failed=1; done
    [ $failed = 0 ] || { tail -25 "$work"/*.log | sed -E "s/${APPLE_ID:-none}/(the Apple ID)/g" >&2; die "the macOS build failed"; }
    for cpu in arm64 x64; do
        name=$cpu; [ $cpu = arm64 ] || name=x86_64
        local app
        app=$(echo "$work/$cpu"/dist/mac*/*.app)
        lipo -archs "$app/Contents/MacOS/hl2trx client" | grep -qx "$name" || die "the $name app isn't for $name"
        cp "$work/$cpu"/dist/*.dmg "$out/hl2trx-client-macos-$name.dmg"
    done
    [ -z "${UNSIGNED:-}" ] || return 0
    pids=()
    for name in arm64 x86_64; do
        seal "$id" "$out/hl2trx-client-macos-$name.dmg" & pids+=($!)
    done
    for p in "${pids[@]}"; do wait "$p" || die "a disk image couldn't be notarised"; done
    for name in arm64 x86_64; do verify "$out/hl2trx-client-macos-$name.dmg"; done
}

in_docker() { # on the Linux host, in this folder: each in a container of its own, together
    local pids=() failed=0 t os cpu args
    for t in "$@"; do
        case $t in
            linux-x64) os=linux cpu=x64 args="--linux AppImage deb" ;;
            linux-arm64) os=linux cpu=arm64 args="--linux AppImage deb" ;;
            win32-x64) os=win32 cpu=x64 args="--win nsis" ;;
        esac
        copy "$here/dist/$t"
        # (as root in the container, which its wine needs; the files are given back)
        docker run --rm -v "$here/dist/$t:/project" -v "$here/package.sh:/package.sh:ro" -v hl2trx-client-cache:/root/.cache $image \
            bash -c "cd /project; bash /package.sh --pack $os $cpu $args; rc=\$?; chown -R $(id -u):$(id -g) /project; exit \$rc" > "$here/dist/$t.log" 2>&1 &
        pids+=($!)
    done
    for p in "${pids[@]}"; do wait "$p" || failed=1; done
    [ $failed = 0 ] || { tail -25 "$here"/dist/*.log >&2; die "a build failed"; }
    mkdir -p "$out"
    for t in "$@"; do
        case $t in
            linux-x64) cp dist/$t/dist/*.AppImage "$out/hl2trx-client-linux-x86_64.AppImage"; cp dist/$t/dist/*.deb "$out/hl2trx-client-linux-x86_64.deb" ;;
            linux-arm64) cp dist/$t/dist/*.AppImage "$out/hl2trx-client-linux-arm64.AppImage"; cp dist/$t/dist/*.deb "$out/hl2trx-client-linux-arm64.deb" ;;
            win32-x64) cp dist/$t/dist/*.exe "$out/hl2trx-client-windows-x86_64.exe" ;;
        esac
    done
}

docker_builds() {
    if [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ] && command -v docker >/dev/null; then
        (cd "$here" && in_docker "$@")
        return
    fi
    local host=${BUILD_HOST:-arecibo} dir=hl2trx-client-build
    ssh "$host" "rm -rf $dir && mkdir $dir"
    COPYFILE_DISABLE=1 tar --no-xattrs -czf - -C "$here" --exclude ./node_modules --exclude ./dist . | ssh "$host" "tar -xzf - -C $dir"
    ssh "$host" "cd $dir && bash package.sh --in-docker $*"
    [ -z "${KEEP_REMOTE:-}" ] || return 0
    rsync -a "$host:$dir/dist/out/" "$out/"
    ssh "$host" "rm -rf $dir"
}

case ${1:-} in
    --pack) shift; pack "$@"; exit ;;
    --verify) shift; for f in "$@"; do verify "$f"; done; exit ;;
    --in-docker) shift; cd "$here"; in_docker "$@"; exit ;;
    "") sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac
mkdir -p "$out"
targets=()
mac=0
for t in "$@"; do
    case $t in
        macos) mac=1 ;;
        linux) targets+=(linux-x64 linux-arm64) ;;
        windows) targets+=(win32-x64) ;;
        *) die "macos, linux, windows: not $t" ;;
    esac
done
[ ${#targets[@]} = 0 ] || docker_builds "${targets[@]}"
[ $mac = 0 ] || macos
ls -l "$out"
