// SPDX-License-Identifier: MPL-2.0
//! Alignment and colour matching of the two lenses where they overlap.
//!
//! The lenses sit a few centimetres apart along their shared axis, so objects
//! close to the camera appear further back in both views and only shift across
//! the seam. That shift differs along the seam and is measured in each photo.
use std::f32::consts::{PI, TAU};

use anyhow::Result;
use opencv::{
    core::{self, Mat, Size, ToInputArray, Vec2f, Vec3b},
    imgproc,
    prelude::*,
    video,
};

use super::projection::{Projection, ramp};

const DEGREE: f32 = PI / 180.0;
const COLUMNS: usize = 2048;
const PADDING: usize = 48;

/// Rows and half width of the strip that both lenses can see.
const STRIP_ROWS: usize = 97;
const STRIP_ANGLE: f32 = 7.5 * DEGREE;
/// Matches beyond this angle touch the dark edge of the image circles.
const RELIABLE_ANGLE: f32 = 5.5 * DEGREE;

/// Rows and half width of the area that bends to bring the lenses together.
/// Spreading it well beyond the overlap keeps straight lines nearly straight.
const WARP_ROWS: usize = 129;
const WARP_ANGLE: f32 = 10.0 * DEGREE;

/// Largest shift along the seam, where aligned lenses have no parallax.
const MAX_SLIDE: f32 = 0.6 * DEGREE;
/// Shifts across the seam from nearby objects have one sign. The remainder
/// allows for calibration error.
const NEAREST_SHIFT: f32 = -6.0 * DEGREE;
const FARTHEST_SHIFT: f32 = 0.4 * DEGREE;

/// Half width of the area whose colours are compared.
const COLOUR_ROWS: usize = 33;
const COLOUR_ANGLE: f32 = 2.5 * DEGREE;
/// Columns over which the colour difference is averaged along the seam.
const COLOUR_BLUR: f64 = 8.0 / 360.0 * COLUMNS as f64;
/// Gray level per sample that pulls uncertain colour matches towards none.
const COLOUR_PRIOR: f32 = 8.0;
const MAX_COLOUR: f32 = 0.16;

/// Everything further from the seam is left as the lens recorded it.
pub(super) const REACH: f32 = 20.0 * DEGREE;

/// Relative change of the red, green and blue levels.
pub(super) type Gain = [f32; 3];

/// Angles along and across the seam to add before sampling each lens.
#[derive(Clone, Copy, Default)]
pub(super) struct Warp {
    pub left: (f32, f32),
    pub right: (f32, f32),
}

/// Values on a grid that wraps around the seam and spans both sides of it.
struct Grid {
    values: Vec<[f32; 2]>,
    rows: usize,
    half_width: f32,
}

impl Grid {
    fn beta(&self, row: usize) -> f32 {
        (2.0 * row as f32 / (self.rows - 1) as f32 - 1.0) * self.half_width
    }

    fn sample(&self, alpha: f32, beta: f32) -> [f32; 2] {
        let x = (alpha + PI).rem_euclid(TAU) / TAU * COLUMNS as f32;
        let last = (self.rows - 1) as f32;
        let y = ((beta / self.half_width + 1.0) * 0.5 * last).clamp(0.0, last);
        let x0 = x as usize % COLUMNS;
        let x1 = (x0 + 1) % COLUMNS;
        let y0 = y as usize;
        let y1 = (y0 + 1).min(self.rows - 1);
        let (tx, ty) = (x.fract(), y.fract());
        std::array::from_fn(|axis| {
            let row = |y: usize| {
                self.values[y * COLUMNS + x0][axis] * (1.0 - tx)
                    + self.values[y * COLUMNS + x1][axis] * tx
            };
            row(y0) * (1.0 - ty) + row(y1) * ty
        })
    }
}

fn column_alpha(column: usize) -> f32 {
    column as f32 / COLUMNS as f32 * TAU - PI
}

/// How far an output pixel has moved from the left view to the right one.
fn progress(beta: f32) -> f32 {
    ramp(beta, WARP_ANGLE)
}

pub(super) struct Seam {
    /// Shift from the left view to the right one, in radians.
    shift: Grid,
    /// Half the log ratio of left to right levels in each column.
    colour: Vec<Gain>,
}

