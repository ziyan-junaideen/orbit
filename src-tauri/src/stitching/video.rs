// SPDX-License-Identifier: MPL-2.0
//! Shared calibrated video projection and initial gravity correction for the ONE.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::AtomicBool,
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::{
    StitchOptions, calibration::Calibration, orientation::HorizonFrame, projection::FixedProjection,
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VideoGeometry {
    calibration: Calibration,
    horizon: HorizonFrame,
    fov: f32,
    leveled: bool,
}

impl VideoGeometry {
    pub(crate) fn read(path: &Path, dimensions: (u32, u32)) -> Result<Self> {
        let mut file = File::open(path)?;
        let length = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(length.saturating_sub(100_000)))?;
        let mut tail = Vec::new();
        (&mut file).take(100_000).read_to_end(&mut tail)?;
        let calibration = Calibration::read(&tail)
            .context(
                "Unsupported INSV lens calibration (Orbit currently supports the original ONE)",
            )?
            .scaled_to(dimensions)?;
        let horizon = initial_horizon(&mut File::open(path)?).unwrap_or(None);
        Ok(Self {
            calibration,
            horizon: horizon.unwrap_or_default(),
            fov: StitchOptions::default().fov,
            leveled: horizon.is_some(),
        })
    }
}

/// The legacy ONE's trailer is a sequence of length-delimited records, with
/// record 0x300 containing 56-byte timestamped accelerometer/gyro samples.
/// Average the initial 500 ms to reduce noise before projecting a fixed horizon.
/// Reference: https://github.com/exiftool/exiftool/blob/master/lib/Image/ExifTool/QuickTimeStream.pl
fn initial_horizon(file: &mut File) -> Result<Option<HorizonFrame>> {
    const FOOTER_SIZE: u64 = 78;
    const SAMPLE_SIZE: u64 = 56;
    let length = file.metadata()?.len();
    if length < FOOTER_SIZE {
        return Ok(None);
    }
    let mut footer = [0; FOOTER_SIZE as usize];
    file.seek(SeekFrom::End(-(FOOTER_SIZE as i64)))?;
    file.read_exact(&mut footer)?;
    if &footer[46..] != b"8db42d694ccc418790edff439fe026bf" {
        return Ok(None);
    }
    let trailer_length = u32::from_le_bytes(footer[38..42].try_into()?) as u64;
    let start = length
        .checked_sub(trailer_length)
        .context("Invalid INSV trailer size")?;
    let mut end = length - FOOTER_SIZE;
    let mut descriptor = [0; 6];
    descriptor.copy_from_slice(&footer[..6]);
    for _ in 0..256 {
        let id = u16::from_le_bytes(descriptor[..2].try_into()?);
        let size = u32::from_le_bytes(descriptor[2..].try_into()?) as u64;
        let position = end
            .checked_sub(size)
            .context("Invalid INSV record length")?;
        ensure!(position >= start, "Invalid INSV record position");
        if id == 0x300 {
            if size < SAMPLE_SIZE || !size.is_multiple_of(SAMPLE_SIZE) {
                return Ok(None);
            }
            file.seek(SeekFrom::Start(position))?;
            let mut total = [0.0_f64; 3];
            let mut count = 0;
            let mut first = None;
            let mut previous = 0;
            for _ in 0..(size / SAMPLE_SIZE).min(4096) {
                let mut bytes = [0; SAMPLE_SIZE as usize];
                file.read_exact(&mut bytes)?;
                let timestamp = u64::from_le_bytes(bytes[..8].try_into()?);
                if timestamp < previous
                    || timestamp.saturating_sub(*first.get_or_insert(timestamp)) > 500
                {
                    break;
                }
                previous = timestamp;
                let acceleration = [
                    f64::from_le_bytes(bytes[8..16].try_into()?),
                    f64::from_le_bytes(bytes[16..24].try_into()?),
                    f64::from_le_bytes(bytes[24..32].try_into()?),
                ];
                let magnitude = acceleration
                    .iter()
                    .map(|value| value * value)
                    .sum::<f64>()
                    .sqrt();
                if (0.5..=1.5).contains(&magnitude) {
                    for (sum, value) in total.iter_mut().zip(acceleration) {
                        *sum += value;
                    }
                    count += 1;
                }
            }
            if count == 0 {
                return Ok(None);
            }
            return Ok(HorizonFrame::from_acceleration(
                total.map(|sum| (sum / count as f64) as f32),
            ));
        }
        let Some(next) = position.checked_sub(6).filter(|next| *next >= start) else {
            break;
        };
        end = next;
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut descriptor)?;
    }
    Ok(None)
}

pub(crate) struct VideoProjector(FixedProjection);

impl VideoProjector {
    pub(crate) fn new(geometry: VideoGeometry, width: u32, cancelled: &AtomicBool) -> Result<Self> {
        ensure!(
            width >= 4 && width.is_multiple_of(4) && width <= 8192,
            "Invalid video panorama resolution"
        );
        Ok(Self(FixedProjection::new(
            geometry.calibration,
            width,
            geometry.fov,
            geometry.horizon,
            cancelled,
        )?))
    }

    pub(crate) fn render(
        &self,
        frame: &[u8],
        output: &mut Vec<u8>,
        cancelled: &AtomicBool,
    ) -> Result<()> {
        self.0.render(frame, output, cancelled)
    }
}
