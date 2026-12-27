// SPDX-License-Identifier: MPL-2.0
mod photo;

use std::fs::{self, File};
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage, codecs::jpeg::JpegEncoder,
};
use serde::Serialize;

use crate::capture_time;
use crate::stitching::{
    Correction, Cover, StitchOptions, logo_preview, stitch_embedded_thumbnail, stitch_insp,
};
use photo::JpegHeader;

const PANORAMA_PREVIEW_WIDTH: u32 = 3072;
const THUMBNAIL_WIDTH: u32 = 256;
const GPANO_NAMESPACE: &str = "http://ns.google.com/photos/1.0/panorama/";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    kind: MediaKind,
    size: u64,
    modified_at: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoDetails {
    dimensions: (u32, u32),
    capture_date: Option<String>,
}

impl PhotoDetails {
    fn new(path: &Path, header: &JpegHeader) -> Self {
        let capture_date = header.capture_date().map(|stored| {
            if !header.is_insta360() {
                return stored;
            }
            capture_time::local(path, stored, |first| {
                let mut reader = BufReader::new(File::open(first).ok()?);
                JpegHeader::read(&mut reader).ok()?.capture_date()
            })
        });
        Self {
            dimensions: header.dimensions,
            capture_date,
        }
    }
}

#[derive(Serialize)]
pub struct Thumbnail {
    url: String,
    details: PhotoDetails,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum MediaKind {
    Folder,
    Insp,
    Insv,
    Jpeg,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    path: String,
    parent: Option<String>,
    entries: Vec<Entry>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    url: String,
    width: u32,
    height: u32,
    is_panorama: bool,
}

fn media_kind(path: &Path) -> Option<MediaKind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "insp" => Some(MediaKind::Insp),
        "insv" => Some(MediaKind::Insv),
        "jpg" | "jpeg" => Some(MediaKind::Jpeg),
        _ => None,
    }
}

/// Whether a file is camera media, including types that Orbit can't show.
pub(crate) fn is_original(path: &Path) -> bool {
    media_kind(path).is_some()
        || path.extension().is_some_and(|extension| {
            ["dng", "mp4", "lrv"]
                .iter()
                .any(|kind| extension.eq_ignore_ascii_case(kind))
        })
}

#[derive(Serialize, Debug)]
pub struct LaunchTarget {
    folder: String,
    file: Option<String>,
}

pub fn launch_target(path: PathBuf) -> Result<LaunchTarget, String> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    let text = path.to_str().ok_or("Orbit requires a UTF-8 path.")?;
    if path.is_dir() {
        return Ok(LaunchTarget {
            folder: text.to_owned(),
            file: None,
        });
    }
    if !path.is_file() || media_kind(&path).is_none() {
        return Err("Open a folder or an INSP, INSV or JPEG file.".into());
    }
    if path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
    {
        return Err("Hidden files are excluded from the media library.".into());
    }
    Ok(LaunchTarget {
        folder: path
            .parent()
            .and_then(Path::to_str)
            .ok_or("Missing parent folder.")?
            .to_owned(),
        file: Some(text.to_owned()),
    })
}

