
# The controllers' rules (70-hl2trx-client.rules), for those plugged in now too
if hash udevadm 2>/dev/null; then
    udevadm control --reload >/dev/null 2>&1 || true
    udevadm trigger --subsystem-match=hidraw >/dev/null 2>&1 || true
fi
