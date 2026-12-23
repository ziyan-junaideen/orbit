use std::{
    f32::consts::{PI, TAU},
    sync::atomic::AtomicBool,
};

use anyhow::Result;
use image::RgbImage;
use opencv::{
    core::{self, Mat, Size, ToInputArray, Vec2f, Vec3b},
    imgproc,
    prelude::*,
    video,
};

use super::calibration::{Calibration, Lens};
use super::check_cancelled;
use super::orientation::HorizonFrame;

const STRIP_WIDTH: usize = 2048;
const STRIP_HEIGHT: usize = 97;
const STRIP_ANGLE: f32 = 7.0 * PI / 180.0;
const SEAM_ANGLE: f32 = 5.7 * PI / 180.0;
const BLEND_ANGLE: f32 = 1.8 * PI / 180.0;
const STRIP_PADDING: i32 = 48;
const BAND_HEIGHT: usize = 64;
const REMAP_BATCH: usize = 24_000;

struct Projection {
    calibration: Calibration,
    focal: f32,
    mean_radius: f32,
}

impl Projection {
    fn new(calibration: Calibration, fov: f32) -> Self {
        Self {
            calibration,
            focal: calibration.height as f32 / 2.0 / (fov / 2.0).to_radians(),
            mean_radius: (calibration.left.radius + calibration.right.radius) / 2.0,
        }
    }

    // alpha follows the circular lens boundary, beta measures distance from it.
    fn map(&self, alpha: f32, beta: f32, right: bool) -> Vec2f {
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
        let angle = (z * sign).clamp(-1.0, 1.0).acos();
        let radial = angle * self.focal * lens.radius / self.mean_radius;
        let scale = radial / x.hypot(y).max(1e-8);
        Vec2f::from_array([lens.x - sign * y * scale, lens.y - x * scale])
    }

    fn strip(&self, source: &impl ToInputArray, right: bool) -> Result<Mat> {
        let mut coordinates = Vec::with_capacity(STRIP_WIDTH * STRIP_HEIGHT);
        for row in 0..STRIP_HEIGHT {
            let beta = -STRIP_ANGLE + row as f32 / (STRIP_HEIGHT - 1) as f32 * 2.0 * STRIP_ANGLE;
            for col in 0..STRIP_WIDTH {
                let alpha = col as f32 / STRIP_WIDTH as f32 * TAU - PI;
                coordinates.push(self.map(alpha, beta, right));
            }
        }
        let map =
            Mat::new_rows_cols_with_data(STRIP_HEIGHT as i32, STRIP_WIDTH as i32, &coordinates)?;
        let mut strip = Mat::default();
        imgproc::remap_def(
            source,
            &mut strip,
            &map,
            &core::no_array(),
            imgproc::INTER_LINEAR,
        )?;

        let mut gray = Mat::default();
        imgproc::cvt_color_def(&strip, &mut gray, imgproc::COLOR_RGB2GRAY)?;
        let mut padded = Mat::default();
        core::copy_make_border_def(
            &gray,
            &mut padded,
            0,
            0,
            STRIP_PADDING,
            STRIP_PADDING,
            core::BORDER_WRAP,
        )?;
        Ok(padded)
    }
}

struct SeamFlow {
    pixels: Mat,
}

impl SeamFlow {
    fn estimate(projection: &Projection, source: &impl ToInputArray) -> Result<Self> {
        let left = projection.strip(source, false)?;
        let right = projection.strip(source, true)?;
        let mut dis = video::DISOpticalFlow::create(video::DISOpticalFlow_PRESET_MEDIUM)?;
        let mut forward = Mat::default();
        let mut backward = Mat::default();
        dis.calc(&left, &right, &mut forward)?;
        dis.calc(&right, &left, &mut backward)?;

        // Combine bidirectional estimates and discard the periodic padding.
        let bounds = core::Rect::new(STRIP_PADDING, 0, STRIP_WIDTH as i32, STRIP_HEIGHT as i32);
        let forward = forward.roi(bounds)?;
        let backward = backward.roi(bounds)?;
        let mut combined = Mat::default();
        core::add_weighted_def(&forward, 0.5, &backward, -0.5, 0.0, &mut combined)?;
        let mut blurred = Mat::default();
        imgproc::gaussian_blur_def(&combined, &mut blurred, Size::new(0, 0), 2.0)?;
        for pixel in blurred.data_typed_mut::<Vec2f>()? {
            for value in pixel.iter_mut() {
                *value = if value.is_finite() {
                    value.clamp(-18.0, 18.0)
                } else {
                    0.0
                };
            }
        }
        Ok(Self { pixels: blurred })
    }

