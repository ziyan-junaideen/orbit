// SPDX-License-Identifier: MPL-2.0
use std::{
    fs::FileTimes,
    io::{Cursor, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::SystemTime,
};

use super::check_cancelled;
use anyhow::{Context, Result, ensure};
use exif::{Context as ExifContext, Field, In, Tag, Value, experimental::Writer};
use image::{ImageEncoder, RgbImage, codecs::jpeg::JpegEncoder};
use img_parts::{
    ImageEXIF,
    jpeg::{Jpeg, JpegSegment, markers},
};

const XMP_PREFIX: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

fn capture_exif(source: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let source_exif = match exif::Reader::new().read_from_container(&mut Cursor::new(source)) {
        Ok(exif) => Some(exif),
        Err(exif::Error::NotFound(_)) => None,
        Err(error) => return Err(error).context("Could not read source EXIF metadata"),
    };
    let mut writer = Writer::new();
    if let Some(exif) = &source_exif {
        // Retain capture metadata while excluding proprietary lens geometry,
        // embedded thumbnails, and tags that describe the old pixel layout.
        for field in exif.fields().filter(|field| field.ifd_num == In::PRIMARY) {
            if field.tag.context() == ExifContext::Gps
                || matches!(
                    field.tag,
                    Tag::Make
                        | Tag::Model
                        | Tag::DateTime
                        | Tag::DateTimeOriginal
                        | Tag::DateTimeDigitized
                        | Tag::OffsetTime
                        | Tag::OffsetTimeOriginal
                        | Tag::OffsetTimeDigitized
                        | Tag::SubSecTime
                        | Tag::SubSecTimeOriginal
                        | Tag::SubSecTimeDigitized
                        | Tag::ExposureTime
                        | Tag::FNumber
                        | Tag::PhotographicSensitivity
                        | Tag::FocalLength
                        | Tag::Flash
                        | Tag::WhiteBalance
                        | Tag::ExposureBiasValue
                        | Tag::ColorSpace
                        | Tag::Copyright
                        | Tag::Artist
                )
            {
                writer.push_field(field);
            }
        }
    }
    let fields = [
        (Tag::Orientation, Value::Short(vec![1])),
        (Tag::Software, Value::Ascii(vec![b"Orbit".to_vec()])),
        (Tag::ImageWidth, Value::Long(vec![width])),
        (Tag::ImageLength, Value::Long(vec![height])),
        (Tag::PixelXDimension, Value::Long(vec![width])),
        (Tag::PixelYDimension, Value::Long(vec![height])),
    ]
    .map(|(tag, value)| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    });
    for field in &fields {
        writer.push_field(field);
    }
    let mut buffer = Cursor::new(Vec::new());
    writer.write(&mut buffer, true)?;
    Ok(buffer.into_inner())
}

fn panorama_xmp(width: u32, height: u32) -> Vec<u8> {
    let xml = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about="" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/"
      GPano:UsePanoramaViewer="True"
      GPano:ProjectionType="equirectangular"
      GPano:CroppedAreaImageWidthPixels="{width}"
      GPano:CroppedAreaImageHeightPixels="{height}"
      GPano:FullPanoWidthPixels="{width}"
      GPano:FullPanoHeightPixels="{height}"
      GPano:CroppedAreaLeftPixels="0"
      GPano:CroppedAreaTopPixels="0"
      GPano:CaptureSoftware="Insta360"
      GPano:StitchingSoftware="Orbit"/>
  </rdf:RDF>
</x:xmpmeta>"#
    );
    [XMP_PREFIX, xml.as_bytes()].concat()
}

pub(super) fn write_jpeg(
    source: &[u8],
    panorama: &RgbImage,
    output: &Path,
    modified: SystemTime,
    cancelled: &AtomicBool,
) -> Result<()> {
    let (width, height) = panorama.dimensions();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 95).write_image(
        panorama.as_raw(),
        width,
        height,
        image::ExtendedColorType::Rgb8,
    )?;
    check_cancelled(cancelled)?;
    let mut jpeg = Jpeg::from_bytes(bytes.into())?;
    let exif = capture_exif(source, width, height)?;
    ensure!(
        exif.len() <= 65_527,
        "Capture EXIF is too large for a JPEG segment"
    );
    jpeg.set_exif(Some(exif.into()));
    let metadata_end = jpeg
        .segments()
        .iter()
        .take_while(|segment| matches!(segment.marker(), markers::APP0 | markers::APP1))
        .count();
    jpeg.segments_mut().insert(
        metadata_end,
        JpegSegment::new_with_contents(markers::APP1, panorama_xmp(width, height).into()),
    );
    let directory = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)
        .context("Could not create a temporary export in the destination directory")?;
    jpeg.encoder().write_to(&mut temp)?;
    temp.flush()?;
    temp.as_file()
        .set_times(FileTimes::new().set_modified(modified))?;
    temp.as_file().sync_all()?;
    check_cancelled(cancelled)?;
    temp.persist_noclobber(output)
        .with_context(|| format!("Could not publish {}", output.display()))?;
    Ok(())
}
