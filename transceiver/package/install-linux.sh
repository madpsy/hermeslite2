#!/bin/sh
# Installs hl2trx on Linux as a systemd service, or updates it: run it again at any time. It only changes what isn't
# as it should be, so a second run with nothing new does nothing; a new release (or a changed service file) is put
# in place and the service restarted.
#
#   curl -fsSL https://raw.githubusercontent.com/madpsy/hermeslite2/main/transceiver/package/install-linux.sh | sudo sh
#   curl -fsSL .../install-linux.sh | sudo sh -s -- --version v0.6.1     (options, piped)
#   sudo sh install-linux.sh [options]
#
# Options:
#   --version TAG    a release (v0.6.1); default the latest
#   --from PATH      install this instead of downloading: a release archive (.tar.gz), its folder, or the binary
#   --user NAME      run as this user (default hl2trx, made if missing; a desktop user for their sound server)
#   --data DIR       the database and everything kept beside it (default /var/lib/hl2trx)
#   --prefix DIR     where the program goes (default /opt/hl2trx)
#   --no-start       install or update without starting or restarting it
#   --uninstall      stop it and take the service and program away (the data stays)
#
# The server's options are in /etc/default/hl2trx (HL2TRX_ARGS), made the first time and never overwritten: edit it,
# then `sudo systemctl restart hl2trx`. The previous program is kept as hl2trx.prev beside it, for going back.
#
# Other computers sign in with the remote-access password: one is made if none is set, and it's shown each time this
# runs. The server answers for hl2trx.local on the network (HL2TRX_MDNS in the options: another name, or off).
set -eu

REPO=madpsy/hermeslite2
NAME=hl2trx
user=hl2trx
data=/var/lib/hl2trx
prefix=/opt/hl2trx
version=latest
from=
start=1
uninstall=0
package=
unit=/etc/systemd/system/$NAME.service
envfile=/etc/default/$NAME
udevrule=/etc/udev/rules.d/70-$NAME-controllers.rules

say() { printf '%s\n' "$*"; }
die() { printf 'hl2trx install: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case $1 in
        --version) version=${2:?--version needs a tag}; shift 2 ;;
        --from) from=${2:?--from needs a path}; shift 2 ;;
        --user) user=${2:?--user needs a name}; shift 2 ;;
        --data) data=${2:?--data needs a folder}; shift 2 ;;
        --prefix) prefix=${2:?--prefix needs a folder}; shift 2 ;;
        --no-start) start=0; shift ;;
        --uninstall) uninstall=1; shift ;;
        --package) package=${2:?--package needs a folder}; shift 2 ;; # (build-deb.sh: only write the files there)
        -h | --help) sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $1 (--help lists them)" ;;
    esac
done

