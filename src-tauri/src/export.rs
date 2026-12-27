// SPDX-License-Identifier: MPL-2.0
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use tauri::{State, async_runtime::spawn_blocking, ipc::Channel};

use crate::library;
use crate::publish::{AlreadyExists, Existing, numbered};
use crate::stitching::{
    Cancelled, Edits, FlatView, export_insp_cancellable, stitch_bytes_cancellable, write_view,
};
use crate::video::{VideoOptions, export_insv_cancellable};

/// Each photo being exported holds its decoded source and its panorama, over
/// 100 MB at full resolution, so limit how many are in memory together.
const MAX_PARALLEL_PHOTOS: usize = 4;

#[derive(Default)]
pub struct ExportState(Mutex<Option<Arc<AtomicBool>>>);

impl ExportState {
    /// Run one batch, saved view, copy or eject at a time. This bounds memory
    /// usage, and keeps devices connected while they are in use.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        export: impl FnOnce(&AtomicBool) -> Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.0.lock().map_err(|error| error.to_string())?;
            if active.is_some() {
                return Err("Another export or copy is still running".to_owned());
            }
            *active = Some(cancelled.clone());
        }
        let result = spawn_blocking(move || export(&cancelled)).await;
        *self.0.lock().map_err(|error| error.to_string())? = None;
        result
            .map_err(|error| error.to_string())?
            .map_err(|error| format!("{error:#}"))
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ExportResult {
    Exported {
        output: PathBuf,
        width: u32,
        height: u32,
    },
    /// Another file already has the export's name.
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
pub enum ExportUpdate {
    Started { index: usize },
    Finished { index: usize, result: ExportResult },
    Progress { index: usize, fraction: f64 },
}

/// A photo or video to export. Edits apply to photos.
#[derive(Clone, Deserialize)]
pub struct ExportInput {
    path: PathBuf,
    #[serde(flatten)]
    edits: Edits,
    /// Finished in an earlier attempt. Retries still include these files, so
    /// that every file keeps the name it was given in the first attempt.
    #[serde(default)]
    done: bool,
}

/// What to do with files that are already in the destination folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExistingFiles {
    Skip,
    KeepBoth,
}

impl From<ExistingFiles> for Existing {
    fn from(files: ExistingFiles) -> Self {
        match files {
            ExistingFiles::Skip => Self::Refuse,
            ExistingFiles::KeepBoth => Self::Number,
        }
    }
}

fn is_video(input: &Path) -> bool {
    input
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("insv"))
}

fn output_name(input: &Path) -> Result<PathBuf> {
    let extension = input.extension().context("Missing media extension")?;
    let name = Path::new(input.file_name().context("Missing media filename")?);
    if extension.eq_ignore_ascii_case("insp") {
        Ok(name.with_extension("jpg"))
    } else if extension.eq_ignore_ascii_case("insv") {
        Ok(name.with_extension("mp4"))
    } else {
        bail!("Select an INSP photo or INSV video to export");
    }
}

/// Name the export of each input. Inputs that would share a name, such as
/// `a.insp` and `a.INSP`, get different ones, so that the second is not
/// mistaken for a file that was exported before.
fn output_names(inputs: &[ExportInput]) -> Vec<Result<PathBuf>> {
    // Memory cards and Windows disks ignore case in filenames.
    let key = |name: &Path| name.to_string_lossy().to_lowercase();
    let names: Vec<_> = inputs
        .iter()
        .map(|input| output_name(&input.path))
        .collect();
    let mut reserved: HashSet<_> = names.iter().flatten().map(|name| key(name)).collect();
    let mut used = HashSet::new();
    let mut distinct = |name: PathBuf| {
        if used.insert(key(&name)) {
            return name;
        }
        (2..)
            .map(|number| numbered(&name, number))
            .find(|name| reserved.insert(key(name)))
            .expect("a selection has fewer files than there are numbers")
    };
    names
        .into_iter()
        .map(|name| name.map(&mut distinct))
        .collect()
}

