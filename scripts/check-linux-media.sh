#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Exercise Orbit's external media tools without touching the camera or desktop.
set -euo pipefail

missing=0
for tool in ffmpeg ffprobe gst-inspect-1.0 gst-launch-1.0 timeout; do
    if ! command -v "$tool" >/dev/null; then
        echo "Missing command: $tool" >&2
        missing=1
    fi
done
if (( missing )); then exit 1; fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
clip="$work/sample.mp4"
ffmpeg -nostdin -v error -f lavfi -i color=size=128x64:rate=10 \
    -f lavfi -i sine=frequency=440 -t 1 -c:v libx264 -pix_fmt yuv420p -c:a aac "$clip"
ffprobe -v error -show_entries stream=codec_name -of csv=p=0 "$clip"
echo "FFmpeg encode and FFprobe inspection passed."

for element in souphttpsrc qtdemux avdec_h264 avdec_aac; do
    if ! gst-inspect-1.0 "$element" >/dev/null 2>&1; then
        echo "Missing GStreamer element: $element" >&2
        missing=1
    fi
done
if (( missing )); then
    echo "On Omarchy check gst-plugins-good and gst-libav." >&2
    exit 1
fi

timeout 15s gst-launch-1.0 -q filesrc location="$clip" ! qtdemux name=demux \
    demux.video_0 ! queue ! avdec_h264 ! fakesink \
    demux.audio_0 ! queue ! avdec_aac ! fakesink
echo "GStreamer HTTP source available and local MP4 decode passed."
