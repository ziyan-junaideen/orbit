// SPDX-License-Identifier: MPL-2.0
use super::*;
use exif::{In, Tag};
use image::{GenericImageView, ImageEncoder, Rgb, codecs::jpeg::JpegEncoder};

const CALIBRATION: &[u8] = b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0";

fn fixture() -> Vec<u8> {
    let image = RgbImage::from_fn(320, 160, |x, _| {
        if x < 160 {
            Rgb([220, 20, 20])
        } else {
            Rgb([20, 20, 220])
        }
    });
    fixture_with_image(image, None)
}

fn fixture_with_image(image: RgbImage, maker_note: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let field = exif::Field {
        tag: Tag::DateTimeOriginal,
        ifd_num: In::PRIMARY,
        value: exif::Value::Ascii(vec![b"2018:01:04 09:11:57".to_vec()]),
    };
    let mut exif = Cursor::new(Vec::new());
    let mut writer = exif::experimental::Writer::new();
    writer.push_field(&field);
    let note = maker_note.map(|bytes| exif::Field {
        tag: Tag::MakerNote,
        ifd_num: In::PRIMARY,
        value: exif::Value::Undefined(bytes.to_vec(), 0),
    });
    if let Some(note) = &note {
        writer.push_field(note);
    }
    writer.write(&mut exif, true).unwrap();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
    encoder.set_exif_metadata(exif.into_inner()).unwrap();
    encoder
        .write_image(image.as_raw(), 320, 160, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes.extend_from_slice(CALIBRATION);
    bytes
}

#[test]
fn levels_a_tilted_synthetic_horizon_around_the_entire_sphere() {
    let tilt = 30.0_f32.to_radians();
    let (sin_tilt, cos_tilt) = tilt.sin_cos();
    let focal = 80.0 / 101.0_f32.to_radians();
    // Generate two fisheye views of a red sky and blue ground with a known
    // 30 degree camera tilt. Their true horizon is perpendicular to the
    // accelerometer-derived up vector in the raw camera frame.
    let image = RgbImage::from_fn(320, 160, |col, row| {
        let (center_x, sign) = if col < 160 {
            (80.0, -1.0)
        } else {
            (240.0, 1.0)
        };
        let dx = col as f32 - center_x;
        let dy = row as f32 - 80.0;
        let radius = dx.hypot(dy);
        let radial = (radius / focal).sin() / radius.max(1e-8);
        let x = -dy * radial;
        let y = -sign * dx * radial;
        if -x * sin_tilt + y * cos_tilt > 0.0 {
            Rgb([220, 20, 20])
        } else {
            Rgb([20, 20, 220])
        }
    });
    let sample = format!(
        "{:.6}_0.000000_{:.6}_0.000000_0.000000_0.000000\0",
        -cos_tilt, sin_tilt
    );
    let source = fixture_with_image(image, Some(sample.as_bytes()));
    let options = StitchOptions {
        width: Some(256),
        optical_flow: false,
        ..Default::default()
    };
    let levelled = stitch_bytes(&source, options).unwrap();
    let tilted = stitch_bytes(
        &source,
        StitchOptions {
            level_horizon: false,
            ..options
        },
    )
    .unwrap();
    for col in (0..256).step_by(16) {
        let above = levelled.get_pixel(col, 56);
        let below = levelled.get_pixel(col, 72);
        assert!(
            above[0] > 180 && above[2] < 60,
            "sky at longitude column {col}"
        );
        assert!(
            below[2] > 180 && below[0] < 60,
            "ground at longitude column {col}"
        );
    }
    // The raw camera-relative horizon rises and falls by the tilt angle.
    assert!(tilted.get_pixel(192, 56)[2] > 180);
    assert!(tilted.get_pixel(64, 72)[0] > 180);
}

/// Fisheye views whose colors are the camera direction each pixel faces, so
/// every pixel of a panorama tells where it was sampled from.
fn direction_fisheyes() -> RgbImage {
    let focal = 80.0 / 101.0_f32.to_radians();
    RgbImage::from_fn(320, 160, |col, row| {
        let (center_x, sign) = if col < 160 {
            (80.0, -1.0)
        } else {
            (240.0, 1.0)
        };
        let dx = col as f32 - center_x;
        let dy = row as f32 - 80.0;
        let radius = dx.hypot(dy);
        let angle = radius / focal;
        let radial = angle.sin() / radius.max(1e-8);
        let direction = [-dy * radial, -sign * dx * radial, sign * angle.cos()];
        Rgb(direction.map(|value| (127.5 + 127.5 * value).round() as u8))
    })
}

fn sampled_direction(panorama: &RgbImage, longitude: f32, latitude: f32) -> [f32; 3] {
    let (width, height) = panorama.dimensions();
    let col = ((longitude / 360.0 + 0.5) * width as f32) as u32 % width;
    let row = ((0.5 - latitude / 180.0) * height as f32) as u32;
    let pixel = panorama.get_pixel(col, row.min(height - 1));
    pixel.0.map(|value| (f32::from(value) - 127.5) / 127.5)
}

/// A direction at a heading and elevation, as x right, y up and z ahead.
fn direction(heading: f32, elevation: f32) -> [f32; 3] {
    let (sin_heading, cos_heading) = heading.to_radians().sin_cos();
    let (sin_elevation, cos_elevation) = elevation.to_radians().sin_cos();
    [
        cos_elevation * sin_heading,
        sin_elevation,
        cos_elevation * cos_heading,
    ]
}

fn assert_direction(actual: [f32; 3], expected: [f32; 3], context: &str) {
    let distance = (0..3)
        .map(|axis| (actual[axis] - expected[axis]).powi(2))
        .sum::<f32>()
        .sqrt();
    // The small JPEG fixture limits the precision to a few degrees.
    assert!(distance < 0.08, "{context}: {actual:?} not {expected:?}");
}

#[test]
fn corrections_set_the_front_tilt_and_roll_of_the_pixels() {
    let source = fixture_with_image(direction_fisheyes(), None);
    let stitch = |heading, tilt, roll| {
        stitch_bytes(
            &source,
            StitchOptions {
                width: Some(512),
                optical_flow: false,
                correction: Correction {
                    heading,
                    tilt,
                    roll,
                },
                ..Default::default()
            },
        )
        .unwrap()
    };
    // Each case lists where a pixel of the corrected panorama came from. The
    // fixture is level, so its camera and level directions are the same.
    for (correction, longitude, latitude, expected) in [
        ((0.0, 0.0, 0.0), 0.0, 0.0, direction(0.0, 0.0)),
        // The front is the chosen heading, and other headings follow it.
        ((60.0, 0.0, 0.0), 0.0, 0.0, direction(60.0, 0.0)),
        ((60.0, 0.0, 0.0), 80.0, 0.0, direction(140.0, 0.0)),
        ((-150.0, 0.0, 0.0), 0.0, 30.0, direction(-150.0, 30.0)),
        // Tilt raises the front, lowers the back and pivots at the sides.
        ((0.0, 20.0, 0.0), 0.0, 0.0, direction(0.0, 20.0)),
        ((0.0, 20.0, 0.0), 0.0, 30.0, direction(0.0, 50.0)),
        ((0.0, 20.0, 0.0), 179.9, 0.0, direction(180.0, -20.0)),
        ((0.0, 20.0, 0.0), 90.0, 0.0, direction(90.0, 0.0)),
        // A clockwise roll lowers the scene on the right and keeps the front.
        ((0.0, 0.0, 20.0), 0.0, 0.0, direction(0.0, 0.0)),
        ((0.0, 0.0, 20.0), 90.0, 0.0, direction(90.0, 20.0)),
        ((0.0, 0.0, 20.0), -90.0, 0.0, direction(-90.0, -20.0)),
        // Tilt and roll act around the chosen front, not the original one.
        ((60.0, 20.0, 0.0), 0.0, 0.0, direction(60.0, 20.0)),
        ((60.0, 0.0, 20.0), 90.0, 0.0, direction(150.0, 20.0)),
        ((60.0, 25.0, 20.0), 0.0, 0.0, direction(60.0, 25.0)),
    ] {
        let (heading, tilt, roll) = correction;
        let panorama = stitch(heading, tilt, roll);
        assert_direction(
            sampled_direction(&panorama, longitude, latitude),
            expected,
            &format!("{correction:?} at {longitude},{latitude}"),
        );
    }
}

#[test]
fn corrections_compose_with_automatic_levelling() {
    // The camera is tilted, and levelling keeps the heading of its right lens.
    let tilt = 30.0_f32.to_radians();
    let frame = HorizonFrame::from_acceleration([-tilt.cos(), tilt.sin(), 0.0]).unwrap();
    let corrected = frame.corrected(Correction {
        heading: 90.0,
        tilt: 10.0,
        roll: 0.0,
    });
    let [x, y, z] = direction(90.0, 10.0);
    let expected: [f32; 3] = frame.camera_direction(x, y, z).into();
    let actual: [f32; 3] = corrected.camera_direction(0.0, 0.0, 1.0).into();
    for axis in 0..3 {
        assert!((actual[axis] - expected[axis]).abs() < 1e-6);
    }

    // The same photo in pixels: the front is level again and faces right.
    let sample = format!(
        "{:.6}_0.000000_{:.6}_0.000000_0.000000_0.000000\0",
        -tilt.cos(),
        tilt.sin()
    );
    let source = fixture_with_image(direction_fisheyes(), Some(sample.as_bytes()));
    let frame = HorizonFrame::read(&source).unwrap();
    let panorama = stitch_bytes(
        &source,
        StitchOptions {
            width: Some(512),
            optical_flow: false,
            correction: Correction {
                heading: 50.0,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    let [x, y, z] = direction(50.0, 0.0);
    assert_direction(
        sampled_direction(&panorama, 0.0, 0.0),
        frame.camera_direction(x, y, z).into(),
        "levelled front",
    );
}

#[test]
fn rejects_invalid_corrections() {
    for (heading, tilt, roll) in [
        (f32::NAN, 0.0, 0.0),
        (f32::INFINITY, 0.0, 0.0),
        (0.0, 91.0, 0.0),
        (0.0, f32::NAN, 0.0),
        (0.0, 0.0, -181.0),
    ] {
        let correction = Correction {
            heading,
            tilt,
            roll,
        };
        let options = StitchOptions {
            width: Some(64),
            correction,
            ..Default::default()
        };
        assert!(stitch_bytes(&fixture(), options).is_err(), "{correction:?}");
    }
}

#[test]
fn handles_missing_invalid_and_vertical_orientation_samples() {
    assert!(HorizonFrame::read(&fixture()).is_none());
    let image = RgbImage::from_pixel(320, 160, Rgb([50, 50, 50]));
    let malformed = fixture_with_image(image, Some(b"0.0_0.0_0.0_0.0_0.0_0.0\0"));
    assert!(HorizonFrame::read(&malformed).is_none());
    assert!(HorizonFrame::from_acceleration([f32::NAN, 0.0, 1.0]).is_none());
    for acceleration in [[0.0, -1.0, 0.0], [0.0, 1.0, 0.0]] {
        let frame = HorizonFrame::from_acceleration(acceleration).unwrap();
        let up = frame.camera_direction(0.0, 1.0, 0.0);
        let forward = frame.camera_direction(0.0, 0.0, 1.0);
        assert_eq!(up, (0.0, 0.0, -acceleration[1]));
        assert!(forward.2.abs() < 1e-6);
        assert!((forward.0.hypot(forward.1) - 1.0).abs() < 1e-6);
    }
}

#[test]
fn validates_calibration_and_dimensions() {
    assert!(Calibration::read(b"ordinary JPEG").is_err());
    assert!(Calibration::read(b"n2_80_80_80").is_err());
    let source = fixture();
    assert!(
        stitch_bytes(
            &source,
            StitchOptions {
                width: Some(127),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(
        stitch_bytes(
            &source,
            StitchOptions {
                fov: f32::NAN,
                ..Default::default()
            }
        )
        .is_err()
    );
    let mut wrong = source[..source.len() - CALIBRATION.len()].to_vec();
    wrong.extend_from_slice(b"n2_80_80_80_0_0_0_80_240_80_0_0_0_640_320\0");
    assert!(stitch_bytes(&wrong, StitchOptions::default()).is_err());
}

#[test]
fn maps_opposing_lenses_and_blends_the_seam() {
    let source = fixture();
    let panorama = stitch_bytes(
        &source,
        StitchOptions {
            width: Some(256),
            optical_flow: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(panorama.dimensions(), (256, 128));
    let back = panorama.get_pixel(0, 64);
    let front = panorama.get_pixel(128, 64);
    let seam = panorama.get_pixel(64, 64);
    assert!(back[0] > 200 && back[2] < 40);
    assert!(front[2] > 200 && front[0] < 40);
    assert!(seam[0] > 50 && seam[2] > 50);
}

#[test]
fn exports_photo_sphere_with_capture_time_and_protects_files() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.insp");
    let output = directory.path().join("photo.jpg");
    let source = fixture();
    fs::write(&input, &source).unwrap();
    let options = StitchOptions {
        width: Some(256),
        ..Default::default()
    };
    assert_eq!(export_insp(&input, &output, options).unwrap(), (256, 128));
    let bytes = fs::read(&output).unwrap();
    assert_eq!(image::open(&output).unwrap().dimensions(), (256, 128));
    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(&bytes))
        .unwrap();
    assert!(matches!(
        &exif.get_field(Tag::DateTimeOriginal, In::PRIMARY).unwrap().value,
        exif::Value::Ascii(values) if values == &[b"2018:01:04 09:11:57".to_vec()]
    ));
    assert_eq!(
        exif.get_field(Tag::Orientation, In::PRIMARY)
            .unwrap()
            .value
            .get_uint(0),
        Some(1)
    );
    assert_eq!(
        exif.get_field(Tag::PixelXDimension, In::PRIMARY)
            .unwrap()
            .value
            .get_uint(0),
        Some(256)
    );
    assert!(
        bytes
            .windows(b"GPano:FullPanoWidthPixels=\"256\"".len())
            .any(|bytes| bytes == b"GPano:FullPanoWidthPixels=\"256\"")
    );
    assert!(export_insp(&input, &output, options).is_err());
    assert_eq!(fs::read(&output).unwrap(), bytes);
    assert_eq!(fs::read(&input).unwrap(), source);
}
