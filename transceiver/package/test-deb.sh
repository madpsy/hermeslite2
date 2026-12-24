#!/bin/bash
# The server's .deb tried on real systems with systemd, in Docker (privileged containers, for systemd), side by side:
#
#   test-deb.sh FILE.deb FILE.tar.gz [IMAGE...]     (the .deb, and the same version's archive, for install-linux.sh)
#
# Installed fresh, updated, disabled and updated, taken over from install-linux.sh, refused where that script was used
# for another user, removed and purged.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
deb=$(realpath "$1") tgz=$(realpath "$2"); shift 2
[ $# -gt 0 ] || set -- debian:trixie debian:bookworm ubuntu:24.04 ubuntu:22.04
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/Dockerfile" <<'D'
ARG BASE
FROM $BASE
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd systemd-sysv udev curl procps >/dev/null
# (Docker's images forbid packages to start services)
RUN rm -f /usr/sbin/policy-rc.d
# (privileged, as systemd needs, it could change the host's own kernel settings: they are read-only to it, and its
# systemd stays away from the kernel's list of other machines' programs, which it would empty: no arm64 on the host then)
RUN systemctl mask systemd-binfmt.service proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount systemd-sysctl.service
CMD mount --bind /proc/sys /proc/sys && mount -o remount,ro,bind /proc/sys && mount -o remount,ro /sys && exec /sbin/init
D
cat > "$work/inside.sh" <<'T'
set -u
bad=0
ok() { if eval "$2"; then echo "  ok    $1"; else echo "  FAIL  $1"; bad=1; fi; }
up() { for _ in $(seq 40); do curl -s -o /dev/null http://127.0.0.1:8073/ && return 0; sleep 0.25; done; return 1; }
pw() { runuser -u hl2trx -- "$(systemctl show -p ExecStart --value hl2trx | sed 's/^{ path=\([^ ]*\) .*/\1/')" --db /var/lib/hl2trx/hl2trx.db --show-password 2>/dev/null; }
get() { DEBIAN_FRONTEND=noninteractive apt-get install -y -q "$@" > /tmp/apt.log 2>&1; }
program() { readlink "/proc/$(systemctl show -p MainPID --value hl2trx)/exe"; }
newer() { # the same package with a higher version
    dpkg-deb -R /t/hl2trx.deb /tmp/n && sed -i 's/^Version: .*/&+1/' /tmp/n/DEBIAN/control && dpkg-deb -Zgzip -z1 -b /tmp/n /tmp/newer.deb >/dev/null; rm -rf /tmp/n
}
for _ in $(seq 40); do systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && break; sleep 0.25; done
apt-get update -qq
echo "fresh"
get /t/hl2trx.deb || cat /tmp/apt.log
ok "the page answers" up
ok "enabled and active" 'systemctl is-enabled -q hl2trx && systemctl is-active -q hl2trx'
ok "as its own user, from /usr/bin" '[ "$(ps -o user= -p "$(systemctl show -p MainPID --value hl2trx)")" = hl2trx ] && [ "$(program)" = /usr/bin/hl2trx ]'
ok "https for other computers" 'curl -sk -o /dev/null https://127.0.0.1:8443/'
ok "the options are root's alone" '[ "$(stat -c "%U %a" /etc/default/hl2trx)" = "root 600" ]'
P=$(pw)
ok "a password was made, and isn't in apt's output" '[ -n "$P" ] && ! grep -qF -- "$P" /tmp/apt.log'
ok "it says where the page is" 'grep -q "http://127.0.0.1:8073/" /tmp/apt.log && grep -q "https://.*:8443/" /tmp/apt.log'
echo "updated"
newer
echo 'HL2TRX_ARGS="--https 0.0.0.0:443 --no-controllers"' > /etc/default/hl2trx
old=$(systemctl show -p MainPID --value hl2trx)
get /tmp/newer.deb || cat /tmp/apt.log
ok "restarted, the options kept" 'up && [ "$(systemctl show -p MainPID --value hl2trx)" != "$old" ] && curl -sk -o /dev/null https://127.0.0.1/'
ok "the same password" '[ "$(pw)" = "$P" ]'
echo "disabled, then updated"
systemctl disable -q --now hl2trx
get --reinstall /tmp/newer.deb || cat /tmp/apt.log
ok "still disabled" '! systemctl is-enabled -q hl2trx'
ok "and not started" '! systemctl is-active -q hl2trx'
systemctl enable -q --now hl2trx; up
echo "install-linux.sh beside it"
ok "refuses, and says how" 'sh /t/install-linux.sh --from /t/hl2trx.tar.gz 2>&1 | grep -q "installed from its .deb"'
echo "removed"
apt-get remove -y -q hl2trx > /tmp/apt.log 2>&1 || cat /tmp/apt.log
ok "stopped and gone" '! systemctl is-active -q hl2trx && [ ! -e /usr/bin/hl2trx ] && ! pgrep -x hl2trx'
ok "the data and options kept" '[ -s /var/lib/hl2trx/hl2trx.db ] && [ -f /etc/default/hl2trx ]'
get /t/hl2trx.deb
ok "installed again: the same password, running" 'up && [ "$(pw)" = "$P" ] && systemctl is-enabled -q hl2trx'
apt-get purge -y -q hl2trx > /tmp/apt.log 2>&1 || cat /tmp/apt.log
ok "purged: the options gone, the data kept, and it says so" '[ ! -e /etc/default/hl2trx ] && [ -s /var/lib/hl2trx/hl2trx.db ] && grep -q "is kept in" /tmp/apt.log'
ok "no service left" '! systemctl cat hl2trx >/dev/null 2>&1 && [ -z "$(find /etc/systemd /var/lib/systemd -name "hl2trx*")" ]'
rm -rf /var/lib/hl2trx; userdel hl2trx
echo "taken over from install-linux.sh"
sh /t/install-linux.sh --from /t/hl2trx.tar.gz > /tmp/i.log 2>&1 || cat /tmp/i.log
ok "the script's own install runs" 'up && [ "$(program)" = /opt/hl2trx/hl2trx ]'
P=$(pw)
echo 'HL2TRX_ARGS="--https 0.0.0.0:443 --listen 0.0.0.0:80"' > /etc/default/hl2trx; systemctl restart hl2trx
get /t/hl2trx.deb || cat /tmp/apt.log
ok "the package's program runs, with the same options" 'for i in $(seq 40); do curl -s -o /dev/null http://127.0.0.1/ && break; sleep 0.25; done; curl -sk -o /dev/null https://127.0.0.1/ && [ "$(program)" = /usr/bin/hl2trx ]'
ok "the same password" '[ "$(pw)" = "$P" ]'
ok "enabled, and nothing of the script's left" 'systemctl is-enabled -q hl2trx && [ ! -e /opt/hl2trx ] && [ ! -e /etc/systemd/system/hl2trx.service ] && [ ! -e /etc/udev/rules.d/70-hl2trx-controllers.rules ]'
apt-get purge -y -q hl2trx >/dev/null 2>&1; rm -rf /var/lib/hl2trx /etc/default/hl2trx
echo "refused where the script was used for another user"
useradd -m op
sh /t/install-linux.sh --from /t/hl2trx.tar.gz --user op --data /home/op/hl2 > /tmp/i.log 2>&1 || cat /tmp/i.log
up
ok "refused, saying why" '! get /t/hl2trx.deb && grep -q "set it up here for the user op" /tmp/apt.log'
ok "and what was there still runs" 'up && [ "$(program)" = /opt/hl2trx/hl2trx ]'
[ $bad = 0 ] && echo PASSED || { journalctl -u hl2trx --no-pager | tail -20; echo FAILED; }
T
cp "$deb" "$work/hl2trx.deb"; cp "$tgz" "$work/hl2trx.tar.gz"; cp "$here/install-linux.sh" "$work/"
one() {
    local tag; tag=hl2trx-debtest:$(echo "$1" | tr : -)
    docker build -q --build-arg BASE="$1" -t "$tag" - < "$work/Dockerfile" >/dev/null
    local c; c=$(docker run -d --rm --privileged --cgroupns=private --tmpfs /run -v "$work:/t:ro" "$tag")
    docker exec "$c" bash /t/inside.sh > "$work/$(echo "$1" | tr :/ --).log" 2>&1 || true
    docker kill "$c" >/dev/null
}
for i in "$@"; do one "$i" & done
wait
failed=0
for i in "$@"; do
    l=$work/$(echo "$i" | tr :/ --).log
    echo "== $i"; cat "$l"
    [ "$(tail -1 "$l")" = PASSED ] || failed=1
done
exit $failed
