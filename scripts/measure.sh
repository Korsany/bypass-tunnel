#!/usr/bin/env bash
# Stage 0 baseline. Phone on USB with adb debugging.
#   scripts/measure.sh size app.apk
#   scripts/measure.sh mem    (run with VPN off, idle, under load)
#   scripts/measure.sh idle   (VPN on; unplug USB when told to)
# PKG=dev.bypasstunnel.app.rust for the Rust build.
set -euo pipefail
PKG="${PKG:-dev.bypasstunnel.app}"
case "${1:-}" in
size)
    ls -l "$2" | awk '{print "apk bytes:", $5}'
    unzip -l "$2" | awk '$4 ~ /\.(so|dex)$/ {print $1, $4}'
    ;;
mem)
    adb shell dumpsys meminfo "$PKG" | grep -E 'TOTAL|Native Heap|Dalvik Heap|\.so mmap|Graphics'
    ;;
idle)
    adb shell dumpsys batterystats --reset >/dev/null
    echo "Unplug USB, turn the screen off, wait 30 minutes, plug back in, press Enter."
    read -r
    out="idle-$PKG-$(date +%Y%m%d-%H%M).txt"
    adb shell dumpsys batterystats --charged "$PKG" > "$out"
    grep -iE 'cpu|wake|Estimated power|Mobile network|Wifi network' "$out" | head -40
    echo "full report: $out"
    ;;
*)
    sed -n '2,7p' "$0"; exit 1 ;;
esac
