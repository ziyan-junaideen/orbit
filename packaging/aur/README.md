# Orbit on the Arch User Repository

Use `orbit360-bin` for the prebuilt application. Its package provides
`orbit360` and conflicts with the native `orbit360` package because both
install the same files. The unrelated AUR packages
[orbit](https://aur.archlinux.org/packages/orbit) and
[orbit-bin](https://aur.archlinux.org/packages/orbit-bin) already install
`/usr/bin/orbit`. Never replace those packages or install an alias there.

If you installed an earlier local test package named `orbit`, inspect
`pacman -Qi orbit` first. Only remove that package if it is the old 360°
media viewer. Its CLI tools and AppStream files overlap the new package.

## Generate and test

The release workflow builds the native package first, then generates the AUR
recipe from that exact archive and SHA256SUMS. It tests both packages before
creating a draft. Download the **orbit-arch** Actions artifact from the
release run. Its `aur/orbit360-bin/` directory contains the two submission
files. Include the hidden `.SRCINFO` when copying them.

To regenerate locally on Arch, place the release binary and its SHA256SUMS
in the same directory. For example, from the repository root run

```sh
python3 scripts/prepare-aur.py dist/arch/orbit360-0.1.0-1-x86_64.pkg.tar.zst
```

This writes `dist/aur/orbit360-bin/{PKGBUILD,.SRCINFO}`. A locally built
package will usually have a different checksum from the GitHub build.
Always use the published bytes for the final recipe. Verify the release
provenance separately from the checksum.

## Before submitting

1. Publish the matching GitHub Release, including the source archive. Confirm
   the AUR name is still available and review the maintainer details.
2. From a clean directory containing just the two generated files, run
   `makepkg --verifysource` with an empty source cache to confirm the public
   URL and checksum. Then run `makepkg --syncdeps` as a regular user.
3. Compare `makepkg --printsrcinfo` with `.SRCINFO`, run `namcap` on the
   recipe and package, then test installation on Omarchy. Confirm the Orbit
   launcher opens camera files through `orbit360`.
4. Submit only PKGBUILD and .SRCINFO to the AUR package repository using
   the maintainer's account. Follow the [AUR submission guidelines](https://wiki.archlinux.org/title/AUR_submission_guidelines).
   No workflow here publishes to the AUR.