fn export_media(
    ExportInput {
        path: input, edits, ..
    }: &ExportInput,
    output: &Path,
    existing: Existing,
    cancelled: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<ExportResult> {
    let extension = input.extension().context("Missing media extension")?;
    let (output, dimensions) = if extension.eq_ignore_ascii_case("insp") {
        let options = edits.clone().into();
        export_insp_cancellable(input, output, existing, options, cancelled)?
    } else {
        let options = VideoOptions::default();
        export_insv_cancellable(input, output, existing, options, cancelled, progress)?
    };
    Ok(ExportResult::Exported {
        output,
        width: dimensions.0,
        height: dimensions.1,
    })
}

pub(crate) fn open_destination(path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .context("Could not open the destination folder")?;
    ensure!(path.is_dir(), "Choose a destination folder");
    Ok(path)
}

#[derive(Debug, Serialize)]
pub struct SavedView {
    output: PathBuf,
    width: u32,
    height: u32,
}

/// Save the framed part of an INSP photo or JPEG photo sphere as a flat JPEG,
/// rendered from the full-resolution source. The view is relative to the
/// corrected front and horizon of an INSP photo, and includes its other edits.
fn save_flat_view(
    input: &Path,
    destination: &Path,
    view: FlatView,
    edits: Edits,
    cancelled: &AtomicBool,
) -> Result<SavedView> {
    view.validate()?;
    let directory = open_destination(destination)?;
    let extension = input.extension().context("Missing media extension")?;
    let stem = input.file_stem().context("Missing media filename")?;
    let read = || fs::read(input).with_context(|| format!("Could not read {}", input.display()));
    let (source, panorama, profile) = if extension.eq_ignore_ascii_case("insp") {
        let source = read()?;
        let panorama = stitch_bytes_cancellable(&source, edits.into(), cancelled)?;
        (source, panorama, None)
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        let source = read()?;
        let (panorama, profile) = library::decode_photo_sphere(&source)?;
        (source, panorama, profile)
    } else {
        bail!("Select an INSP photo or a JPEG photo sphere to save a view");
    };
    let modified = fs::metadata(input)?.modified()?;
    let photo = view.render(panorama, cancelled)?;
    let output = write_view(
        &source, &photo, profile, &directory, stem, modified, cancelled,
    )?;
    Ok(SavedView {
        output,
        width: photo.width(),
        height: photo.height(),
    })
}

fn photo_workers() -> usize {
    thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_PARALLEL_PHOTOS)
}

/// Export the inputs that are not done. The results line up with the inputs,
/// and are empty for those that were.
///
/// Up to `workers` photos are exported together. Videos follow one at a time,
/// as FFmpeg already uses several processor cores for each.
fn run_batch(
    inputs: Vec<ExportInput>,
    destination: PathBuf,
    existing: ExistingFiles,
    workers: usize,
    cancelled: &AtomicBool,
    update: impl FnMut(ExportUpdate) + Send,
) -> Result<Vec<Option<ExportResult>>> {
    ensure!(
        inputs.iter().any(|input| !input.done),
        "Select at least one INSP photo or INSV video to export"
    );
    let destination = open_destination(&destination)?;
    let names = output_names(&inputs);
    let results = Mutex::new(vec![None; inputs.len()]);
    let update = Mutex::new(update);
    let send = |message| (*update.lock().unwrap())(message);
    let export = |(index, (input, name)): (usize, (ExportInput, Result<PathBuf>))| {
        let result = if cancelled.load(Ordering::Relaxed) {
            ExportResult::Cancelled
        } else {
            send(ExportUpdate::Started { index });
            let result = name.and_then(|name| {
                let output = destination.join(name);
                export_media(&input, &output, existing.into(), cancelled, |fraction| {
                    send(ExportUpdate::Progress { index, fraction })
                })
            });
            match result {
                Ok(result) => result,
                Err(error) if error.is::<Cancelled>() => ExportResult::Cancelled,
                Err(error) => match error.downcast::<AlreadyExists>() {
                    Ok(AlreadyExists(output)) => ExportResult::Skipped { output },
                    Err(error) => ExportResult::Failed {
                        error: format!("{error:#}"),
                    },
                },
            }
        };
        results.lock().unwrap()[index] = Some(result.clone());
        send(ExportUpdate::Finished { index, result });
    };

    let (videos, photos): (Vec<_>, Vec<_>) = inputs
        .into_iter()
        .zip(names)
        .enumerate()
        .filter(|(_, (input, _))| !input.done)
        .partition(|(_, (input, _))| is_video(&input.path));
    let workers = workers.clamp(1, photos.len().max(1));
    let photos = Mutex::new(photos.into_iter());
    // A separate function releases the queue before the photo is exported.
    let next_photo = || photos.lock().unwrap().next();
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(photo) = next_photo() {
                    export(photo);
                }
            });
        }
    });
    videos.into_iter().for_each(export);
    Ok(results.into_inner().unwrap())
}

#[tauri::command]
pub async fn export_batch(
    inputs: Vec<ExportInput>,
    destination: PathBuf,
    existing: ExistingFiles,
    on_update: Channel<ExportUpdate>,
    state: State<'_, ExportState>,
) -> Result<Vec<Option<ExportResult>>, String> {
    state
        .run(move |cancelled| {
            let workers = photo_workers();
            run_batch(
                inputs,
                destination,
                existing,
                workers,
                cancelled,
                |update| {
                    // Continue safely even if the window's progress listener disappears.
                    let _ = on_update.send(update);
                },
            )
        })
        .await
}

