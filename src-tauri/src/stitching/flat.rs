// SPDX-License-Identifier: MPL-2.0
//! Flat (rectilinear) photos framed in the 360° preview.

use std::{f32::consts::TAU, sync::atomic::AtomicBool};

use anyhow::{Result, ensure};
use image::RgbImage;
use opencv::{
    core::{self, Mat, Vec2f, Vec3b},
    imgproc,
    prelude::*,
};
use serde::Deserialize;

use super::check_cancelled;

/// Pixels added around the panorama so cubic sampling never leaves it.
const PADDING: usize = 4;
const BAND_HEIGHT: usize = 64;
/// OpenCV's remap limits each source axis to 32767 pixels.
const MAX_PANORAMA_WIDTH: u32 = 32_766 - 2 * PADDING as u32;

#[derive(Clone, Copy, Debug, Deserialize)]
pub(crate) enum Aspect {
    #[serde(rename = "16:9")]
    Landscape,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "9:16")]
    Portrait,
}

impl Aspect {
    fn ratio(self) -> f32 {
        match self {
            Self::Landscape => 16.0 / 9.0,
            Self::Square => 1.0,
            Self::Portrait => 9.0 / 16.0,
        }
    }
}

/// The part of a panorama inside the preview's frame. Angles are in degrees.
#[derive(Clone, Copy, Debug, Deserialize)]
pub(crate) struct FlatView {
    /// Heading, clockwise from the centre of the panorama.
    pub yaw: f32,
    /// Elevation, from -90 straight down to 90 straight up.
    pub pitch: f32,
    /// Vertical field of view of the frame.
    pub fov: f32,
    pub aspect: Aspect,
}

impl FlatView {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.yaw.is_finite() && (-90.0..=90.0).contains(&self.pitch),
            "Invalid view direction"
        );
        ensure!(
            (1.0..=120.0).contains(&self.fov),
            "The view must cover between 1 and 120 degrees"
        );
        Ok(())
    }

    /// Focal length and output size, all in pixels. A flat photo is least
    /// detailed at its centre, where this matches the panorama pixel for pixel.
    fn size(&self, panorama_width: u32) -> (f32, u32, u32) {
        let focal = panorama_width as f32 / TAU;
        let height = 2.0 * focal * (self.fov / 2.0).to_radians().tan();
        let pixels = |length: f32| (length.round() as u32).max(1);
        (focal, pixels(height * self.aspect.ratio()), pixels(height))
    }

    pub fn render(&self, panorama: RgbImage, cancelled: &AtomicBool) -> Result<RgbImage> {
        self.validate()?;
        let (source_width, source_height) = panorama.dimensions();
        ensure!(
            source_width > 0 && source_width == source_height * 2,
            "A panorama must be twice as wide as it is high"
        );
        ensure!(
            source_width <= MAX_PANORAMA_WIDTH,
            "Panoramas wider than {MAX_PANORAMA_WIDTH} pixels are not supported"
        );
        check_cancelled(cancelled)?;
        let padded = pad(&panorama);
        drop(panorama);
        let source = Mat::new_rows_cols_with_bytes::<Vec3b>(
            source_height as i32 + 2 * PADDING as i32,
            source_width as i32 + 2 * PADDING as i32,
            &padded,
        )?;

        let (focal, width, height) = self.size(source_width);
        let (sin_yaw, cos_yaw) = self.yaw.to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.to_radians().sin_cos();
        // One radian spans the same number of panorama pixels on both axes.
        let scale = source_width as f32 / TAU;
        let offset = PADDING as f32 - 0.5;
        let mut output = Vec::with_capacity(width as usize * height as usize * 3);
        let mut coordinates = Vec::with_capacity(width as usize * BAND_HEIGHT);
        for start in (0..height).step_by(BAND_HEIGHT) {
            check_cancelled(cancelled)?;
            let end = (start + BAND_HEIGHT as u32).min(height);
            coordinates.clear();
            for row in start..end {
                let up = height as f32 / 2.0 - (row as f32 + 0.5);
                // Tilt the ray, then turn it. Its heading stays defined when
                // the view looks straight up or down.
                let y = up * cos_pitch + focal * sin_pitch;
                let ahead = focal * cos_pitch - up * sin_pitch;
                for col in 0..width {
                    let right = col as f32 + 0.5 - width as f32 / 2.0;
                    let x = right * cos_yaw + ahead * sin_yaw;
                    let z = ahead * cos_yaw - right * sin_yaw;
                    let longitude = x.atan2(z);
                    let latitude = y.atan2(x.hypot(z));
                    coordinates.push(Vec2f::from_array([
                        source_width as f32 / 2.0 + longitude * scale + offset,
                        source_height as f32 / 2.0 - latitude * scale + offset,
                    ]));
                }
            }
            let map = Mat::new_rows_cols_with_data(
                (end - start) as i32,
                width as i32,
                coordinates.as_slice(),
            )?;
            let mut band = Mat::default();
            imgproc::remap_def(
                &source,
                &mut band,
                &map,
                &core::no_array(),
                imgproc::INTER_CUBIC,
            )?;
            output.extend_from_slice(band.data_bytes()?);
        }
        RgbImage::from_raw(width, height, output)
            .ok_or_else(|| anyhow::anyhow!("Invalid photo buffer"))
    }
}