impl Seam {
    pub fn estimate(projection: &Projection, source: &impl ToInputArray) -> Result<Self> {
        let left = strip(projection, source, false)?;
        let right = strip(projection, source, true)?;
        let forward = flow(&left, &right, 1.0)?;
        let backward = flow(&right, &left, -1.0)?;
        let mut seam = Self {
            shift: combine(&forward, &backward),
            colour: vec![[0.0; 3]; COLUMNS],
        };
        seam.colour = seam.match_colour(projection, source)?;
        Ok(seam)
    }

    pub fn warp(&self, alpha: f32, beta: f32) -> Warp {
        let t = progress(beta);
        // At the edges of the warp one lens is used, and it is not shifted.
        let [da, db] = self.shift.sample(alpha, beta);
        Warp {
            left: (-da * t, -db * t),
            right: (da * (1.0 - t), db * (1.0 - t)),
        }
    }

    /// The colour change of the right lens, fading out away from the seam.
    pub fn gain(&self, alpha: f32, beta: f32) -> Gain {
        let x = (alpha + PI).rem_euclid(TAU) / TAU * COLUMNS as f32;
        let x0 = x as usize % COLUMNS;
        let t = x.fract();
        let fade = ramp(REACH - 2.0 * beta.abs(), REACH);
        std::array::from_fn(|channel| {
            fade * (self.colour[x0][channel] * (1.0 - t)
                + self.colour[(x0 + 1) % COLUMNS][channel] * t)
        })
    }

    /// Compare the aligned views, which removes differences between scenes.
    fn match_colour(
        &self,
        projection: &Projection,
        source: &impl ToInputArray,
    ) -> Result<Vec<Gain>> {
        let sample = |right| {
            remap(source, COLOUR_ROWS, |row, column| {
                let beta = (2.0 * row as f32 / (COLOUR_ROWS - 1) as f32 - 1.0) * COLOUR_ANGLE;
                let alpha = column_alpha(column);
                let warp = self.warp(alpha, beta);
                let (da, db) = if right { warp.right } else { warp.left };
                projection.map(alpha + da, beta + db, right)
            })
        };
        let (left, right) = (sample(false)?, sample(true)?);
        let mut totals = vec![[0.0_f32; 6]; COLUMNS];
        for (index, (left, right)) in left
            .data_typed::<Vec3b>()?
            .iter()
            .zip(right.data_typed::<Vec3b>()?)
            .enumerate()
        {
            // Skip blown highlights and places where the views still differ.
            let usable = (0..3).all(|channel| {
                left[channel] < 250
                    && right[channel] < 250
                    && left[channel].abs_diff(right[channel]) < 40
            });
            if usable {
                let total = &mut totals[index % COLUMNS];
                for channel in 0..3 {
                    total[channel] += f32::from(left[channel]);
                    total[channel + 3] += f32::from(right[channel]);
                }
            }
        }
        let totals = blur_around(&totals);
        let prior = COLOUR_PRIOR * COLOUR_ROWS as f32;
        Ok(totals
            .iter()
            .map(|total| {
                std::array::from_fn(|channel| {
                    let ratio = (total[channel] + prior) / (total[channel + 3] + prior);
                    ratio.ln().clamp(-MAX_COLOUR, MAX_COLOUR) / 2.0
                })
            })
            .collect())
    }
}

/// Average columns with a Gaussian that wraps around the seam.
fn blur_around(columns: &[[f32; 6]]) -> Vec<[f32; 6]> {
    let reach = (3.0 * COLOUR_BLUR) as isize;
    let kernel: Vec<_> = (-reach..=reach)
        .map(|offset| (-0.5 * (offset as f64 / COLOUR_BLUR).powi(2)).exp() as f32)
        .collect();
    let sum: f32 = kernel.iter().sum();
    (0..columns.len() as isize)
        .map(|column| {
            let mut average = [0.0; 6];
            for (offset, weight) in (-reach..=reach).zip(&kernel) {
                let source = columns[(column + offset).rem_euclid(columns.len() as isize) as usize];
                for (total, value) in average.iter_mut().zip(source) {
                    *total += value * weight / sum;
                }
            }
            average
        })
        .collect()
}

/// Apply a colour change, sparing highlights so that a white sky stays white.
pub(super) fn recolour(pixel: Vec3b, gain: Gain) -> [f32; 3] {
    let brightest = pixel.iter().copied().max().unwrap_or(0);
    let headroom = ((255.0 - f32::from(brightest)) / 30.0).min(1.0);
    std::array::from_fn(|channel| {
        // The change is at most 8%, where this is close to its exponential.
        (f32::from(pixel[channel]) * (1.0 + gain[channel] * headroom)).min(255.0)
    })
}

