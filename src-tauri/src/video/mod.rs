// SPDX-License-Identifier: MPL-2.0
//! Legacy ONE INSV video probing, calibration, preview thumbnails and export.
mod mp4;
pub(crate) mod server;

use std::{
    fs::{self, File, FileTimes},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use serde::{Deserialize, Serialize};

use crate::capture_time;
use crate::publish::{Existing, check_available, publish};
use crate::stitching::{VideoGeometry, VideoProjector, check_cancelled};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoDetails {
    pub dimensions: (u32, u32),
    pub capture_date: Option<String>,
    pub duration: f64,
    pub frame_rate: f64,
    #[serde(skip)]
    rate: String,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Deserialize)]
struct Stream {
    width: u32,
    height: u32,
    avg_frame_rate: String,
    r_frame_rate: String,
    duration: Option<String>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Deserialize)]
struct Format {
    duration: Option<String>,
    #[serde(default)]
    tags: Tags,
}

#[derive(Default, Deserialize)]
struct Tags {
    creation_time: Option<String>,
}

fn check_insv(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("insv")),
        "Select an INSV video"
    );
    ensure!(path.is_file(), "The INSV video is unavailable");
    Ok(())
}

fn rate_value(rate: &str) -> Option<f64> {
    let (numerator, denominator) = rate.split_once('/')?;
    let rate = numerator.parse::<u32>().ok()? as f64 / denominator.parse::<u32>().ok()? as f64;
    (rate.is_finite() && (0.1..=240.0).contains(&rate)).then_some(rate)
}

fn read_metadata(path: &Path) -> Result<Probe> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v", "-show_entries",
            "stream=width,height,avg_frame_rate,r_frame_rate,duration:stream_tags=creation_time:format=duration:format_tags=creation_time",
            "-of", "json"])
        .arg(path)
        .output()
        .context("Could not start ffprobe. Install FFmpeg to work with INSV videos.")?;
    ensure!(
        output.status.success(),
        "Could not read INSV video: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    serde_json::from_slice(&output.stdout).context("Invalid video metadata")
}

fn creation_time(data: &Probe) -> Option<String> {
    data.streams
        .first()
        .and_then(|stream| stream.tags.creation_time.as_ref())
        .or(data.format.tags.creation_time.as_ref())
        .and_then(|time| time.get(..19))
        .map(|time| time.replace('T', " "))
}

fn local_creation_time(path: &Path, data: &Probe) -> Option<String> {
    creation_time(data).map(|stored| {
        capture_time::local(path, stored, |first| {
            creation_time(&read_metadata(first).ok()?)
        })
    })
}

/// The local capture time of any video, including those Orbit can't play.
pub(crate) fn capture_date(path: &Path) -> Option<String> {
    local_creation_time(path, &read_metadata(path).ok()?)
}

pub fn probe(path: &Path) -> Result<VideoDetails> {
    check_insv(path)?;
    let data = read_metadata(path)?;
    ensure!(
        data.streams.len() == 1,
        "Orbit currently supports single-stream INSV videos"
    );
    let stream = &data.streams[0];
    ensure!(
        stream.width == stream.height.saturating_mul(2) && (4..=8192).contains(&stream.width),
        "Unsupported INSV video dimensions"
    );
    let duration = stream
        .duration
        .as_deref()
        .or(data.format.duration.as_deref())
        .and_then(|duration| duration.parse::<f64>().ok())
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .context("Video duration is unavailable")?;
    let (rate, frame_rate) = [&stream.avg_frame_rate, &stream.r_frame_rate]
        .into_iter()
        .find_map(|rate| rate_value(rate).map(|value| (rate.clone(), value)))
        .context("Unsupported video frame rate")?;
    let capture_date = local_creation_time(path, &data);
    Ok(VideoDetails {
        dimensions: (stream.width, stream.height),
        capture_date,
        duration,
        frame_rate,
        rate,
    })
}

#[derive(Serialize)]
pub(crate) struct VideoThumbnail {
    url: String,
    details: VideoDetails,
}

pub(crate) fn thumbnail(path: &Path) -> Result<VideoThumbnail> {
    let details = probe(path)?;
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-threads", "2", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=320:160",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .context("Could not start FFmpeg")?;
    ensure!(
        output.status.success() && output.stdout.len() == 320 * 160 * 3,
        "Could not decode video thumbnail"
    );
    let mut pixels = output.stdout;
    let mut dimensions = (320, 160);
    if let Ok(geometry) = VideoGeometry::read(path, dimensions) {
        let cancelled = AtomicBool::new(false);
        let projector = VideoProjector::new(geometry, 256, &cancelled)?;
        let mut projected = Vec::new();
        projector.render(&pixels, &mut projected, &cancelled)?;
        pixels = projected;
        dimensions = (256, 128);
    }
    let image = RgbImage::from_raw(dimensions.0, dimensions.1, pixels)
        .context("Invalid video thumbnail")?;
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 80).encode_image(&image)?;
    Ok(VideoThumbnail {
        url: format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
        details,
    })
}

