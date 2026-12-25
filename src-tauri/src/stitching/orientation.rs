// SPDX-License-Identifier: MPL-2.0
use std::io::Cursor;

use anyhow::{Result, ensure};
use exif::{In, Tag, Value};
use serde::{Deserialize, Serialize};

/// A manual change to the front and horizon of a levelled panorama, in degrees.
/// The panorama turns to its new front first, then tilts and rolls around it.
/// Keep in step with `rotation` in `src/rotation.ts`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct Correction {
    /// Direction of the new front, clockwise from the automatic one.
    pub heading: f32,
    /// Elevation of the new front. Positive angles lower the scene there.
    pub tilt: f32,
    /// Clockwise turn of the scene at the new front.
    pub roll: f32,
}

impl Correction {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.heading.is_finite()
                && (-90.0..=90.0).contains(&self.tilt)
                && (-180.0..=180.0).contains(&self.roll),
            "Invalid front or horizon correction"
        );
        Ok(())
    }

    /// Map a direction in the corrected panorama into the levelled one.
    fn level_direction(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let (sin_roll, cos_roll) = self.roll.to_radians().sin_cos();
        let (sin_tilt, cos_tilt) = self.tilt.to_radians().sin_cos();
        let (sin_heading, cos_heading) = self.heading.to_radians().sin_cos();
        let (x, y) = (x * cos_roll - y * sin_roll, x * sin_roll + y * cos_roll);
        let (y, z) = (y * cos_tilt + z * sin_tilt, z * cos_tilt - y * sin_tilt);
        [
            x * cos_heading + z * sin_heading,
            y,
            z * cos_heading - x * sin_heading,
        ]
    }
}

/// Orthonormal basis mapping a panorama into the camera's coordinates.
#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct HorizonFrame {
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
}

impl Default for HorizonFrame {
    fn default() -> Self {
        Self {
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, 1.0],
        }
    }
}

fn length(vector: [f32; 3]) -> f32 {
    vector.iter().map(|value| value * value).sum::<f32>().sqrt()
}

fn normalize(vector: [f32; 3]) -> [f32; 3] {
    let magnitude = length(vector);
    vector.map(|value| value / magnitude)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl HorizonFrame {
    /// The ONE stores a shutter-time accelerometer and gyroscope sample as
    /// six underscore-separated numbers at the start of its EXIF MakerNote.
    /// The first three values are accelerometer axes in units of g.
    pub fn read(source: &[u8]) -> Option<Self> {
        let exif = exif::Reader::new()
            .read_from_container(&mut Cursor::new(source))
            .ok()?;
        Self::from_exif(&exif)
    }

    pub(super) fn from_exif(exif: &exif::Exif) -> Option<Self> {
        let note = match &exif.get_field(Tag::MakerNote, In::PRIMARY)?.value {
            Value::Undefined(bytes, _) | Value::Byte(bytes) => bytes.as_slice(),
            Value::Ascii(strings) => strings.first()?.as_slice(),
            _ => return None,
        };
        let sample = std::str::from_utf8(note.split(|byte| *byte == 0).next()?).ok()?;
        let values: [f32; 6] = sample
            .split('_')
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        if !values.iter().all(|value| value.is_finite()) {
            return None;
        }
        Self::from_acceleration([values[0], values[1], values[2]])
    }

    pub(super) fn from_acceleration([ax, ay, az]: [f32; 3]) -> Option<Self> {
        // This sensor-to-panorama axis mapping was verified on legacy ONE
        // photos with vertical structures and several different camera tilts.
        let acceleration = [-az, -ax, -ay];
        let magnitude = length(acceleration);
        if !magnitude.is_finite() || magnitude <= f32::EPSILON {
            return None;
        }
        let up = normalize(acceleration);

        // Preserve the heading of the right lens by projecting its optical
        // axis onto the level horizontal plane.
        let mut right = cross(up, [0.0, 0.0, 1.0]);
        if length(right) < 1e-4 {
            // When that lens points directly up or down, its horizontal
            // heading is undefined. Use the camera's horizontal right axis.
            right = [1.0 - up[0] * up[0], -up[0] * up[1], -up[0] * up[2]];
        }
        let right = normalize(right);
        let forward = cross(right, up);
        Some(Self { right, up, forward })
    }

    /// Compose a manual correction with this frame.
    pub fn corrected(self, correction: Correction) -> Self {
        // Photos without a correction keep exactly the same pixels.
        if correction == Correction::default() {
            return self;
        }
        let axis = |axis| {
            let [x, y, z] = correction.level_direction(axis);
            self.camera_direction(x, y, z).into()
        };
        let level = Self::default();
        Self {
            right: axis(level.right),
            up: axis(level.up),
            forward: axis(level.forward),
        }
    }

    pub fn camera_direction(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        (
            self.right[0] * x + self.up[0] * y + self.forward[0] * z,
            self.right[1] * x + self.up[1] * y + self.forward[1] * z,
            self.right[2] * x + self.up[2] * y + self.forward[2] * z,
        )
    }
}
