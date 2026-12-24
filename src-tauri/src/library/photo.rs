// SPDX-License-Identifier: MPL-2.0
use std::io::{Read, Seek};

use anyhow::{Context, Result, ensure};
use exif::{Exif, In, Tag, Value};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};

pub(super) struct JpegHeader {
    pub dimensions: (u32, u32),
    pub exif: Option<Exif>,
}

impl JpegHeader {
    /// Read only the marker segments before the image scan. In particular,
    /// skip the ONE's large proprietary APP2 segments without reading them.
    pub fn read(reader: &mut (impl Read + Seek)) -> Result<Self> {
        let mut pair = [0; 2];
        reader.read_exact(&mut pair)?;
        ensure!(pair == [0xff, 0xd8], "Not a JPEG image");
        let mut dimensions = None;
        let mut exif = None;
        loop {
            reader.read_exact(&mut pair)?;
            ensure!(pair[0] == 0xff, "Invalid JPEG marker");
            while pair[1] == 0xff {
                reader.read_exact(&mut pair[1..])?;
            }
            let marker = pair[1];
            if matches!(marker, 0xda | 0xd9) {
                break;
            }
            // TEM and restart markers have no length field.
            if matches!(marker, 0x01 | 0xd0..=0xd7) {
                continue;
            }
            ensure!(!matches!(marker, 0x00 | 0xd8), "Invalid JPEG marker");
            reader.read_exact(&mut pair)?;
            let length = u16::from_be_bytes(pair)
                .checked_sub(2)
                .context("Invalid JPEG segment length")?;
            if marker == 0xe1 && exif.is_none() && length >= 6 {
                let mut identifier = [0; 6];
                reader.read_exact(&mut identifier)?;
                if &identifier == b"Exif\0\0" {
                    let mut tiff = vec![0; usize::from(length - 6)];
                    reader.read_exact(&mut tiff)?;
                    exif = exif::Reader::new().read_raw(tiff).ok();
                } else {
                    reader.seek_relative(i64::from(length - 6))?;
                }
            } else if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
                && length >= 5
            {
                let mut frame = [0; 5];
                reader.read_exact(&mut frame)?;
                let height = u16::from_be_bytes([frame[1], frame[2]]);
                let width = u16::from_be_bytes([frame[3], frame[4]]);
                ensure!(width > 0 && height > 0, "Invalid JPEG dimensions");
                dimensions = Some((u32::from(width), u32::from(height)));
                reader.seek_relative(i64::from(length - 5))?;
            } else {
                reader.seek_relative(i64::from(length))?;
            }
            if dimensions.is_some() && exif.is_some() {
                break;
            }
        }
        Ok(Self {
            dimensions: dimensions.context("JPEG dimensions were not found")?,
            exif,
        })
    }

    pub fn capture_date(&self) -> Option<String> {
        let exif = self.exif.as_ref()?;
        // DateTimeOriginal is the capture clock. DateTimeDigitized is a
        // useful fallback for cameras that omit the original field.
        [Tag::DateTimeOriginal, Tag::DateTimeDigitized]
            .into_iter()
            .find_map(|tag| {
                let Value::Ascii(values) = &exif.get_field(tag, In::PRIMARY)?.value else {
                    return None;
                };
                let date = exif::DateTime::from_ascii(values.first()?).ok()?;
                (date.year > 0
                    && (1..=12).contains(&date.month)
                    && (1..=31).contains(&date.day)
                    && date.hour < 24
                    && date.minute < 60
                    && date.second < 60)
                    .then(|| date.to_string())
            })
    }

    pub fn is_insta360(&self) -> bool {
        self.exif
            .as_ref()
            .and_then(|exif| exif.get_field(Tag::Model, In::PRIMARY))
            .is_some_and(|field| match &field.value {
                Value::Ascii(values) => values
                    .first()
                    .is_some_and(|model| model.starts_with(b"Insta360")),
                _ => false,
            })
    }

    pub fn embedded_thumbnail(&self) -> Option<DynamicImage> {
        let exif = self.exif.as_ref()?;
        let offset = exif
            .get_field(Tag::JPEGInterchangeFormat, In::THUMBNAIL)?
            .value
            .get_uint(0)? as usize;
        let length = exif
            .get_field(Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)?
            .value
            .get_uint(0)? as usize;
        let bytes = exif.buf().get(offset..offset.checked_add(length)?)?;
        if !bytes.starts_with(&[0xff, 0xd8]) {
            return None;
        }
        let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), ImageFormat::Jpeg);
        let mut limits = Limits::default();
        limits.max_image_width = Some(1024);
        limits.max_image_height = Some(1024);
        reader.limits(limits);
        reader.decode().ok()
    }
}