fn remap(
    source: &impl ToInputArray,
    rows: usize,
    coordinate: impl Fn(usize, usize) -> Vec2f,
) -> Result<Mat> {
    let coordinates: Vec<_> = (0..rows * COLUMNS)
        .map(|index| coordinate(index / COLUMNS, index % COLUMNS))
        .collect();
    let map = Mat::new_rows_cols_with_data(rows as i32, COLUMNS as i32, &coordinates)?;
    let mut output = Mat::default();
    imgproc::remap_def(
        source,
        &mut output,
        &map,
        &core::no_array(),
        imgproc::INTER_LINEAR,
    )?;
    Ok(output)
}

/// The overlap as one lens sees it, repeated at the ends so matches can wrap.
fn strip(projection: &Projection, source: &impl ToInputArray, right: bool) -> Result<Mat> {
    let strip = remap(source, STRIP_ROWS, |row, column| {
        let beta = (2.0 * row as f32 / (STRIP_ROWS - 1) as f32 - 1.0) * STRIP_ANGLE;
        projection.map(column_alpha(column), beta, right)
    })?;
    let mut gray = Mat::default();
    imgproc::cvt_color_def(&strip, &mut gray, imgproc::COLOR_RGB2GRAY)?;
    let mut padded = Mat::default();
    let padding = PADDING as i32;
    core::copy_make_border_def(
        &gray,
        &mut padded,
        0,
        0,
        padding,
        padding,
        core::BORDER_WRAP,
    )?;
    Ok(padded)
}

/// Shifts from one strip to the other in radians, multiplied by `sign`, and
/// limited to those that the geometry of the lenses allows.
fn flow(from: &Mat, to: &Mat, sign: f32) -> Result<Grid> {
    let mut dis = video::DISOpticalFlow::create(video::DISOpticalFlow_PRESET_MEDIUM)?;
    let mut flow = Mat::default();
    dis.calc(from, to, &mut flow)?;
    let mut smooth = Mat::default();
    imgproc::gaussian_blur_def(&flow, &mut smooth, Size::new(0, 0), 2.0)?;
    let along = sign * TAU / COLUMNS as f32;
    let across = sign * 2.0 * STRIP_ANGLE / (STRIP_ROWS - 1) as f32;
    let limit = |value: f32, low, high| {
        if value.is_finite() {
            value.clamp(low, high)
        } else {
            0.0
        }
    };
    let values = smooth
        .data_typed::<Vec2f>()?
        .chunks_exact(COLUMNS + 2 * PADDING)
        .flat_map(|row| &row[PADDING..PADDING + COLUMNS])
        .map(|pixel| {
            [
                limit(pixel[0] * along, -MAX_SLIDE, MAX_SLIDE),
                limit(pixel[1] * across, NEAREST_SHIFT, FARTHEST_SHIFT),
            ]
        })
        .collect();
    Ok(Grid {
        values,
        rows: STRIP_ROWS,
        half_width: STRIP_ANGLE,
    })
}

/// Find the shift that makes both lenses agree at each output position. The
/// flows start from positions in a single view, so solve for those positions.
fn combine(forward: &Grid, backward: &Grid) -> Grid {
    let mut grid = Grid {
        values: Vec::with_capacity(WARP_ROWS * COLUMNS),
        rows: WARP_ROWS,
        half_width: WARP_ANGLE,
    };
    for row in 0..WARP_ROWS {
        let beta = grid.beta(row);
        let t = progress(beta);
        for column in 0..COLUMNS {
            let alpha = column_alpha(column);
            let mut shift = [0.0; 2];
            for _ in 0..3 {
                let at = |grid: &Grid, amount: f32| {
                    grid.sample(
                        alpha + amount * shift[0],
                        (beta + amount * shift[1]).clamp(-RELIABLE_ANGLE, RELIABLE_ANGLE),
                    )
                };
                let (from_left, from_right) = (at(forward, -t), at(backward, 1.0 - t));
                shift =
                    std::array::from_fn(|axis| from_left[axis] * (1.0 - t) + from_right[axis] * t);
            }
            grid.values.push(shift);
        }
    }
    grid
}
