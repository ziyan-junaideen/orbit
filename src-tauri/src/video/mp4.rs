// SPDX-License-Identifier: MPL-2.0
//! Add Spatial Media V2 metadata to an FFmpeg-produced, non-fragmented MP4.
//! The moov atom must follow the media data so chunk offsets remain valid.
//! https://github.com/google/spatial-media/blob/master/docs/spherical-video-v2-rfc.md

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};

use anyhow::{Context, Result, ensure};

/// A ONE records proprietary metadata after the MP4 atoms. Exclude it
/// from playback so a container demuxer sees the actual end of the movie.
pub(super) fn media_length(file: &mut File) -> Result<u64> {
    let length = file.metadata()?.len();
    if length < 78 {
        return Ok(length);
    }
    let mut footer = [0; 78];
    file.seek(SeekFrom::End(-78))?;
    file.read_exact(&mut footer)?;
    if &footer[46..] == b"8db42d694ccc418790edff439fe026bf" {
        let trailer = u32::from_le_bytes(footer[38..42].try_into()?) as u64;
        if (78..length).contains(&trailer) {
            return Ok(length - trailer);
        }
    }
    Ok(length)
}

fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(payload.len() + 8);
    bytes.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(payload);
    bytes
}

fn spherical_boxes() -> Vec<u8> {
    let stereo = atom(b"st3d", &[0; 5]); // full box, monoscopic
    let header = atom(b"svhd", b"\0\0\0\0Orbit\0");
    let pose = atom(b"prhd", &[0; 16]); // full box, yaw/pitch/roll = 0
    let bounds = atom(b"equi", &[0; 20]); // full box, uncropped sphere
    let projection = atom(b"proj", &[pose, bounds].concat());
    [stereo, atom(b"sv3d", &[header, projection].concat())].concat()
}

fn atom_header(bytes: &[u8]) -> Result<(usize, usize, [u8; 4])> {
    ensure!(bytes.len() >= 8, "Truncated MP4 atom");
    let short = u32::from_be_bytes(bytes[..4].try_into()?) as usize;
    let kind = bytes[4..8].try_into()?;
    let (size, header) = match short {
        0 => (bytes.len(), 8),
        1 => {
            ensure!(bytes.len() >= 16, "Truncated extended MP4 atom");
            (
                usize::try_from(u64::from_be_bytes(bytes[8..16].try_into()?))?,
                16,
            )
        }
        size => (size, 8),
    };
    ensure!(
        size >= header && size <= bytes.len(),
        "Invalid MP4 atom size"
    );
    Ok((size, header, kind))
}

/// Rewrite only the container ancestors of the generated AVC sample entry.
/// Audio sample descriptions and unrelated metadata are copied byte-for-byte.
fn rewrite_atoms(bytes: &[u8], path: &[&[u8; 4]]) -> Result<(Vec<u8>, usize)> {
    let mut output = Vec::new();
    let mut offset = 0;
    let mut inserted = 0;
    while offset < bytes.len() {
        let (size, header, kind) = atom_header(&bytes[offset..])?;
        let original = &bytes[offset..offset + size];
        if path.first().is_some_and(|target| **target == kind) {
            let payload = &original[header..];
            if path.len() == 1 {
                ensure!(payload.len() >= 78, "Truncated AVC sample entry");
                let mut modified = payload.to_vec();
                modified.extend_from_slice(&spherical_boxes());
                output.extend_from_slice(&atom(&kind, &modified));
                inserted += 1;
            } else {
                // stsd has version/flags and an entry count before child atoms.
                let prefix = if &kind == b"stsd" { 8 } else { 0 };
                ensure!(payload.len() >= prefix, "Truncated MP4 sample table");
                let (children, count) = rewrite_atoms(&payload[prefix..], &path[1..])?;
                if count > 0 {
                    output
                        .extend_from_slice(&atom(&kind, &[&payload[..prefix], &children].concat()));
                    inserted += count;
                } else {
                    output.extend_from_slice(original);
                }
            }
        } else {
            output.extend_from_slice(original);
        }
        offset += size;
    }
    Ok((output, inserted))
}

pub(super) fn inject_spherical(file: &mut File) -> Result<()> {
    let length = file.metadata()?.len();
    let mut position = 0_u64;
    while position < length {
        file.seek(SeekFrom::Start(position))?;
        let mut header = [0; 8];
        file.read_exact(&mut header)?;
        let short = u32::from_be_bytes(header[..4].try_into()?) as u64;
        let size = match short {
            0 => length - position,
            1 => {
                let mut extended = [0; 8];
                file.read_exact(&mut extended)?;
                u64::from_be_bytes(extended)
            }
            size => size,
        };
        ensure!(
            size >= 8 && size <= length - position,
            "Invalid top-level MP4 atom"
        );
        if &header[4..] == b"moov" {
            ensure!(
                position + size == length,
                "Expected MP4 metadata after media data"
            );
            ensure!(size <= 64 * 1024 * 1024, "MP4 metadata is too large");
            file.seek(SeekFrom::Start(position))?;
            let mut bytes = vec![0; usize::try_from(size)?];
            file.read_exact(&mut bytes)?;
            let path = [
                b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", b"avc1",
            ];
            let (modified, inserted) = rewrite_atoms(&bytes, &path)?;
            ensure!(inserted == 1, "Expected one AVC video sample entry");
            file.seek(SeekFrom::Start(position))?;
            file.write_all(&modified)?;
            file.set_len(position + modified.len() as u64)?;
            return Ok(());
        }
        position += size;
    }
    Err(anyhow::anyhow!("MP4 movie metadata was not found"))
        .context("Could not mark video as spherical")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omits_the_legacy_camera_trailer_from_playback() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0; 100]).unwrap();
        let mut footer = [0; 78];
        footer[38..42].copy_from_slice(&78_u32.to_le_bytes());
        footer[46..].copy_from_slice(b"8db42d694ccc418790edff439fe026bf");
        file.write_all(&footer).unwrap();
        assert_eq!(media_length(&mut file).unwrap(), 100);
    }

    #[test]
    fn inserts_spherical_boxes_without_changing_media_offsets() {
        let mut file = tempfile::tempfile().unwrap();
        let media = atom(b"mdat", b"sample encoded frames");
        let entry = atom(b"avc1", &[0; 78]);
        let mut descriptions = vec![0; 8];
        descriptions[7] = 1;
        descriptions.extend_from_slice(&entry);
        let mut metadata = atom(b"stsd", &descriptions);
        for kind in [b"stbl", b"minf", b"mdia", b"trak", b"moov"] {
            metadata = atom(kind, &metadata);
        }
        file.write_all(&media).unwrap();
        file.write_all(&metadata).unwrap();
        inject_spherical(&mut file).unwrap();
        file.rewind().unwrap();
        let mut result = Vec::new();
        file.read_to_end(&mut result).unwrap();
        assert_eq!(&result[..media.len()], &media);
        for kind in [b"st3d", b"sv3d", b"svhd", b"proj", b"prhd", b"equi"] {
            assert!(result.windows(4).any(|value| value == kind));
        }
        let moov_size =
            u32::from_be_bytes(result[media.len()..media.len() + 4].try_into().unwrap());
        assert_eq!(moov_size as usize, result.len() - media.len());
    }
}
