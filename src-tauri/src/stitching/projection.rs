// SPDX-License-Identifier: MPL-2.0
use std::{
    f32::consts::{PI, TAU},
    sync::atomic::AtomicBool,
};

use anyhow::Result;
use image::RgbImage;
use opencv::{
    core::{self, Mat, ToInputArray, Vec2f, Vec3b},
    imgproc,
    prelude::*,
};

use super::calibration::{Calibration, Lens, lens_radius};
use super::check_cancelled;
use super::orientation::HorizonFrame;
use super::seam::{self, Gain, Seam};

const BLEND_ANGLE: f32 = 1.8 * PI / 180.0;
const BAND_HEIGHT: usize = 64;
const REMAP_BATCH: usize = 24_000;

pub(super) struct Projection {
    calibration: Calibration,
}

impl Projection {
    // alpha follows the circular lens boundary, beta measures distance from it.
    pub(super) fn map(&self, alpha: f32, beta: f32, right: bool) -> Vec2f {
        let (sin_alpha, cos_alpha) = alpha.sin_cos();
        let (sin_beta, cos_beta) = beta.sin_cos();
        let lens = if right {
            self.calibration.right
        } else {
            self.calibration.left
        };
        let sign = if right { 1.0 } else { -1.0 };
        self.project(
            lens,
            sign,
            cos_beta * cos_alpha,
            cos_beta * sin_alpha,
            sin_beta,
        )
    }

    fn project(&self, lens: Lens, sign: f32, x: f32, y: f32, z: f32) -> Vec2f {
        let [x, y, z] = lens
            .rotation
            .map(|row| row[0] * x + row[1] * y + row[2] * z);
        let angle = (z * sign).clamp(-1.0, 1.0).acos();
        let scale = lens_radius(angle) * lens.radius / x.hypot(y).max(1e-8);
        Vec2f::from_array([lens.x - sign * y * scale, lens.y - x * scale])
    }
}

struct BlendPixel {
    index: usize,
    right: Vec2f,
    weight: f32,
    /// Colour change of the right lens. The left lens gets the opposite.
    gain: Gain,
}

