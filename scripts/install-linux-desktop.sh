#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Stage desktop resources in a package root. Cache updates belong to the package manager.
set -euo pipefail
root=${1:?Usage: install-linux-desktop.sh PACKAGE_ROOT}
root=$(realpath -m -- "$root")
share="$root/usr/share"
cd "$(dirname "$0")/.."
install -Dm644 packaging/linux/orbit360.desktop "$share/applications/orbit360.desktop"
install -Dm644 packaging/linux/com.jdeen.orbit.xml "$share/mime/packages/com.jdeen.orbit.xml"
install -Dm644 packaging/linux/com.jdeen.orbit.metainfo.xml "$share/metainfo/com.jdeen.orbit.metainfo.xml"
for size in 32 64 128 256 512; do
    case $size in
        256) icon=128x128@2x ;;
        512) icon=icon ;;
        *) icon="${size}x${size}" ;;
    esac
    install -Dm644 "src-tauri/icons/$icon.png" "$share/icons/hicolor/${size}x${size}/apps/orbit360.png"
done
