# Building Orbit for Omarchy

This local x86_64 recipe targets Omarchy with OpenCV 5.1. It builds the
snapshot pinned by `_commit` in PKGBUILD. Use a full Git checkout containing
that commit. A newer working tree does not change the packaged application.

From the repository root, with Arch base-devel and Git installed, run

```sh
scripts/build-arch.sh --force --verifysource
scripts/build-arch.sh --syncdeps
```

The second command uses makepkg and can install missing build, check and
runtime dependencies through Pacman. Run it as a regular user. npm and Cargo
may need network access to populate their caches. The package is written to
`dist/arch/` with the default makepkg settings. Use a compatible OpenCV build
when packaging for a different system. The binary links to the .501 libraries.

## Testing

```sh
scripts/check-arch-package.sh dist/arch/orbit-0.1.0-1-x86_64.pkg.tar.zst
```

The check uses fakeroot and a temporary Pacman root with a copy of the local
package database. It verifies dependencies, binaries, desktop resources and
media support before removing Orbit and checking the recorded paths. When
runtime packages are missing from the host, pass their verified local package
archives as additional arguments. Only use trusted archives. These checks
use host libraries and manually rebuild the temporary desktop caches. Test
distribution hooks and the graphical launcher on a clean Omarchy machine
before release.

## Installing on a test machine

With compatible repositories and dependencies available, run

```sh
sudo pacman -U dist/arch/orbit-0.1.0-1-x86_64.pkg.tar.zst
```

Open Orbit from the launcher or use Open With on camera files. Run
`sudo pacman -R orbit` to remove the package.

## Updating the snapshot

1. Commit the application changes. Update `_commit`, `pkgver` and `pkgrel`
   in PKGBUILD. Increase pkgrel for changes within the same application version.
2. Generate the checksum from the repository root with
   `git archive --prefix=orbit-0.1.0/ COMMIT | sha256sum`, substituting the
   matching version and commit. Update sha256sums.
3. Run `(cd packaging/arch && makepkg --printsrcinfo > .SRCINFO)` and repeat
   the build and tests.

This is an unsigned local package. The licence field is a placeholder pending
the owner's licensing decision. Before publishing, supply the chosen licence
and required notices, replace the local archive with a public versioned
source and checksum, and test a clean Arch build.