# --- the files it writes (the .deb has the same: build-deb.sh takes them from here, with --package) ---------------
udev_text() {
    cat <<EOF
# hl2trx: the Expert Electronics E-Coder panel, the Icom RC-28 and the ELAD TM-2, for the service's user (install-linux.sh writes this)
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="1fc9", ATTRS{idProduct}=="0003", MODE="0660", GROUP="$group"
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0c26", ATTRS{idProduct}=="001e", MODE="0660", GROUP="$group"
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="1721", ATTRS{idProduct}=="0614", MODE="0660", GROUP="$group"
EOF
}
options_text() {
    cat <<'EOF'
# hl2trx's options (see its README, or `hl2trx --help`); the database is given by the service (--db).
# After a change: sudo systemctl restart hl2trx
#
# --https 0.0.0.0:8443   the page for other computers (https://this-computer:8443); any port, 443 too
# --listen 127.0.0.1:8073  plain http (no microphone in browsers but on this computer); 0.0.0.0:80 for the network
# --radio 192.168.1.67   a radio discovery doesn't reach (repeat for several)
# --no-local-trust       nobody is trusted as the operator, this computer included: everyone signs in. For a reverse
#                        proxy here that doesn't pass X-Forwarded-For (nginx's own settings don't), which would make
#                        every visitor look local. The password then goes in HL2TRX_TOKEN, below.
HL2TRX_ARGS="--https 0.0.0.0:8443"
#
# The remote-access password, instead of the one kept in the database (this file is root's alone):
# HL2TRX_TOKEN=
#
# The name it answers for on the network, as NAME.local (https://hl2trx.local:8443); off for none:
# HL2TRX_MDNS=hl2trx
EOF
}
unit_text() { # unit_text COMMENT
    # (home folders hidden from it, unless its data is in one or it is a login user's, with their sound server)
    protect_home=true
    case $data in /home/* | /root/*) protect_home=false ;; esac
    [ "$desktop" = 0 ] || protect_home=false
    sound=""
    if [ "$desktop" = 1 ]; then
        sound="# (sound through $user's own sound server, whose socket is in their runtime folder)
Environment=XDG_RUNTIME_DIR=/run/user/$uid
"
    fi
    after_user=""
    [ "$desktop" = 0 ] || after_user=" user@$uid.service"
    groups_line=""
    [ -z "$groups" ] || groups_line="# (serial ports: amplifiers, tuners; the computer's sound devices)
SupplementaryGroups=$groups
"
    cat <<EOF
$1
[Unit]
Description=hl2trx, the Hermes-Lite 2 transceiver server
Documentation=https://github.com/$REPO
Wants=network-online.target$after_user
After=network-online.target$after_user

[Service]
Type=simple
User=$user
Group=$group
${groups_line}WorkingDirectory=$data
Environment=HOME=$env_home NO_COLOR=1
# (the name it answers for on the network, hl2trx.local: HL2TRX_MDNS in $envfile changes it, or off)
Environment=HL2TRX_MDNS=hl2trx
${sound}EnvironmentFile=-$envfile
ExecStart=$bin --db $data/hl2trx.db --no-open \$HL2TRX_ARGS
Restart=on-failure
RestartSec=5
# (it lets the radio and an amplifier go as it stops)
KillSignal=SIGTERM
TimeoutStopSec=20
# (ports below 1024 too, such as --https 0.0.0.0:443, without root; nothing else)
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=full
ProtectHome=$protect_home
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF
}

if [ -n "$package" ]; then
    # (as the package installs it: the service's own user, on Debian and its kind)
    bin=/usr/bin/$NAME group=$user uid=0 env_home=$data desktop=0 groups="dialout audio"
    udev_text | sed 's/ (install-linux.sh writes this)//' > "$package/udev"
    options_text > "$package/options"
    unit_text "# From the hl2trx package. Options go in $envfile; changes to this file: sudo systemctl edit $NAME" > "$package/unit"
    exit 0
fi

[ "$(id -u)" = 0 ] || die "run it as root (sudo sh $0 ...)"
command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ] || die "this needs systemd, and it isn't running here"
bin=$prefix/$NAME

if [ "$(dpkg-query -W -f '${Status}' $NAME 2>/dev/null || true)" = "install ok installed" ]; then
    [ "$uninstall" = 0 ] || die "hl2trx was installed from its .deb package: sudo apt remove $NAME"
    die "hl2trx is installed from its .deb package: to update it, install the newer hl2trx-server-linux-*.deb the same way"
fi

if [ "$uninstall" = 1 ]; then
    systemctl disable --now "$NAME" 2>/dev/null || true
    rm -f "$unit"
    systemctl daemon-reload
    if [ -f "$udevrule" ]; then
        rm -f "$udevrule"
        command -v udevadm >/dev/null 2>&1 && udevadm control --reload 2>/dev/null || true
    fi
    rm -f "$bin" "$bin.prev" "$bin.new"
    rmdir "$prefix" 2>/dev/null || true
    say "hl2trx uninstalled. Kept: the data in $data, the options in $envfile, and the user $user."
    exit 0
fi

# --- the program: downloaded (checked against the release's SHA256SUMS) or given ----------------------------------
case $(uname -m) in
    x86_64 | amd64) arch=linux-x86_64 ;;
    aarch64 | arm64) arch=linux-arm64 ;;
    *) die "no hl2trx build for $(uname -m) (there are x86_64 and arm64)" ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fetch() { # url file
    if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then wget -q -O "$2" "$1"
    else die "needs curl or wget to download"; fi
}

if [ -n "$from" ]; then
    if [ -d "$from" ]; then cp "$from/$NAME" "$tmp/$NAME" 2>/dev/null || die "no $NAME in $from"
    elif [ "${from%.tar.gz}" != "$from" ]; then
        tar -xzf "$from" -C "$tmp" || die "can't unpack $from"
        found=$(find "$tmp" -type f -name "$NAME" | head -n 1)
        [ -n "$found" ] || die "no $NAME in $from"
        [ "$found" = "$tmp/$NAME" ] || mv "$found" "$tmp/$NAME"
    elif [ -f "$from" ]; then cp "$from" "$tmp/$NAME"
    else die "$from: no such file or folder"; fi
    got="$from"
else
    if [ "$version" = latest ]; then base=https://github.com/$REPO/releases/latest/download
    else base=https://github.com/$REPO/releases/download/$version; fi
    asset=$NAME-$arch.tar.gz
    say "Downloading $asset ($version) ..."
    fetch "$base/$asset" "$tmp/$asset" || die "can't download $base/$asset"
    if fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" 2>/dev/null; then
        want=$(awk -v a="$asset" '$2 == a || $2 == "*" a { print $1 }' "$tmp/SHA256SUMS")
        [ -n "$want" ] || die "$asset isn't in the release's SHA256SUMS"
        [ "$(sha256sum "$tmp/$asset" | cut -d' ' -f1)" = "$want" ] || die "$asset doesn't match its SHA256SUMS: not installed"
    else
        say "(the release has no SHA256SUMS: not checked)"
    fi
    tar -xzf "$tmp/$asset" -C "$tmp"
    found=$(find "$tmp" -type f -name "$NAME" | head -n 1)
    [ -n "$found" ] || die "no $NAME in $asset"
    [ "$found" = "$tmp/$NAME" ] || mv "$found" "$tmp/$NAME"
    got="$asset ($version)"
fi
chmod 755 "$tmp/$NAME"

# (it runs here, or says what's missing: ALSA's library, installed if the package manager is one we know)
if ! "$tmp/$NAME" --version >/dev/null 2>&1; then
    if ldd "$tmp/$NAME" 2>/dev/null | grep -q 'libasound.*not found'; then
        say "Installing ALSA's library (libasound) ..."
        if command -v apt-get >/dev/null 2>&1; then
            apt-get install -y -q libasound2t64 >/dev/null 2>&1 || apt-get install -y -q libasound2 >/dev/null 2>&1 ||
                { apt-get update -q >/dev/null 2>&1 && { apt-get install -y -q libasound2t64 >/dev/null 2>&1 || apt-get install -y -q libasound2 >/dev/null; }; }
        elif command -v dnf >/dev/null 2>&1; then dnf install -y -q alsa-lib
        elif command -v pacman >/dev/null 2>&1; then pacman -S --noconfirm --needed alsa-lib
        elif command -v zypper >/dev/null 2>&1; then zypper -q -n install libasound2
        fi
    fi
    "$tmp/$NAME" --version >/dev/null 2>&1 || {
        ldd "$tmp/$NAME" 2>&1 | grep 'not found' >&2 || true
        die "the program doesn't run on this system (above: what it lacks)"
    }
fi
newver=$("$tmp/$NAME" --version | awk '{ print $NF }')

# --- the user, its groups, the data folder ------------------------------------------------------------------------
if ! id "$user" >/dev/null 2>&1; then
    nologin=$(command -v nologin || echo /usr/sbin/nologin)
    useradd --system --user-group --home-dir "$data" --no-create-home --shell "$nologin" "$user"
    say "Made the user $user."
fi
group=$(id -gn "$user")
uid=$(id -u "$user")
home=$(getent passwd "$user" | cut -d: -f6)

# Serial ports (amplifiers, tuners) and the computer's own sound devices: the groups that own them, given to the
# service (SupplementaryGroups), not added to the account. Serial: dialout (Debian, Ubuntu, Raspberry Pi OS, Fedora,
# openSUSE), uucp on Arch. Sound: audio, for ALSA's devices directly.
groups=""
for g in dialout audio; do getent group "$g" >/dev/null && groups="$groups $g"; done
getent group dialout >/dev/null || { getent group uucp >/dev/null && groups="$groups uucp"; }
groups=${groups# }

# Controllers plugged into this computer: the E-Coder panel (USB HID 1fc9:0003), the Icom RC-28 (0c26:001e) and the
# ELAD TM-2 (1721:0614) read and written by the service's user through /dev/hidraw*, which is root's alone otherwise:
# a udev rule gives its group their devices (written only when it differs, then applied to those plugged in now).
# MIDI controllers need only the audio group (above).
rule=$(udev_text)
if [ "$(cat "$udevrule" 2>/dev/null || true)" != "$rule" ]; then
    printf '%s\n' "$rule" > "$udevrule"
    if command -v udevadm >/dev/null 2>&1; then
        udevadm control --reload 2>/dev/null || true
        udevadm trigger --action=change --subsystem-match=hidraw 2>/dev/null || true
    fi
    say "Added $udevrule: an E-Coder panel, RC-28 or TM-2 plugged in here is usable by $user (group $group)."
fi

# A login user's own sound server (PipeWire, PulseAudio): a desktop's sound devices are its, and a program reaches
# them through it, by the user's runtime folder. So for a login user (not the service's own), the service is given
# that folder and starts after the user's session manager, which lingering keeps running from boot without a login.
# The service's own user has no sound server: ALSA's devices directly (fine where nothing else holds them: a
# computer without a desktop).
desktop=0
if [ "$uid" -ge 1000 ] && { command -v pipewire >/dev/null 2>&1 || command -v pulseaudio >/dev/null 2>&1; }; then
    desktop=1
    if command -v loginctl >/dev/null 2>&1 && [ "$(loginctl show-user "$user" -p Linger --value 2>/dev/null)" != yes ]; then
        loginctl enable-linger "$user"
        say "Lingering on for $user (their session manager, and so their sound server, runs from boot)."
    fi
elif [ "$uid" -lt 1000 ]; then
    for p in $(pgrep -x 'pipewire|pulseaudio' 2>/dev/null || true); do
        who=$(ps -o user= -p "$p" 2>/dev/null | tr -d ' ')
        [ -n "$who" ] && [ "$who" != "$user" ] || continue
        say "Note: $who's sound server is running here: the computer's sound devices are its, and $user can't reach"
        say "  them (pages' audio is unaffected). For those devices, install it as that user: --user $who"
        break
    done
fi

# Programs that take serial ports from under it: ModemManager probes each new port with modem commands (an
# amplifier on it sees them), and brltty (Ubuntu) claims some USB serial adapters (CH340) as braille displays.
if systemctl is-active --quiet ModemManager 2>/dev/null; then
    say "Note: ModemManager is running, and probes new serial ports (an amplifier's too). Without a modem here:"
    say "  sudo systemctl disable --now ModemManager"
fi
if systemctl is-active --quiet brltty 2>/dev/null || systemctl is-active --quiet 'brltty-udev' 2>/dev/null; then
    say "Note: brltty is running, and claims some USB serial adapters (CH340) as braille displays. Without one:"
    say "  sudo systemctl disable --now brltty-udev brltty"
fi
if [ ! -d "$data" ]; then
    install -d -m 750 -o "$user" -g "$group" "$data"
    say "Made $data."
elif [ "$(stat -c %U "$data")" != "$user" ]; then
    die "$data belongs to $(stat -c %U "$data"), not $user: pass --user $(stat -c %U "$data"), or another --data"
fi

# --- another hl2trx running outside the service would hold the ports ----------------------------------------------
main=$(systemctl show -p MainPID --value "$NAME" 2>/dev/null || echo 0)
for p in $(pgrep -x "$NAME" 2>/dev/null || true); do
    [ "$p" = "$main" ] && continue
    die "hl2trx is already running (pid $p), not as this service: stop it first (kill $p), then run this again"
done

# --- the program in place (atomically; the one before kept) -------------------------------------------------------
changed=0
install -d -m 755 "$prefix"
if [ -f "$bin" ] && cmp -s "$tmp/$NAME" "$bin"; then
    say "hl2trx $newver is installed already."
else
    oldver=$([ -x "$bin" ] && "$bin" --version 2>/dev/null | awk '{ print $NF }' || true)
    cp "$tmp/$NAME" "$bin.new"
    chmod 755 "$bin.new"
    [ -f "$bin" ] && cp -p "$bin" "$bin.prev"
    mv -f "$bin.new" "$bin"
    changed=1
    if [ -n "$oldver" ]; then say "Updated hl2trx $oldver to $newver, from $got."
    else say "Installed hl2trx $newver, from $got."; fi
fi

# --- its options (made once: yours from then on) ------------------------------------------------------------------
if [ ! -f "$envfile" ]; then
    install -d -m 755 "$(dirname "$envfile")"
    options_text > "$envfile"
    changed=1
    say "Made $envfile (the server's options)."
fi
# (root's alone: it may hold the password)
if [ "$(stat -c %a "$envfile")" != 600 ]; then
    chmod 600 "$envfile"
    say "Made $envfile readable by root only."
fi

# --- the remote-access password: one made if none is set, and shown --------------------------------------------
if [ "$uid" -lt 1000 ]; then env_home=$data; else env_home=$home; fi
as_user() { # the program as the service's user (the files it makes beside the database stay theirs)
    if command -v runuser >/dev/null 2>&1; then runuser -u "$user" -- env HOME="$env_home" NO_COLOR=1 RUST_LOG=warn "$@"
    else setpriv --reuid "$uid" --regid "$(id -g "$user")" --init-groups -- env HOME="$env_home" NO_COLOR=1 RUST_LOG=warn "$@"; fi
}
# The one in use, as the service has it (HL2TRX_TOKEN or --token in the options, else the database's): exit 3 for none
# (anything else that isn't 0, a mistake in the options among them, is no answer: no password is made then). With
# "say": what it says of it instead (that it's weak).
password() {
    (
        HL2TRX_ARGS=""
        set -a
        # shellcheck disable=SC1090
        . "$envfile"
        set +a
        # shellcheck disable=SC2086
        if [ "${1:-}" = say ]; then as_user "$bin" --db "$data/hl2trx.db" $HL2TRX_ARGS --show-password 2>&1 >/dev/null | grep "it's weak"
        else as_user "$bin" --db "$data/hl2trx.db" $HL2TRX_ARGS --show-password 2>/dev/null; fi
    )
}
pw_made=0
pw=$(password) && pw_status=0 || pw_status=$?
if [ "$pw_status" = 3 ]; then
    # (set with the server stopped: it keeps its settings in memory and would write them back over it)
    was_up=0
    if systemctl is-active --quiet "$NAME"; then
        was_up=1
        say "Stopping hl2trx to set a password ..."
        systemctl stop "$NAME"
    fi
    as_user "$bin" --db "$data/hl2trx.db" --set-password auto >/dev/null || die "couldn't set a password (sudo -u $user $bin --db $data/hl2trx.db --set-password auto says why)"
    pw=$(password) || die "a password was set, but it can't be read back"
    pw_made=1
    changed=1
    [ "$start" = 1 ] || [ "$was_up" = 0 ] || systemctl start "$NAME"
elif [ "$pw_status" != 0 ]; then
    say "Note: the password couldn't be read (sudo -u $user $bin --db $data/hl2trx.db --show-password says why): none made."
    pw=""
fi
show_password() {
    [ -n "$pw" ] || return 0
    if [ "$pw_made" = 1 ]; then say "  password (new, for other computers): $pw"
    else say "  password (for other computers): $pw"; fi
    weak=$(password say || true)
    [ -z "$weak" ] || say "    $weak"
    if pw_in_options; then say "    (it's HL2TRX_TOKEN or --token in $envfile: change it there)"
    else say "    (another: sudo systemctl stop $NAME && sudo -u $user $bin --db $data/hl2trx.db --set-password && sudo systemctl start $NAME)"; fi
}
pw_in_options() {
    (
        HL2TRX_ARGS="" HL2TRX_TOKEN=""
        # shellcheck disable=SC1090
        . "$envfile"
        [ -n "$HL2TRX_TOKEN" ] || case " $HL2TRX_ARGS " in *" --token"*) true ;; *) false ;; esac
    )
}

# --- the service --------------------------------------------------------------------------------------------------
unit_text "# Made by install-linux.sh, which writes it again when it runs: options go in $envfile." > "$tmp/unit"
if ! cmp -s "$tmp/unit" "$unit" 2>/dev/null; then
    install -m 644 "$tmp/unit" "$unit"
    systemctl daemon-reload
    changed=1
    say "Wrote $unit."
fi
systemctl is-enabled --quiet "$NAME" 2>/dev/null || { systemctl enable --quiet "$NAME"; say "Enabled the service (it starts with the computer)."; }

if [ "$start" = 0 ]; then
    say "Not started (--no-start): sudo systemctl restart $NAME"
    show_password
    exit 0
fi
if [ "$changed" = 1 ] || ! systemctl is-active --quiet "$NAME"; then
    if systemctl is-active --quiet "$NAME"; then say "Restarting hl2trx ..."; else say "Starting hl2trx ..."; fi
    since=$(date '+%Y-%m-%d %H:%M:%S')
    systemctl restart "$NAME"
    # (up: listening, or it gave up)
    i=0
    while [ $i -lt 30 ]; do
        systemctl is-active --quiet "$NAME" || break
        journalctl -u "$NAME" --since "$since" -o cat 2>/dev/null | grep -q 'serving http' && break
        sleep 1
        i=$((i + 1))
    done
    if ! systemctl is-active --quiet "$NAME"; then
        journalctl -u "$NAME" -n 20 --no-pager -o cat >&2 || true
        die "the service didn't stay up (its log above; all of it: journalctl -u $NAME)"
    fi
else
    say "Nothing to do: hl2trx $newver is running."
fi

say ""
say "hl2trx $newver: running as the service $NAME (user $user)."
# (where it's serving, and the name it answers for on the network, as its log said when it started)
inv=$(systemctl show -p InvocationID --value "$NAME" 2>/dev/null || true)
if [ -n "$inv" ]; then started=$(journalctl -b -o cat _SYSTEMD_INVOCATION_ID="$inv" 2>/dev/null || true)
else started=$(journalctl -u "$NAME" -b -o cat 2>/dev/null | tail -n 200 || true); fi
printf '%s\n' "$started" | grep -E 'hl2trx: serving' | tail -n 2 | sed 's/^.*INFO hl2trx: /  /' || true
printf '%s\n' "$started" | grep -E 'mdns: (answering|another|.*not announced)' | sed 's/^.*mdns: /  /' || true
show_password
say "  data: $data   options: $envfile   log: journalctl -u $NAME -f"
say "  update: run this again   back to the one before: sudo cp $bin.prev $bin && sudo systemctl restart $NAME"
