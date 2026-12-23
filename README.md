# Orbit

Orbit is a desktop workspace for 360° camera media on Linux. The goal is to browse, preview, stitch and export camera photographs locally, starting with Insta360 INSP files and eventually supporting INSV video.

![Orbit browsing a synthetic camera library and previewing a dual-fisheye calibration target](docs/screenshot.png)

## Current state

The initial Rust/Tauri application can:

- Discover mounted media under the conventional Linux desktop mount directories and open an attached camera's `DCIM` folder directly.
- Browse a local folder and list INSP, INSV and JPEG media.
- Decode INSP and JPEG photos on a background Rust thread and show their original image and dimensions.
- Stitch original Insta360 ONE INSP photos into JPEG photo spheres using the native Rust engine and its command-line tool.

Interactive spherical previews, conversion inside the GUI, USB hotplug monitoring and video playback are planned. The [Python stitching prototype](artifacts/README.md) remains available for comparison and lens calibration research.

## Stitching photos

Run the Rust converter with a source INSP photo and a destination JPEG path.

```sh
cargo run --release --manifest-path src-tauri/Cargo.toml --bin orbit-stitch -- photo.insp panorama.jpg
```

The engine reads the camera's legacy lens calibration, remaps both fisheye views onto a 2:1 equirectangular panorama, and corrects and blends their overlap with bidirectional DIS optical flow. It produces a full-resolution JPEG with Photo Sphere XMP metadata and capture EXIF, and protects existing files. Use `--width 1600` for a smaller panorama, `--no-flow` to compare projections without optical flow, or `--fov 202` to tune the effective lens field of view. The current lens model targets the original Insta360 ONE, with possible seam artifacts on nearby objects.

## Development

Install Rust, Node.js, [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/), OpenCV 4 or 5, and Clang/libclang for generating the Rust OpenCV bindings. On Arch Linux and Omarchy, install `opencv`, `clang` and `webkit2gtk-4.1`. On Ubuntu, install `libopencv-dev`, `clang` and `libclang-dev` alongside the Tauri dependencies. The repository also includes a Mise configuration for the Rust toolchain.

```sh
npm ci
npm run tauri dev
```

For validation:

```sh
npm run check
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

With an Insta360 ONE camera mounted by Linux, optionally exercise the physical device using `ORBIT_CAMERA_MOUNT=/run/media/$USER/disk cargo test --manifest-path src-tauri/Cargo.toml connected_camera_smoke_test -- --ignored --nocapture` (substitute the actual mount directory).

To build the desktop binary without distro installers:

```sh
npm run tauri build -- --no-bundle
```

The UI uses Svelte and TypeScript, with Tauri connecting it to the Rust media browser. The stitching engine lives in `src-tauri/src/stitching/` and exposes in-memory rendering and JPEG export for future GUI integration. The converter in `artifacts/` is an independent reference implementation and is ready to try without building the desktop app.
