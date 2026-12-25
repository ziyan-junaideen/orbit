// SPDX-License-Identifier: MPL-2.0
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use tauri::{State, async_runtime::spawn_blocking, ipc::Channel};

use crate::library;
use crate::stitching::{
    Cancelled, Correction, FlatView, StitchOptions, export_insp_cancellable,
    stitch_bytes_cancellable, write_view,
};
use crate::video::{VideoOptions, export_insv_cancellable};

#[derive(Default)]
pub struct ExportState(Mutex<Option<Arc<AtomicBool>>>);

impl ExportState {
    /// Run one export at a time, as each holds a full-resolution photo.
    async fn run<T: Send + 'static>(
        &self,
        export: impl FnOnce(&AtomicBool) -> Result<T> + Send + 'static,
    ) -> Result<T, String> {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.0.lock().map_err(|error| error.to_string())?;
            if active.is_some() {
                return Err("An export is already running".to_owned());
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

/// A photo or video to export. Corrections apply to photos.
#[derive(Clone, Deserialize)]
pub struct ExportInput {
    path: PathBuf,
    correction: Option<Correction>,
}

fn stitch_options(correction: Option<Correction>) -> StitchOptions {
    StitchOptions {
        correction: correction.unwrap_or_default(),
        ..Default::default()
    }
}

fn export_media(
    ExportInput {
        path: input,
        correction,
    }: &ExportInput,
    directory: &Path,
    cancelled: &AtomicBool,
    progress: impl FnMut(f64),
) -> Result<ExportResult> {
    let extension = input.extension().context("Missing media extension")?;
    let name = input.file_name().context("Missing media filename")?;
    let (output, dimensions) = if extension.eq_ignore_ascii_case("insp") {
        let output = directory.join(name).with_extension("jpg");
        let dimensions =
            export_insp_cancellable(input, &output, stitch_options(*correction), cancelled)?;
        (output, dimensions)
    } else if extension.eq_ignore_ascii_case("insv") {
        let output = directory.join(name).with_extension("mp4");
        let dimensions =
            export_insv_cancellable(input, &output, VideoOptions::default(), cancelled, progress)?;
        (output, dimensions)
    } else {
        bail!("Select an INSP photo or INSV video to export");
    };
    Ok(ExportResult::Exported {
        output,
        width: dimensions.0,
        height: dimensions.1,
    })
}

fn open_destination(path: &Path) -> Result<PathBuf> {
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
/// corrected front and horizon of an INSP photo.
fn save_flat_view(
    input: &Path,
    destination: &Path,
    view: FlatView,
    correction: Option<Correction>,
    cancelled: &AtomicBool,
) -> Result<SavedView> {
    view.validate()?;
    let directory = open_destination(destination)?;
    let extension = input.extension().context("Missing media extension")?;
    let stem = input.file_stem().context("Missing media filename")?;
    let read = || fs::read(input).with_context(|| format!("Could not read {}", input.display()));
    let (source, panorama, profile) = if extension.eq_ignore_ascii_case("insp") {
        let source = read()?;
        let panorama = stitch_bytes_cancellable(&source, stitch_options(correction), cancelled)?;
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

fn run_batch(
    inputs: Vec<ExportInput>,
    destination: PathBuf,
    cancelled: &AtomicBool,
    mut update: impl FnMut(ExportUpdate),
) -> Result<Vec<ExportResult>> {
    ensure!(
        !inputs.is_empty(),
        "Select at least one INSP photo or INSV video to export"
    );
    let destination = open_destination(&destination)?;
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
    inputs: Vec<ExportInput>,
    destination: PathBuf,
    on_update: Channel<ExportUpdate>,
    state: State<'_, ExportState>,
) -> Result<Vec<ExportResult>, String> {
    state
        .run(move |cancelled| {
            run_batch(inputs, destination, cancelled, |update| {
                // Continue safely even if the window's progress listener disappears.
                let _ = on_update.send(update);
            })
        })
        .await
}

#[tauri::command]
pub async fn save_view(
    input: PathBuf,
    destination: PathBuf,
    view: FlatView,
    correction: Option<Correction>,
    state: State<'_, ExportState>,
) -> Result<SavedView, String> {
    state
        .run(move |cancelled| save_flat_view(&input, &destination, view, correction, cancelled))
        .await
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
            correction: None,
        };
        paths.iter().map(input).collect()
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
        let results = run_batch(inputs, destination.path().into(), &cancelled, |_| {}).unwrap();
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
            save_flat_view(&turned, destination.path(), view, correction, &cancelled).unwrap()
        };
        assert!(is_red(front(&save(Some(correction)).output)));
        assert!(is_blue(front(&save(None).output)));
        assert_eq!(fs::read(&turned).unwrap(), original);
    }

    #[test]
    fn batch_continues_after_errors_and_keeps_existing_exports() {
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
        let results = run_batch(
            inputs(&paths),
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
                None,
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
            let saved =
                save_flat_view(&input, directory.path(), view(yaw, "1:1"), None, &cancelled)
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
            None,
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
                None,
                &cancelled
            )
            .is_err()
        );
    }
}