pub fn list_folder(path: PathBuf) -> Result<Folder, String> {
    let path = path.canonicalize().map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    let directory = fs::read_dir(&path).map_err(|error| error.to_string())?;
    for entry in directory {
        let entry = entry.map_err(|error| error.to_string())?;
        let entry_path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        let (kind, size, modified_at) =
            if file_type.is_dir() {
                (MediaKind::Folder, 0, None)
            } else if file_type.is_file() {
                let Some(kind) = media_kind(&entry_path) else {
                    continue;
                };
                let metadata = entry.metadata().map_err(|error| error.to_string())?;
                let modified_at = metadata.modified().ok().and_then(|time| {
                    match time.duration_since(UNIX_EPOCH) {
                        Ok(duration) => i64::try_from(duration.as_millis()).ok(),
                        Err(error) => i64::try_from(error.duration().as_millis())
                            .ok()
                            .map(|millis| -millis),
                    }
                });
                (kind, metadata.len(), modified_at)
            } else {
                continue;
            };
        if let Some(entry_path) = entry_path.to_str() {
            entries.push(Entry {
                name,
                path: entry_path.to_owned(),
                kind,
                size,
                modified_at,
            });
        }
    }
    entries.sort_by(|a, b| {
        (b.kind == MediaKind::Folder)
            .cmp(&(a.kind == MediaKind::Folder))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(Folder {
        path: path.to_string_lossy().into_owned(),
        parent: path
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned()),
        entries,
    })
}

fn is_full_panorama(xmp: &[u8], width: u32, height: u32) -> bool {
    if width != height.saturating_mul(2) {
        return false;
    }
    let Ok(xml) = std::str::from_utf8(xmp) else {
        return false;
    };
    let Ok(document) = roxmltree::Document::parse(xml) else {
        return false;
    };
    let property = |name| {
        document.descendants().find_map(|node| {
            node.attribute((GPANO_NAMESPACE, name)).or_else(|| {
                node.has_tag_name((GPANO_NAMESPACE, name))
                    .then(|| node.text())
                    .flatten()
            })
        })
    };
    property("ProjectionType") == Some("equirectangular")
        && [
            ("FullPanoWidthPixels", width),
            ("FullPanoHeightPixels", height),
            ("CroppedAreaImageWidthPixels", width),
            ("CroppedAreaImageHeightPixels", height),
            ("CroppedAreaLeftPixels", 0),
            ("CroppedAreaTopPixels", 0),
        ]
        .iter()
        .all(|(name, expected)| {
            property(*name).is_none_or(|value| value.parse::<u32>().ok() == Some(*expected))
        })
}

fn jpeg_data_url(image: &DynamicImage, quality: u8) -> Result<String, String> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, quality)
        .encode_image(image)
        .map_err(|error| error.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes)))
}

fn encode_preview(
    image: &DynamicImage,
    width: u32,
    height: u32,
    is_panorama: bool,
) -> Result<Preview, String> {
    Ok(Preview {
        url: jpeg_data_url(image, 88)?,
        width,
        height,
        is_panorama,
    })
}

fn photo_decoder(path: &Path) -> Result<impl ImageDecoder, String> {
    // Inspect the bytes instead of trusting the proprietary INSP extension.
    ImageReader::open(path)
        .map_err(|error| error.to_string())?
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .into_decoder()
        .map_err(|error| error.to_string())
}

pub fn photo_preview(path: PathBuf) -> Result<Preview, String> {
    if !matches!(media_kind(&path), Some(MediaKind::Insp | MediaKind::Jpeg)) {
        return Err("Select an INSP or JPEG photo to preview.".to_owned());
    }
    let mut decoder = photo_decoder(&path)?;
    let (width, height) = decoder.dimensions();
    let is_panorama = media_kind(&path) == Some(MediaKind::Jpeg)
        && decoder
            .xmp_metadata()
            .ok()
            .flatten()
            .is_some_and(|xmp| is_full_panorama(&xmp, width, height));
    let image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    let preview = if is_panorama {
        image.thumbnail(PANORAMA_PREVIEW_WIDTH, PANORAMA_PREVIEW_WIDTH / 2)
    } else {
        image.thumbnail(1600, 1600)
    };
    encode_preview(&preview, width, height, is_panorama)
}

/// Decode a JPEG photo sphere at full resolution with its color profile.
pub(crate) fn decode_photo_sphere(source: &[u8]) -> anyhow::Result<(RgbImage, Option<Vec<u8>>)> {
    let mut decoder = ImageReader::with_format(Cursor::new(source), ImageFormat::Jpeg)
        .into_decoder()
        .context("Could not read the JPEG photo")?;
    let (width, height) = decoder.dimensions();
    ensure!(
        decoder
            .xmp_metadata()
            .ok()
            .flatten()
            .is_some_and(|xmp| is_full_panorama(&xmp, width, height)),
        "This JPEG is not a complete photo sphere"
    );
    let profile = decoder.icc_profile().ok().flatten();
    let image = DynamicImage::from_decoder(decoder).context("Could not decode the JPEG photo")?;
    Ok((image.into_rgb8(), profile))
}

