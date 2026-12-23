#!/usr/bin/env bash
# Build the pinned local snapshot without including uncommitted files.
set -euo pipefail
cd "$(dirname "$0")/.."
recipe=packaging/arch/PKGBUILD
revision=$(sed -n 's/^_commit=//p' "$recipe")
version=$(sed -n 's/^pkgver=//p' "$recipe")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p dist/arch
export PKGDEST="$PWD/dist/arch"
cp "$recipe" "$work/"
git archive --prefix="orbit-$version/" "$revision" > "$work/orbit-$version.tar"
(
    cd "$work"
    makepkg "$@"
)
