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
    let mut bytes = Vec::new();
    let field = exif::Field {
        tag: Tag::DateTimeOriginal,
        ifd_num: In::PRIMARY,
        value: exif::Value::Ascii(vec![b"2018:01:04 09:11:57".to_vec()]),
    };
    let mut exif = Cursor::new(Vec::new());
    let mut writer = exif::experimental::Writer::new();
    writer.push_field(&field);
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
