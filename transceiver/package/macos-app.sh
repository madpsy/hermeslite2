#!/bin/sh
# "hl2trx server.app" in a disk image, on a Mac: the server (hl2trx) and the program that keeps it in the menu bar
# (hl2trx-server: server/crates/tray), both built already.
#
#   macos-app.sh FOLDER VERSION IMAGE     (FOLDER: with both programs in it)
#
# With PACKAGE_MACOS_SIGN=1, as a release does: the app and the image signed, notarised and checked (scripts/macos-sign.sh).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
top=$(cd "$here/.." && pwd)
sign=$top/../scripts/macos-sign.sh
from=$1 version=$2 image=$3
name="hl2trx server"
work=$(mktemp -d "${TMPDIR:-/tmp}/hl2trx-app.XXXXXX")
trap 'rm -rf "$work"' EXIT
disk=$work/disk
app=$disk/$name.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/icon.iconset"
cp "$from/hl2trx" "$from/hl2trx-server" "$app/Contents/MacOS/"
for s in 16 32 128 256 512; do
    sips -z $s $s "$top/desktop/assets/icon-mac.png" --out "$work/icon.iconset/icon_${s}x$s.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$top/desktop/assets/icon-mac.png" --out "$work/icon.iconset/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns -o "$app/Contents/Resources/icon.icns" "$work/icon.iconset"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>com.hl2trx.server</string>
    <key>CFBundleName</key>
    <string>$name</string>
    <key>CFBundleDisplayName</key>
    <string>$name</string>
    <key>CFBundleExecutable</key>
    <string>hl2trx-server</string>
    <key>CFBundleIconFile</key>
    <string>icon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <!-- In the menu bar, not the Dock -->
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSHumanReadableCopyright</key>
    <string>GPL-3.0-or-later</string>
    <key>NSLocalNetworkUsageDescription</key>
    <string>To find and use the radios on your network.</string>
    <key>NSBonjourServices</key>
    <array>
        <string>_hl2trx._tcp</string>
    </array>
    <key>NSMicrophoneUsageDescription</key>
    <string>To transmit from a microphone connected to this Mac.</string>
</dict>
</plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
[ -z "${PACKAGE_MACOS_SIGN:-}" ] || "$sign" --app "$app"
ln -s /Applications "$disk/Applications"
rm -f "$image"
hdiutil create -quiet -volname "$name" -srcfolder "$disk" -fs HFS+ -format UDZO -imagekey zlib-level=9 "$image"
if [ -n "${PACKAGE_MACOS_SIGN:-}" ]; then
    "$sign" --image "$image"
    "$sign" --verify-image "$image"
fi
