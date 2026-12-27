// SPDX-License-Identifier: MPL-2.0
//! Hides the tripod, stick or hand at the bottom of a panorama.
//!
//! The cover is drawn on a plane below the camera, as if painted on the floor,
//! so it is round and undistorted when looking straight down. Positions on it
//! are measured from the bottom, with its radius as the unit. The first axis
//! points to the right of the panorama's front and the second towards it.
//! Keep in step with `src/coverMesh.ts`, which draws the same cover in the preview.

use std::{
    f32::consts::{PI, TAU},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageReader, Limits, RgbImage, Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use serde::Deserialize;

/// The cover is solid up to this radius and fades out from there to its edge.
const SOLID: f32 = 0.75;
/// Grid cells along one radius. The blur is much wider than a cell, so an
/// export and its smaller preview get the same colours.
const CELLS: usize = 24;
/// Standard deviation of the blur in cells, a quarter of the radius.
const SIGMA: f32 = CELLS as f32 / 4.0;
/// Cells that the blur reaches in each direction, also beyond the edge.
const REACH: usize = 3 * CELLS / 4;
/// Samples along each side of a cell.
const SAMPLES: usize = 4;
/// Share of the solid part that a logo fills, which leaves room for smooth edges.
const LOGO_SHARE: f32 = 0.98;
const MAX_LOGO_SIZE: u32 = 4096;
const LOGO_PREVIEW_SIZE: u32 = 1024;

/// A round cover at the bottom of a panorama.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Cover {
    /// Angle from one edge to the other, in degrees.
    pub size: f32,
    /// A PNG or JPEG image shown on top of the blur.
    pub logo: Option<PathBuf>,
}