/// Position from 0 to 1 across a band of the given half width at the seam.
pub(super) fn ramp(beta: f32, half_width: f32) -> f32 {
    let t = ((beta / half_width + 1.0) * 0.5).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn render(
    image: &RgbImage,
    calibration: Calibration,
    width: u32,
    optical_flow: bool,
    horizon: HorizonFrame,
    cancelled: &AtomicBool,
) -> Result<RgbImage> {
    check_cancelled(cancelled)?;
    let source = Mat::new_rows_cols_with_bytes::<Vec3b>(
        image.height() as i32,
        image.width() as i32,
        image.as_raw(),
    )?;
    let projection = Projection { calibration };
    let seam = optical_flow
        .then(|| Seam::estimate(&projection, &source))
        .transpose()?;
    let height = width / 2;
    let longitudes = longitudes(width);
    let mut output = Vec::with_capacity(width as usize * height as usize * 3);

    // Render bands to avoid holding full-resolution coordinate maps for both lenses.
    for start in (0..height as usize).step_by(BAND_HEIGHT) {
        check_cancelled(cancelled)?;
        let end = (start + BAND_HEIGHT).min(height as usize);
        let band = BandMap::new(
            &projection,
            width,
            start..end,
            &longitudes,
            horizon,
            seam.as_ref(),
        );
        band.render(&source, width, imgproc::INTER_CUBIC, &mut output)?;
    }
    RgbImage::from_raw(width, height, output)
        .ok_or_else(|| anyhow::anyhow!("Invalid panorama buffer"))
}

struct BandMap {
    coordinates: Vec<Vec2f>,
    /// Colour changes for pixels near the seam that use a single lens.
    gains: Vec<(usize, Gain)>,
    blend: Vec<BlendPixel>,
}

impl BandMap {
    fn new(
        projection: &Projection,
        width: u32,
        rows: std::ops::Range<usize>,
        longitudes: &[(f32, f32)],
        horizon: HorizonFrame,
        seam: Option<&Seam>,
    ) -> Self {
        let calibration = projection.calibration;
        let height = width / 2;
        let mut coordinates = Vec::with_capacity(rows.len() * width as usize);
        let mut gains = Vec::new();
        let mut blend = Vec::new();
        let blend_limit = BLEND_ANGLE.sin();
        // Only the blend needs seam coordinates when nothing is corrected.
        let seam_limit = seam.map_or(blend_limit, |_| seam::REACH.sin());
        for row in rows {
            let latitude = PI / 2.0 - (row as f32 + 0.5) / height as f32 * PI;
            let (y, cos_lat) = latitude.sin_cos();
            for &(sin_lon, cos_lon) in longitudes {
                let (x, y, z) = horizon.camera_direction(cos_lat * sin_lon, y, cos_lat * cos_lon);
                let is_right = z >= 0.0;
                if z.abs() >= seam_limit {
                    let (lens, sign) = if is_right {
                        (calibration.right, 1.0)
                    } else {
                        (calibration.left, -1.0)
                    };
                    coordinates.push(projection.project(lens, sign, x, y, z));
                    continue;
                }
                let alpha = y.atan2(x);
                let beta = z.asin();
                let warp = seam.map(|seam| seam.warp(alpha, beta)).unwrap_or_default();
                let gain = seam.map_or([0.0; 3], |seam| seam.gain(alpha, beta));
                let index = coordinates.len();
                let map = |right| {
                    let (da, db) = if right { warp.right } else { warp.left };
                    projection.map(alpha + da, beta + db, right)
                };
                if z.abs() >= blend_limit {
                    let sign = if is_right { 1.0 } else { -1.0 };
                    gains.push((index, gain.map(|value| value * sign)));
                    coordinates.push(map(is_right));
                    continue;
                }
                blend.push(BlendPixel {
                    index,
                    right: map(true),
                    weight: ramp(beta, BLEND_ANGLE),
                    gain,
                });
                coordinates.push(map(false));
            }
        }
        Self {
            coordinates,
            gains,
            blend,
        }
    }

    fn render(
        &self,
        source: &impl ToInputArray,
        width: u32,
        interpolation: i32,
        output: &mut Vec<u8>,
    ) -> Result<()> {
        let rows = self.coordinates.len() / width as usize;
        let map = Mat::new_rows_cols_with_data(rows as i32, width as i32, &self.coordinates)?;
        let mut band = Mat::default();
        imgproc::remap_def(source, &mut band, &map, &core::no_array(), interpolation)?;
        let band_pixels = band.data_typed_mut::<Vec3b>()?;

        for &(index, gain) in &self.gains {
            let pixel = &mut band_pixels[index];
            *pixel = seam::recolour(*pixel, gain)
                .map(|value| value.round() as u8)
                .into();
        }

        // OpenCV remap limits each axis to 32767 pixels.
        for batch in self.blend.chunks(REMAP_BATCH) {
            let right_coordinates: Vec<_> = batch.iter().map(|pixel| pixel.right).collect();
            let right_map = Mat::from_slice(&right_coordinates)?;
            let mut samples = Mat::default();
            imgproc::remap_def(
                source,
                &mut samples,
                &right_map,
                &core::no_array(),
                interpolation,
            )?;
            for (pixel, right) in batch.iter().zip(samples.data_typed::<Vec3b>()?) {
                let output = &mut band_pixels[pixel.index];
                let left = seam::recolour(*output, pixel.gain.map(|value| -value));
                let right = seam::recolour(*right, pixel.gain);
                for channel in 0..3 {
                    output[channel] = (left[channel] * (1.0 - pixel.weight)
                        + right[channel] * pixel.weight)
                        .round() as u8;
                }
            }
        }
        output.extend_from_slice(band.data_bytes()?);
        Ok(())
    }
}

/// A fixed lens mapping with cached coordinates for consecutive video frames.
/// A stable seam blend avoids frame-to-frame optical-flow flicker.
pub(super) struct FixedProjection {
    width: u32,
    calibration: Calibration,
    bands: Vec<BandMap>,
}

impl FixedProjection {
    pub(super) fn new(
        calibration: Calibration,
        width: u32,
        horizon: HorizonFrame,
        cancelled: &AtomicBool,
    ) -> Result<Self> {
        let projection = Projection { calibration };
        let longitudes = longitudes(width);
        let height = width as usize / 2;
        let mut bands = Vec::new();
        for start in (0..height).step_by(BAND_HEIGHT) {
            check_cancelled(cancelled)?;
            let end = (start + BAND_HEIGHT).min(height);
            bands.push(BandMap::new(
                &projection,
                width,
                start..end,
                &longitudes,
                horizon,
                None,
            ));
        }
        Ok(Self {
            width,
            calibration,
            bands,
        })
    }

    pub(super) fn render(
        &self,
        frame: &[u8],
        output: &mut Vec<u8>,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        let source = Mat::new_rows_cols_with_bytes::<Vec3b>(
            self.calibration.height as i32,
            self.calibration.width as i32,
            frame,
        )?;
        output.clear();
        for band in &self.bands {
            check_cancelled(cancelled)?;
            band.render(&source, self.width, imgproc::INTER_LINEAR, output)?;
        }
        Ok(())
    }
}

fn longitudes(width: u32) -> Vec<(f32, f32)> {
    (0..width)
        .map(|col| (((col as f32 + 0.5) / width as f32) * TAU - PI).sin_cos())
        .collect()
}