#[derive(Clone, Copy, Default)]
pub struct VideoOptions {
    pub width: Option<u32>,
    pub start: f64,
    pub duration: Option<f64>,
}

struct Process {
    child: Child,
    stderr: File,
}

impl Process {
    fn spawn(command: &mut Command) -> Result<Self> {
        let stderr = tempfile::tempfile()?;
        let child = command
            .stderr(stderr.try_clone()?)
            .spawn()
            .context("Could not start FFmpeg")?;
        Ok(Self { child, stderr })
    }

    fn finish(&mut self, cancelled: &AtomicBool, description: &str) -> Result<()> {
        let status = loop {
            check_cancelled(cancelled)?;
            if let Some(status) = self.child.try_wait()? {
                break status;
            }
            thread::sleep(Duration::from_millis(50));
        };
        if !status.success() {
            let length = self.stderr.metadata()?.len();
            self.stderr
                .seek(std::io::SeekFrom::Start(length.saturating_sub(4096)))?;
            let mut error = Vec::new();
            (&mut self.stderr).take(4096).read_to_end(&mut error)?;
            anyhow::bail!("{description}: {}", String::from_utf8_lossy(&error).trim());
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // On cancellation or a broken pipe, release both FFmpeg processes and
        // their file handles before the temporary output is removed.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn has_x264(encoders: &str) -> bool {
    encoders
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some("libx264"))
}

fn check_video_encoder() -> Result<()> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .context("Cannot run FFmpeg. Install FFmpeg with libx264 support to export video.")?;
    ensure!(
        output.status.success(),
        "FFmpeg could not list its encoders."
    );
    ensure!(
        has_x264(&String::from_utf8_lossy(&output.stdout)),
        "Video export requires FFmpeg with the libx264 encoder. Install an FFmpeg build with libx264 support."
    );
    Ok(())
}

pub fn export_insv(
    input: &Path,
    output: &Path,
    options: VideoOptions,
    progress: impl FnMut(f64),
) -> Result<(u32, u32)> {
    let cancelled = AtomicBool::new(false);
    let (_, dimensions) = export_insv_cancellable(
        input,
        output,
        Existing::Refuse,
        options,
        &cancelled,
        progress,
    )?;
    Ok(dimensions)
}

