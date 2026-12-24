// SPDX-License-Identifier: MPL-2.0
use std::io::Cursor;

use exif::{In, Tag, Value};
use serde::Serialize;

/// Orthonormal basis mapping a level panorama into the camera's coordinates.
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

    pub fn camera_direction(&self, x: f32, y: f32, z: f32) -> (f32, f32, f32) {
        (
            self.right[0] * x + self.up[0] * y + self.forward[0] * z,
            self.right[1] * x + self.up[1] * y + self.forward[1] * z,
            self.right[2] * x + self.up[2] * y + self.forward[2] * z,
        )
    }
}
