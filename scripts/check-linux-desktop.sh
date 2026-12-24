#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Test the staged launcher and MIME registrations without touching user defaults.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
scripts/install-linux-desktop.sh "$root"
export XDG_DATA_HOME="$root/usr/share"
export XDG_CONFIG_HOME="$root/config"
apps="$XDG_DATA_HOME/applications"
desktop-file-validate "$apps/orbit360.desktop"
appstreamcli validate --no-net "$XDG_DATA_HOME/metainfo/com.jdeen.orbit.metainfo.xml"
update-mime-database "$XDG_DATA_HOME/mime"
update-desktop-database "$apps"
for size in 32 64 128 256 512; do
    test -s "$XDG_DATA_HOME/icons/hicolor/${size}x${size}/apps/orbit360.png"
done

check_registration() {
    local path="$root/$1" mime=$2
    printf 'sample' > "$path"
    LC_ALL=C gio info -a standard::content-type "$path" | grep -F "standard::content-type: $mime"
    grep -Fx "$mime=orbit360.desktop;" "$apps/mimeinfo.cache"
}
check_registration "Camera 01.INSP" image/x-insta360-insp
check_registration "Clip.InSv" video/x-insta360-insv
