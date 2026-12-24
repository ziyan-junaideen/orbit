// SPDX-License-Identifier: MPL-2.0
use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Lens {
    pub radius: f32,
    pub x: f32,
    pub y: f32,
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
        };
        Ok(Self {
            left: scale_lens(self.left),
            right: scale_lens(self.right),
            width,
            height,
        })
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
        };
        let right = Lens {
            radius: values[6],
            x: values[7],
            y: values[8],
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
