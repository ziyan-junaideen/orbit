// SPDX-License-Identifier: MPL-2.0
//! Native stitching for the legacy Insta360 ONE dual-fisheye JPEG format.

mod adjustments;
mod calibration;
mod cover;
mod flat;
mod metadata;
mod orientation;
mod projection;
mod seam;
mod video;
pub use adjustments::Adjustments;
pub use cover::Cover;
pub(crate) use cover::logo_preview;
pub(crate) use flat::FlatView;
pub(crate) use metadata::write_view;
pub use orientation::Correction;
pub(crate) use video::{VideoGeometry, VideoProjector};

use std::{
    fs,
    io::{Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, ensure};
use image::{ImageFormat, ImageReader, RgbImage};
use serde::Deserialize;

use crate::publish::{Existing, check_available};
use calibration::Calibration;
use orientation::HorizonFrame;

/// Options shared by interactive previews and full-resolution exports.
#[derive(Clone, Debug)]
pub struct StitchOptions {
    /// Panorama width in pixels. Defaults to the width of the camera JPEG.
    pub width: Option<u32>,
    /// Align the lenses with optical flow and match their colours at the seam.
    pub optical_flow: bool,
    /// Level the panorama using the photo's shutter-time accelerometer sample.
    pub level_horizon: bool,
    /// Manual front and horizon, applied on top of automatic levelling.
    pub correction: Correction,
    /// Exposure, contrast and white balance. The logo of a cover keeps its colours.
    pub adjustments: Adjustments,
    /// Hide the bottom of the corrected panorama.
    pub cover: Option<Cover>,
}

impl Default for StitchOptions {
    fn default() -> Self {
        Self {
            width: None,
            optical_flow: true,
            level_horizon: true,
            correction: Correction::default(),
            adjustments: Adjustments::default(),
            cover: None,
        }
    }
}

/// What the user changed about a photo. Matches `Edits` in the frontend.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Edits {
    pub correction: Option<Correction>,
    pub cover: Option<Cover>,
    pub adjustments: Option<Adjustments>,
}

impl From<Edits> for StitchOptions {
    fn from(edits: Edits) -> Self {
        Self {
            correction: edits.correction.unwrap_or_default(),
            adjustments: edits.adjustments.unwrap_or_default(),
            cover: edits.cover,
            ..Default::default()
        }
    }
}

fn stitch_bytes(source: &[u8], options: StitchOptions) -> Result<RgbImage> {
    stitch_bytes_cancellable(source, options, &AtomicBool::new(false))
}

#[derive(Debug)]
pub(crate) struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Export cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub(crate) fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(Cancelled.into());
    }
    Ok(())
}

pub(crate) fn stitch_bytes_cancellable(
    source: &[u8],
    options: StitchOptions,
    cancelled: &AtomicBool,
) -> Result<RgbImage> {
    check_cancelled(cancelled)?;
    let calibration = Calibration::read(source)?;
    let width = options.width.unwrap_or(calibration.width);
    ensure!(
        (2..=16_384).contains(&width) && width.is_multiple_of(2),
        "Panorama width must be even and between 2 and 16384"
    );
    options.correction.validate()?;
    options.adjustments.validate()?;
    let cover = options
        .cover
        .map(|cover| anyhow::Ok((cover.load_logo(width)?, cover)))
        .transpose()?;
    let reader = ImageReader::with_format(Cursor::new(source), ImageFormat::Jpeg);
    // Check the JPEG header before allocating its decoded pixel buffer.
    let dimensions = ImageReader::with_format(Cursor::new(source), ImageFormat::Jpeg)
        .into_dimensions()
        .context("Could not read the INSP JPEG dimensions")?;
    ensure!(
        dimensions == (calibration.width, calibration.height),
        "Source image dimensions do not match lens calibration"
    );
    let image = reader
        .decode()
        .context("Could not decode the INSP JPEG")?
        .into_rgb8();
    let horizon = if options.level_horizon {
        HorizonFrame::read(source).unwrap_or_default()
    } else {
        HorizonFrame::default()
    }
    .corrected(options.correction);
    let mut panorama = projection::render(
        &image,
        calibration,
        width,
        options.optical_flow,
        horizon,
        cancelled,
    )
    .context("Could not stitch the dual-fisheye image")?;
    options.adjustments.apply(&mut panorama);
    if let Some((logo, cover)) = cover {
        cover.apply(&mut panorama, logo.as_ref());
    }
    Ok(panorama)
}

/// Render a 2:1 panorama in memory for use by a preview or an export.
pub fn stitch_insp(path: &Path, options: StitchOptions) -> Result<RgbImage> {
    let source = fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;
    stitch_bytes(&source, options)
}

/// Project the camera's small embedded dual-fisheye JPEG using the same
/// calibration and horizon as the full photo. Read only the calibration
/// trailer, so visible library rows do not need to decode the main image.
pub(crate) fn stitch_embedded_thumbnail(
    reader: &mut (impl Read + Seek),
    thumbnail: &RgbImage,
    original_dimensions: (u32, u32),
    exif: Option<&exif::Exif>,
    width: u32,
) -> Result<RgbImage> {
    let length = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(length.saturating_sub(100_000)))?;
    let mut trailer = Vec::new();
    reader.take(100_000).read_to_end(&mut trailer)?;
    let calibration = Calibration::read(&trailer)?;
    ensure!(
        (calibration.width, calibration.height) == original_dimensions,
        "Source image dimensions do not match lens calibration"
    );
    let calibration = calibration.scaled_to(thumbnail.dimensions())?;
    let horizon = exif.and_then(HorizonFrame::from_exif).unwrap_or_default();
    projection::render(
        thumbnail,
        calibration,
        width,
        false,
        horizon,
        &AtomicBool::new(false),
    )
}

/// Stitch and atomically publish a JPEG with Photo Sphere metadata.
/// Existing files are protected even if multiple exports use the same path.
pub fn export_insp(input: &Path, output: &Path, options: StitchOptions) -> Result<(u32, u32)> {
    let cancelled = AtomicBool::new(false);
    let (_, dimensions) =
        export_insp_cancellable(input, output, Existing::Refuse, options, &cancelled)?;
    Ok(dimensions)
}

/// Returns the published path, which has a number if `existing` asks for one.
pub(crate) fn export_insp_cancellable(
    input: &Path,
    output: &Path,
    existing: Existing,
    options: StitchOptions,
    cancelled: &AtomicBool,
) -> Result<(PathBuf, (u32, u32))> {
    check_cancelled(cancelled)?;
    check_available(output, existing)?;
    ensure!(
        output
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg"
            )),
        "Output must have a JPG or JPEG extension"
    );
    let modified = fs::metadata(input)?.modified()?;
    let source = fs::read(input).with_context(|| format!("Could not read {}", input.display()))?;
    let panorama = stitch_bytes_cancellable(&source, options, cancelled)?;
    check_cancelled(cancelled)?;
    let output =
        metadata::write_panorama(&source, &panorama, output, existing, modified, cancelled)?;
    Ok((output, panorama.dimensions()))
}

#[cfg(test)]
mod tests;
