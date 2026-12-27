// SPDX-License-Identifier: MPL-2.0
//! Exposure, contrast and white balance of a panorama.
//!
//! Every pixel changes by its own levels alone, whatever its position, so the
//! left and right edges of a panorama still match. Black stays black and white
//! stays white, which keeps a bright sky from clipping or changing colour.
//! Keep in step with `src/adjustments.ts`, which the preview uses.

use anyhow::{Result, ensure};
use image::RgbImage;
use serde::Deserialize;

/// Stops between neutral and the end of the range, for red and blue in
/// opposite directions and for green.
const TEMPERATURE_STOPS: f64 = 0.75;
const TINT_STOPS: f64 = 0.5;
/// Share of each colour in the brightness, which white balance preserves.
const BRIGHTNESS: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Changes to the tones and colours of a photo. Zero leaves them alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct Adjustments {
    /// Stops to brighten the photo, from -3 to 3.
    pub exposure: f32,
    /// From -100 to 100.
    pub contrast: f32,
    /// From -100 for cooler to 100 for warmer colours.
    pub temperature: f32,
    /// From -100 for greener to 100 for more magenta colours.
    pub tint: f32,
}

impl Adjustments {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (-3.0..=3.0).contains(&self.exposure),
            "The exposure must be between -3 and 3 stops"
        );
        ensure!(
            [self.contrast, self.temperature, self.tint]
                .iter()
                .all(|value| (-100.0..=100.0).contains(value)),
            "The contrast, temperature and tint must be between -100 and 100"
        );
        Ok(())
    }

    /// The new level for every level of red, green and blue.
    fn curves(&self) -> [[u8; 256]; 3] {
        let temperature = f64::from(self.temperature) / 100.0 * TEMPERATURE_STOPS;
        let tint = f64::from(self.tint) / 100.0 * TINT_STOPS;
        let balance = [temperature, -tint, -temperature].map(f64::exp2);
        let brightness: f64 = balance.iter().zip(BRIGHTNESS).map(|(a, b)| a * b).sum();
        let contrast = f64::from(self.contrast) / 100.0;
        balance.map(|balance| {
            let gain = f64::from(self.exposure).exp2() * balance / brightness;
            std::array::from_fn(|level| {
                let light = to_linear(level as f64 / 255.0);
                // Multiplies dark tones, and levels off towards white.
                let light = gain * light / (1.0 + (gain - 1.0) * light);
                let tone = from_linear(light);
                let curve = tone * tone * (3.0 - 2.0 * tone);
                ((tone + contrast * (curve - tone)) * 255.0).round() as u8
            })
        })
    }

    pub(super) fn apply(&self, panorama: &mut RgbImage) {
        if *self == Self::default() {
            return;
        }
        let curves = self.curves();
        for pixel in panorama.pixels_mut() {
            for (level, curve) in pixel.0.iter_mut().zip(&curves) {
                *level = curve[usize::from(*level)];
            }
        }
    }
}

fn to_linear(level: f64) -> f64 {
    if level <= 0.04045 {
        level / 12.92
    } else {
        ((level + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(light: f64) -> f64 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Adjustments = Adjustments {
        exposure: 0.0,
        contrast: 0.0,
        temperature: 0.0,
        tint: 0.0,
    };

    #[test]
    fn neutral_curves_change_nothing() {
        for curve in NONE.curves() {
            assert!((0..=255).all(|level| curve[usize::from(level)] == level));
        }
    }

    #[test]
    fn curves_keep_black_white_and_the_order_of_tones() {
        let ends = [-1.0, 0.0, 1.0];
        for exposure in ends.map(|end| 3.0 * end) {
            for contrast in ends.map(|end| 100.0 * end) {
                for temperature in ends.map(|end| 100.0 * end) {
                    for tint in ends.map(|end| 100.0 * end) {
                        let adjustments = Adjustments {
                            exposure,
                            contrast,
                            temperature,
                            tint,
                        };
                        assert!(adjustments.validate().is_ok());
                        for curve in adjustments.curves() {
                            assert_eq!((curve[0], curve[255]), (0, 255), "{adjustments:?}");
                            assert!(curve.is_sorted(), "{adjustments:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn each_adjustment_has_the_expected_direction() {
        let [red, _, _] = Adjustments {
            exposure: 1.0,
            ..NONE
        }
        .curves();
        // One stop doubles the light of dark tones.
        let ratio = to_linear(f64::from(red[40]) / 255.0) / to_linear(40.0 / 255.0);
        assert!((1.9..2.05).contains(&ratio), "{ratio}");
        assert!(red[128] > 150 && red[250] > 250);

        let contrast = Adjustments {
            contrast: 50.0,
            ..NONE
        };
        let [red, green, blue] = contrast.curves();
        assert!(red[64] < 60 && red[128].abs_diff(128) <= 1 && red[192] > 196);
        assert!(red == green && green == blue);

        let warm = Adjustments {
            temperature: 50.0,
            ..NONE
        };
        let [red, green, blue] = warm.curves();
        assert!(red[128] > 135 && green[128].abs_diff(128) < 6 && blue[128] < 120);

        let magenta = Adjustments { tint: 50.0, ..NONE };
        let [red, green, blue] = magenta.curves();
        assert!(red[128] > 130 && green[128] < 128 && blue == red);
    }

    /// The preview's curves, so that a change to one side alone is noticed.
    #[test]
    fn curves_match_the_preview() {
        let adjustments = Adjustments {
            exposure: 0.7,
            contrast: 40.0,
            temperature: -35.0,
            tint: 20.0,
        };
        let levels = [8, 32, 64, 128, 192, 224, 250];
        let curves = adjustments
            .curves()
            .map(|curve| levels.map(|level| curve[level]));
        assert_eq!(
            curves,
            [
                [8, 30, 68, 149, 216, 239, 253],
                [8, 33, 72, 156, 220, 241, 253],
                [11, 38, 83, 169, 227, 244, 254]
            ]
        );
    }

    #[test]
    fn rejects_values_outside_the_range() {
        for invalid in [
            Adjustments {
                exposure: 3.1,
                ..NONE
            },
            Adjustments {
                exposure: f32::NAN,
                ..NONE
            },
            Adjustments {
                contrast: -101.0,
                ..NONE
            },
            Adjustments {
                tint: f32::INFINITY,
                ..NONE
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?}");
        }
    }
}
