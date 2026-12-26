// SPDX-License-Identifier: MPL-2.0
//! Local capture times for cameras that record UTC inside the file.
//!
//! The ONE X writes UTC to EXIF and MP4 metadata without saying so, and local
//! time to the filename, as in `IMG_20261224_184758_00_222.insp`. The difference
//! is the zone the camera was set to when it took the picture.
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use time::{Date, Duration, PrimitiveDateTime, UtcOffset, macros::format_description};

/// Files are named shortly before or after the time stored in them.
const TOLERANCE: Duration = Duration::seconds(60);

/// Converts the time stored in an Insta360 file to the camera's local time.
/// Times already in local time, and files without the camera's name, keep the
/// stored time. `read_stored` reads the stored time of another file.
pub fn local(
    path: &Path,
    stored: String,
    read_stored: impl FnOnce(&Path) -> Option<String>,
) -> String {
    let Some(time) = parse(&stored) else {
        return stored;
    };
    let first = first_in_sequence(path);
    let offset = if first == path {
        zone_offset(path, time)
    } else {
        read_stored(&first)
            .and_then(|stored| parse(&stored))
            .and_then(|time| zone_offset(&first, time))
    };
    offset
        .and_then(|offset| time.checked_add(offset))
        .and_then(|time| {
            time.format(format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second]"
            ))
            .ok()
        })
        .unwrap_or(stored)
}

fn parse(stored: &str) -> Option<PrimitiveDateTime> {
    let format = format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
    PrimitiveDateTime::parse(stored, format).ok()
}

/// Splits `IMG_20261224_184758_00_222` into the shared name and the file number.
fn camera_name(path: &Path) -> Option<(&str, &str)> {
    let stem = path.file_stem()?.to_str()?;
    // LRV files are the camera's small previews of its videos.
    ["IMG_", "VID_", "LRV_"]
        .iter()
        .any(|prefix| stem.starts_with(prefix))
        .then(|| stem.rsplit_once('_'))
        .flatten()
}

/// The local time in a camera's filename.
fn named_time(path: &Path) -> Option<PrimitiveDateTime> {
    let (name, _) = camera_name(path)?;
    let format = format_description!("[year][month][day]_[hour][minute][second]");
    PrimitiveDateTime::parse(name.get(4..19)?, format).ok()
}

/// The date in a camera's filename, as `2026-12-24`.
pub fn named_day(path: &Path) -> Option<String> {
    Some(named_time(path)?.date().to_string())
}

/// The date of a capture time, if it is valid.
pub fn day(time: &str) -> Option<String> {
    let format = format_description!("[year]-[month]-[day]");
    let date = Date::parse(time.get(..10)?, format).ok()?;
    Some(date.to_string())
}

/// The date of a file's modification time in this computer's time zone.
pub fn local_day(modified: SystemTime) -> Option<String> {
    let time = time::OffsetDateTime::from(modified);
    #[cfg(target_os = "linux")]
    let offset = gio::glib::DateTime::from_unix_local(time.unix_timestamp())
        .ok()?
        .utc_offset()
        .as_seconds();
    #[cfg(not(target_os = "linux"))]
    let offset = 0;
    let offset = UtcOffset::from_whole_seconds(i32::try_from(offset).ok()?).ok()?;
    Some(time.to_offset(offset).date().to_string())
}

fn zone_offset(path: &Path, stored: PrimitiveDateTime) -> Option<Duration> {
    let difference = named_time(path)? - stored;
    // Every zone in use is a multiple of 15 minutes from UTC.
    let quarters = (difference.as_seconds_f64() / 900.0).round() as i64;
    let offset = Duration::minutes(quarters * 15);
    let seconds = i32::try_from(offset.whole_seconds()).ok()?;
    ((difference - offset).abs() <= TOLERANCE
        && UtcOffset::from_whole_seconds(seconds).is_ok()
        && offset.abs() <= Duration::hours(14))
    .then_some(offset)
}

/// Bursts and interval shots are all named after the time the first was taken,
/// so only the first file's name can be compared with its stored time.
fn first_in_sequence(path: &Path) -> PathBuf {
    let mut first = path.to_owned();
    let Some((name, number)) = camera_name(path) else {
        return first;
    };
    let (Ok(mut value), Some(extension)) = (
        number.parse::<u32>(),
        path.extension().and_then(|extension| extension.to_str()),
    ) else {
        return first;
    };
    while value > 0 {
        value -= 1;
        let width = number.len();
        let previous = path.with_file_name(format!("{name}_{value:0width$}.{extension}"));
        if !previous.is_file() {
            break;
        }
        first = previous;
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single(name: &str, stored: &str) -> String {
        local(Path::new(name), stored.into(), |_| panic!("not a sequence"))
    }

    #[test]
    fn converts_utc_using_the_zone_in_the_filename() {
        for (name, stored, expected) in [
            // Recorded by a ONE X, including a video named 10 seconds late.
            (
                "IMG_20180101_053037_00_185.insp",
                "2018-01-01 00:00:37",
                "2018-01-01 05:30:37",
            ),
            (
                "VID_20180101_054609_00_183.insv",
                "2018-01-01 00:15:59",
                "2018-01-01 05:45:59",
            ),
            // West of UTC, across midnight.
            (
                "IMG_20261224_213000_00_001.jpg",
                "2026-12-25 01:00:01",
                "2026-12-24 21:30:01",
            ),
            // Already local, or no usable camera name.
            (
                "IMG_20180104_091157_00_001.insp",
                "2018-01-04 09:11:57",
                "2018-01-04 09:11:57",
            ),
            (
                "IMG_20180104_091157_00_001.insp",
                "2018-01-04 04:04:57",
                "2018-01-04 04:04:57",
            ),
            (
                "IMG_20190104_091157_00_001.insp",
                "2018-01-04 09:11:57",
                "2018-01-04 09:11:57",
            ),
            ("photo.insp", "2018-01-04 09:11:57", "2018-01-04 09:11:57"),
            ("IMG_é_1.insp", "2018-01-04 09:11:57", "2018-01-04 09:11:57"),
        ] {
            assert_eq!(single(name, stored), expected, "{name}");
        }
    }

    #[test]
    fn uses_the_first_file_of_a_sequence() {
        let directory = tempfile::tempdir().unwrap();
        let file = |number| {
            directory
                .path()
                .join(format!("IMG_20261224_184758_00_{number:03}.insp"))
        };
        for number in 99..102 {
            std::fs::write(file(number), b"").unwrap();
        }
        // Half an hour into an interval shot, the name suggests another zone.
        let time = local(&file(101), "2026-12-24 13:47:58".into(), |first| {
            assert_eq!(first, file(99));
            Some("2026-12-24 13:17:58".into())
        });
        assert_eq!(time, "2026-12-24 19:17:58");
    }
}