impl Cover {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (10.0..=120.0).contains(&self.size),
            "The bottom cover must be between 10 and 120 degrees wide"
        );
        Ok(())
    }

    /// Radius of the cover on a plane at a distance of 1 below the camera.
    fn radius(&self) -> f32 {
        (self.size / 2.0).to_radians().tan()
    }

    /// Read the logo for a panorama of the given width. Do this before
    /// stitching, so that a missing logo is reported right away.
    pub(super) fn load_logo(&self, panorama_width: u32) -> Result<Option<RgbaImage>> {
        self.validate()?;
        let pixels = 2.0 * SOLID * self.radius() * panorama_width as f32 / TAU;
        self.logo
            .as_deref()
            .map(|path| read_logo(path, (pixels.ceil() as u32).max(1)))
            .transpose()
    }

    /// Cover the bottom of a levelled and corrected panorama.
    pub(super) fn apply(&self, panorama: &mut RgbImage, logo: Option<&RgbaImage>) {
        let radius = self.radius();
        let blur = blur(panorama, radius);
        let (width, height) = panorama.dimensions();
        let headings: Vec<_> = (0..width)
            .map(|col| (((col as f32 + 0.5) / width as f32) * TAU - PI).sin_cos())
            .collect();
        for row in (height / 2..height).rev() {
            let angle = (height as f32 - row as f32 - 0.5) / height as f32 * PI;
            let distance = angle.tan() / radius;
            if distance >= 1.0 {
                break;
            }
            let opacity = opacity(distance);
            for (col, &(sin, cos)) in headings.iter().enumerate() {
                let (x, y) = (distance * sin, distance * cos);
                let mut cover = blur.sample(x, y);
                if let Some(logo) = logo
                    && distance < SOLID
                {
                    let [red, green, blue, alpha] = sample_logo(logo, x / SOLID, y / SOLID);
                    let below = 1.0 - alpha / 255.0;
                    cover = [
                        cover[0] * below + red,
                        cover[1] * below + green,
                        cover[2] * below + blue,
                    ];
                }
                let pixel = panorama.get_pixel_mut(col as u32, row);
                for (value, cover) in pixel.0.iter_mut().zip(cover) {
                    let mixed = f32::from(*value) * (1.0 - opacity) + cover * opacity;
                    *value = mixed.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn opacity(distance: f32) -> f32 {
    let t = ((1.0 - distance) / (1.0 - SOLID)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Blurred colours in rows of cells, starting behind the camera on the left.
struct Blur(Vec<[f32; 3]>);

fn blur(panorama: &RgbImage, radius: f32) -> Blur {
    const OUTPUT: usize = 2 * CELLS;
    const INPUT: usize = OUTPUT + 2 * REACH;
    let (width, height) = panorama.dimensions();
    // The middle of a sample, from the first one to the end of the input.
    let position = |sample: usize| {
        let cells = (sample as f32 + 0.5) / SAMPLES as f32 - (CELLS + REACH) as f32;
        cells / CELLS as f32 * radius
    };
    let mut cells = vec![[0.0; 3]; INPUT * INPUT];
    for row in 0..INPUT * SAMPLES {
        let y = position(row);
        for col in 0..INPUT * SAMPLES {
            let x = position(col);
            let longitude = x.atan2(y);
            let angle = x.hypot(y).atan();
            let pixel = panorama.get_pixel(
                (((longitude / TAU + 0.5) * width as f32) as u32).min(width - 1),
                (((1.0 - angle / PI) * height as f32) as u32).min(height - 1),
            );
            let cell = &mut cells[row / SAMPLES * INPUT + col / SAMPLES];
            for (total, value) in cell.iter_mut().zip(pixel.0) {
                *total += f32::from(value) / (SAMPLES * SAMPLES) as f32;
            }
        }
    }

    let mut kernel: Vec<_> = (0..=2 * REACH)
        .map(|cell| (-0.5 * ((cell as f32 - REACH as f32) / SIGMA).powi(2)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|weight| *weight /= total);
    let weighted = |first: usize, step: usize, cells: &[[f32; 3]]| {
        let mut sum = [0.0; 3];
        for (index, weight) in kernel.iter().enumerate() {
            for (sum, value) in sum.iter_mut().zip(cells[first + index * step]) {
                *sum += value * weight;
            }
        }
        sum
    };
    // Blur along each row, and then along the columns of the result.
    let rows: Vec<_> = (0..INPUT * OUTPUT)
        .map(|index| weighted(index / OUTPUT * INPUT + index % OUTPUT, 1, &cells))
        .collect();
    Blur(
        (0..OUTPUT * OUTPUT)
            .map(|index| weighted(index, OUTPUT, &rows))
            .collect(),
    )
}

impl Blur {
    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let size = 2 * CELLS;
        let position = |value: f32| {
            let position = ((value + 1.0) * CELLS as f32 - 0.5).clamp(0.0, (size - 1) as f32);
            let first = (position as usize).min(size - 2);
            (first, position - first as f32)
        };
        let ((col, across), (row, along)) = (position(x), position(y));
        std::array::from_fn(|channel| {
            let at = |row: usize, col: usize| self.0[row * size + col][channel];
            let near = at(row, col) * (1.0 - across) + at(row, col + 1) * across;
            let far = at(row + 1, col) * (1.0 - across) + at(row + 1, col + 1) * across;
            near * (1.0 - along) + far * along
        })
    }
}

/// Bilinear sample of a square logo, whose edges are at a distance of 1.
fn sample_logo(logo: &RgbaImage, x: f32, y: f32) -> [f32; 4] {
    let size = logo.width();
    let position = |value: f32| {
        let position = ((value + 1.0) / 2.0 * size as f32 - 0.5).clamp(0.0, (size - 1) as f32);
        let first = position as u32;
        (first, (first + 1).min(size - 1), position - first as f32)
    };
    let ((left, right, across), (top, bottom, down)) = (position(x), position(-y));
    let [a, b, c, d] = [(left, top), (right, top), (left, bottom), (right, bottom)]
        .map(|(col, row)| logo.get_pixel(col, row).0);
    std::array::from_fn(|channel| {
        let mix = |a: u8, b: u8, share: f32| f32::from(a) * (1.0 - share) + f32::from(b) * share;
        mix(a[channel], b[channel], across) * (1.0 - down)
            + mix(c[channel], d[channel], across) * down
    })
}

/// Read a logo into a square with the given side. Its visible pixels fill the
/// circle inside the square, so a round logo covers the circle and any other
/// shape is shown whole. Colours are multiplied by their opacity.
fn read_logo(path: &Path, side: u32) -> Result<RgbaImage> {
    let read = || -> Result<DynamicImage> {
        let mut reader = ImageReader::open(path)?.with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_LOGO_SIZE);
        limits.max_image_height = Some(MAX_LOGO_SIZE);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image)
    };
    let image = read().with_context(|| {
        format!(
            "Could not read the logo {}. Use a PNG or JPEG image up to {MAX_LOGO_SIZE} pixels wide and high",
            path.display()
        )
    })?;
    let mut logo = image.into_rgba8();
    let centre = (logo.width() as f32 / 2.0, logo.height() as f32 / 2.0);
    let mut extent = 0.0_f32;
    for (col, row, Rgba([red, green, blue, alpha])) in logo.enumerate_pixels_mut() {
        // Ignore pixels too faint to see.
        if *alpha > 8 {
            let x = (col as f32 + 0.5 - centre.0).abs() + 0.5;
            let y = (row as f32 + 0.5 - centre.1).abs() + 0.5;
            extent = extent.max(x.hypot(y));
        }
        // Resizing would otherwise mix in the colours of transparent pixels.
        for value in [red, green, blue] {
            *value = ((u16::from(*value) * u16::from(*alpha) + 127) / 255) as u8;
        }
    }
    ensure!(extent > 0.0, "The logo {} is empty", path.display());

    // Drop transparent margins, equally on both sides to keep it centred.
    let margin = |length: u32| (length as f32 / 2.0 - extent).max(0.0) as u32;
    let (left, top) = (margin(logo.width()), margin(logo.height()));
    let (width, height) = (logo.width() - 2 * left, logo.height() - 2 * top);
    let scale = side as f32 * LOGO_SHARE / (2.0 * extent);
    let scaled = |length: u32| ((length as f32 * scale).round() as u32).max(1);
    let logo = imageops::crop_imm(&logo, left, top, width, height).to_image();
    let logo = imageops::resize(&logo, scaled(width), scaled(height), FilterType::CatmullRom);
    let mut square = RgbaImage::new(side, side);
    let offset = |length: u32| (i64::from(side) - i64::from(length)) / 2;
    let (x, y) = (offset(logo.width()), offset(logo.height()));
    imageops::replace(&mut square, &logo, x, y);
    Ok(square)
}

/// The square that a preview draws on the solid part of a cover.
pub(crate) fn logo_preview(path: &Path) -> Result<RgbaImage> {
    read_logo(path, LOGO_PREVIEW_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn cover(size: f32) -> Cover {
        Cover { size, logo: None }
    }

    /// Distance from the bottom in degrees, and the heading, of a pixel.
    fn direction(panorama: &RgbImage, col: u32, row: u32) -> (f32, f32) {
        let (width, height) = panorama.dimensions();
        (
            (height as f32 - row as f32 - 0.5) / height as f32 * 180.0,
            ((col as f32 + 0.5) / width as f32 - 0.5) * 360.0,
        )
    }

    /// A gray floor with a red object within some degrees of the bottom.
    fn floor(width: u32, object: f32) -> RgbImage {
        let mut image = RgbImage::from_pixel(width, width / 2, Rgb([120; 3]));
        for (col, row) in (0..width).flat_map(|col| (0..width / 2).map(move |row| (col, row))) {
            if direction(&image, col, row).0 < object {
                image.put_pixel(col, row, Rgb([220, 20, 20]));
            }
        }
        image
    }

    fn save_logo(directory: &Path, image: RgbaImage) -> PathBuf {
        let path = directory.join("logo.png");
        image.save(&path).unwrap();
        path
    }

    #[test]
    fn is_round_with_a_soft_edge_and_leaves_the_rest_alone() {
        let original = floor(720, 3.0);
        let mut covered = original.clone();
        cover(60.0).apply(&mut covered, None);
        let mut previous = None;
        for row in 180..360 {
            let (angle, _) = direction(&original, 0, row);
            let pixels: Vec<_> = (0..720).map(|col| covered.get_pixel(col, row).0).collect();
            if angle > 30.0 {
                assert!((0..720).all(|col| pixels[col as usize] == original.get_pixel(col, row).0));
                continue;
            }
            // Every heading looks the same, so the cover is a circle.
            let red = pixels.iter().map(|pixel| pixel[0]);
            let (low, high) = (red.clone().min().unwrap(), red.max().unwrap());
            assert!(high - low <= 2, "{low} to {high} at {angle} degrees");
            // Colours change gradually, without a visible edge.
            if let Some(previous) = previous.replace(high) {
                assert!(high.abs_diff(previous) <= 2, "at {angle} degrees");
            }
        }
        // The object is gone.
        let bottom = covered.get_pixel(0, 359);
        assert!(bottom[0] < 140 && bottom[1] > 100, "{bottom:?}");
    }

    #[test]
    fn looks_the_same_at_every_resolution() {
        let render = |width| {
            let mut image = floor(width, 12.0);
            cover(50.0).apply(&mut image, None);
            image
        };
        let (small, large) = (render(720), render(2160));
        for row in 310..360 {
            for col in (0..720).step_by(45) {
                let small = small.get_pixel(col, row);
                let large = large.get_pixel(col * 3 + 1, row * 3 + 1);
                assert!((0..3).all(|channel| small[channel].abs_diff(large[channel]) <= 3));
            }
        }
    }

    #[test]
    fn logo_faces_the_front_and_keeps_straight_edges() {
        let directory = tempfile::tempdir().unwrap();
        // Blue ahead and green behind, on a square.
        let image = RgbaImage::from_fn(200, 200, |_, row| {
            if row < 100 {
                Rgba([0, 0, 255, 255])
            } else {
                Rgba([0, 255, 0, 255])
            }
        });
        let cover = Cover {
            size: 80.0,
            logo: Some(save_logo(directory.path(), image)),
        };
        let mut panorama = floor(1440, 0.0);
        let logo = cover.load_logo(1440).unwrap();
        cover.apply(&mut panorama, logo.as_ref());
        // The corners of the square almost reach the solid radius.
        let half = LOGO_SHARE * SOLID * 40.0_f32.to_radians().tan() / 2.0_f32.sqrt();
        for row in 480..720 {
            for col in 0..1440 {
                let (angle, heading) = direction(&panorama, col, row);
                let distance = angle.to_radians().tan();
                let (sin, cos) = heading.to_radians().sin_cos();
                let (x, y) = (distance * sin, distance * cos);
                let edge = (x.abs().max(y.abs()) - half).abs().min(y.abs());
                if edge < 0.01 || angle > 85.0 {
                    continue;
                }
                let pixel = panorama.get_pixel(col, row).0;
                let expected = match (x.abs().max(y.abs()) < half, y > 0.0) {
                    (true, true) => [0, 0, 255],
                    (true, false) => [0, 255, 0],
                    _ => [120; 3],
                };
                let close = (0..3).all(|index| pixel[index].abs_diff(expected[index]) <= 3);
                assert!(close, "{pixel:?} at {angle}, {heading}");
            }
        }
    }

    #[test]
    fn a_round_logo_fills_the_circle_without_dark_edges() {
        let directory = tempfile::tempdir().unwrap();
        // A white disc with black in its transparent corners and margins.
        let image = RgbaImage::from_fn(400, 300, |col, row| {
            let inside = (col as f32 - 199.5).hypot(row as f32 - 149.5) < 100.0;
            if inside { Rgba([255; 4]) } else { Rgba([0; 4]) }
        });
        let logo = read_logo(&save_logo(directory.path(), image), 100).unwrap();
        assert_eq!(logo.dimensions(), (100, 100));
        assert!(logo.get_pixel(50, 3)[3] > 200 && logo.get_pixel(3, 50)[3] > 200);
        assert_eq!(logo.get_pixel(3, 3)[3], 0);
        for pixel in logo.pixels() {
            assert!(pixel[0].abs_diff(pixel[3]) <= 1, "{pixel:?}");
        }
    }

    #[test]
    fn rejects_invalid_covers_and_logos() {
        for size in [0.0, 121.0, f32::NAN] {
            assert!(cover(size).load_logo(640).is_err());
        }
        assert!(cover(60.0).load_logo(640).unwrap().is_none());
        let directory = tempfile::tempdir().unwrap();
        let missing = Cover {
            size: 60.0,
            logo: Some(directory.path().join("missing.png")),
        };
        let error = missing.load_logo(640).unwrap_err();
        assert!(error.to_string().contains("missing.png"));
        let empty = save_logo(directory.path(), RgbaImage::new(20, 20));
        assert!(read_logo(&empty, 64).is_err());
        std::fs::write(&empty, b"not an image").unwrap();
        assert!(read_logo(&empty, 64).is_err());
    }
}
