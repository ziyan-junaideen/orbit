// SPDX-License-Identifier: MPL-2.0
use super::*;
use exif::{In, Tag};
use image::{GenericImageView, ImageEncoder, Rgb, codecs::jpeg::JpegEncoder};

const CALIBRATION: &[u8] = b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0";

/// The angle from the optical axis at a distance from a fixture lens centre.
fn lens_angle(radius: f32) -> f32 {
    let (mut low, mut high) = (0.0, 1.8);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if calibration::lens_radius(middle) * 80.0 < radius {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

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
        let radial = lens_angle(radius).sin() / radius.max(1e-8);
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
    let levelled = stitch_bytes(&source, options.clone()).unwrap();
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
    RgbImage::from_fn(320, 160, |col, row| {
        let (center_x, sign) = if col < 160 {
            (80.0, -1.0)
        } else {
            (240.0, 1.0)
        };
        let dx = col as f32 - center_x;
        let dy = row as f32 - 80.0;
        let radius = dx.hypot(dy);
        let angle = lens_angle(radius);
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
    assert_eq!(
        export_insp(&input, &output, options.clone()).unwrap(),
        (256, 128)
    );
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

#[test]
fn adjustments_keep_the_metadata_and_match_at_the_edges() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("photo.insp");
    // Smooth all around, so that any step at the edges is a fault.
    fs::write(&input, fixture_with_image(direction_fisheyes(), None)).unwrap();
    let export = |name: &str, adjustments| {
        let output = directory.path().join(name);
        let options = StitchOptions {
            width: Some(1024),
            optical_flow: false,
            adjustments,
            ..Default::default()
        };
        export_insp(&input, &output, options).unwrap();
        fs::read(output).unwrap()
    };
    let plain = export("plain.jpg", Adjustments::default());
    let adjustments = Adjustments {
        exposure: 1.0,
        contrast: 60.0,
        temperature: -80.0,
        tint: 40.0,
    };
    let adjusted = export("adjusted.jpg", adjustments);
    // Everything before the compressed pixels, with the EXIF and XMP.
    let header = |bytes: &[u8]| {
        let start = bytes
            .windows(2)
            .position(|marker| marker == [0xff, 0xdb])
            .unwrap();
        bytes[..start].to_vec()
    };
    let has = |text: &[u8]| {
        header(&adjusted)
            .windows(text.len())
            .any(|bytes| bytes == text)
    };
    assert!(has(b"GPano:ProjectionType") && has(b"2018:01:04 09:11:57"));
    assert_eq!(header(&adjusted), header(&plain));

    let image = image::load_from_memory(&adjusted).unwrap().into_rgb8();
    assert_ne!(image, image::load_from_memory(&plain).unwrap().into_rgb8());
    // Compare the step across the edges with the steps next to it.
    let step = |a: u32, b: u32| {
        let difference = |row| {
            let (a, b) = (image.get_pixel(a, row).0, image.get_pixel(b, row).0);
            (0..3)
                .map(|channel| u32::from(a[channel].abs_diff(b[channel])))
                .sum::<u32>()
        };
        (0..512).map(difference).sum::<u32>() as f32 / 512.0
    };
    let beside = step(1022, 1023).max(step(0, 1)).max(1.0);
    assert!(
        step(1023, 0) < 3.0 * beside,
        "{} beside {beside}",
        step(1023, 0)
    );
}

#[test]
fn reads_the_mounting_error_of_the_right_lens() {
    let read = |angles: &str| {
        let record = format!("n2_1479_1527_1516_0_0_0_1482_4544_1529_{angles}_6080_3040_1\0");
        Calibration::read(record.as_bytes()).unwrap()
    };
    let aligned = read("0.000_0.000_180.000");
    assert_eq!(aligned.left.rotation, aligned.right.rotation);

    // A roll turns the lens around its axis, so only x and y change.
    let roll = 0.919_f32.to_radians();
    let rolled = read("0.000_0.000_179.081").right.rotation;
    assert!((rolled[0][1] - roll.sin()).abs() < 1e-5);
    assert!((rolled[1][0] + roll.sin()).abs() < 1e-5);
    assert_eq!(rolled[2], [0.0, 0.0, 1.0]);

    // The rotation has to stay orthonormal with every angle present.
    let rows = read("-0.095_-0.099_179.081").right.rotation;
    for (a, first) in rows.iter().enumerate() {
        for (b, second) in rows.iter().enumerate() {
            let dot: f32 = (0..3).map(|axis| first[axis] * second[axis]).sum();
            assert!((dot - f32::from(a == b)).abs() < 1e-5);
        }
    }

    // Another convention is ignored instead of turning the lens over.
    assert_eq!(read("0_0_0").right.rotation, aligned.right.rotation);
}

#[test]
fn crops_photo_calibration_to_the_video_frame() {
    let photo =
        Calibration::read(b"n2_1440_1520_1520_0_0_0_1440_4560_1520_0_0_180_6080_3040_1\0").unwrap();
    let video = photo.for_video((3840, 1920)).unwrap();
    assert_eq!((video.width, video.height), (3840, 1920));
    // Each lens stays centred, and its circle covers more of the frame.
    assert_eq!((video.left.x, video.left.y), (960.0, 960.0));
    assert_eq!((video.right.x, video.right.y), (2880.0, 960.0));
    assert_eq!(video.left.radius, 960.0);

    // The crop is only known for the ONE X.
    let other = Calibration::read(CALIBRATION).unwrap();
    assert_eq!(other.for_video((640, 320)).unwrap().left.radius, 160.0);
}

/// A sphere of soft blobs seen by two lenses. Each lens sees the scene shifted
/// back from the seam, as if everything were close to the camera, and the
/// right lens is darker.
fn close_scene(shift: f32, darker: f32) -> Vec<u8> {
    let image = RgbImage::from_fn(1280, 640, |col, row| {
        let sign = if col < 640 { -1.0 } else { 1.0 };
        let dx = (col % 640) as f32 - 320.0;
        let dy = row as f32 - 320.0;
        let radius = dx.hypot(dy);
        // Undo the shift that this lens sees at its edge.
        let angle = lens_angle(radius / 4.0) - shift / 2.0;
        let alpha = (-sign * dx).atan2(-dy);
        let beta = sign * (std::f32::consts::FRAC_PI_2 - angle);
        let level = 130.0
            + 45.0 * (alpha * 40.0).sin() * (beta * 45.0).cos()
            + 35.0 * (alpha * 23.0 + beta * 31.0).sin();
        let scale = if sign > 0.0 { darker } else { 1.0 };
        Rgb([(level * scale) as u8; 3])
    });
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 98)
        .write_image(image.as_raw(), 1280, 640, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes.extend_from_slice(b"n2_320_320_320_0_0_0_320_960_320_0_0_180_1280_640\0");
    bytes
}

/// Mean difference from the scene that `close_scene` shows, within an angle
/// of the seam. Longitude 90° looks along the seam at the horizon.
fn seam_error(panorama: &RgbImage) -> f32 {
    let (width, height) = panorama.dimensions();
    let mut total = 0.0;
    let mut count = 0.0;
    for (col, row, pixel) in panorama.enumerate_pixels() {
        let lon = ((col as f32 + 0.5) / width as f32 - 0.5) * std::f32::consts::TAU;
        let lat = (0.5 - (row as f32 + 0.5) / height as f32) * std::f32::consts::PI;
        let (x, y, z) = (lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos());
        let (alpha, beta) = (y.atan2(x), z.asin());
        if beta.abs() < 1.8_f32.to_radians() {
            let level = 130.0
                + 45.0 * (alpha * 40.0).sin() * (beta * 45.0).cos()
                + 35.0 * (alpha * 23.0 + beta * 31.0).sin();
            total += (f32::from(pixel[0]) - level).abs();
            count += 1.0;
        }
    }
    total / count
}

#[test]
fn aligns_close_objects_at_the_seam() {
    let source = close_scene(2.0_f32.to_radians(), 1.0);
    let stitch = |optical_flow| {
        let options = StitchOptions {
            optical_flow,
            ..Default::default()
        };
        seam_error(&stitch_bytes(&source, options).unwrap())
    };
    let (plain, aligned) = (stitch(false), stitch(true));
    assert!(aligned < plain * 0.4, "{aligned} against {plain}");
}

#[test]
fn matches_the_colours_of_the_lenses_at_the_seam() {
    let source = close_scene(0.0, 0.9);
    let level = |optical_flow| {
        let options = StitchOptions {
            optical_flow,
            ..Default::default()
        };
        let panorama = stitch_bytes(&source, options).unwrap();
        // The seam runs down this column. Compare both sides of the blend.
        let mean = |degrees: f32| {
            let column = ((0.75 + degrees / 360.0) * 1280.0) as u32;
            (260..380)
                .flat_map(|row| (column - 4..column + 4).map(move |col| (col, row)))
                .map(|(col, row)| f32::from(panorama.get_pixel(col, row)[0]))
                .sum::<f32>()
                / 960.0
        };
        // The left lens covers headings beyond 90 degrees.
        mean(-3.5) / mean(3.5)
    };
    let (plain, matched) = (level(false), level(true));
    assert!(plain < 0.95, "{plain}");
    assert!(
        (matched - 1.0).abs() < (plain - 1.0).abs() * 0.5,
        "{matched} against {plain}"
    );
}

#[test]
fn keeps_blown_highlights_white() {
    let white = opencv::core::Vec3b::from([255, 255, 255]);
    assert_eq!(seam::recolour(white, [-0.08; 3]), [255.0; 3]);
    let gray = opencv::core::Vec3b::from([100, 100, 100]);
    assert_eq!(seam::recolour(gray, [0.5; 3]), [150.0; 3]);
}