/// Returns the published path, which has a number if `existing` asks for one.
pub(crate) fn export_insv_cancellable(
    input: &Path,
    output: &Path,
    existing: Existing,
    options: VideoOptions,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<(PathBuf, (u32, u32))> {
    check_cancelled(cancelled)?;
    check_available(output, existing)?;
    ensure!(
        output
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("mp4")),
        "Output must have an MP4 extension"
    );
    let details = probe(input)?;
    let geometry = VideoGeometry::read(input, details.dimensions)?;
    ensure!(
        options.start.is_finite() && (0.0..details.duration).contains(&options.start),
        "Invalid start time"
    );
    let remaining = details.duration - options.start;
    let requested_duration = options.duration.unwrap_or(remaining);
    ensure!(
        requested_duration.is_finite() && requested_duration > 0.0,
        "Invalid export duration"
    );
    let duration = requested_duration.min(remaining);
    ensure!(
        duration.is_finite() && duration > 0.0,
        "Invalid export duration"
    );
    let width = options.width.unwrap_or(details.dimensions.0);
    let height = width / 2;
    check_video_encoder()?;
    let projector = VideoProjector::new(geometry, width, cancelled)?;
    progress(0.0);
    check_cancelled(cancelled)?;
    let directory = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::Builder::new()
        .prefix(".orbit-video-")
        .suffix(".mp4")
        .tempfile_in(directory)?;
    let start = options.start.to_string();
    let duration_arg = duration.to_string();
    let dimensions = format!("{width}x{height}");
    let fps_filter = format!("fps={}", details.rate);

    let mut decode = Process::spawn(
        Command::new("ffmpeg")
            .args([
                "-v", "error", "-nostdin", "-threads", "4", "-ss", &start, "-i",
            ])
            .arg(input)
            .args([
                "-t",
                &duration_arg,
                "-map",
                "0:v:0",
                "-an",
                "-vf",
                &fps_filter,
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped()),
    )?;
    let mut decoded = decode
        .child
        .stdout
        .take()
        .context("Could not open FFmpeg video pipe")?;
    let mut encode = Process::spawn(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                &dimensions,
                "-framerate",
                &details.rate,
                "-i",
                "pipe:0",
                "-ss",
                &start,
                "-i",
            ])
            .arg(input)
            .args([
                "-t",
                &duration_arg,
                "-map",
                "0:v:0",
                "-map",
                "1:a:0?",
                "-map_metadata",
                "1",
                "-map_chapters",
                "-1",
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "20",
                "-threads",
                "6",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "160k",
                "-f",
                "mp4",
            ])
            .arg(temporary.path())
            .stdin(Stdio::piped()),
    )?;
    let mut encoder = encode
        .child
        .stdin
        .take()
        .context("Could not open FFmpeg encoder pipe")?;
    let mut source = vec![0; details.dimensions.0 as usize * details.dimensions.1 as usize * 3];
    let mut panorama = Vec::with_capacity(width as usize * height as usize * 3);
    let mut frames = 0_u64;
    let mut last_progress = Instant::now();
    loop {
        check_cancelled(cancelled)?;
        // A zero-byte read between frames is normal EOF. A partial frame is an error.
        if decoded.read(&mut source[..1])? == 0 {
            break;
        }
        decoded
            .read_exact(&mut source[1..])
            .context("Incomplete decoded video frame")?;
        projector.render(&source, &mut panorama, cancelled)?;
        if let Err(error) = encoder.write_all(&panorama) {
            check_cancelled(cancelled)?;
            encode.finish(cancelled, "FFmpeg could not encode MP4")?;
            return Err(error).context("Could not write video frame");
        }
        frames += 1;
        if frames == 1 || last_progress.elapsed() >= Duration::from_millis(300) {
            progress((frames as f64 / details.frame_rate / duration).clamp(0.0, 0.99));
            last_progress = Instant::now();
        }
    }
    drop(encoder);
    decode.finish(cancelled, "FFmpeg could not decode INSV")?;
    encode.finish(cancelled, "FFmpeg could not encode MP4")?;
    ensure!(frames > 0, "No video frames were decoded");
    check_cancelled(cancelled)?;
    mp4::inject_spherical(temporary.as_file_mut())?;
    temporary
        .as_file()
        .set_times(FileTimes::new().set_modified(fs::metadata(input)?.modified()?))?;
    temporary.as_file().sync_all()?;
    check_cancelled(cancelled)?;
    let output = publish(temporary, output, existing)?;
    progress(1.0);
    Ok((output, (width, height)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn requires_the_exact_x264_encoder() {
        assert!(has_x264(" V....D libx264 H.264 encoder"));
        assert!(!has_x264(
            " V....D libx264rgb RGB encoder\n V....D h264_nvenc H.264"
        ));
    }

    #[test]
    fn exports_a_synthetic_clip_with_audio_and_spherical_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("synthetic.insv");
        let output = directory.path().join("sphere.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x160:rate=10:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1",
                "-c:v",
                "libx264",
                "-threads",
                "2",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-metadata",
                "creation_time=2020-01-02T03:04:05Z",
                "-f",
                "mp4",
            ])
            .arg(&source)
            .status()
            .expect("FFmpeg must be installed for video tests");
        assert!(status.success());
        fs::OpenOptions::new()
            .append(true)
            .open(&source)
            .unwrap()
            .write_all(b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0")
            .unwrap();
        let original = fs::read(&source).unwrap();
        let details = probe(&source).unwrap();
        assert_eq!(details.dimensions, (320, 160));
        assert_eq!(details.frame_rate, 10.0);
        let thumbnail = thumbnail(&source).unwrap();
        assert!(thumbnail.url.starts_with("data:image/jpeg;base64,"));
        assert_eq!(
            export_insv(&source, &output, VideoOptions::default(), |_| {}).unwrap(),
            (320, 160)
        );
        let metadata = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_streams",
                "-show_format",
                "-of",
                "json",
            ])
            .arg(&output)
            .output()
            .unwrap();
        assert!(metadata.status.success());
        let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
        assert_eq!(metadata["streams"][0]["codec_name"], "h264");
        assert_eq!(metadata["streams"][1]["codec_name"], "aac");
        assert_eq!(
            metadata["format"]["tags"]["creation_time"],
            "2020-01-02T03:04:05.000000Z"
        );
        assert!(
            metadata["streams"][0]["side_data_list"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["projection"] == "equirectangular")
        );
        let existing = fs::read(&output).unwrap();
        let error = export_insv(&source, &output, VideoOptions::default(), |_| {}).unwrap_err();
        assert!(error.is::<crate::publish::AlreadyExists>());
        let cancelled = AtomicBool::new(false);
        let (second, _) = export_insv_cancellable(
            &source,
            &output,
            Existing::Number,
            VideoOptions::default(),
            &cancelled,
            |_| {},
        )
        .unwrap();
        assert_eq!(second, directory.path().join("sphere-2.mp4"));
        assert!(second.is_file());
        let cancelled_path = directory.path().join("cancelled.mp4");
        let result = export_insv_cancellable(
            &source,
            &cancelled_path,
            Existing::Refuse,
            VideoOptions::default(),
            &cancelled,
            |fraction| {
                if fraction > 0.0 {
                    cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        );
        assert!(result.unwrap_err().is::<crate::stitching::Cancelled>());
        assert!(!cancelled_path.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read(&output).unwrap(), existing);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 3);
    }
}
