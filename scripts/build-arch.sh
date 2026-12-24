#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Build the pinned local snapshot without including uncommitted files.
set -euo pipefail
cd "$(dirname "$0")/.."
recipe=packaging/arch/PKGBUILD
revision=$(sed -n 's/^_commit=//p' "$recipe")
version=$(sed -n 's/^pkgver=//p' "$recipe")
mkdir -p dist/arch
work=$(mktemp -d "$PWD/dist/arch/.build.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export PKGDEST="$PWD/dist/arch"
cp "$recipe" "$work/"
git archive --prefix="orbit-$version/" "$revision" > "$work/orbit-$version.tar"
(
    cd "$work"
    makepkg "$@"
)