#[tauri::command]
pub async fn save_view(
    input: PathBuf,
    destination: PathBuf,
    view: FlatView,
    edits: Edits,
    state: State<'_, ExportState>,
) -> Result<SavedView, String> {
    state
        .run(move |cancelled| save_flat_view(&input, &destination, view, edits, cancelled))
        .await
}

#[tauri::command]
pub fn cancel_export(state: State<'_, ExportState>) -> Result<(), String> {
    if let Some(cancelled) = state.0.lock().map_err(|error| error.to_string())?.as_ref() {
        cancelled.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// Show an export folder in the desktop's file manager.
#[cfg(target_os = "linux")]
fn show_folder(path: &Path) -> Result<()> {
    use gio::prelude::FileExt;

    // Only folders are opened, never a file that took the folder's place.
    let folder = open_destination(path)?;
    let uri = gio::File::for_path(folder).uri();
    gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE)
        .context("Could not open the file manager")
}

#[cfg(not(target_os = "linux"))]
fn show_folder(_path: &Path) -> Result<()> {
    bail!("Opening the export folder is supported on Linux.")
}

#[tauri::command]
pub async fn open_folder(path: PathBuf) -> Result<(), String> {
    spawn_blocking(move || show_folder(&path))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stitching::{Correction, Cover};
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Write;

    fn photo(directory: &Path, name: &str) -> PathBuf {
        let image = RgbImage::from_pixel(320, 160, Rgb([42, 84, 126]));
        photo_of(directory, name, image)
    }

    fn photo_of(directory: &Path, name: &str, image: RgbImage) -> PathBuf {
        let path = directory.join(name);
        image.save_with_format(&path, ImageFormat::Jpeg).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0")
            .unwrap();
        path
    }

    /// A red photo behind the camera and a blue one in front.
    fn two_sided_photo(directory: &Path, name: &str) -> PathBuf {
        let image = RgbImage::from_fn(320, 160, |col, _| {
            if col < 160 {
                Rgb([220, 20, 20])
            } else {
                Rgb([20, 20, 220])
            }
        });
        photo_of(directory, name, image)
    }

    fn inputs(paths: &[PathBuf]) -> Vec<ExportInput> {
        let input = |path: &PathBuf| ExportInput {
            path: path.clone(),
            edits: Edits::default(),
            done: false,
        };
        paths.iter().map(input).collect()
    }

    /// Export files that are not done yet without cancelling.
    fn export(
        inputs: Vec<ExportInput>,
        destination: &Path,
        existing: ExistingFiles,
    ) -> Vec<ExportResult> {
        let cancelled = AtomicBool::new(false);
        let workers = MAX_PARALLEL_PHOTOS;
        run_batch(
            inputs,
            destination.into(),
            existing,
            workers,
            &cancelled,
            |_| {},
        )
        .unwrap()
        .into_iter()
        .flatten()
        .collect()
    }

    /// The status and output filename of each result.
    fn outcomes(results: &[ExportResult]) -> Vec<String> {
        let name = |output: &Path| output.file_name().unwrap().to_str().unwrap().to_owned();
        let outcome = |result: &ExportResult| match result {
            ExportResult::Exported { output, .. } => format!("exported {}", name(output)),
            ExportResult::Skipped { output } => format!("skipped {}", name(output)),
            ExportResult::Failed { .. } => "failed".to_owned(),
            ExportResult::Cancelled => "cancelled".to_owned(),
        };
        results.iter().map(outcome).collect()
    }

    #[test]
    fn batch_and_views_use_the_correction_of_each_photo() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let turned = two_sided_photo(source.path(), "turned.insp");
        let untouched = two_sided_photo(source.path(), "untouched.insp");
        let original = fs::read(&turned).unwrap();
        // The same values that the frontend sends.
        let inputs = serde_json::from_value(serde_json::json!([
            { "path": turned, "correction": { "heading": 180.0, "tilt": 0.0, "roll": 0.0 } },
            { "path": untouched, "correction": null },
        ]))
        .unwrap();
        let results = export(inputs, destination.path(), ExistingFiles::Skip);
        assert!(
            results
                .iter()
                .all(|result| matches!(result, ExportResult::Exported { .. }))
        );
        let front = |path: &Path| {
            let image = image::open(path).unwrap().into_rgb8();
            *image.get_pixel(image.width() / 2, image.height() / 2)
        };
        let is_red = |pixel: Rgb<u8>| pixel[0] > 200 && pixel[2] < 40;
        let is_blue = |pixel: Rgb<u8>| pixel[2] > 200 && pixel[0] < 40;
        assert!(is_red(front(&destination.path().join("turned.jpg"))));
        assert!(is_blue(front(&destination.path().join("untouched.jpg"))));

        let correction = Correction {
            heading: 180.0,
            ..Default::default()
        };
        let save = |correction| {
            let view = view(0.0, "1:1");
            let edits = Edits {
                correction,
                ..Default::default()
            };
            save_flat_view(&turned, destination.path(), view, edits, &cancelled).unwrap()
        };
        assert!(is_red(front(&save(Some(correction)).output)));
        assert!(is_blue(front(&save(None).output)));
        assert_eq!(fs::read(&turned).unwrap(), original);
    }

    #[test]
    fn batch_and_views_cover_the_corrected_bottom() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let logo = source.path().join("logo.png");
        RgbImage::from_pixel(64, 64, Rgb([20, 220, 20]))
            .save(&logo)
            .unwrap();
        let covered = two_sided_photo(source.path(), "covered.insp");
        // Looking up at the front moves another part of the photo to the bottom.
        let correction = serde_json::json!({ "heading": 0.0, "tilt": 40.0, "roll": 10.0 });
        let missing = source.path().join("missing.png");
        // The same values that the frontend sends.
        let inputs = serde_json::from_value(serde_json::json!([
            { "path": covered, "correction": correction, "cover": { "size": 60.0, "logo": logo } },
            { "path": two_sided_photo(source.path(), "plain.insp"), "correction": correction, "cover": null },
            { "path": two_sided_photo(source.path(), "failed.insp"), "cover": { "size": 60.0, "logo": missing } },
        ]))
        .unwrap();
        let results = export(inputs, destination.path(), ExistingFiles::Skip);
        assert!(
            matches!(&results[2], ExportResult::Failed { error } if error.contains("missing.png"))
        );

        let open = |name: &str| {
            let image = image::open(destination.path().join(name)).unwrap();
            image.into_rgb8()
        };
        let is_green = |pixel: &Rgb<u8>| pixel[1] > 180 && pixel[0] < 60 && pixel[2] < 60;
        let (covered_image, plain) = (open("covered.jpg"), open("plain.jpg"));
        assert!((0..320).all(|col| is_green(covered_image.get_pixel(col, 158))));
        assert!(!(0..320).any(|col| is_green(plain.get_pixel(col, 158))));
        // Everything more than 30 degrees from the bottom is unchanged, apart
        // from JPEG blocks that contain the edge.
        for (col, row, pixel) in covered_image.enumerate_pixels() {
            assert!(row >= 128 || pixel == plain.get_pixel(col, row));
        }

        let down = serde_json::from_value(serde_json::json!({
            "yaw": 0.0, "pitch": -90.0, "fov": 60.0, "aspect": "1:1",
        }))
        .unwrap();
        let edits = Edits {
            correction: serde_json::from_value(correction).unwrap(),
            cover: Some(Cover {
                size: 60.0,
                logo: Some(logo),
            }),
            ..Default::default()
        };
        let saved = save_flat_view(
            &covered,
            destination.path(),
            down,
            edits,
            &AtomicBool::new(false),
        )
        .unwrap();
        let saved = image::open(saved.output).unwrap().into_rgb8();
        assert!(is_green(
            saved.get_pixel(saved.width() / 2, saved.height() / 2)
        ));
    }

    #[test]
    fn batch_and_views_adjust_everything_except_the_logo() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let logo = source.path().join("logo.png");
        RgbImage::from_pixel(64, 64, Rgb([128; 3]))
            .save(&logo)
            .unwrap();
        let gray = RgbImage::from_pixel(320, 160, Rgb([90; 3]));
        let adjusted = photo_of(source.path(), "adjusted.insp", gray.clone());
        let original = fs::read(&adjusted).unwrap();
        // The same values that the frontend sends.
        let edits = serde_json::json!({
            "correction": null,
            "cover": { "size": 60.0, "logo": logo },
            "adjustments": { "exposure": 1.0, "contrast": 0.0, "temperature": 50.0, "tint": 0.0 },
        });
        let mut input = edits.clone();
        input["path"] = serde_json::json!(adjusted);
        let inputs = serde_json::from_value(serde_json::json!([
            input,
            { "path": photo_of(source.path(), "neutral.insp", gray.clone()), "adjustments":
                { "exposure": 0.0, "contrast": 0.0, "temperature": 0.0, "tint": 0.0 } },
            { "path": photo_of(source.path(), "plain.insp", gray), "adjustments": null },
        ]))
        .unwrap();
        let results = export(inputs, destination.path(), ExistingFiles::Skip);
        assert_eq!(
            outcomes(&results),
            [
                "exported adjusted.jpg",
                "exported neutral.jpg",
                "exported plain.jpg"
            ]
        );
        let is_warm = |pixel: &Rgb<u8>| pixel[0] > 125 && pixel[0] > pixel[2] + 20;
        let is_logo = |pixel: &Rgb<u8>| pixel.0.iter().all(|level| level.abs_diff(128) <= 3);
        let read = |name: &str| fs::read(destination.path().join(name)).unwrap();
        let image = image::load_from_memory(&read("adjusted.jpg"))
            .unwrap()
            .into_rgb8();
        assert!((0..320).all(|col| is_warm(image.get_pixel(col, 80))));
        assert!((0..320).all(|col| is_logo(image.get_pixel(col, 158))));
        // Adjustments of zero give the same file as none at all.
        assert_eq!(read("neutral.jpg"), read("plain.jpg"));

        let save = |pitch| {
            let view = FlatView {
                pitch,
                ..view(0.0, "1:1")
            };
            let edits = serde_json::from_value(edits.clone()).unwrap();
            let cancelled = AtomicBool::new(false);
            let saved = save_flat_view(&adjusted, destination.path(), view, edits, &cancelled);
            let image = image::open(saved.unwrap().output).unwrap().into_rgb8();
            *image.get_pixel(image.width() / 2, image.height() / 2)
        };
        assert!(is_warm(&save(0.0)) && is_logo(&save(-90.0)));
        assert_eq!(fs::read(&adjusted).unwrap(), original);
    }

    #[test]
    fn batch_continues_after_errors_and_skips_existing_exports() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let paths = [
            photo(source.path(), "existing.INSP"),
            source.path().join("missing.insp"),
            photo(source.path(), "new.INSP"),
        ];
        let original = fs::read(&paths[2]).unwrap();
        let existing = destination.path().join("existing.jpg");
        fs::write(&existing, b"existing export").unwrap();
        let results = export(inputs(&paths), destination.path(), ExistingFiles::Skip);
        assert!(matches!(&results[0], ExportResult::Skipped { output } if *output == existing));
        assert!(matches!(&results[1], ExportResult::Failed { .. }));
        assert!(matches!(
            &results[2],
            ExportResult::Exported {
                width: 320,
                height: 160,
                ..
            }
        ));
        assert_eq!(fs::read(&existing).unwrap(), b"existing export");
        assert_eq!(fs::read(&paths[2]).unwrap(), original);
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 2);
    }

    #[test]
    fn cancellation_keeps_completed_files_and_marks_remaining_photos() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let paths = [
            photo(source.path(), "first.insp"),
            photo(source.path(), "second.insp"),
            photo(source.path(), "third.insp"),
        ];
        let cancelled = AtomicBool::new(false);
        let results = run_batch(
            inputs(&paths),
            destination.path().to_path_buf(),
            ExistingFiles::Skip,
            1,
            &cancelled,
            |update| {
                if matches!(update, ExportUpdate::Started { index: 1 }) {
                    cancelled.store(true, Ordering::Relaxed);
                }
            },
        )
        .unwrap();
        assert!(matches!(&results[0], Some(ExportResult::Exported { .. })));
        assert!(matches!(&results[1], Some(ExportResult::Cancelled)));
        assert!(matches!(&results[2], Some(ExportResult::Cancelled)));
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
        assert!(destination.path().join("first.jpg").is_file());
    }

    #[test]
    fn cancellation_stops_every_photo_in_progress() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..8)
            .map(|number| photo(source.path(), &format!("{number}.insp")))
            .collect();
        let cancelled = AtomicBool::new(false);
        let mut finished = Vec::new();
        let results = run_batch(
            inputs(&paths),
            destination.path().into(),
            ExistingFiles::Skip,
            3,
            &cancelled,
            |update| {
                if let ExportUpdate::Finished { index, .. } = update {
                    cancelled.store(true, Ordering::Relaxed);
                    finished.push(index);
                }
            },
        )
        .unwrap();
        // Only photos that were in progress with the first one can complete.
        let count = |status: fn(&ExportResult) -> bool| {
            results.iter().flatten().filter(|item| status(item)).count()
        };
        let exported = count(|result| matches!(result, ExportResult::Exported { .. }));
        let stopped = count(|result| matches!(result, ExportResult::Cancelled));
        assert!((1..=3).contains(&exported), "{exported} exported");
        assert_eq!(exported + stopped, paths.len());
        // Cancelled photos leave no temporary files behind.
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), exported);
        finished.sort();
        assert_eq!(finished, (0..paths.len()).collect::<Vec<_>>());
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_photo_does_not_hold_up_the_others() {
        use std::{sync::mpsc, time::Duration};

        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let bytes = fs::read(photo(source.path(), "original.insp")).unwrap();
        let slow = source.path().join("slow.insp");
        let made = std::process::Command::new("mkfifo").arg(&slow).status();
        assert!(made.unwrap().success());
        let paths = [slow.clone(), photo(source.path(), "quick.insp")];
        let (sender, receiver) = mpsc::channel();
        let mut finished = Vec::new();
        let results = thread::scope(|scope| {
            scope.spawn(move || {
                // Send the slow photo once the other one has finished. Give up
                // waiting eventually, so that a failure does not hang the test.
                let mut writer = fs::OpenOptions::new().write(true).open(&slow).unwrap();
                let _ = receiver.recv_timeout(Duration::from_secs(10));
                writer.write_all(&bytes).unwrap();
            });
            run_batch(
                inputs(&paths),
                destination.path().into(),
                ExistingFiles::Skip,
                2,
                &AtomicBool::new(false),
                |update| {
                    if let ExportUpdate::Finished { index, .. } = update {
                        finished.push(index);
                        let _ = sender.send(());
                    }
                },
            )
            .unwrap()
        });
        assert_eq!(finished, [1, 0]);
        // Results keep the order of the selection.
        let results: Vec<_> = results.into_iter().flatten().collect();
        assert_eq!(
            outcomes(&results),
            ["exported slow.jpg", "exported quick.jpg"]
        );
    }

    #[test]
    fn videos_are_exported_one_at_a_time_after_photos() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        // The missing videos fail, but are still attempted in turn.
        let paths = [
            source.path().join("first.insv"),
            photo(source.path(), "photo.insp"),
            source.path().join("second.INSV"),
        ];
        let mut events = Vec::new();
        let results = run_batch(
            inputs(&paths),
            destination.path().into(),
            ExistingFiles::Skip,
            MAX_PARALLEL_PHOTOS,
            &AtomicBool::new(false),
            |update| match update {
                ExportUpdate::Started { index } => events.push(("started", index)),
                ExportUpdate::Finished { index, .. } => events.push(("finished", index)),
                ExportUpdate::Progress { .. } => {}
            },
        )
        .unwrap();
        let expected = [1, 0, 2].map(|index| [("started", index), ("finished", index)]);
        assert_eq!(events, expected.concat());
        let results: Vec<_> = results.into_iter().flatten().collect();
        assert_eq!(
            outcomes(&results),
            ["failed", "exported photo.jpg", "failed"]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_folders_that_exist_are_shown() {
        let directory = tempfile::tempdir().unwrap();
        let file = photo(directory.path(), "photo.insp");
        for path in [file, directory.path().join("missing")] {
            assert!(show_folder(&path).is_err());
        }
    }

    #[test]
    fn repeated_exports_skip_or_number_existing_files() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let first = destination.path().join("photo.jpg");
        let paths = [photo(source.path(), "photo.insp")];
        let repeat = |existing| export(inputs(&paths), destination.path(), existing);
        assert_eq!(
            outcomes(&repeat(ExistingFiles::Skip)),
            ["exported photo.jpg"]
        );
        fs::write(&first, b"edited since").unwrap();
        for (existing, outcome) in [
            (ExistingFiles::Skip, "skipped photo.jpg"),
            (ExistingFiles::KeepBoth, "exported photo-2.jpg"),
            (ExistingFiles::KeepBoth, "exported photo-3.jpg"),
            (ExistingFiles::Skip, "skipped photo.jpg"),
        ] {
            assert_eq!(outcomes(&repeat(existing)), [outcome]);
        }
        assert_eq!(fs::read(&first).unwrap(), b"edited since");
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 3);

        // Skipping comes before reading the photo, so it takes no time.
        fs::write(&paths[0], b"not a photo").unwrap();
        assert_eq!(
            outcomes(&repeat(ExistingFiles::Skip)),
            ["skipped photo.jpg"]
        );
        assert_eq!(outcomes(&repeat(ExistingFiles::KeepBoth)), ["failed"]);
    }

    #[cfg(unix)]
    #[test]
    fn files_that_appear_during_an_export_are_kept() {
        let source = tempfile::tempdir().unwrap();
        let input = photo(source.path(), "photo.insp");
        let bytes = fs::read(&input).unwrap();
        // Hand the photo over through a pipe, so that the other file appears
        // after the first check and before the photo can be stitched.
        for (existing, outcome, count) in [
            (ExistingFiles::Skip, "skipped piped.jpg", 1),
            (ExistingFiles::KeepBoth, "exported piped-2.jpg", 2),
        ] {
            let destination = tempfile::tempdir().unwrap();
            let pipe = source.path().join("piped.insp");
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            assert!(made.unwrap().success());
            let taken = destination.path().join("piped.jpg");
            let results = std::thread::scope(|scope| {
                scope.spawn(|| {
                    // Opening waits until the export starts reading.
                    let mut writer = fs::OpenOptions::new().write(true).open(&pipe).unwrap();
                    fs::write(&taken, b"other file").unwrap();
                    writer.write_all(&bytes).unwrap();
                });
                export(
                    inputs(std::slice::from_ref(&pipe)),
                    destination.path(),
                    existing,
                )
            });
            assert_eq!(outcomes(&results), [outcome]);
            assert_eq!(fs::read(&taken).unwrap(), b"other file");
            // No temporary file is left behind.
            assert_eq!(fs::read_dir(destination.path()).unwrap().count(), count);
            fs::remove_file(&pipe).unwrap();
        }
    }

    #[test]
    fn selected_files_with_the_same_output_name_are_all_exported() {
        let source = tempfile::tempdir().unwrap();
        let paths = [
            photo(source.path(), "photo.insp"),
            photo(source.path(), "photo.INSP"),
            photo(source.path(), "photo-2.insp"),
        ];
        let names = ["photo.jpg", "photo-3.jpg", "photo-2.jpg"];
        for existing in [ExistingFiles::Skip, ExistingFiles::KeepBoth] {
            let destination = tempfile::tempdir().unwrap();
            let results = export(inputs(&paths), destination.path(), existing);
            assert_eq!(
                outcomes(&results),
                names.map(|name| format!("exported {name}"))
            );
        }

        // The first photo was exported on its own before the others.
        let destination = tempfile::tempdir().unwrap();
        export(inputs(&paths[..1]), destination.path(), ExistingFiles::Skip);
        let results = export(inputs(&paths), destination.path(), ExistingFiles::Skip);
        assert_eq!(
            outcomes(&results),
            [
                "skipped photo.jpg",
                "exported photo-3.jpg",
                "exported photo-2.jpg"
            ]
        );
        let results = export(inputs(&paths), destination.path(), ExistingFiles::Skip);
        assert_eq!(
            outcomes(&results),
            names.map(|name| format!("skipped {name}"))
        );

        // Retrying the second photo doesn't mistake the first one's export
        // for its own.
        let destination = tempfile::tempdir().unwrap();
        export(inputs(&paths[..1]), destination.path(), ExistingFiles::Skip);
        let mut retry = inputs(&paths);
        retry[0].done = true;
        retry[2].done = true;
        let mut updated = Vec::new();
        let results = run_batch(
            retry,
            destination.path().into(),
            ExistingFiles::Skip,
            1,
            &AtomicBool::new(false),
            |update| {
                if let ExportUpdate::Finished { index, .. } = update {
                    updated.push(index);
                }
            },
        )
        .unwrap();
        assert!(results[0].is_none() && results[2].is_none());
        let result = results[1].clone().unwrap();
        assert_eq!(outcomes(&[result]), ["exported photo-3.jpg"]);
        assert_eq!(updated, [1]);
    }

    #[test]
    fn names_that_differ_in_case_are_kept_apart() {
        let paths = ["/a/photo.insp", "/a/PHOTO.insp", "/a/photo.insv"].map(PathBuf::from);
        let names: Vec<_> = output_names(&inputs(&paths))
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            names,
            ["photo.jpg", "PHOTO-2.jpg", "photo.mp4"].map(PathBuf::from)
        );
    }

    fn view(yaw: f32, aspect: &str) -> FlatView {
        serde_json::from_value(serde_json::json!({
            "yaw": yaw, "pitch": 0.0, "fov": 60.0, "aspect": aspect,
        }))
        .unwrap()
    }

    fn contains(bytes: &[u8], text: &[u8]) -> bool {
        bytes.windows(text.len()).any(|window| window == text)
    }

    #[test]
    fn saves_several_views_of_one_photo_without_replacing_files() {
        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let input = photo(directory.path(), "photo.INSP");
        let original = fs::read(&input).unwrap();
        let taken = directory.path().join("photo-view-2.jpg");
        fs::write(&taken, b"existing photo").unwrap();
        // Save beside the original, the most likely place for a clash.
        for (number, aspect, dimensions) in [
            (1, "16:9", (105, 59)),
            (3, "1:1", (59, 59)),
            (4, "9:16", (33, 59)),
        ] {
            let saved = save_flat_view(
                &input,
                directory.path(),
                view(0.0, aspect),
                Edits::default(),
                &cancelled,
            )
            .unwrap();
            assert_eq!(
                saved.output.file_name().unwrap().to_str().unwrap(),
                format!("photo-view-{number}.jpg")
            );
            assert_eq!((saved.width, saved.height), dimensions);
            assert_eq!(image::image_dimensions(&saved.output).unwrap(), dimensions);
        }
        assert_eq!(fs::read(&taken).unwrap(), b"existing photo");
        assert_eq!(fs::read(&input).unwrap(), original);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 5);
    }

    #[test]
    fn views_of_photo_spheres_keep_capture_details_and_drop_sphere_metadata() {
        use exif::{In, Tag};
        use image::{ImageEncoder, codecs::jpeg::JpegEncoder};
        use img_parts::{
            ImageICC,
            jpeg::{Jpeg, JpegSegment, markers},
        };

        let directory = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let mut writer = exif::experimental::Writer::new();
        let capture = exif::Field {
            tag: Tag::DateTimeOriginal,
            ifd_num: In::PRIMARY,
            value: exif::Value::Ascii(vec![b"2018:01:04 09:11:57".to_vec()]),
        };
        writer.push_field(&capture);
        let mut metadata = std::io::Cursor::new(Vec::new());
        writer.write(&mut metadata, true).unwrap();
        // The middle half of the panorama is blue and the rest is red.
        let panorama = RgbImage::from_fn(320, 160, |col, _| {
            if (80..240).contains(&col) {
                Rgb([20, 20, 220])
            } else {
                Rgb([220, 20, 20])
            }
        });
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
        encoder.set_exif_metadata(metadata.into_inner()).unwrap();
        encoder
            .set_icc_profile(b"example color profile".to_vec())
            .unwrap();
        encoder.encode_image(&panorama).unwrap();
        let ordinary = directory.path().join("ordinary.jpg");
        fs::write(&ordinary, &bytes).unwrap();
        let mut jpeg = Jpeg::from_bytes(bytes.into()).unwrap();
        jpeg.segments_mut().insert(
            1,
            JpegSegment::new_with_contents(
                markers::APP1,
                b"http://ns.adobe.com/xap/1.0/\0<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:GPano=\"http://ns.google.com/photos/1.0/panorama/\"><rdf:Description GPano:ProjectionType=\"equirectangular\"/></rdf:RDF>"
                    .to_vec()
                    .into(),
            ),
        );
        let input = directory.path().join("sphere.jpeg");
        jpeg.encoder()
            .write_to(fs::File::create(&input).unwrap())
            .unwrap();
        let original = fs::read(&input).unwrap();

        // Looking back shows the panorama's outer edges joined together.
        for (yaw, color) in [(0.0, 2), (180.0, 0)] {
            let saved = save_flat_view(
                &input,
                directory.path(),
                view(yaw, "1:1"),
                Edits::default(),
                &cancelled,
            )
            .unwrap();
            let bytes = fs::read(&saved.output).unwrap();
            assert!(
                image::load_from_memory(&bytes)
                    .unwrap()
                    .into_rgb8()
                    .pixels()
                    .all(|pixel| pixel[color] > 200 && pixel[2 - color] < 40)
            );
            assert!(!contains(&bytes, b"GPano"));
            assert!(!contains(&bytes, b"http://ns.adobe.com/xap/1.0/"));
            let exif = exif::Reader::new()
                .read_from_container(&mut std::io::Cursor::new(&bytes))
                .unwrap();
            let field = |tag| exif.get_field(tag, In::PRIMARY).unwrap();
            assert!(matches!(
                &field(Tag::DateTimeOriginal).value,
                exif::Value::Ascii(values) if values == &[b"2018:01:04 09:11:57".to_vec()]
            ));
            assert_eq!(
                field(Tag::PixelXDimension).value.get_uint(0),
                Some(saved.width)
            );
            assert_eq!(
                Jpeg::from_bytes(bytes.into())
                    .unwrap()
                    .icc_profile()
                    .as_deref(),
                Some(b"example color profile".as_slice())
            );
        }
        assert_eq!(fs::read(&input).unwrap(), original);
        let error = save_flat_view(
            &ordinary,
            directory.path(),
            view(0.0, "1:1"),
            Edits::default(),
            &cancelled,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("not a complete photo sphere"), "{error}");
        assert!(
            save_flat_view(
                &directory.path().join("clip.insv"),
                directory.path(),
                view(0.0, "1:1"),
                Edits::default(),
                &cancelled
            )
            .is_err()
        );
    }
}
