#!/usr/bin/env bash
# Connect over Wi-Fi while the capture card uses the USB port.
#   android/adb-wifi.sh          discover via mDNS or try the previous address
#   android/adb-wifi.sh IP:PORT  use the address shown under Wireless debugging
# Pair once with adb pair IP:PORT. See android/README.md.
# Use ANDROID_SERIAL to select among multiple devices.
set -euo pipefail

: "${ANDROID_HOME:=${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
adb="$ANDROID_HOME/platform-tools/adb"
memo="$(cd "$(dirname "$0")" && pwd)/.adb-address"

online() { "$adb" devices | awk 'NR > 1 && $2 == "device" { print $1 }'; }

"$adb" start-server >/dev/null 2>&1
"$adb" reconnect offline >/dev/null 2>&1 || true

if [ $# -gt 0 ]; then
    "$adb" connect "$1"
    echo "$1" > "$memo"
fi

devices=$(online)
for _ in 1 2 3 4 5 6 7 8; do
    [ -n "$devices" ] && break
    for address in $("$adb" mdns services | awk -F'\t' '$2 ~ /_adb-tls-connect/ { print $3 }'); do
        "$adb" connect "$address" >/dev/null 2>&1 || true
    done
    devices=$(online)
    [ -n "$devices" ] && break
    if [ -f "$memo" ]; then
        "$adb" connect "$(cat "$memo")" >/dev/null 2>&1 || true
        devices=$(online)
    fi
    [ -n "$devices" ] || sleep 1
done

if [ -z "$devices" ]; then
    cat >&2 <<'EOF'
No device found. Check the following on your phone or tablet.
  - Use the same Wi-Fi network as the laptop.
  - Enable Wireless debugging in Developer options and keep the screen awake.
  - Complete adb pair first.
To supply the address directly, run android/adb-wifi.sh IP:PORT
EOF
    exit 1
fi

for serial in $devices; do
    model=$("$adb" -s "$serial" shell getprop ro.product.model | tr -d '\r')
    android=$("$adb" -s "$serial" shell getprop ro.build.version.release | tr -d '\r')
    # Wi-Fi can interfere with Bluetooth in the 2.4 GHz band.
    wifi=$("$adb" -s "$serial" shell dumpsys wifi 2>/dev/null | grep -m1 -o 'Frequency: [0-9]*MHz' || true)
    echo "Connected: $serial — $model, Android $android${wifi:+, Wi-Fi ${wifi#Frequency: }}"
done
