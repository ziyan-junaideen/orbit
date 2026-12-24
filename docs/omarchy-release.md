# Orbit 0.1.0 release audit for Omarchy

Audited revision `e14287f` on Omarchy 4.6.1, x86_64, Wayland. The first
target is an Arch package tested on Omarchy. This audit used the existing
development environment. A clean installation remains a release requirement.

## Results

| Check | Outcome |
| --- | --- |
| Svelte diagnostics and production frontend | Passed. Vite warned about the 546 kB panorama chunk. |
| Rust formatting and locked tests | Passed all 19 default tests, including synthetic spherical MP4 export with audio. |
| Locked Tauri release build | Passed without bundling. All three binaries resolved their shared libraries on this host, including OpenCV 5.1 (SONAME suffix .501). Both CLI help and version checks passed. |
| Mounted camera | Both opt-in tests passed. UDisks2 found the device. Orbit indexed 221 entries, decoded a 6080 × 3040 photo and stitched a 3072 × 1536 preview. |
| FFmpeg and FFprobe | Encoded and inspected H.264 and AAC successfully. |
| GStreamer on the host | Failed. The default plugin path lacked `souphttpsrc`, `qtdemux`, `avdec_h264` and `avdec_aac`. |
| GStreamer with locally staged plugins | Passed HTTP source discovery and local audio/video decoding. WebKit playback and seeking still need an interactive test. |

## Packaging requirements

- Build with Rust, Cargo, Node.js, npm, pkg-config, Clang/libclang and the
  native development libraries. Use the committed npm and Cargo lockfiles.
  Keep build tools out of runtime dependencies.
- Include WebKitGTK 4.1, GTK 3, D-Bus and OpenCV. Check the shared library
  dependencies of all three installed binaries on each release. Rebuild
  precompiled packages when the OpenCV ABI changes.
- Declare `ffmpeg`, `gst-plugins-good` and `gst-libav` explicitly. Orbit
  launches `ffmpeg` and `ffprobe` through PATH. Its WebKit video player reads
  MP4 data over a loopback HTTP connection. A working export can coexist with
  broken preview. Never rely on plugins from a developer's build directory.
- Include `udisks2` for device discovery and mounting. Without it, Orbit
  still scans `/proc/self/mountinfo` for mounted media under `/media` and
  `/run/media`. No developer-specific absolute paths were found in the GUI
  or Rust runtime sources.
- Install `orbit360`, `orbit-clock`, `orbit-stitch` and `orbit-video` on PATH.
  Verify the CLI tools independently of the desktop bundle.

## Desktop integration

Run `scripts/install-linux-desktop.sh "$pkgdir"` from the repository root
when building the Arch package. It stages the launcher, MIME definitions,
AppStream metadata and five hicolor icon sizes under the package root.
Install the binaries separately and let the distribution update desktop and
MIME caches. The launcher and icon use `orbit360` to match the observed native
Wayland class. The AppStream component ID remains `com.jdeen.orbit`.

Run `scripts/check-linux-desktop.sh` to validate a temporary installation
with desktop-file-utils, appstream, shared-mime-info and GLib's gio.
A manual GIO launch on Omarchy opened a synthetic INSV file with spaces in
its path in a native Wayland window. This check used staged GStreamer plugins.

## Before distributing a build

1. Verify Open With from the file manager for real INSP and INSV media
   after package installation. Check the launcher icon at fractional scaling.
2. Build in a clean Arch environment. Install on a fresh Omarchy system,
   run the media check without plugin overrides, then check launcher startup,
   scaling, WebGL, camera mounting, playback with sound, seeking, export,
   cancellation and device removal. Verify upgrade and uninstall.
3. Confirm package name availability and distribution rights for Orbit and
   bundled assets. Verify the packaged MPL licence and source location.
4. Extend the Ubuntu CI checks with an Arch package build and installed
   package tests. Publish versioned artifacts and checksums before AUR submission.

## Repeat the audit

Run from the repository root after installing the development dependencies.

```sh
npm ci
npm run check
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri build -- --no-bundle -- --locked
scripts/check-linux-media.sh
```

For the two hardware tests, follow the [mounted camera instructions](../README.md#development).
The media check generates a one-second test clip in a temporary directory
and removes it on exit. It needs Bash, coreutils, FFmpeg and GStreamer tools.
It checks the recommended software decoders even if hardware decoding is available.
