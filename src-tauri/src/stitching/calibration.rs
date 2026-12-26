// SPDX-License-Identifier: MPL-2.0
use anyhow::{Context, Result, ensure};
use serde::Serialize;

/// Distance from the lens centre, as a share of the calibrated radius, for a
/// ray at `angle` radians from the optical axis. These are the coefficients of
/// `angle`, `angle³`, `angle⁵` and `angle⁷`, measured from matches in the lens
/// overlap and straight edges across the photos described in
/// `docs/stitching.md`. The video preview shader uses the same curve.
pub(super) const LENS_CURVE: [f32; 4] = [0.5773, 0.0194, -0.0009, -0.002];
/// The curve is only meaningful inside the image circle.
const MAX_ANGLE: f32 = 1.8;

/// Larger angles than this are another convention, not a mounting tolerance.
const MAX_MISALIGNMENT: f32 = 5.0;

/// The ONE X records video from the central 2880 of its 3040 photo pixels, and
/// calibrates only the photo layout.
const PHOTO_HEIGHT: u32 = 3040;
const VIDEO_CROP: f32 = 2880.0;

pub(super) fn lens_radius(angle: f32) -> f32 {
    let angle = angle.min(MAX_ANGLE);
    let square = angle * angle;
    let [a, b, c, d] = LENS_CURVE;
    angle * (a + square * (b + square * (c + square * d)))
}

type Rotation = [[f32; 3]; 3];
const IDENTITY: Rotation = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Lens {
    pub radius: f32,
    pub x: f32,
    pub y: f32,
    /// Maps a camera direction into the lens's own axes.
    pub rotation: Rotation,
}

/// The mounting error of the right lens relative to the left one, from its
/// recorded yaw, pitch and roll in degrees. An ideal pair has a roll of 180.
fn mounting(yaw: f32, pitch: f32, roll: f32) -> Rotation {
    let angles = [yaw, -pitch, 180.0 - roll];
    if angles.iter().any(|angle| angle.abs() > MAX_MISALIGNMENT) {
        return IDENTITY;
    }
    let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|angle| angle.to_radians().sin_cos());
    // Transpose of Rz · Ry · Rx, which turns the lens into the camera's axes.
    [
        [cz * cy, sz * cy, -sy],
        [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx],
        [cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx],
    ]
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Calibration {
    pub left: Lens,
    pub right: Lens,
    pub width: u32,
    pub height: u32,
}

impl Calibration {
    pub(super) fn scaled_to(self, (width, height): (u32, u32)) -> Result<Self> {
        ensure!(
            width > 0 && width == height.saturating_mul(2),
            "Unsupported embedded lens layout"
        );
        let scale = width as f32 / self.width as f32;
        let scale_lens = |lens: Lens| Lens {
            radius: lens.radius * scale,
            x: lens.x * scale,
            y: lens.y * scale,
            ..lens
        };
        Ok(Self {
            left: scale_lens(self.left),
            right: scale_lens(self.right),
            width,
            height,
        })
    }

    /// The lens geometry of a video frame, which has a narrower field of view
    /// than a photo from the same sensor.
    pub(super) fn for_video(mut self, dimensions: (u32, u32)) -> Result<Self> {
        if self.height == PHOTO_HEIGHT {
            let margin = (PHOTO_HEIGHT as f32 - VIDEO_CROP) / 2.0;
            self.left.x -= margin;
            self.right.x -= 3.0 * margin;
            self.left.y -= margin;
            self.right.y -= margin;
            self.width = 2 * VIDEO_CROP as u32;
            self.height = VIDEO_CROP as u32;
        }
        self.scaled_to(dimensions)
    }

    pub fn read(source: &[u8]) -> Result<Self> {
        // The original ONE records its lens geometry in the proprietary JPEG trailer.
        let trailer = &source[source.len().saturating_sub(100_000)..];
        let start = trailer
            .windows(3)
            .position(|bytes| bytes == b"n2_")
            .context("Legacy n2 lens calibration was not found")?;
        let record = &trailer[start + 3..];
        let end = record
            .iter()
            .position(|byte| !byte.is_ascii_digit() && !b"._-".contains(byte))
            .unwrap_or(record.len());
        let values = std::str::from_utf8(&record[..end])?
            .split('_')
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .context("Invalid n2 lens calibration")?;
        ensure!(values.len() >= 14, "Incomplete n2 lens calibration");
        ensure!(
            values.iter().all(|value| value.is_finite()),
            "Non-finite lens calibration"
        );

        let (width, height) = (values[12], values[13]);
        ensure!(
            width == 2.0 * height && height >= 1.0 && width <= 16_384.0 && height.fract() == 0.0,
            "Unsupported dual-fisheye dimensions"
        );
        let left = Lens {
            radius: values[0],
            x: values[1],
            y: values[2],
            rotation: IDENTITY,
        };
        let right = Lens {
            radius: values[6],
            x: values[7],
            y: values[8],
            rotation: mounting(values[9], values[10], values[11]),
        };
        for lens in [left, right] {
            ensure!(
                lens.radius > 0.0
                    && lens.radius <= height
                    && (0.0..width).contains(&lens.x)
                    && (0.0..height).contains(&lens.y),
                "Invalid lens radius or center"
            );
        }
        ensure!(
            left.x < width / 2.0 && right.x >= width / 2.0,
            "Unsupported lens layout"
        );

        Ok(Self {
            left,
            right,
            width: width as u32,
            height: height as u32,
        })
    }
}
