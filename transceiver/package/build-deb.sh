#!/bin/sh
# The server's .deb (Debian 12, Ubuntu 22.04, Raspberry Pi OS bookworm, or later): the program, its systemd service
# (enabled, started, and restarted on an update), the rule for controllers, and an entry in a desktop's menu. The
# service, rule and options are install-linux.sh's own (--package).
#
#   build-deb.sh PROGRAM amd64|arm64 VERSION FILE.deb       (needs dpkg-deb)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
program=$1 arch=$2 version=$3 deb=$4
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/root
sh "$here/install-linux.sh" --package "$work"
install -D -m 755 "$program" "$root/usr/bin/hl2trx"
install -D -m 644 "$work/unit" "$root/usr/lib/systemd/system/hl2trx.service"
install -D -m 644 "$work/udev" "$root/usr/lib/udev/rules.d/70-hl2trx-controllers.rules"
install -D -m 644 "$work/options" "$root/usr/share/hl2trx/options"
install -D -m 644 "$here/deb/hl2trx.desktop" "$root/usr/share/applications/hl2trx.desktop"
install -D -m 644 "$here/../desktop/assets/icon.svg" "$root/usr/share/icons/hicolor/scalable/apps/hl2trx.svg"
install -D -m 644 "$here/../README.md" "$root/usr/share/doc/hl2trx/README.md"
printf 'hl2trx: https://github.com/madpsy/hermeslite2\nCopyright (c) 2026 madpsy\nLicense: GPL-3.0-or-later (/usr/share/common-licenses/GPL-3)\n' > "$work/copyright"
install -D -m 644 "$work/copyright" "$root/usr/share/doc/hl2trx/copyright"
mkdir -p "$root/DEBIAN"
for s in preinst postinst prerm postrm; do install -m 755 "$here/deb/$s" "$root/DEBIAN/$s"; done
# (libasound2t64 first: Ubuntu 24.04 gives another package for plain libasound2)
cat > "$root/DEBIAN/control" <<CONTROL
Package: hl2trx
Version: $version
Architecture: $arch
Maintainer: madpsy <madpsy@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libasound2t64 | libasound2, passwd, util-linux, init-system-helpers (>= 1.54)
Recommends: udev, ca-certificates
Suggests: hl2trx-client, xdg-utils
Section: hamradio
Priority: optional
Homepage: https://hl2trx.com/
Description: transceiver server for the Hermes-Lite 2
 Receives and transmits with Hermes-Lite 2 radios on the network, and serves
 the transceiver's page to this computer's browser and, with a password, to
 other computers and phones. It runs as a systemd service, hl2trx.
CONTROL
(cd "$root" && find usr -type f -exec md5sum {} + > DEBIAN/md5sums)
rm -f "$deb"
dpkg-deb --root-owner-group -Zxz --build "$root" "$deb" >/dev/null
dpkg-deb --info "$deb" | sed -n 's/^ \(Package\|Version\|Architecture\|Installed-Size\)/  \1/p'
