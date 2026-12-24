#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run only in the disposable Arch container with source and output mounts.
set -euo pipefail
[[ -f /input/PKGBUILD && -d /output && ( -e /.dockerenv || -e /run/.containerenv ) ]]
useradd --create-home builder
cd /home/builder
cp /input/PKGBUILD /input/orbit-*.tar .
as_builder() {
    runuser -u builder -- "$@"
}
as_builder makepkg --printsrcinfo > release.srcinfo
mapfile -t packages < <(awk '$1 ~ /^(make|check)?depends$/ {sub(/[<>=].*/, "", $3); print $3}' release.srcinfo | sort -u)
# Pacman installs by name. makepkg enforces the exact OpenCV bounds.
pacman -Syu --needed --noconfirm rust "${packages[@]}"
as_builder makepkg --cleanbuild --noconfirm
pkg=(orbit360-*-x86_64.pkg.tar.zst)
[[ ${#pkg[@]} == 1 && -f ${pkg[0]} ]]
as_builder src/orbit-*/scripts/check-arch-package.sh "${pkg[0]}"
install -m644 "${pkg[0]}" /output/
source_name="${pkg[0]%-x86_64.pkg.tar.zst}-source.tar.gz"
gzip -n -c /input/orbit-*.tar > "/output/$source_name"
cd /output
sha256sum "${pkg[0]}" "$source_name" > SHA256SUMS
sha256sum --check SHA256SUMS

# Rehearse the AUR recipe against the exact asset before the release goes live.
cd /home/builder
as_builder python3 src/orbit-*/scripts/prepare-aur.py "/output/${pkg[0]}" --output aur
install -m644 "/output/${pkg[0]}" aur/
(
    cd aur
    as_builder makepkg --noconfirm
)
as_builder src/orbit-*/scripts/check-arch-package.sh aur/orbit360-bin-*.pkg.tar.zst
install -Dm644 -t /output/aur/orbit360-bin aur/PKGBUILD aur/.SRCINFO
