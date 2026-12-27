# Orbit

Browse, back up, preview, stitch and export 360° media on Linux. Orbit processes files locally and supports INSP photos and single-stream INSV videos from the original Insta360 ONE.

![Orbit browsing a camera library of generated sample landscapes as a grid, with one open in the interactive 360° preview](docs/screenshot.png)

## Install on Omarchy and Arch Linux

[Download Orbit 0.5.0 for x86_64](https://github.com/ziyan-junaideen/orbit/releases/download/v0.5.0/orbit360-0.5.0-1-x86_64.pkg.tar.zst) or paste this block into a Bash terminal. It downloads the unsigned [GitHub release](https://github.com/ziyan-junaideen/orbit/releases/tag/v0.5.0), verifies its SHA-256 checksum and asks Pacman to install Orbit and its dependencies.

```bash
(
  set -e
  file=$(mktemp --suffix=.pkg.tar.zst)
  trap 'unlink "$file"' EXIT
  pkg=orbit360-0.5.0-1-x86_64.pkg.tar.zst
  curl -fL "https://github.com/ziyan-junaideen/orbit/releases/download/v0.5.0/$pkg" -o "$file"
  echo "1c83cb05c48a04f138a09b5a8ba226cdd4ea083ca77e57478175a93049c2589a  $file" | sha256sum --check -
  sudo pacman -U --needed "$file"
)
```

Press **Super + Space** on Omarchy and search for **Orbit**, or run `orbit360`. Connect your camera in USB disk mode or choose **Open folder**. The package also includes `orbit-clock`, `orbit-stitch` and `orbit-video`.

This build requires OpenCV 5.1. If Pacman reports an incompatible version, use the [source build instructions](#development). Check [GitHub Releases](https://github.com/ziyan-junaideen/orbit/releases) for updates. To uninstall, run `sudo pacman -R orbit360`. The packages named `orbit` and `orbit-bin` are unrelated.

## Features

- Detect USB cameras and removable storage automatically using UDisks2 and Linux mount information. Mount connected storage from the start screen or source menu and open an attached camera's `DCIM` folder directly.
- Copy originals from a camera or memory card into folders by capture date. Each copy is verified, files that are already backed up are skipped, and the device can be ejected afterwards.
- Browse local folders with lazily loaded photo and video thumbnails, dimensions, capture dates, video durations, filename search, media-type filters and name/date/size sorting.
- Decode INSP and JPEG photos on a background Rust thread and show their original image and dimensions.
- Automatically stitch an INSP into a 3072 × 1536 interactive panorama. View complete JPEG photo spheres directly using their GPano metadata.
- Choose the front of an INSP panorama and correct its tilt and roll. Previews and exports use the same correction.
- Hide the tripod, selfie stick or hand at the bottom of a photo with a round blur or your own logo.
- Adjust the exposure, contrast and white balance of a photo with a live preview, and copy the adjustments to other photos.
- Frame part of a photo in the 360° preview and save it as a normal 16:9, 1:1 or 9:16 JPEG that anyone can open.
- Export single or multiple original Insta360 ONE INSP photos into full-resolution JPEG photo spheres, with background processing, cancellation, per-photo results and safe retries. Repeat an export to add only the new photos, and see in the library which files were exported. The native command-line tool uses the same processing engine.
- Play supported INSV clips interactively in 360° or as the original dual-fisheye video, with seeking and audio. Export full-resolution spherical MP4s with capture timestamps and progress.
- Use the colours of the current Omarchy theme, light or dark, and change with it while Orbit is running. Orbit keeps its own dark colours on other desktops and on top of photos.

The [Python stitching prototype](artifacts/README.md) remains available for comparison and lens calibration research.

## Opening files on Linux

Run `orbit360` to choose a device or folder on the start screen, or pass one local folder or media file.
For example, `orbit360 "/path/to/Camera 01.INSP"` opens its folder and previews the photo.
Orbit also accepts INSV and JPEG files. Each launch opens a new window.

The Linux desktop entry offers **Open With → Orbit** for INSP and INSV files.
It leaves JPEG associations and user defaults alone. These resources need to be
installed by the package. A standalone build does not register them.

## Browsing the library

Connect a camera in USB disk mode or insert a memory card. The start screen lists connected storage and updates automatically as it is connected, mounted or removed. Select a device to browse it, mounting it through UDisks2 first if needed, or choose **Open folder**. While browsing, use the source menu beside the Orbit logo to switch to another device or folder. A notice offers to open storage connected in the meantime. On Linux desktops without UDisks2, Orbit still detects changes in the conventional mount directories. Removing the storage being browsed returns to the start screen, and interrupts an active export using that storage while keeping completed results.

Orbit names a camera after the model recorded in its photos, such as **ONE X**. A memory card from the camera shows the same name.

USB disk mode exposes only the camera's media. To set its clock, see [Setting the camera clock](#setting-the-camera-clock).

Open a camera or folder to list its media immediately. Orbit loads thumbnails near the visible rows, generating small horizon-level panoramas from the original ONE's embedded dual-fisheye JPEG previews whenever possible. Other photos use their embedded JPEG preview or a reduced image decoded on demand. INSV thumbnails use a calibrated projection of the first decoded video frame. A bounded in-memory thumbnail cache keeps scrolling responsive.

Photo dimensions and the EXIF capture date as recorded by the camera are read from JPEG headers in the background. FFprobe supplies video dimensions, duration, frame rate and capture timestamps. The ONE X records UTC inside its files and local time in their names, so Orbit uses the difference to show when each was taken in local time. Keep the original names for this to work. Files without capture metadata show their filesystem modification date. Use the search field and the filter and sort buttons beside it to find photos by name, type, date or size. Select a folder in the path above the search field to go back to it. The grid button switches between a detailed list and larger thumbnails, and dragging the divider beside the library resizes it. Orbit remembers both. Date sorting starts with filesystem dates while indexing and switches to capture dates as soon as indexing is complete.

The selection checkbox selects matching exportable INSP photos and INSV videos in the filtered list. Previously checked files remain selected across filters, with the number of hidden selections shown in the selection bar below the library. Use **Clear** to clear the entire selection.

A check mark above a line shows the files that Orbit has exported on this computer. Point at it to see when and where the latest export was saved, or open the file details below the preview. Select the crossed-out check mark beside the filter button to list only INSP photos and INSV videos that are not exported yet.

The mark records that a file was exported, so it stays when you move or delete the export. Orbit recognizes files by filename and size, in any folder. A new recording that reuses an old filename is not marked, and nothing is written to the camera. Saved flat views, skipped files and exports made with Orbit 0.3.0 or earlier are not marked.

## Backing up originals

Open a camera or memory card and choose **Copy all originals…** below the library, or select files and choose **Copy originals…**. Then pick a backup folder on another disk. Orbit remembers it for next time.

Copying everything covers the folder that is open. It includes DNG, MP4 and LRV files, which the library does not show, but not subfolders. Files go into a folder for the day they were captured, such as `2026-12-24`, using the [local capture time](#browsing-the-library). Without one, Orbit uses the date in the camera's filename, or else the file's modification date.

Copies are identical to the originals and keep their names and modification times. Orbit reads each copy back from the disk and compares it with the original before giving it its final name, so cancelling or unplugging the camera leaves no partial files under those names. It checks that everything fits before copying.

Repeat the copy after taking new photos to add only those. A file counts as copied if the folder for its day has one with the same name, size and modification time, or with identical content. If a different file has the name, the new copy gets a number, such as `photo-2.insp`. Nothing is replaced, and nothing on the camera is changed or deleted.

Choose **Eject** when the copy is done, or **Eject** in the source menu at any other time, and unplug the device once Orbit says so. This uses UDisks2 and disconnects every partition of the device. Orbit does not eject a device while it is copying or exporting.

## Setting the camera clock

An Insta360 ONE X returns to 1 January 2018 when its battery is removed or left empty. Orbit can set the time and time zone from this computer over the camera's own Wi-Fi.

Unplug the camera from USB, turn it on and choose **Set camera clock…** on the start screen or in the source menu. Orbit joins the camera's Wi-Fi through NetworkManager, sets the clock and reconnects to your previous network, which takes about 15 seconds. It asks for the camera's Wi-Fi password if this computer has not saved it, and does not store it. You are offline meanwhile if Wi-Fi is your only connection.

Without NetworkManager, use `orbit-clock` instead:

1. Unplug the camera from USB and turn it on. Its network name and password are under **Settings → Wi-Fi → Wi-Fi password** on the camera ([Insta360 instructions](https://onlinemanual.insta360.com/onex/en-us/camera/wifi)).
2. Connect this computer to that network. If Wi-Fi is your only connection, you will be offline until you switch back.
3. Set the clock:

```sh
orbit-clock
```

Add `--check` to show the camera's time without changing it. The command reads the clock back afterwards and reports an error if the camera did not keep the new time. Files already recorded keep their old dates.

This uses the undocumented connection made by Insta360's phone app. It has been tested on a ONE X with firmware 1.18.27.

## Interactive preview

Select an INSP photo in the library to open a stitched 360° preview, and press the arrow keys to step through the library. Drag the photo with your mouse or touch screen, or use the arrow keys while the viewer is focused. Scroll, pinch or use the zoom buttons to change the field of view. **Reset view** restores the initial angle and zoom.

Switch between **360°**, **Flat** and **Original** to inspect the spherical image, the stitched equirectangular panorama and the source dual-fisheye photograph. The **Expand** button gives the preview the full application workspace. Press Escape or select **Library** to restore the media browser. The information button below the preview shows the file's dimensions, capture date and location.

Preview stitching runs on a background Rust thread. Rapid selection changes retain only the latest pending request, and switching preview modes reuses the result already rendered for the selected photo. Three.js renders the panorama locally using WebGL.

## Setting the front and horizon

A panorama faces the direction of the camera's right lens, and its automatic horizon can be slightly off if the camera moved. Select **Front & horizon…** in the 360° preview of an INSP photo to change both:

- Look towards the new front and select **Use this view as front**. It becomes the centre of the panorama.
- Move **Tilt** and **Roll** until the horizon follows the horizontal line. Both act around the front. Enter an angle for large changes, such as a photo taken sideways.
- **Reset correction** returns to the automatic front and horizon.

The 360° and flat previews, saved views and exports all use the correction. Exports contain corrected pixels, so they look the same in every viewer. In a batch export, each photo keeps its own correction.

Orbit remembers corrections on this computer by filename and size, so they also apply to copies of a photo in other folders. Originals are never changed. Videos and JPEG photo spheres can't be corrected.

## Hiding the tripod or hand

Select **Hide bottom…** in the 360° preview of an INSP photo to look straight down and cover what is there:

- **Blur** covers the bottom with a round blur that has a soft edge.
- **Logo** adds a PNG or JPEG image on top of the blur, up to 4096 pixels wide and high. It is shown whole, with its top towards the front. A round logo with transparent corners fills the circle.
- **Size** sets how much is hidden, from 20° to 120°. The default of 60° hides a hand that holds the camera.
- **None** shows the bottom again. This is the default.

The cover stays at the bottom when you correct the front or horizon. The 360° and flat previews, saved views and exports all include it. Orbit remembers covers like corrections, by filename and size, and never changes originals. It remembers where a logo is, so keep the image there. Exporting a photo fails if its logo is missing.

To hide the bottom of every photo in an export, choose **All photos** under **Hide the bottom** in the export dialog. Photos without a cover of their own get the one you used last. Videos and JPEG photo spheres can't be covered.

## Adjusting exposure and colours

Select **Adjust…** in the 360° preview of an INSP photo. The preview shows each change right away:

- **Exposure** darkens or brightens the photo by up to 3 stops. Bright areas change less than the rest, so a white sky stays white.
- **Contrast** brings light and dark tones closer together or further apart.
- **Temperature** makes the colours cooler or warmer, and **Tint** makes them greener or more magenta. Use both to correct the white balance, for example of a photo with a yellow cast.
- **Reset adjustments** returns to the original exposure and colours.

To give other photos the same adjustments, select their checkboxes in the library and choose **Copy to _N_ selected**. This replaces the adjustments they had. Their front, horizon and bottom cover stay as they are.

The 360° and flat previews, saved views and exports all include the adjustments. A logo at the bottom keeps its own colours. Orbit remembers adjustments like corrections, by filename and size, and never changes originals. Library thumbnails, videos and JPEG photo spheres are not adjusted.

## Saving a flat photo

Select **Save view…** in the 360° preview of an INSP photo or JPEG photo sphere. Choose **16:9**, **1:1** or **9:16**, then look around and zoom until the frame shows the photo you want. **Save photo** saves what is inside the frame, and asks for a folder the first time. Press Escape or select **Close** to leave the frame.

Orbit renders the photo from the full-resolution original, not from the preview. The size shown beside the buttons follows the detail in the original, so zooming in gives a smaller photo instead of an enlarged one. Views are named after the original, such as `photo-view-1.jpg` and `photo-view-2.jpg`, and never replace existing files. They keep the capture EXIF and leave out the Photo Sphere XMP, so other apps show them as ordinary photos.

## Exporting photos

Preview an INSP and select **Export this photo**, or use the checkboxes in the library to select multiple INSP files and choose **Export _N_ selected** in the bar below the library. **Export this photo** always exports the previewed photo, regardless of the checkboxes. The selection checkbox selects every exportable INSP or INSV in the current unfiltered folder. Then pick a destination folder using the native folder dialog.

Orbit exports each selected photo at its original resolution and automatically levels its horizon, with any [front and horizon correction](#setting-the-front-and-horizon), [bottom cover](#hiding-the-tripod-or-hand) and [adjustments](#adjusting-exposure-and-colours) you set. The output uses the original filename with a `.jpg` extension, retaining capture EXIF and Photo Sphere XMP for interactive viewers such as Google Photos.

Choose what happens **If a file already exists** in the destination folder. **Skip** leaves out photos that were exported there before, without stitching them again, so you can select a whole folder after taking new photos. **Keep both** adds a number to the new name, such as `photo-2.jpg`. Use it to export a photo again after changing its front, horizon, bottom cover or adjustments. Existing files are compared by name and never replaced.

Orbit stitches up to four photos at once, depending on the number of processor cores. Videos in the same selection follow one at a time. The export dialog shows progress and individual results. **Cancel export** stops processing at the next available cancellation checkpoint. Completed JPEGs remain available, and cancelled or failed photos can be retried from the dialog. Skipped photos are counted separately and are not retried. Once a file is exported, **Open folder** shows it in your file manager.

## Playing and exporting video

Select a legacy ONE INSV clip to open the interactive video preview. Press Play, seek with the timeline, drag to look around, or switch between **360°** and **Original**. The same decoder and audio track stay active across preview modes. Orbit streams the selected file directly to the webview through a local, seekable media session, and uses WebGL to stitch the two lenses during playback. Even multi-gigabyte recordings require no full-file conversion or copy before viewing.

Select **Export this video** or check video files alongside INSP photos and choose a destination. Video exports use the source resolution and frame rate, H.264 with AAC audio, capture timestamps, and [Spatial Media V2 spherical metadata](https://github.com/google/spatial-media/blob/master/docs/spherical-video-v2-rfc.md). The dialog offers the same choice for existing files, reports per-video progress and supports cancellation and safe retries. Export maps are computed once and reused for each frame, with a fixed overlap blend. The initial orientation is leveled using the first 500 ms of valid accelerometer samples when available.

The initial video implementation supports the original ONE's single-stream dual-fisheye layout and legacy `n2_` calibration. It uses a fixed initial horizon throughout the clip. Per-frame gyro stabilization, optical-flow seam refinement for motion, reframed flat video export, and multi-stream cameras are future work. A moving camera can introduce tilt after the start of the clip.

For an independent export or a short excerpt:

```sh
cargo run --release --manifest-path src-tauri/Cargo.toml --bin orbit-video -- clip.insv sphere.mp4
cargo run --release --manifest-path src-tauri/Cargo.toml --bin orbit-video -- clip.insv sample.mp4 --start 10 --duration 5 --width 1920
```

## Stitching photos

Run the Rust converter with a source INSP photo and a destination JPEG path.

```sh
cargo run --release --manifest-path src-tauri/Cargo.toml --bin orbit-stitch -- photo.insp panorama.jpg
```

The engine reads the camera's lens calibration, including the angle between the lenses, and remaps both fisheye views onto a 2:1 equirectangular panorama. It aligns their overlap with bidirectional DIS optical flow, evens out colour differences and blends the seam. [Lens model and seam](docs/stitching.md) explains the measurements behind it. It automatically levels each panorama using the accelerometer sample in the original ONE's EXIF MakerNote. It produces a full-resolution JPEG with Photo Sphere XMP metadata and capture EXIF, and protects existing files.

Use `--width 1600` for a smaller panorama, `--no-flow` to compare projections without optical flow and colour matching, or `--no-level` to preserve the camera's captured tilt. Add `--heading`, `--tilt` and `--roll` in degrees to change the front and horizon. `--exposure`, `--contrast`, `--temperature` and `--tint` take the same values as in the app. `--cover 60` hides the bottom 60°, and `--logo logo.png` adds an image to that. The command does not use corrections, covers or adjustments made in the app. The lens model was measured on an Insta360 ONE X. Objects almost touching the camera can still show a seam. Photos without a valid accelerometer reading retain their captured orientation, and camera motion at the moment of capture can reduce leveling accuracy.

## Development

See the [Arch packaging guide](packaging/arch/README.md) for local packages and the [release guide](docs/releases.md) for GitHub Actions builds.

For the [Omarchy release checklist](docs/omarchy-release.md), run `scripts/check-linux-media.sh` to verify FFmpeg and GStreamer support without a camera.

Install Rust, Node.js, FFmpeg (including ffprobe and the libx264 encoder), [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/), OpenCV 4 or 5, and Clang/libclang for generating the Rust OpenCV bindings. On Arch Linux and Omarchy, install `opencv`, `clang`, `webkit2gtk-4.1`, `ffmpeg`, `gst-plugins-good` and `gst-libav`. On Ubuntu, install `libopencv-dev`, `clang`, `libclang-dev`, `ffmpeg`, `gstreamer1.0-plugins-good` and `gstreamer1.0-libav` alongside the Tauri dependencies. The GStreamer packages provide MP4 demuxing, H.264/AAC decoding, and HTTP playback for the Linux WebKit webview. The repository also includes a Mise configuration for the Rust toolchain.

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

## Licence

Orbit's source code is available under the [Mozilla Public License 2.0](LICENSE)
(SPDX identifier `MPL-2.0`). This includes the desktop app, command-line tools,
reference code and build scripts. Third-party code retains its own licences.
See [third-party notices](THIRD_PARTY_NOTICES.md).

For the source corresponding to a release, download the source archive from
[Orbit releases](https://github.com/ziyan-junaideen/orbit/releases). Arch
packages also identify their exact source commit in
`/usr/share/licenses/orbit360/SOURCE.txt`.
