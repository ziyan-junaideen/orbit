#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Usage: check-arch-package.sh ORBIT_PACKAGE [TRUSTED_LOCAL_DEPENDENCY ...]
# Exercise transactions against a copy of the host package database. Host
# libraries remain available, so this complements a clean-machine test.
set -euo pipefail
package=$(realpath "${1:?Pass the Orbit package followed by any missing dependency archives}")
shift
name=$(pacman -Qpq "$package")
[[ $name == orbit360 || $name == orbit360-bin ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root="$work/root"
mkdir -p "$root/var/lib/pacman" "$root/var/log" "$root/var/cache/pacman/pkg"
cp -r /var/lib/pacman/local "$root/var/lib/pacman/"
printf '[options]\nArchitecture = auto\nLocalFileSigLevel = Optional\n' > "$work/pacman.conf"
sandbox_pacman() {
    fakeroot pacman --config "$work/pacman.conf" --root "$root" --noconfirm "$@"
}
if (( $# )); then sandbox_pacman -U "$@"; fi
sandbox_pacman -U "$package"
sandbox_pacman -Qk "$name"
for notice in LICENSE THIRD_PARTY_NOTICES.md DEPENDENCIES.txt SOURCE.txt; do
    test -s "$root/usr/share/licenses/orbit360/$notice"
done
grep -q "Mozilla Public License Version 2.0" "$root/usr/share/licenses/orbit360/LICENSE"
sandbox_pacman -Qlq "$name" > "$work/files"
export XDG_DATA_HOME="$root/usr/share" XDG_CONFIG_HOME="$work/config"
export LD_LIBRARY_PATH="$root/usr/lib"
export GST_PLUGIN_PATH="$root/usr/lib/gstreamer-1.0" GST_REGISTRY="$work/registry"
test ! -e "$root/usr/bin/orbit"
grep -Fx "Exec=orbit360 %f" "$XDG_DATA_HOME/applications/orbit360.desktop"
for bin in orbit360 orbit-clock orbit-stitch orbit-video; do
    file="$root/usr/bin/$bin"
    test -x "$file"
    links=$(LC_ALL=C ldd "$file")
    if [[ $links == *"not found"* ]]; then echo "$links" >&2; exit 1; fi
done
"$root/usr/bin/orbit-clock" --version
"$root/usr/bin/orbit-stitch" --version
"$root/usr/bin/orbit-video" --version
for size in 32 64 128 256 512; do
    test -s "$XDG_DATA_HOME/icons/hicolor/${size}x${size}/apps/orbit360.png"
done
desktop-file-validate "$XDG_DATA_HOME/applications/orbit360.desktop"
appstreamcli validate --no-net "$XDG_DATA_HOME/metainfo/com.jdeen.orbit.metainfo.xml"
update-desktop-database "$XDG_DATA_HOME/applications"
update-mime-database "$XDG_DATA_HOME/mime"
for type in image/x-insta360-insp video/x-insta360-insv; do
    grep -Fx "$type=orbit360.desktop;" "$XDG_DATA_HOME/applications/mimeinfo.cache"
done
"$(dirname "$0")/check-linux-media.sh"
sandbox_pacman -R "$name"
while IFS= read -r path; do
    [[ $path == */ || ( ! -e $path && ! -L $path ) ]] || { echo "Left behind: $path" >&2; exit 1; }
done < "$work/files"
echo 'Orbit package installation and removal passed.'
