# Orbit

Orbit is a desktop workspace for 360° camera media on Linux. The goal is to browse, preview, stitch and export camera photographs locally, starting with Insta360 INSP files and eventually supporting INSV video.

![Orbit browsing a synthetic camera library and previewing a dual-fisheye calibration target](docs/screenshot.png)

## Current state

The initial Rust/Tauri application can:

- Discover mounted media under the conventional Linux desktop mount directories and open an attached camera's `DCIM` folder directly.
- Browse a local folder and list INSP, INSV and JPEG media.
- Decode INSP and JPEG photos on a background Rust thread and show their original image and dimensions.

Interactive spherical previews, conversion inside the GUI, USB hotplug monitoring and video playback are planned. The [Python stitching prototype](artifacts/README.md) already produces 2:1 stitched JPEGs with Google Photo Sphere metadata, serving as the basis for the future processing library.

## Development

Install Rust, Node.js and the [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/). On Arch Linux and Omarchy, Tauri needs a working WebKitGTK 4.1 installation and the native build tools. The repository also includes a Mise configuration for the Rust toolchain.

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

The UI uses Svelte and TypeScript, with Tauri connecting it to the Rust media browser. The converter in `artifacts/` is an independent reference implementation and is ready to try without building the desktop app.