/// Surround a panorama with the pixels that continue it on the sphere: across
/// its left and right edges, and over each pole to the opposite heading.
fn pad(panorama: &RgbImage) -> Vec<u8> {
    let (width, height) = (panorama.width() as usize, panorama.height() as usize);
    let pixels = panorama.as_raw();
    let mut padded = Vec::with_capacity((width + 2 * PADDING) * (height + 2 * PADDING) * 3);
    for row in 0..height + 2 * PADDING {
        let (row, turn) = if row < PADDING {
            (PADDING - 1 - row, width / 2)
        } else if row < height + PADDING {
            (row - PADDING, 0)
        } else {
            ((2 * height + PADDING - 1).saturating_sub(row), width / 2)
        };
        // Tiny panoramas can be smaller than the padding.
        let line = &pixels[row.min(height - 1) * width * 3..][..width * 3];
        let mut col = (turn + width * PADDING - PADDING) % width;
        let mut remaining = width + 2 * PADDING;
        while remaining > 0 {
            let run = remaining.min(width - col);
            padded.extend_from_slice(&line[col * 3..(col + run) * 3]);
            remaining -= run;
            col = 0;
        }
    }
    padded
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    const ASPECTS: [Aspect; 3] = [Aspect::Landscape, Aspect::Square, Aspect::Portrait];

    fn render(panorama: &RgbImage, view: FlatView) -> RgbImage {
        view.render(panorama.clone(), &AtomicBool::new(false))
            .unwrap()
    }

    /// A panorama whose colors are the direction each pixel faces, so every
    /// pixel of a flat photo tells where it was sampled from.
    fn directions(width: u32) -> RgbImage {
        RgbImage::from_fn(width, width / 2, |col, row| {
            let longitude = ((col as f32 + 0.5) / width as f32 - 0.5) * TAU;
            let latitude = (0.5 - (row as f32 + 0.5) / (width / 2) as f32) * TAU / 2.0;
            let direction = [
                latitude.cos() * longitude.sin(),
                latitude.sin(),
                latitude.cos() * longitude.cos(),
            ];
            Rgb(direction.map(|value| (127.5 + 127.5 * value).round() as u8))
        })
    }

    /// The viewer's camera: a look-at basis with the up vector pointing to the
    /// zenith, in three.js coordinates where the panorama's centre is at -z.
    fn viewer_direction(view: FlatView, x: f64, y: f64) -> [f64; 3] {
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let normalize = |v: [f64; 3]| {
            let length = v.iter().map(|value| value * value).sum::<f64>().sqrt();
            v.map(|value| value / length)
        };
        let azimuth = f64::from(view.yaw).to_radians();
        let elevation = f64::from(view.pitch).clamp(-89.99, 89.99).to_radians();
        let ahead = [
            elevation.cos() * azimuth.sin(),
            elevation.sin(),
            -elevation.cos() * azimuth.cos(),
        ];
        let right = normalize(cross(ahead, [0.0, 1.0, 0.0]));
        let up = cross(right, ahead);
        let half = (f64::from(view.fov) / 2.0).to_radians().tan();
        let across = x * half * f64::from(view.aspect.ratio());
        let [a, b, c] = normalize(std::array::from_fn(|axis| {
            ahead[axis] + right[axis] * across + up[axis] * y * half
        }));
        [a, b, -c]
    }

    #[test]
    fn matches_the_viewer_camera_at_the_edges_and_poles() {
        let panorama = directions(1024);
        for (yaw, pitch) in [
            (0.0, 0.0),
            (37.0, -25.0),
            (180.0, 0.0),
            (-180.0, 10.0),
            (359.0, 80.0),
            (120.0, 90.0),
            (-75.0, -90.0),
        ] {
            for aspect in ASPECTS {
                for fov in [25.0, 100.0] {
                    let view = FlatView {
                        yaw,
                        pitch,
                        fov,
                        aspect,
                    };
                    let photo = render(&panorama, view);
                    let (width, height) = photo.dimensions();
                    for (col, row, pixel) in photo.enumerate_pixels() {
                        let x = (f64::from(col) + 0.5) / f64::from(width) * 2.0 - 1.0;
                        let y = 1.0 - (f64::from(row) + 0.5) / f64::from(height) * 2.0;
                        let expected = viewer_direction(view, x, y);
                        for channel in 0..3 {
                            let value = (f64::from(pixel[channel]) - 127.5) / 127.5;
                            assert!(
                                (value - expected[channel]).abs() < 0.02,
                                "{view:?} at {col},{row}: {pixel:?} instead of {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn keeps_the_frame_upright_and_unmirrored() {
        // Four headings in different colors, with a white sky.
        let panorama = RgbImage::from_fn(512, 256, |col, row| {
            if row < 64 {
                return Rgb([255, 255, 255]);
            }
            match (col + 64) % 512 / 128 {
                0 => Rgb([220, 20, 20]),
                1 => Rgb([20, 220, 20]),
                2 => Rgb([20, 20, 220]),
                _ => Rgb([220, 220, 20]),
            }
        });
        let photo = render(
            &panorama,
            FlatView {
                yaw: 180.0,
                pitch: 0.0,
                fov: 100.0,
                aspect: Aspect::Landscape,
            },
        );
        let (width, height) = photo.dimensions();
        // Behind the viewer is the panorama's seam. Its right edge is on the left.
        assert!(photo.get_pixel(width / 2, height / 2)[0] > 200);
        assert_eq!(photo.get_pixel(2, height / 2), &Rgb([220, 220, 20]));
        assert_eq!(photo.get_pixel(width - 3, height / 2), &Rgb([20, 220, 20]));
        assert_eq!(photo.get_pixel(width / 2, 1), &Rgb([255, 255, 255]));
    }

    #[test]
    fn leaves_no_seam_at_the_edges_or_poles() {
        let panorama = RgbImage::from_pixel(256, 128, Rgb([90, 140, 200]));
        for pitch in [-90.0, 0.0, 90.0] {
            for aspect in ASPECTS {
                let photo = render(
                    &panorama,
                    FlatView {
                        yaw: 180.0,
                        pitch,
                        fov: 100.0,
                        aspect,
                    },
                );
                assert!(photo.pixels().all(|pixel| pixel == &Rgb([90, 140, 200])));
            }
        }
        // Panoramas smaller than the padding are still surrounded completely.
        let tiny = RgbImage::from_pixel(2, 1, Rgb([90, 140, 200]));
        assert_eq!(pad(&tiny), [90, 140, 200].repeat(10 * 9));
    }

    #[test]
    fn output_size_follows_the_zoom_and_panorama() {
        let size = |fov, aspect, width| {
            let view = FlatView {
                yaw: 0.0,
                pitch: 0.0,
                fov,
                aspect,
            };
            let (_, width, height) = view.size(width);
            (width, height)
        };
        assert_eq!(size(90.0, Aspect::Square, 6080), (1935, 1935));
        assert_eq!(size(90.0, Aspect::Landscape, 6080), (3441, 1935));
        assert_eq!(size(90.0, Aspect::Portrait, 6080), (1089, 1935));
        assert_eq!(size(90.0, Aspect::Square, 3040), (968, 968));
        assert_eq!(size(25.0, Aspect::Square, 6080), (429, 429));

        // Neighbouring pixels at the centre are one panorama pixel apart.
        let panorama = RgbImage::from_fn(1024, 512, |col, _| Rgb([(col % 256) as u8; 3]));
        let photo = render(
            &panorama,
            FlatView {
                yaw: 45.0,
                pitch: 0.0,
                fov: 40.0,
                aspect: Aspect::Square,
            },
        );
        let (x, y) = (photo.width() / 2, photo.height() / 2);
        let step = i16::from(photo.get_pixel(x + 10, y)[0]) - i16::from(photo.get_pixel(x, y)[0]);
        assert!((9..=11).contains(&step), "{step}");
    }

    #[test]
    fn rejects_invalid_views() {
        let view = FlatView {
            yaw: 0.0,
            pitch: 0.0,
            fov: 70.0,
            aspect: Aspect::Square,
        };
        assert!(view.validate().is_ok());
        for invalid in [
            FlatView { fov: 0.0, ..view },
            FlatView { fov: 180.0, ..view },
            FlatView {
                fov: f32::NAN,
                ..view
            },
            FlatView {
                pitch: 91.0,
                ..view
            },
            FlatView {
                yaw: f32::INFINITY,
                ..view
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?}");
        }
        assert!(
            view.render(RgbImage::new(100, 100), &AtomicBool::new(false))
                .is_err()
        );
        assert!(
            view.render(RgbImage::new(128, 64), &AtomicBool::new(true))
                .unwrap_err()
                .is::<super::super::Cancelled>()
        );
    }
}
