# Releasing Orbit for Omarchy

The [Arch release workflow](../.github/workflows/release.yml) builds an
unsigned x86_64 package and a matching source archive. A manual run produces a downloadable workflow
artifact. Only a pushed version tag can create a draft GitHub Release.
Publishing remains a manual decision.

## Rehearse a release

1. In GitHub Actions, select **Arch release → Run workflow** and choose the
   branch to test. Wait for both Ubuntu CI and the Arch package job.
2. Download and extract the **orbit-arch** artifact. Run
   `sha256sum --check SHA256SUMS` in the extracted folder.
3. On a clean Omarchy test machine, install the package with
   `sudo pacman -U ./orbit360-*.pkg.tar.zst`. Verify the launcher, opening camera
   files, playback with sound, seeking, export and device removal against
   the [Omarchy checklist](omarchy-release.md). Test an upgrade from the
   previous package when one exists.

## Prepare the tag

Keep the version in package.json, both root entries in package-lock.json,
src-tauri/tauri.conf.json, src-tauri/Cargo.toml and the orbit package in
src-tauri/Cargo.lock in sync. Use a version such as `0.1.0` or
`0.1.0-beta.1`. The workflow accepts numbered alpha, beta and rc builds.
It removes the hyphen for Arch pkgver and marks their drafts as prereleases.

Commit the version changes and verify the intended release commit. For
example, to trigger a draft for version 0.1.0 from that commit, run

```sh
git tag -a v0.1.0 -m "Orbit 0.1.0"
git push origin refs/tags/v0.1.0
```

The workflow packages the tagged source, independently of the commit pinned
for [local Arch builds](../packaging/arch/README.md). It regenerates the
source checksum and keeps the recipe's pkgrel. Review pkgrel and the OpenCV
version bounds before tagging. A mismatch with the Arch repositories stops
the build so incompatible binaries are not uploaded.

The draft job waits for both test jobs, downloads the package, verifies its
SHA-256 checksum and attaches the package, source archive and SHA256SUMS with generated
release notes. Only this job receives repository write permission. If draft
creation fails, check for an existing or partially uploaded draft before
retrying. Do not move an already published tag.

## Before publishing

Review the generated notes and add camera compatibility, installation
instructions and known limitations. Verify the exact draft assets on Omarchy.
Verify that the source archive for the tag is accessible to everyone who
receives the binaries. Check the packaged MPL 2.0 licence, source link and
third-party notices. The workflow does not sign packages or submit to the AUR.

## AUR handoff

The workflow also builds and tests `orbit360-bin` from the native package.
Find the candidate PKGBUILD and .SRCINFO in the Actions artifact under
`aur/orbit360-bin/`. Follow the [submission checklist](../packaging/aur/README.md)
after publishing the matching GitHub Release.
