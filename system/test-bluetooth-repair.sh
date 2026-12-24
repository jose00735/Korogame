#!/usr/bin/env bash
# Tests bluetooth-repair on pretended USB devices.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"; T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail() { echo "FAILED: $1"; cat "$T/out"; exit 1; }
make() { # a computer whose adapter on port 5 of bus 3 is lost. $1: what else hangs on that USB controller
    rm -rf "$T/sys"; local pci="$T/sys/devices/pci/0000:09:00.3" drv="$T/sys/bus/pci/drivers/xhci_hcd"
    mkdir -p "$pci/usb3/3-0:1.0/usb3-port5" "$pci/usb4" "$drv" "$T/sys/bus/usb/devices" "$T/sys/class/bluetooth"
    echo 09 | tee "$pci/usb3/bDeviceClass" >"$pci/usb4/bDeviceClass"; ln -s "$drv" "$pci/driver"
    ln -s "$pci/usb3" "$T/sys/bus/usb/devices/usb3"
    : >"$pci/usb3/3-0:1.0/usb3-port5/disable"; : >"$drv/bind"; : >"$drv/unbind"
    printf '%s\n' "usb 3-5: device descriptor read/64, error -71" "usb usb3-port5: unable to enumerate USB device" "input: Keyboard" >"$T/sys/log"
    [ -z "$1" ] || { mkdir -p "$pci/usb3/3-1"; echo "$1" >"$pci/usb3/3-1/bDeviceClass"; }
}
run() { KOROGAME_TEST_SYS="$T/sys" bash "$here/bluetooth-repair" >"$T/out" 2>&1; }
make ""; run && fail "no adapter must be an error"
grep -q 'usb3-port5/disable: 0' "$T/out" || fail "the port is switched"
[ "$(cat "$T/sys/bus/pci/drivers/xhci_hcd/bind")" = 0000:09:00.3 ] || fail "the controller is started again"
make 00; run && fail "still no adapter"
[ ! -s "$T/sys/bus/pci/drivers/xhci_hcd/unbind" ] || fail "never with a keyboard on it"
make ""; mkdir "$T/sys/class/bluetooth/hci0"; mkdir -p "$T/sys/bus/usb/devices/3-5"; cd "$T/sys/bus/usb/devices/3-5"
echo e0 >bDeviceClass; echo 01 >bDeviceSubClass; echo 01 >bDeviceProtocol; echo 1 >authorized; cd /
run || fail "with an adapter"; grep -q 'systemctl restart bluetooth.service' "$T/out" || fail "Bluetooth starts again"
grep -q 'authorized: 0' "$T/out" && [ ! -s "$T/sys/bus/pci/drivers/xhci_hcd/unbind" ] || fail "only the adapter is touched"
echo "bluetooth-repair: all good"
P="$T/sys/module/hid_xpadneo/parameters/ff_connect_notify"; C="$T/etc/modprobe.d/korogame-rumble.conf"
rumble() { KOROGAME_TEST_ROOT="$T" bash "$here/welcome-rumble" "$@" >"$T/out" 2>&1; }
rumble off || fail "without the driver"; grep -q '^options hid_xpadneo ff_connect_notify=0$' "$C" || fail "kept for the next start"
[ ! -e "$P" ] || fail "nothing is made up"
mkdir -p "${P%/*}"; echo Y >"$P"; rumble off; [ "$(cat "$P")" = 0 ] || fail "off at once"
rumble on; [ "$(cat "$P")" = 1 ] && [ ! -e "$C" ] || fail "on again"
rumble ../x && fail "only on and off"; rumble && fail "never without a word"
echo "welcome-rumble: all good"
