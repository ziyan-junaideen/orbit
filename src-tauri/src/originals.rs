// SPDX-License-Identifier: MPL-2.0
//! Copies original camera files into folders by capture date.
//!
//! A file only gets its final name once its copy has been read back and
//! matches. Nothing is ever replaced, or written to the camera.
use std::{
    fs::{self, File, FileTimes},
    io::{ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{State, async_runtime::spawn_blocking, ipc::Channel};

use crate::export::{ExportState, open_destination};
use crate::publish::{Existing, numbered, publish};
use crate::stitching::{Cancelled, check_cancelled};
use crate::{capture_time, library, video};

const CHUNK_SIZE: usize = 1024 * 1024;
/// Write to the disk regularly, so that progress is realistic and cancelling
/// never waits for gigabytes of cached data.
const FLUSH_INTERVAL: u64 = 64 * 1024 * 1024;
/// FAT stores modification times in steps of two seconds.
const MODIFIED_TOLERANCE: Duration = Duration::from_secs(2);

#[derive(Serialize)]
pub struct Original {
    name: String,
    path: PathBuf,
    size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum CopyResult {
    Copied {
        output: PathBuf,
    },
    /// An identical copy is already in the destination.
    Skipped {
        output: PathBuf,
    },
    Failed {
        error: String,
    },
    Cancelled,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CopyUpdate {
    /// Looking for an earlier copy, before anything is copied.
    Checking {
        index: usize,
    },
    Started {
        index: usize,
    },
    Progress {
        index: usize,
        fraction: f64,
    },
    Finished {
        index: usize,
        result: CopyResult,
    },
}

/// Every original in a folder, including types that the library doesn't show.
fn list(folder: &Path) -> Result<Vec<Original>> {
    let mut originals = Vec::new();
    for entry in fs::read_dir(folder).context("Could not read the folder")? {
        let entry = entry.context("Could not read the folder")?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || !library::is_original(&path) || !entry.file_type()?.is_file() {
            continue;
        }
        originals.push(Original {
            name,
            size: entry.metadata()?.len(),
            path,
        });
    }
    originals.sort_by_cached_key(|original| original.name.to_lowercase());
    Ok(originals)
}

/// The local date a file was captured on, as `2026-12-24`.
fn capture_day(path: &Path, modified: SystemTime) -> Result<String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let recorded = match extension.as_str() {
        "insp" | "jpg" | "jpeg" => library::capture_date(path),
        // A raw photo is taken together with an INSP. Keep them together.
        "dng" => ["insp", "INSP"]
            .iter()
            .find_map(|extension| library::capture_date(&path.with_extension(extension))),
        _ => video::capture_date(path),
    };
    // The date becomes a folder name, so use nothing but a valid date.
    recorded
        .and_then(|date| capture_time::day(&date))
        .or_else(|| capture_time::named_day(path))
        .or_else(|| capture_time::local_day(modified))
        .context("Could not determine the capture date")
}

/// Reads to the end and returns the number of bytes and their digest.
fn digest(
    mut reader: impl Read,
    cancelled: &AtomicBool,
    mut each: impl FnMut(&[u8]) -> Result<()>,
) -> Result<(u64, [u8; 32])> {
    let mut hash = Sha256::new();
    let mut length = 0;
    let mut buffer = vec![0; CHUNK_SIZE];
    loop {
        check_cancelled(cancelled)?;
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        hash.update(&buffer[..count]);
        length += count as u64;
        each(&buffer[..count])?;
    }
    Ok((length, hash.finalize().into()))
}

struct Copy {
    input: PathBuf,
    size: u64,
    modified: SystemTime,
    output: PathBuf,
}

enum Plan {
    Copy(Copy),
    /// The earlier copy.
    Done(PathBuf),
}

/// Whether `output` is a copy of the input. The size and time are enough for
/// copies made by Orbit. Compare the content if another program changed the time.
fn is_copy(copy: &Copy, output: &Path, cancelled: &AtomicBool) -> Result<bool> {
    let Ok(metadata) = fs::metadata(output) else {
        // A link to a missing file.
        return Ok(false);
    };
    if !metadata.is_file() || metadata.len() != copy.size {
        return Ok(false);
    }
    let modified = metadata.modified()?;
    let difference = modified
        .duration_since(copy.modified)
        .unwrap_or_else(|error| error.duration());
    if difference <= MODIFIED_TOLERANCE {
        return Ok(true);
    }
    let read = |path: &Path| {
        let file =
            File::open(path).with_context(|| format!("Could not read {}", path.display()))?;
        digest(file, cancelled, |_| Ok(()))
    };
    Ok(read(output)? == read(&copy.input)?)
}

fn plan(input: PathBuf, destination: &Path, cancelled: &AtomicBool) -> Result<Plan> {
    let metadata = fs::metadata(&input).context("Could not read the original")?;
    ensure!(
        metadata.is_file() && library::is_original(&input),
        "Select a photo or video from the camera"
    );
    let modified = metadata.modified()?;
    let name = input.file_name().context("Missing media filename")?;
    let copy = Copy {
        output: destination.join(capture_day(&input, modified)?).join(name),
        size: metadata.len(),
        modified,
        input,
    };
    // Look past a different file that uses the name, as an earlier copy may
    // have been given a number because of it.
    let mut output = copy.output.clone();
    for number in 2.. {
        match fs::symlink_metadata(&output) {
            Err(error) if error.kind() == ErrorKind::NotFound => break,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not check for {}", output.display()));
            }
            Ok(_) if is_copy(&copy, &output, cancelled)? => return Ok(Plan::Done(output)),
            Ok(_) => output = numbered(&copy.output, number),
        }
    }
    Ok(Plan::Copy(copy))
}

/// Read a finished copy back from the disk and compare it with the original.
fn verify(
    mut file: &File,
    expected: [u8; 32],
    cancelled: &AtomicBool,
    each: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    // Written data stays in memory. Release it, so that this reads the disk.
    #[cfg(target_os = "linux")]
    let _ = rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed);
    file.rewind()?;
    let (_, actual) = digest(file, cancelled, each).context("Could not read the copy back")?;
    ensure!(
        actual == expected,
        "The copy did not match the original and was discarded"
    );
    Ok(())
}

fn write_copy(
    copy: &Copy,
    directory: &Path,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<PathBuf> {
    let source = File::open(&copy.input).context("Could not read the original")?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".orbit-copy-");
    // Give copies the permissions of a normal file. The default is private.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut temp = builder
        .tempfile_in(directory)
        .context("Could not create a file in the destination folder")?;

    // Every byte is copied once and then read back once.
    let total = (copy.size * 2).max(1) as f64;
    let mut processed = 0;
    let mut last_update = Instant::now();
    let mut advance = |count: usize| {
        processed += count as u64;
        if last_update.elapsed() >= Duration::from_millis(100) {
            progress((processed as f64 / total).min(1.0));
            last_update = Instant::now();
        }
    };
    let mut unflushed = 0;
    let (length, expected) = digest(source, cancelled, |bytes| {
        temp.write_all(bytes).context("Could not write the copy")?;
        unflushed += bytes.len() as u64;
        if unflushed >= FLUSH_INTERVAL {
            temp.as_file().sync_data()?;
            unflushed = 0;
        }
        advance(bytes.len());
        Ok(())
    })
    .context("Could not copy the original")?;
    ensure!(
        length == copy.size,
        "The original changed while it was being copied"
    );
    temp.as_file()
        .set_times(FileTimes::new().set_modified(copy.modified))
        .context("Could not keep the modification time")?;
    temp.as_file()
        .sync_all()
        .context("Could not write the copy")?;
    verify(temp.as_file(), expected, cancelled, |bytes| {
        advance(bytes.len());
        Ok(())
    })?;
    check_cancelled(cancelled)?;
    let output = publish(temp, &copy.output, Existing::Number)?;
    // Make the new name durable too, where the filesystem supports it.
    #[cfg(unix)]
    let _ = File::open(directory).and_then(|directory| directory.sync_all());
    Ok(output)
}

fn copy_file(copy: &Copy, cancelled: &AtomicBool, progress: impl FnMut(f64)) -> Result<PathBuf> {
    let directory = copy.output.parent().context("Missing destination folder")?;
    let created = !directory.exists();
    fs::create_dir_all(directory)
        .with_context(|| format!("Could not create {}", directory.display()))?;
    let result = write_copy(copy, directory, cancelled, progress);
    if result.is_err() && created {
        // Only succeeds while the folder is empty.
        let _ = fs::remove_dir(directory);
    }
    result
}

/// Space available to the user, and the unit in which files occupy it.
struct Space {
    available: u64,
    block: u64,
}

/// Returns nothing for filesystems that don't report their size.
#[cfg(unix)]
fn free_space(path: &Path) -> Result<Option<Space>> {
    let stats = rustix::fs::statvfs(path).context("Could not check the free space")?;
    Ok((stats.f_blocks > 0).then(|| Space {
        available: stats.f_bavail.saturating_mul(stats.f_frsize),
        block: stats.f_frsize.max(1),
    }))
}

#[cfg(not(unix))]
fn free_space(_path: &Path) -> Result<Option<Space>> {
    Ok(None)
}

fn size_label(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes >= 1024.0 {
        format!("{:.1} GB", megabytes / 1024.0)
    } else {
        format!("{megabytes:.1} MB")
    }
}

fn failure(error: anyhow::Error) -> CopyResult {
    if error.is::<Cancelled>() {
        CopyResult::Cancelled
    } else {
        CopyResult::Failed {
            error: format!("{error:#}"),
        }
    }
}

/// Copy the files that have no copy yet, one at a time. Fails before copying
/// anything if they don't all fit.
fn copy_all(
    inputs: Vec<PathBuf>,
    destination: &Path,
    free_space: impl Fn(&Path) -> Result<Option<Space>>,
    cancelled: &AtomicBool,
    mut update: impl FnMut(CopyUpdate),
) -> Result<Vec<CopyResult>> {
    ensure!(!inputs.is_empty(), "Select at least one file to copy");
    let destination = open_destination(destination)?;
    let mut results = vec![CopyResult::Cancelled; inputs.len()];
    let mut copies = Vec::new();
    for (index, input) in inputs.into_iter().enumerate() {
        update(CopyUpdate::Checking { index });
        let result =
            match check_cancelled(cancelled).and_then(|()| plan(input, &destination, cancelled)) {
                Ok(Plan::Copy(copy)) => {
                    copies.push((index, copy));
                    continue;
                }
                Ok(Plan::Done(output)) => CopyResult::Skipped { output },
                Err(error) => failure(error),
            };
        results[index] = result.clone();
        update(CopyUpdate::Finished { index, result });
    }

    if !copies.is_empty()
        && !cancelled.load(Ordering::Relaxed)
        && let Some(space) = free_space(&destination)?
    {
        let needed: u64 = copies
            .iter()
            .map(|(_, copy)| copy.size.next_multiple_of(space.block))
            .sum();
        ensure!(
            needed <= space.available,
            "Not enough space in the backup folder. The files need {} and {} is free. Nothing was copied.",
            size_label(needed),
            size_label(space.available)
        );
    }

    for (index, copy) in copies {
        let result = check_cancelled(cancelled).and_then(|()| {
            update(CopyUpdate::Started { index });
            copy_file(&copy, cancelled, |fraction| {
                update(CopyUpdate::Progress { index, fraction })
            })
        });
        let result = match result {
            Ok(output) => CopyResult::Copied { output },
            Err(error) => failure(error),
        };
        results[index] = result.clone();
        update(CopyUpdate::Finished { index, result });
    }
    Ok(results)
}

#[tauri::command]
pub async fn list_originals(path: PathBuf) -> Result<Vec<Original>, String> {
    spawn_blocking(move || list(&path))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn copy_originals(
    inputs: Vec<PathBuf>,
    destination: PathBuf,
    on_update: Channel<CopyUpdate>,
    state: State<'_, ExportState>,
) -> Result<Vec<CopyResult>, String> {
    state
        .run(move |cancelled| {
            copy_all(inputs, &destination, free_space, cancelled, |update| {
                // Continue safely even if the window's progress listener disappears.
                let _ = on_update.send(update);
            })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24 December 2026, 12:00:00.5 UTC.
    const MODIFIED: Duration = Duration::from_millis(1_798_113_600_500);

    fn original(directory: &Path, name: &str, content: &[u8]) -> PathBuf {
        let path = directory.join(name);
        fs::write(&path, content).unwrap();
        set_modified(&path, SystemTime::UNIX_EPOCH + MODIFIED);
        path
    }

    fn set_modified(path: &Path, modified: SystemTime) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_times(FileTimes::new().set_modified(modified))
            .unwrap();
    }

    fn copy(inputs: &[PathBuf], destination: &Path) -> Vec<CopyResult> {
        let cancelled = AtomicBool::new(false);
        copy_all(inputs.to_vec(), destination, free_space, &cancelled, |_| {}).unwrap()
    }

    /// Every file and folder below a directory, including hidden ones.
    fn contents(directory: &Path) -> Vec<String> {
        fn visit(root: &Path, directory: &Path, names: &mut Vec<String>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                names.push(path.strip_prefix(root).unwrap().display().to_string());
                if path.is_dir() {
                    visit(root, &path, names);
                }
            }
        }
        let mut names = Vec::new();
        visit(directory, directory, &mut names);
        names.sort();
        names
    }

    #[test]
    fn copies_are_identical_and_sorted_by_capture_date() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let backup = backup.path().canonicalize().unwrap();
        // Larger than a chunk, and not a multiple of it.
        let content: Vec<u8> = (0..CHUNK_SIZE + 4321).map(|byte| byte as u8).collect();
        let inputs = [
            original(camera.path(), "IMG_20261224_235959_00_001.insp", &content),
            original(camera.path(), "VID_20261225_000001_00_002.insv", b"video"),
            original(camera.path(), "IMG_20261225_000009_00_003.dng", b""),
        ];
        let mut fractions = Vec::new();
        let results = copy_all(
            inputs.to_vec(),
            &backup,
            free_space,
            &AtomicBool::new(false),
            |update| {
                if let CopyUpdate::Progress { fraction, .. } = update {
                    fractions.push(fraction);
                }
            },
        )
        .unwrap();
        assert!(fractions.iter().all(|value| (0.0..=1.0).contains(value)));
        for ((input, result), day) in inputs.iter().zip(results).zip([24, 25, 25]) {
            let output = backup
                .join(format!("2026-12-{day}"))
                .join(input.file_name().unwrap());
            assert_eq!(
                result,
                CopyResult::Copied {
                    output: output.clone()
                }
            );
            assert_eq!(fs::read(&output).unwrap(), fs::read(input).unwrap());
            let modified = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
            assert_eq!(modified(&output), modified(input));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // Readable like any other new file, not private to the user.
                let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode();
                assert_eq!(mode(&output), mode(input));
            }
        }
        // Two folders and three files, without temporary files.
        assert_eq!(contents(&backup).len(), 5);
        assert_eq!(contents(camera.path()).len(), 3);
    }

    #[test]
    fn uses_the_capture_date_in_the_file_before_its_name() {
        use exif::{Field, In, Tag, Value, experimental::Writer};
        use image::{ImageEncoder, RgbImage, codecs::jpeg::JpegEncoder};

        let camera = tempfile::tempdir().unwrap();
        // The ONE X stores UTC, half past midnight in the camera's zone.
        let mut writer = Writer::new();
        let fields = [
            (Tag::Model, "Insta360 One2"),
            (Tag::DateTimeOriginal, "2026:12:24 19:00:00"),
        ]
        .map(|(tag, text)| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.into()]),
        });
        for field in &fields {
            writer.push_field(field);
        }
        let mut metadata = std::io::Cursor::new(Vec::new());
        writer.write(&mut metadata, true).unwrap();
        let mut photo = Vec::new();
        let mut encoder = JpegEncoder::new(&mut photo);
        encoder.set_exif_metadata(metadata.into_inner()).unwrap();
        encoder.encode_image(&RgbImage::new(16, 8)).unwrap();

        let modified = SystemTime::UNIX_EPOCH + MODIFIED;
        let day = |name: &str, content: &[u8]| {
            capture_day(&original(camera.path(), name, content), modified).unwrap()
        };
        assert_eq!(day("IMG_20261225_003000_00_001.insp", &photo), "2026-12-25");
        // A renamed photo has only the stored time, and its raw file follows it.
        assert_eq!(day("beach.insp", &photo), "2026-12-24");
        assert_eq!(day("beach.dng", b"raw"), "2026-12-24");
        // Without a stored time, use the name and then the modification date.
        assert_eq!(day("LRV_20261231_235900_01_004.lrv", b""), "2026-12-31");
        assert_eq!(
            day("unknown.insp", b""),
            capture_time::local_day(modified).unwrap()
        );
    }

    #[test]
    fn repeated_copies_skip_files_and_keep_different_ones_apart() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let backup = backup.path().canonicalize().unwrap();
        let name = "IMG_20261224_120000_00_001.insp";
        let day = backup.join("2026-12-24");
        let first = day.join(name);
        let second = day.join("IMG_20261224_120000_00_001-2.insp");
        let copied = |output: &Path| {
            vec![CopyResult::Copied {
                output: output.into(),
            }]
        };
        let skipped = |output: &Path| {
            vec![CopyResult::Skipped {
                output: output.into(),
            }]
        };
        let input = [original(camera.path(), name, b"first")];
        assert_eq!(copy(&input, &backup), copied(&first));
        assert_eq!(copy(&input, &backup), skipped(&first));

        // Another program made the copy and did not keep the time.
        let now = SystemTime::now();
        set_modified(&first, now);
        assert_eq!(copy(&input, &backup), skipped(&first));

        // The camera reused the name for a photo of the same size.
        original(camera.path(), name, b"other");
        assert_eq!(copy(&input, &backup), copied(&second));
        assert_eq!(copy(&input, &backup), skipped(&second));
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"other");
        assert_eq!(contents(&backup).len(), 3);
    }

    #[test]
    fn an_interrupted_copy_leaves_nothing_behind_and_can_be_repeated() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let names =
            [1, 2, 3].map(|number| format!("IMG_2026122{number}_120000_00_00{number}.insp"));
        let inputs = names.map(|name| original(camera.path(), &name, &vec![7; 3 * CHUNK_SIZE]));
        let cancelled = AtomicBool::new(false);
        let mut finished = Vec::new();
        let results = copy_all(
            inputs.to_vec(),
            backup.path(),
            free_space,
            &cancelled,
            |update| match update {
                CopyUpdate::Started { index: 1 } => cancelled.store(true, Ordering::Relaxed),
                CopyUpdate::Finished { index, .. } => finished.push(index),
                _ => {}
            },
        )
        .unwrap();
        assert!(matches!(results[0], CopyResult::Copied { .. }));
        assert_eq!(results[1..], [CopyResult::Cancelled, CopyResult::Cancelled]);
        assert_eq!(finished, [0, 1, 2]);
        // The second day's folder is gone along with its temporary file.
        assert_eq!(contents(backup.path()).len(), 2);

        let results = copy(&inputs, backup.path());
        assert!(matches!(results[0], CopyResult::Skipped { .. }));
        assert!(matches!(results[1], CopyResult::Copied { .. }));
        assert!(matches!(results[2], CopyResult::Copied { .. }));
    }

    #[test]
    fn a_file_that_disappears_does_not_stop_the_others() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let inputs = [1, 2, 3].map(|number| {
            let name = format!("IMG_2026122{number}_120000_00_00{number}.insp");
            original(camera.path(), &name, b"photo")
        });
        fs::remove_file(&inputs[0]).unwrap();
        let results = copy_all(
            inputs.to_vec(),
            backup.path(),
            free_space,
            &AtomicBool::new(false),
            |update| {
                if matches!(update, CopyUpdate::Started { index: 1 }) {
                    fs::remove_file(&inputs[1]).unwrap();
                }
            },
        )
        .unwrap();
        assert!(matches!(results[0], CopyResult::Failed { .. }));
        assert!(matches!(results[1], CopyResult::Failed { .. }));
        assert!(matches!(results[2], CopyResult::Copied { .. }));
        assert_eq!(contents(backup.path()).len(), 2);
    }

    #[test]
    fn an_original_that_ends_early_is_not_published() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let input = original(camera.path(), "IMG_20261224_120000_00_001.insp", b"photo");
        let results = copy_all(
            vec![input.clone()],
            backup.path(),
            free_space,
            &AtomicBool::new(false),
            |update| {
                if matches!(update, CopyUpdate::Started { .. }) {
                    fs::write(&input, b"pho").unwrap();
                }
            },
        )
        .unwrap();
        assert!(
            matches!(&results[0], CopyResult::Failed { error } if error.contains("changed")),
            "{results:?}"
        );
        assert!(contents(backup.path()).is_empty());
    }

    #[test]
    fn a_copy_that_differs_on_the_disk_is_rejected() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"photo").unwrap();
        let cancelled = AtomicBool::new(false);
        let (_, expected) = digest(&b"photo"[..], &cancelled, |_| Ok(())).unwrap();
        verify(&file, expected, &cancelled, |_| Ok(())).unwrap();
        file.rewind().unwrap();
        file.write_all(b"P").unwrap();
        assert!(verify(&file, expected, &cancelled, |_| Ok(())).is_err());
    }

    #[test]
    fn low_disk_space_is_reported_before_copying() {
        let camera = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let inputs = [1, 2].map(|number| {
            let name = format!("IMG_20261224_120000_00_00{number}.insp");
            original(camera.path(), &name, &[1; 1000])
        });
        // Each file occupies two blocks.
        let attempt = |available| {
            copy_all(
                inputs.to_vec(),
                backup.path(),
                |_| {
                    Ok(Some(Space {
                        available,
                        block: 512,
                    }))
                },
                &AtomicBool::new(false),
                |update| {
                    assert!(available >= 2048 || !matches!(update, CopyUpdate::Started { .. }))
                },
            )
        };
        let error = attempt(2047).unwrap_err().to_string();
        assert!(error.starts_with("Not enough space"), "{error}");
        assert!(contents(backup.path()).is_empty());
        assert_eq!(attempt(2048).unwrap().len(), 2);
        // Files that are already copied need no more space.
        fs::remove_file(
            backup
                .path()
                .join("2026-12-24")
                .join(inputs[0].file_name().unwrap()),
        )
        .unwrap();
        assert!(attempt(1023).is_err());
        assert_eq!(size_label(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
        assert_eq!(size_label(1024 * 1024 * 5 / 2), "2.5 MB");
    }

    #[test]
    fn lists_every_kind_of_original_in_a_folder() {
        let camera = tempfile::tempdir().unwrap();
        for name in [
            "b.INSP",
            "a.dng",
            "c.insv",
            "d.mp4",
            "e.lrv",
            "f.jpg",
            "fileinfo_list.list",
            "._a.dng",
        ] {
            original(camera.path(), name, b"media");
        }
        fs::create_dir(camera.path().join("folder.insp")).unwrap();
        let originals = list(camera.path()).unwrap();
        let names: Vec<_> = originals.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(
            names,
            ["a.dng", "b.INSP", "c.insv", "d.mp4", "e.lrv", "f.jpg"]
        );
        assert!(originals.iter().all(|item| item.size == 5));
        assert!(list(&camera.path().join("missing")).is_err());
    }
}
