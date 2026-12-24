# Updating Orbit and releasing for Omarchy

An Orbit commit, a GitHub release and an Omarchy package update are separate steps. A push to a branch runs CI. Only a pushed version tag triggers a draft release. Installed copies continue to run the version the user installed.

## Decide what needs updating

| Change | In Orbit | In Omarchy |
| --- | --- | --- |
| UI, application code or tests on a development branch | Test and commit. Group related changes into a release when ready. | Leave the published package alone. |
| Documentation or screenshots only | Update the documentation. Label unreleased features if the installation instructions still point to an older build. | No package update needed. |
| New stable version available on GitHub | Verify the published assets and update the installation instructions. | Follow the [Omarchy handoff](#omarchy-handoff) below. |
| Packaging fix for the same upstream version | Identify which recipe needs the fix. Keep published assets immutable. | For an Omarchy recipe change, increase its `pkgrel` and rebuild. |
| New runtime library, OpenCV ABI, executable, MIME type or installation path | Update the dependencies, desktop resources and package tests as needed. | Review the recipe and upgrade impact before shipping the affected release. |

For example, the new start screen, thumbnail grid and resizable library can ship together as **v0.2.0**. This is a suggested feature release. A small bug fix to v0.1.0 could instead ship as v0.1.1. Neither requires a separate Omarchy PR for every commit.

## 1. Check a change before merging

From the Orbit repository root, run `npm ci` on a fresh checkout or after dependency changes. Then run the relevant checks.

```sh
npm run check
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo test --locked --manifest-path src-tauri/Cargo.toml
python3 scripts/dependency-notices.py
scripts/check-linux-desktop.sh
scripts/check-linux-media.sh
```

On Omarchy, run `npm run tauri dev` to test the working tree. The installed `orbit360` command and the launcher still open the installed package.

- For library changes, open a folder from the start screen, change sources, navigate breadcrumbs, switch between list and grid, select with the keyboard and resize the library. Restart and check the saved view preference.
- Verify photo and video previews, export, cancellation and camera removal when those paths change. The two [physical camera tests](../README.md#development) are opt-in.
- Refresh the README and screenshot when the visible workflow changes. Use sample media without personal information.
- Review `git status` and the diff. Commit the intended changes, push the branch and check CI. Do not tag every commit.

## 2. Prepare and rehearse a release

1. Review the changes since the last published tag with `git log --oneline v0.1.0..HEAD`, substituting the current release tag. Decide the next version and summarize user-visible changes, camera support and known limitations.
2. Set the same version, without the leading `v`, in `package.json`, both root entries in `package-lock.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and the Orbit entry in `src-tauri/Cargo.lock`. Review the lockfile diffs for unrelated updates.
3. Review `packaging/arch/PKGBUILD`. Reset `pkgrel` to 1 for a new version. The [local build script](../packaging/arch/README.md) builds its pinned commit. Update the snapshot, checksum and `.SRCINFO` if refreshing that build. The [GitHub workflow](../.github/workflows/release.yml) generates a temporary recipe from the checked-out commit and uses the recipe's `pkgrel`.
4. Commit and push the release candidate. In GitHub Actions, choose **Arch release → Run workflow** on the intended branch. A manual run creates an artifact without creating a tag or release. Confirm both Ubuntu CI and the Arch job passed for the intended commit.
5. Extract the **orbit-arch** artifact into an empty directory. Run `sha256sum --check SHA256SUMS`, then `sudo pacman -U ./orbit360-*.pkg.tar.zst` on a test machine. Test a fresh install and an upgrade from the previous version. Verify the launcher, file associations, scaling and media workflows using the [Omarchy checklist](omarchy-release.md).

## 3. Tag, verify and publish

Confirm the release commit matches the successful rehearsal. The following example assumes v0.2.0 was chosen, prepared and approved for release. The tag becomes public immediately.

```sh
git status --short
git rev-parse HEAD
git tag -a v0.2.0 -m "Orbit 0.2.0"
git push origin refs/tags/v0.2.0
```

The workflow accepts stable versions and numbered alpha, beta and rc tags such as `v0.2.0-beta.1`. It marks prerelease drafts accordingly. Do not move a published tag or overwrite a released package.

- Wait for the tag workflow. Check the draft's package, matching source archive and SHA256SUMS. Verify the exact draft downloads, which can have different checksums from the rehearsal. If the job fails, inspect any partial draft before retrying.
- Review release notes, installation instructions, known limitations, MPL terms and third-party notices. Publish the reviewed draft when ready. The workflow does not publish automatically.
- Download the public assets without GitHub credentials. Verify checksums and confirm the source matches the tag. Update the README download link, release URL, filename, version, SHA-256 digest and any changed requirements together. Test the installation block before pushing it.

## Omarchy handoff

The [initial Omarchy PR #6553](https://github.com/omacom/omarchy-pkgs/pull/6553) packages the public GitHub binary. Its recipe lives in a **separate repository**, under `pkgbuilds/orbit360-bin/`. Check its current status before editing anything.

- **PR open, no new public release:** keep the current version and digest. Address requested packaging corrections on the existing branch.
- **PR open, new stable release published:** if the PR should ship the new version, update the existing `add-orbit360` branch in the fork. Set `pkgver`, reset the Omarchy `pkgrel` to 1, check the upstream asset filename and use the SHA-256 of the published binary. The upstream filename's release number and Omarchy's `pkgrel` are independent. Retest and push to the same PR. Avoid duplicate submissions.
- **PR merged:** check the merged `.omarchy/package.json`. The proposed watch matches stable GitHub releases and has a 24-hour minimum release age. After that delay, look for an automated update PR on the next sync. Check for an existing bot PR before opening a manual one. Investigate missed updates, changed asset names, dependencies or failed builds. Merge and promotion through edge, rc and stable are separate events.
- **PR closed without merging:** read the maintainer feedback before deciding whether to revise the proposal. The direct GitHub installation remains available.

From the Omarchy package repository on the contribution branch, follow its current [contribution instructions](https://github.com/omacom/omarchy-pkgs#contribute-a-package). For a recipe update, run the checks below. Regenerate ownership with `bin/release-owners orbit360-bin` first if package names, architectures, provides or replacements changed.

```sh
python3 helpers/upstream-watch.py check pkgbuilds/orbit360-bin
python3 tests/recipe-hygiene.py
tests/pinned-sources.sh
tests/package-metadata.sh
tests/pkgname-unique.sh
tests/pgp-keys-vendored.sh
bin/release-owners --check
CONTAINER_ENGINE=podman bin/build --package orbit360-bin
```

Verify the resulting package on a test system. Only advertise repository installation after the package appears in the target channel. Users who installed the direct GitHub package should check GitHub Releases for updates until they switch to a repository-managed package.

## AUR handoff

The release workflow also tests an AUR recipe. Its candidate PKGBUILD and .SRCINFO are under `aur/orbit360-bin/` in the Actions artifact. Follow the [AUR submission checklist](../packaging/aur/README.md) separately. The workflow does not submit to either repository.
