# Orbit

Orbit is a desktop workspace for 360° camera media on Linux. The goal is to browse, preview, stitch and export camera photographs locally, starting with Insta360 INSP files and eventually supporting INSV video.

![Orbit browsing a synthetic camera library and previewing a dual-fisheye calibration target](docs/screenshot.png)

## Current state

The Rust/Tauri application can:

- Detect USB cameras and removable storage automatically using UDisks2 and Linux mount information. Mount connected storage from the sidebar and open an attached camera's `DCIM` folder directly.
- Browse local folders with lazily loaded photo thumbnails, dimensions, capture dates, filename search, media-type filters and name/date/size sorting.
- Decode INSP and JPEG photos on a background Rust thread and show their original image and dimensions.
- Automatically stitch an INSP into a 3072 × 1536 interactive panorama. View complete JPEG photo spheres directly using their GPano metadata.
- Export single or multiple original Insta360 ONE INSP photos into full-resolution JPEG photo spheres, with background processing, cancellation, per-photo results and safe retries. The native command-line tool uses the same processing engine.

Video playback is planned. The [Python stitching prototype](artifacts/README.md) remains available for comparison and lens calibration research.

## Browsing the library

Connect a camera in USB disk mode or insert a memory card. The Devices sidebar updates automatically as storage is connected, mounted or removed. Select a mounted device to browse it, or select **Click to mount** to mount a connected USB filesystem through UDisks2. On Linux desktops without UDisks2, Orbit still detects changes in the conventional mount directories. Removing the storage being browsed clears the library and preview, and interrupts an active export using that storage while keeping completed results.

Open a camera or folder to list its media immediately. Orbit loads thumbnails near the visible rows, generating small horizon-level panoramas from the original ONE's embedded dual-fisheye JPEG previews whenever possible. Other photos use their embedded JPEG preview or a reduced image decoded on demand. A bounded in-memory thumbnail cache keeps scrolling responsive.

Photo dimensions and the EXIF capture date as recorded by the camera are read from JPEG headers in the background. Files without capture metadata show their filesystem modification date. Use the search field, media-type filter and sort menu to find photos by name, date or size. Date sorting starts with filesystem dates while indexing and switches to capture dates as soon as indexing is complete.

Checking **Select shown INSP photos** with a filter active selects all matching INSP files in the filtered list. Previously checked photos remain selected across filters, with the number of hidden selections shown in the library footer. Use **Clear** to clear the entire selection.

## Interactive preview

Select an INSP photo in the library to open a stitched 360° preview. Drag the photo with your mouse or touch screen, or use the arrow keys while the viewer is focused. Scroll, pinch or use the zoom buttons to change the field of view. **Reset view** restores the initial angle and zoom.

Switch between **360°**, **Flat** and **Original** to inspect the spherical image, the stitched equirectangular panorama and the source dual-fisheye photograph. The **Expand** button gives the preview the full application workspace. Press Escape or select **Library** to restore the media browser.

Preview stitching runs on a background Rust thread. Rapid selection changes retain only the latest pending request, and switching preview modes reuses the result already rendered for the selected photo. Three.js renders the panorama locally using WebGL.

## Exporting photos

Preview an INSP and select **Export photo**, or use the checkboxes in the library to select multiple INSP files. **Select all INSP photos** selects every INSP in the current unfiltered folder. Use the export button and pick a destination folder using the native folder dialog.

Orbit exports each selected photo at its original resolution and automatically levels its horizon. The output uses the original filename with a `.jpg` extension, retaining capture EXIF and Photo Sphere XMP for interactive viewers such as Google Photos. Existing destination files are protected.

The export dialog shows the current photo, progress and individual results. **Cancel export** stops processing at the next available cancellation checkpoint. Completed JPEGs remain available, and cancelled or failed photos can be retried from the dialog. Choose a different destination if a filename already exists there.

## Stitching photos

Run the Rust converter with a source INSP photo and a destination JPEG path.

```sh
cargo run --release --manifest-path src-tauri/Cargo.toml --bin orbit-stitch -- photo.insp panorama.jpg
```

The engine reads the camera's legacy lens calibration, remaps both fisheye views onto a 2:1 equirectangular panorama, and corrects and blends their overlap with bidirectional DIS optical flow. It automatically levels each panorama using the accelerometer sample in the original ONE's EXIF MakerNote. It produces a full-resolution JPEG with Photo Sphere XMP metadata and capture EXIF, and protects existing files.

Use `--width 1600` for a smaller panorama, `--no-flow` to compare projections without optical flow, `--no-level` to preserve the camera's captured tilt, or `--fov 202` to tune the effective lens field of view. The current lens model targets the original Insta360 ONE, with possible seam artifacts on nearby objects. Photos without a valid accelerometer reading retain their captured orientation, and camera motion at the moment of capture can reduce leveling accuracy.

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

The UI uses Svelte and TypeScript, with Tauri connecting it to the Rust media browser and the stitching engine in `src-tauri/src/stitching/`. The converter in `artifacts/` is an independent reference implementation and is ready to try without building the desktop app.