pub fn photo_metadata(path: PathBuf) -> Result<PhotoDetails, String> {
    if !matches!(media_kind(&path), Some(MediaKind::Insp | MediaKind::Jpeg)) {
        return Err("Select an INSP or JPEG photo to read its metadata.".to_owned());
    }
    let mut reader = BufReader::new(File::open(&path).map_err(|error| error.to_string())?);
    let header = JpegHeader::read(&mut reader).map_err(|error| format!("{error:#}"))?;
    Ok(PhotoDetails::new(&path, &header))
}

/// The local capture time of a photo, if it is recorded.
pub(crate) fn capture_date(path: &Path) -> Option<String> {
    photo_metadata(path.to_owned()).ok()?.capture_date
}

#[cfg(target_os = "linux")]
/// Names the camera that took the photos in a folder, such as `ONE X`.
pub(crate) fn camera_model(folder: &Path) -> Option<String> {
    // Source discovery runs on device changes. Limit the sample to avoid
    // scanning the whole card, and read JPEG headers without decoding pixels.
    fs::read_dir(folder)
        .ok()?
        .take(256)
        .filter_map(Result::ok)
        .filter(|entry| {
            media_kind(&entry.path()) == Some(MediaKind::Insp)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .take(8)
        .find_map(|entry| {
            let mut file = BufReader::new(File::open(entry.path()).ok()?);
            let header = JpegHeader::read(&mut file).ok()?;
            let exif::Value::Ascii(values) = &header
                .exif
                .as_ref()?
                .get_field(exif::Tag::Model, exif::In::PRIMARY)?
                .value
            else {
                return None;
            };
            let model = std::str::from_utf8(values.first()?).ok()?.trim();
            if model.is_empty() || model.len() > 80 || model.chars().any(char::is_control) {
                return None;
            }
            // Insta360's OSC API reports the ONE X as "Insta360 One2".
            Some(if model.eq_ignore_ascii_case("Insta360 One2") {
                "ONE X".to_owned()
            } else {
                model.strip_prefix("Insta360 ").unwrap_or(model).to_owned()
            })
        })
}

fn encode_thumbnail(image: &DynamicImage, details: PhotoDetails) -> Result<Thumbnail, String> {
    Ok(Thumbnail {
        url: jpeg_data_url(image, 80)?,
        details,
    })
}

pub fn photo_thumbnail(path: PathBuf) -> Result<Thumbnail, String> {
    let kind = media_kind(&path);
    if !matches!(kind, Some(MediaKind::Insp | MediaKind::Jpeg)) {
        return Err("Select an INSP or JPEG photo for a thumbnail.".to_owned());
    }
    let mut reader = BufReader::new(File::open(&path).map_err(|error| error.to_string())?);
    let header = JpegHeader::read(&mut reader).ok();
    if let Some(header) = &header
        && let Some(thumbnail) = header.embedded_thumbnail()
    {
        if kind == Some(MediaKind::Insp)
            && let Ok(panorama) = stitch_embedded_thumbnail(
                &mut reader,
                &thumbnail.to_rgb8(),
                header.dimensions,
                header.exif.as_ref(),
                THUMBNAIL_WIDTH,
            )
        {
            return encode_thumbnail(
                &DynamicImage::ImageRgb8(panorama),
                PhotoDetails::new(&path, header),
            );
        }
        return encode_thumbnail(
            &thumbnail.thumbnail(THUMBNAIL_WIDTH, THUMBNAIL_WIDTH),
            PhotoDetails::new(&path, header),
        );
    }
    // Ordinary JPEGs and older files may lack an embedded preview. Decode
    // their pixels on demand, only for rows near the visible library area.
    if kind == Some(MediaKind::Insp)
        && let Some(header) = &header
        && let Ok(panorama) = stitch_insp(
            &path,
            StitchOptions {
                width: Some(THUMBNAIL_WIDTH),
                optical_flow: false,
                ..Default::default()
            },
        )
    {
        return encode_thumbnail(
            &DynamicImage::ImageRgb8(panorama),
            PhotoDetails::new(&path, header),
        );
    }
    let decoder = photo_decoder(&path)?;
    let details = header
        .as_ref()
        .map(|header| PhotoDetails::new(&path, header))
        .unwrap_or(PhotoDetails {
            dimensions: decoder.dimensions(),
            capture_date: None,
        });
    let image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    encode_thumbnail(&image.thumbnail(THUMBNAIL_WIDTH, THUMBNAIL_WIDTH), details)
}

/// A data URL of a logo as it is drawn on a cover.
pub fn cover_logo(path: PathBuf) -> Result<String, String> {
    let logo = logo_preview(&path).map_err(|error| format!("{error:#}"))?;
    let mut bytes = Cursor::new(Vec::new());
    logo.write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    let data = STANDARD.encode(bytes.into_inner());
    Ok(format!("data:image/png;base64,{data}"))
}

pub fn panorama_preview(
    path: PathBuf,
    correction: Correction,
    cover: Option<Cover>,
) -> Result<Preview, String> {
    if media_kind(&path) != Some(MediaKind::Insp) {
        return Err("Select an INSP photo to stitch.".to_owned());
    }
    let panorama = stitch_insp(
        &path,
        StitchOptions {
            width: Some(PANORAMA_PREVIEW_WIDTH),
            correction,
            cover,
            ..Default::default()
        },
    )
    .map_err(|error| format!("{error:#}"))?;
    let (width, height) = panorama.dimensions();
    encode_preview(&DynamicImage::ImageRgb8(panorama), width, height, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_targets_match_library_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let folder = launch_target(root.clone()).unwrap();
        assert_eq!(folder.folder, root.to_str().unwrap());
        assert!(folder.file.is_none());
        for name in ["Camera 01.INSP", "clip.InSv", "360°.jpeg"] {
            let path = root.join(name);
            fs::write(&path, []).unwrap();
            let target = launch_target(path).unwrap();
            let listing = list_folder(target.folder.into()).unwrap();
            assert!(
                listing
                    .entries
                    .iter()
                    .any(|entry| Some(&entry.path) == target.file.as_ref())
            );
        }
        assert!(launch_target(root.join("missing.insp")).is_err());
        for name in ["notes.txt", ".hidden.insp"] {
            let path = root.join(name);
            fs::write(&path, []).unwrap();
            assert!(launch_target(path).is_err());
        }
    }

    use image::Rgb;

    #[test]
    fn browser_filters_media_and_decodes_insp_by_content() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("DCIM")).unwrap();
        fs::write(root.join("video.INSV"), b"example").unwrap();
        fs::write(root.join("ignored.txt"), b"example").unwrap();
        fs::write(root.join("._hidden.insp"), b"example").unwrap();
        let photo = root.join("photo.insp");
        RgbImage::from_pixel(320, 160, Rgb([42, 84, 126]))
            .save_with_format(&photo, ImageFormat::Jpeg)
            .unwrap();

        use std::io::Write;
        fs::OpenOptions::new()
            .append(true)
            .open(&photo)
            .unwrap()
            .write_all(b"example proprietary trailer")
            .unwrap();

        let folder = list_folder(root.to_path_buf()).unwrap();
        let names: Vec<_> = folder
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["DCIM", "photo.insp", "video.INSV"]);
        assert!(folder.entries[1].modified_at.is_some());
        let details = photo_metadata(photo.clone()).unwrap();
        assert_eq!(details.dimensions, (320, 160));
        assert!(details.capture_date.is_none());

        let thumbnail = photo_thumbnail(photo.clone()).unwrap();
        let bytes = STANDARD
            .decode(
                thumbnail
                    .url
                    .strip_prefix("data:image/jpeg;base64,")
                    .unwrap(),
            )
            .unwrap();
        let thumbnail = image::load_from_memory(&bytes).unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (256, 128));

        let preview = photo_preview(photo).unwrap();
        assert_eq!((preview.width, preview.height), (320, 160));
        assert!(preview.url.starts_with("data:image/jpeg;base64,"));
        assert!(!preview.is_panorama);
        assert!(photo_preview(root.join("video.INSV")).is_err());
    }

    #[test]
    fn reads_capture_metadata_and_stitches_the_embedded_thumbnail() {
        use exif::{Field, In, Tag, Value, experimental::Writer};
        use image::ImageEncoder;
        use std::io::{Cursor, Write};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("photo.INSP");
        let mut thumbnail = Vec::new();
        let thumbnail_image = RgbImage::from_fn(64, 32, |x, _| {
            if x < 32 {
                Rgb([220, 20, 20])
            } else {
                Rgb([20, 20, 220])
            }
        });
        JpegEncoder::new_with_quality(&mut thumbnail, 95)
            .encode_image(&thumbnail_image)
            .unwrap();
        let capture = Field {
            tag: Tag::DateTimeOriginal,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![b"2018:01:04 09:11:57".to_vec()]),
        };
        let mut writer = Writer::new();
        writer.push_field(&capture);
        let model = Field {
            tag: Tag::Model,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![b"Insta360 One2".to_vec()]),
        };
        writer.push_field(&model);
        writer.set_jpeg(&thumbnail, In::THUMBNAIL);
        let mut exif = Cursor::new(Vec::new());
        writer.write(&mut exif, true).unwrap();
        // The main image has different colors, so the thumbnail's pixels
        // verify that the full-resolution JPEG was not used for this render.
        let mut file = File::create(&path).unwrap();
        let mut encoder = JpegEncoder::new(&mut file);
        encoder.set_exif_metadata(exif.into_inner()).unwrap();
        encoder
            .encode_image(&RgbImage::from_pixel(320, 160, Rgb([20, 220, 20])))
            .unwrap();
        file.write_all(b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0")
            .unwrap();
        fs::write(directory.path().join("broken.jpg"), b"broken JPEG").unwrap();

        let folder = list_folder(directory.path().to_path_buf()).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(camera_model(directory.path()).as_deref(), Some("ONE X"));
        assert_eq!(folder.entries.len(), 2);
        assert!(photo_metadata(directory.path().join("broken.jpg")).is_err());
        assert!(photo_thumbnail(directory.path().join("broken.jpg")).is_err());
        let details = photo_metadata(path.clone()).unwrap();
        assert_eq!(details.capture_date.as_deref(), Some("2018-01-04 09:11:57"));
        assert_eq!(details.dimensions, (320, 160));
        let thumbnail = photo_thumbnail(path).unwrap();
        assert_eq!(thumbnail.details.dimensions, (320, 160));
        assert_eq!(thumbnail.details.capture_date, details.capture_date);
        let bytes = STANDARD
            .decode(
                thumbnail
                    .url
                    .strip_prefix("data:image/jpeg;base64,")
                    .unwrap(),
            )
            .unwrap();
        let panorama = image::load_from_memory(&bytes).unwrap().into_rgb8();
        assert_eq!(panorama.dimensions(), (256, 128));
        assert!(panorama.get_pixel(0, 64)[0] > 180);
        assert!(panorama.get_pixel(128, 64)[2] > 180);
    }

    #[test]
    #[ignore = "requires a mounted Insta360 camera; set ORBIT_CAMERA_MOUNT"]
    fn connected_camera_smoke_test() {
        let mount = std::env::var("ORBIT_CAMERA_MOUNT").expect("set ORBIT_CAMERA_MOUNT");
        let source = crate::devices::sources()
            .unwrap()
            .into_iter()
            .find(|source| source.mount_path.as_deref() == Some(mount.as_str()))
            .expect("mounted camera was not discovered");
        assert!(source.is_camera);
        println!("Camera: {}", source.name);
        let start = std::time::Instant::now();
        let folder = list_folder(PathBuf::from(source.browse_path.unwrap())).unwrap();
        println!(
            "Indexed {} library entries in {:.2?}",
            folder.entries.len(),
            start.elapsed()
        );
        assert!(folder.path.ends_with("DCIM/Camera01"));
        let photo = folder
            .entries
            .iter()
            .find(|entry| entry.kind == MediaKind::Insp)
            .expect("camera has no INSP photo");
        let preview = photo_preview(PathBuf::from(&photo.path)).unwrap();
        assert!(preview.width > 0 && preview.height > 0);
        assert!(preview.url.starts_with("data:image/jpeg;base64,"));
        let details = photo_metadata(PathBuf::from(&photo.path)).unwrap();
        assert_eq!(details.dimensions, (preview.width, preview.height));
        assert!(details.capture_date.is_some());
        let start = std::time::Instant::now();
        let thumbnail = photo_thumbnail(PathBuf::from(&photo.path)).unwrap();
        assert!(thumbnail.url.starts_with("data:image/jpeg;base64,"));
        println!("Camera thumbnail generated in {:.2?}", start.elapsed());
        let panorama =
            panorama_preview(PathBuf::from(&photo.path), Correction::default(), None).unwrap();
        assert!(panorama.is_panorama);
        assert_eq!((panorama.width, panorama.height), (3072, 1536));
        assert!(panorama.url.starts_with("data:image/jpeg;base64,"));
        println!(
            "Real camera preview decoded at {} × {} pixels",
            preview.width, preview.height
        );
        println!(
            "Stitched interactive preview at {} × {} pixels",
            panorama.width, panorama.height
        );
    }

    #[test]
    fn recognizes_only_complete_jpeg_photo_spheres() {
        let xmp = |description: &str| {
            format!(
                r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:pano="{GPANO_NAMESPACE}"><rdf:Description {description}/></rdf:RDF>"#
            )
        };
        let full = xmp(
            r#"pano:ProjectionType="equirectangular" pano:FullPanoWidthPixels="6080" pano:FullPanoHeightPixels="3040""#,
        );
        assert!(is_full_panorama(full.as_bytes(), 6080, 3040));
        assert!(!is_full_panorama(full.as_bytes(), 3000, 1500));
        assert!(!is_full_panorama(full.as_bytes(), 6080, 2000));
        let cropped =
            xmp(r#"pano:ProjectionType="equirectangular" pano:CroppedAreaLeftPixels="500""#);
        assert!(!is_full_panorama(cropped.as_bytes(), 6080, 3040));
        assert!(!is_full_panorama(b"<unknown/>", 6080, 3040));
    }

    #[test]
    fn jpeg_preview_reads_photo_sphere_xmp() {
        use img_parts::jpeg::{Jpeg, JpegSegment, markers};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sphere.jpg");
        let mut bytes = Vec::new();
        JpegEncoder::new(&mut bytes)
            .encode_image(&RgbImage::from_pixel(320, 160, Rgb([20, 50, 90])))
            .unwrap();
        let mut jpeg = Jpeg::from_bytes(bytes.into()).unwrap();
        let xmp = format!(
            "http://ns.adobe.com/xap/1.0/\0<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:pano=\"{GPANO_NAMESPACE}\"><rdf:Description pano:ProjectionType=\"equirectangular\" pano:FullPanoWidthPixels=\"320\" pano:FullPanoHeightPixels=\"160\"/></rdf:RDF>"
        );
        jpeg.segments_mut().insert(
            1,
            JpegSegment::new_with_contents(markers::APP1, xmp.into_bytes().into()),
        );
        jpeg.encoder()
            .write_to(fs::File::create(&path).unwrap())
            .unwrap();
        let preview = photo_preview(path).unwrap();
        assert!(preview.is_panorama);
        assert_eq!((preview.width, preview.height), (320, 160));
    }
}
