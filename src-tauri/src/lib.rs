// SPDX-License-Identifier: MPL-2.0
pub mod camera_clock;
mod capture_time;
mod devices;
mod export;
mod library;
pub mod stitching;
pub mod video;

use std::path::PathBuf;
use tauri::async_runtime::spawn_blocking;

#[tauri::command]
async fn launch_target() -> Result<Option<library::LaunchTarget>, String> {
    let Some(path) = std::env::args_os().nth(1) else {
        return Ok(None);
    };
    spawn_blocking(move || library::launch_target(path.into()))
        .await
        .map_err(|error| error.to_string())?
        .map(Some)
}

#[tauri::command]
async fn mounted_sources() -> Result<Vec<devices::Source>, String> {
    spawn_blocking(devices::sources)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn mount_device(device_path: String) -> Result<String, String> {
    spawn_blocking(move || devices::mount_device(device_path))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn list_folder(path: String) -> Result<library::Folder, String> {
    spawn_blocking(move || library::list_folder(PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn photo_preview(path: String) -> Result<library::Preview, String> {
    spawn_blocking(move || library::photo_preview(PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn photo_metadata(path: String) -> Result<library::PhotoDetails, String> {
    spawn_blocking(move || library::photo_metadata(PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn photo_thumbnail(path: String) -> Result<library::Thumbnail, String> {
    spawn_blocking(move || library::photo_thumbnail(PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn panorama_preview(path: String) -> Result<library::Preview, String> {
    spawn_blocking(move || library::panorama_preview(PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn video_metadata(path: String) -> Result<video::VideoDetails, String> {
    spawn_blocking(move || video::probe(PathBuf::from(path).as_path()))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn video_thumbnail(path: String) -> Result<video::VideoThumbnail, String> {
    spawn_blocking(move || video::thumbnail(PathBuf::from(path).as_path()))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn open_video(
    path: String,
    state: tauri::State<'_, video::server::VideoState>,
) -> Result<video::server::VideoPreview, String> {
    let state = state.inner().clone();
    spawn_blocking(move || state.open(PathBuf::from(path).as_path()))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn close_video(token: String, state: tauri::State<'_, video::server::VideoState>) {
    state.close(&token);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(export::ExportState::default())
        .manage(video::server::VideoState::default())
        .setup(|app| {
            devices::watch(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            launch_target,
            mounted_sources,
            mount_device,
            list_folder,
            photo_preview,
            photo_metadata,
            photo_thumbnail,
            panorama_preview,
            video_metadata,
            video_thumbnail,
            open_video,
            close_video,
            export::export_batch,
            export::cancel_export
        ])
        .run(tauri::generate_context!())
        .expect("error while running Orbit");
}