    fn displacement(pixels: &[Vec2f], alpha: f32, beta: f32) -> (f32, f32) {
        let x = (alpha + PI) / TAU * STRIP_WIDTH as f32;
        let y = ((beta + STRIP_ANGLE) / (2.0 * STRIP_ANGLE) * (STRIP_HEIGHT - 1) as f32)
            .clamp(0.0, (STRIP_HEIGHT - 1) as f32);
        let x0 = x.floor() as usize % STRIP_WIDTH;
        let x1 = (x0 + 1) % STRIP_WIDTH;
        let y0 = y.floor() as usize;
        let y1 = (y0 + 1).min(STRIP_HEIGHT - 1);
        let tx = x.fract();
        let ty = y.fract();
        let sample = |channel| {
            let top = pixels[y0 * STRIP_WIDTH + x0][channel] * (1.0 - tx)
                + pixels[y0 * STRIP_WIDTH + x1][channel] * tx;
            let bottom = pixels[y1 * STRIP_WIDTH + x0][channel] * (1.0 - tx)
                + pixels[y1 * STRIP_WIDTH + x1][channel] * tx;
            top * (1.0 - ty) + bottom * ty
        };
        let fade = (1.0 - beta.abs() / SEAM_ANGLE).clamp(0.0, 1.0);
        (
            sample(0) * TAU / STRIP_WIDTH as f32 * fade,
            sample(1) * 2.0 * STRIP_ANGLE / (STRIP_HEIGHT - 1) as f32 * fade,
        )
    }
}

struct BlendPixel {
    index: usize,
    right: Vec2f,
    weight: f32,
}

fn blend_weight(beta: f32) -> f32 {
    let t = ((beta / BLEND_ANGLE + 1.0) * 0.5).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn render(
    image: &RgbImage,
    calibration: Calibration,
    width: u32,
    fov: f32,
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
    let projection = Projection::new(calibration, fov);
    let flow = optical_flow
        .then(|| SeamFlow::estimate(&projection, &source))
        .transpose()?;
    let flow_pixels = flow
        .as_ref()
        .map(|flow| flow.pixels.data_typed::<Vec2f>())
        .transpose()?;
    let height = width / 2;
    let longitudes: Vec<_> = (0..width)
        .map(|col| (((col as f32 + 0.5) / width as f32) * TAU - PI).sin_cos())
        .collect();
    let mut output = Vec::with_capacity(width as usize * height as usize * 3);
    let blend_limit = BLEND_ANGLE.sin();

    // Render bands to avoid holding full-resolution coordinate maps for both lenses.
    for start in (0..height as usize).step_by(BAND_HEIGHT) {
        check_cancelled(cancelled)?;
        let end = (start + BAND_HEIGHT).min(height as usize);
        let mut coordinates = Vec::with_capacity((end - start) * width as usize);
        let mut blend = Vec::new();
        for row in start..end {
            let latitude = PI / 2.0 - (row as f32 + 0.5) / height as f32 * PI;
            let (y, cos_lat) = latitude.sin_cos();
            for &(sin_lon, cos_lon) in &longitudes {
                // Rotate the world ray into the raw camera's frame before
                // choosing the lens and sampling its seam correction.
                let (x, y, z) = horizon.camera_direction(cos_lat * sin_lon, y, cos_lat * cos_lon);
                // Outside the blend interval the contributing lens has zero
                // displacement, so only its direct projection is needed.
                if z.abs() >= blend_limit {
                    let (lens, sign) = if z < 0.0 {
                        (calibration.left, -1.0)
                    } else {
                        (calibration.right, 1.0)
                    };
                    coordinates.push(projection.project(lens, sign, x, y, z));
                    continue;
                }
                let alpha = y.atan2(x);
                let beta = z.asin();
                let (da, db) = flow_pixels
                    .map(|pixels| SeamFlow::displacement(pixels, alpha, beta))
                    .unwrap_or((0.0, 0.0));
                let weight = blend_weight(beta);
                blend.push(BlendPixel {
                    index: coordinates.len(),
                    right: projection.map(
                        alpha + da * (1.0 - weight),
                        beta + db * (1.0 - weight),
                        true,
                    ),
                    weight,
                });
                coordinates.push(projection.map(alpha - da * weight, beta - db * weight, false));
            }
        }
        let map = Mat::new_rows_cols_with_data((end - start) as i32, width as i32, &coordinates)?;
        let mut band = Mat::default();
        imgproc::remap_def(
            &source,
            &mut band,
            &map,
            &core::no_array(),
            imgproc::INTER_CUBIC,
        )?;
        let band_pixels = band.data_typed_mut::<Vec3b>()?;

        // OpenCV remap limits each axis to 32767 pixels.
        for batch in blend.chunks(REMAP_BATCH) {
            let right_coordinates: Vec<_> = batch.iter().map(|pixel| pixel.right).collect();
            let right_map = Mat::from_slice(&right_coordinates)?;
            let mut samples = Mat::default();
            imgproc::remap_def(
                &source,
                &mut samples,
                &right_map,
                &core::no_array(),
                imgproc::INTER_CUBIC,
            )?;
            for (pixel, right) in batch.iter().zip(samples.data_typed::<Vec3b>()?) {
                let left = &mut band_pixels[pixel.index];
                for channel in 0..3 {
                    left[channel] = (left[channel] as f32 * (1.0 - pixel.weight)
                        + right[channel] as f32 * pixel.weight)
                        as u8;
                }
            }
        }
        output.extend_from_slice(band.data_bytes()?);
    }
    RgbImage::from_raw(width, height, output)
        .ok_or_else(|| anyhow::anyhow!("Invalid panorama buffer"))
}
