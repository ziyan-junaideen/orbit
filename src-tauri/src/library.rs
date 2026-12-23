use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    name: String,
    mount_path: String,
    browse_path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    path: String,
    kind: MediaKind,
    size: u64,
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
pub struct Preview {
    url: String,
    width: u32,
    height: u32,
}

fn media_kind(path: &Path) -> Option<MediaKind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "insp" => Some(MediaKind::Insp),
        "insv" => Some(MediaKind::Insv),
        "jpg" | "jpeg" => Some(MediaKind::Jpeg),
        _ => None,
    }
}

// mountinfo escapes whitespace and backslashes with octal sequences.
fn decode_mount_path(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn discover_sources(mountinfo: &str) -> Vec<Source> {
    let mut sources = Vec::new();
    for line in mountinfo.lines() {
        let Some(value) = line.split_whitespace().nth(4) else {
            continue;
        };
        let mount_path = decode_mount_path(value);
        let path = Path::new(&mount_path);
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        // Desktop automounters normally mount devices under these directories.
        if !path.starts_with("/run/media") && !path.starts_with("/media") {
            continue;
        }
        if !path.is_dir()
            || sources
                .iter()
                .any(|source: &Source| source.mount_path == mount_path)
        {
            continue;
        }
        let dcim = path.join("DCIM");
        let camera = dcim.join("Camera01");
        let is_camera = camera.is_dir();
        let browse_path = if is_camera {
            camera
        } else if dcim.is_dir() {
            dcim
        } else {
            path.to_path_buf()
        };
        sources.push(Source {
            name: if is_camera {
                format!("Camera ({name})")
            } else {
                name.to_owned()
            },
            mount_path,
            browse_path: browse_path.to_string_lossy().into_owned(),
        });
    }
    sources.sort_by_cached_key(|source| source.name.to_lowercase());
    sources
}

pub fn mounted_sources() -> Result<Vec<Source>, String> {
    if !cfg!(target_os = "linux") {
        return Ok(Vec::new());
    }
    let mountinfo =
        fs::read_to_string("/proc/self/mountinfo").map_err(|error| error.to_string())?;
    Ok(discover_sources(&mountinfo))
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
        let (kind, size) = if file_type.is_dir() {
            (MediaKind::Folder, 0)
        } else if file_type.is_file() {
            let Some(kind) = media_kind(&entry_path) else {
                continue;
            };
            let size = entry.metadata().map_err(|error| error.to_string())?.len();
            (kind, size)
        } else {
            continue;
        };
        if let Some(entry_path) = entry_path.to_str() {
            entries.push(Entry {
                name,
                path: entry_path.to_owned(),
                kind,
                size,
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

pub fn photo_preview(path: PathBuf) -> Result<Preview, String> {
    if !matches!(media_kind(&path), Some(MediaKind::Insp | MediaKind::Jpeg)) {
        return Err("Select an INSP or JPEG photo to preview.".to_owned());
    }
    // Inspect the bytes instead of trusting the proprietary INSP extension.
    let image = ImageReader::open(&path)
        .map_err(|error| error.to_string())?
        .with_guessed_format()
        .map_err(|error| error.to_string())?
        .decode()
        .map_err(|error| error.to_string())?;
    let (width, height) = (image.width(), image.height());
    let preview = image.thumbnail(1600, 1600);
    let mut bytes = Cursor::new(Vec::new());
    preview
        .write_to(&mut bytes, ImageFormat::Jpeg)
        .map_err(|error| error.to_string())?;
    Ok(Preview {
        url: format!(
            "data:image/jpeg;base64,{}",
            STANDARD.encode(bytes.into_inner())
        ),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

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

        let preview = photo_preview(photo).unwrap();
        assert_eq!((preview.width, preview.height), (320, 160));
        assert!(preview.url.starts_with("data:image/jpeg;base64,"));
        assert!(photo_preview(root.join("video.INSV")).is_err());
    }

    #[test]
    #[ignore = "requires a mounted Insta360 camera; set ORBIT_CAMERA_MOUNT"]
    fn connected_camera_smoke_test() {
        let mount = std::env::var("ORBIT_CAMERA_MOUNT").expect("set ORBIT_CAMERA_MOUNT");
        let source = mounted_sources()
            .unwrap()
            .into_iter()
            .find(|source| source.mount_path == mount)
            .expect("mounted camera was not discovered");
        let folder = list_folder(PathBuf::from(source.browse_path)).unwrap();
        assert!(folder.path.ends_with("DCIM/Camera01"));
        let photo = folder
            .entries
            .iter()
            .find(|entry| entry.kind == MediaKind::Insp)
            .expect("camera has no INSP photo");
        let preview = photo_preview(PathBuf::from(&photo.path)).unwrap();
        assert!(preview.width > 0 && preview.height > 0);
        assert!(preview.url.starts_with("data:image/jpeg;base64,"));
        println!(
            "Real camera preview decoded at {} × {} pixels",
            preview.width, preview.height
        );
    }

    #[test]
    fn decodes_mountinfo_escaped_paths() {
        assert_eq!(
            decode_mount_path(r"/run/media/user/Camera\040Card"),
            "/run/media/user/Camera Card"
        );
        assert_eq!(
            decode_mount_path(r"/media/user/Camera\134040"),
            r"/media/user/Camera\040"
        );
    }
}
