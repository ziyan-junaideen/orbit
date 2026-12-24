# Third-party notices

Orbit's MPL-2.0 licence covers Orbit code. Dependencies retain their own
licences. The Arch package installs the full Orbit licence, source location
and generated dependency notices under `/usr/share/licenses/orbit360/`.

## Components included in builds

The desktop interface uses Svelte, Three.js and Tauri. The Rust application
uses Tauri, the OpenCV Rust bindings and the crates resolved in
`src-tauri/Cargo.lock`. Run `python3 scripts/dependency-notices.py` after
`npm ci` and `npm run build` to produce the inventory and licence texts.
The inventory includes build dependencies as well as runtime code. It lists
versioned upstream source locations, including for MPL-covered crates.
Unmodified dependency source can also be retrieved with Cargo and npm using
the committed lockfiles.

The dlopen2 and dlopen2_derive packages omit their shared MIT licence file.
The copy in packaging/licenses comes from their
[upstream revision](https://github.com/OpenByteDev/dlopen2/blob/cc80e4a0a90d499b677fdf7743699b4b3a43a989/LICENSE).

## External Linux software

The Arch package relies on separately installed OpenCV, GTK, WebKitGTK,
GStreamer plugins, D-Bus and UDisks2. Consult the distribution's packages
for the corresponding source and notices.

Orbit invokes the system's FFmpeg and FFprobe executables. Video export sends
raw frames through a pipe to FFmpeg and requests its libx264 H.264 encoder
and AAC encoder. The Arch package does not ship FFmpeg or x264. Their
licensing depends on the installed build. See [FFmpeg licensing](https://ffmpeg.org/legal.html)
and [VideoLAN x264](https://www.videolan.org/developers/x264.html).
