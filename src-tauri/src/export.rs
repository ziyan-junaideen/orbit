// SPDX-License-Identifier: MPL-2.0
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use tauri::{State, async_runtime::spawn_blocking, ipc::Channel};

use crate::stitching::{Cancelled, StitchOptions, export_insp_cancellable};
use crate::video::{VideoOptions, export_insv_cancellable};

#[derive(Default)]
pub struct ExportState(Mutex<Option<Arc<AtomicBool>>>);

#[derive(Clone, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ExportResult {
    Exported {
        output: PathBuf,
        width: u32,
        height: u32,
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

fn export_media(
    input: &Path,
    directory: &Path,
    cancelled: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<ExportResult> {
    let extension = input.extension().context("Missing media extension")?;
    let name = input.file_name().context("Missing media filename")?;
    let (output, dimensions) = if extension.eq_ignore_ascii_case("insp") {
        let output = directory.join(name).with_extension("jpg");
        let dimensions =
            export_insp_cancellable(input, &output, StitchOptions::default(), cancelled)?;
        (output, dimensions)
    } else if extension.eq_ignore_ascii_case("insv") {
        let output = directory.join(name).with_extension("mp4");
        let dimensions =
            export_insv_cancellable(input, &output, VideoOptions::default(), cancelled, progress)?;
        (output, dimensions)
    } else {
        anyhow::bail!("Select an INSP photo or INSV video to export");
    };
    Ok(ExportResult::Exported {
        output,
        width: dimensions.0,
        height: dimensions.1,
    })
}

fn run_batch(
    inputs: Vec<PathBuf>,
    destination: PathBuf,
    cancelled: &AtomicBool,
    mut update: impl FnMut(ExportUpdate),
) -> Result<Vec<ExportResult>> {
    ensure!(
        !inputs.is_empty(),
        "Select at least one INSP photo or INSV video to export"
    );
    let destination = destination
        .canonicalize()
        .context("Could not open the destination folder")?;
    ensure!(destination.is_dir(), "Choose a destination folder");
    let mut results = Vec::with_capacity(inputs.len());
    // Process one full-resolution photo or video at a time to bound memory usage.
    for (index, input) in inputs.into_iter().enumerate() {
        let result = if cancelled.load(Ordering::Relaxed) {
            ExportResult::Cancelled
        } else {
            update(ExportUpdate::Started { index });
            match export_media(&input, &destination, cancelled, |fraction| {
                update(ExportUpdate::Progress { index, fraction })
            }) {
                Ok(result) => result,
                Err(error) if error.is::<Cancelled>() => ExportResult::Cancelled,
                Err(error) => ExportResult::Failed {
                    error: format!("{error:#}"),
                },
            }
        };
        update(ExportUpdate::Finished {
            index,
            result: result.clone(),
        });
        results.push(result);
    }
    Ok(results)
}

#[tauri::command]
pub async fn export_batch(
    inputs: Vec<PathBuf>,
    destination: PathBuf,
    on_update: Channel<ExportUpdate>,
    state: State<'_, ExportState>,
) -> Result<Vec<ExportResult>, String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut active = state.0.lock().map_err(|error| error.to_string())?;
        if active.is_some() {
            return Err("An export is already running".to_owned());
        }
        *active = Some(cancelled.clone());
    }
    let result = spawn_blocking(move || {
        run_batch(inputs, destination, &cancelled, |update| {
            // Continue safely even if the window's progress listener disappears.
            let _ = on_update.send(update);
        })
    })
    .await;
    *state.0.lock().map_err(|error| error.to_string())? = None;
    result
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub fn cancel_export(state: State<'_, ExportState>) -> Result<(), String> {
    if let Some(cancelled) = state.0.lock().map_err(|error| error.to_string())?.as_ref() {
        cancelled.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::{fs, io::Write};

    fn photo(directory: &Path, name: &str) -> PathBuf {
        let path = directory.join(name);
        RgbImage::from_pixel(320, 160, Rgb([42, 84, 126]))
            .save_with_format(&path, ImageFormat::Jpeg)
            .unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"n2_80_80_80_0_0_0_80_240_80_0_0_0_320_160\0")
            .unwrap();
        path
    }

    #[test]
    fn batch_continues_after_errors_and_keeps_existing_exports() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let inputs = vec![
            photo(source.path(), "existing.INSP"),
            source.path().join("missing.insp"),
            photo(source.path(), "new.INSP"),
        ];
        let original = fs::read(&inputs[2]).unwrap();
        let existing = destination.path().join("existing.jpg");
        fs::write(&existing, b"existing export").unwrap();
        let results = run_batch(
            inputs.clone(),
            destination.path().to_path_buf(),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(
            matches!(&results[0], ExportResult::Failed { error } if error.contains("already exists"))
        );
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
        assert_eq!(fs::read(&inputs[2]).unwrap(), original);
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 2);
    }

    #[test]
    fn cancellation_keeps_completed_files_and_marks_remaining_photos() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let inputs = vec![
            photo(source.path(), "first.insp"),
            photo(source.path(), "second.insp"),
            photo(source.path(), "third.insp"),
        ];
        let cancelled = AtomicBool::new(false);
        let results = run_batch(
            inputs,
            destination.path().to_path_buf(),
            &cancelled,
            |update| {
                if matches!(update, ExportUpdate::Started { index: 1 }) {
                    cancelled.store(true, Ordering::Relaxed);
                }
            },
        )
        .unwrap();
        assert!(matches!(&results[0], ExportResult::Exported { .. }));
        assert!(matches!(&results[1], ExportResult::Cancelled));
        assert!(matches!(&results[2], ExportResult::Cancelled));
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
        assert!(destination.path().join("first.jpg").is_file());
    }
}
