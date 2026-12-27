// SPDX-License-Identifier: MPL-2.0
pub mod camera_clock;
#[cfg(target_os = "linux")]
mod camera_wifi;
mod capture_time;
mod devices;
mod export;
mod library;
mod originals;
mod publish;
pub mod stitching;
mod theme;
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
fn desktop_theme() -> Option<theme::Theme> {
    theme::current()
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

/// Waits for its turn like an export, so a device in use is never ejected.
#[tauri::command]
async fn eject_device(
    mount_path: String,
    state: tauri::State<'_, export::ExportState>,
) -> Result<(), String> {
    state
        .run(move |_| devices::eject(&mount_path).map_err(anyhow::Error::msg))
        .await
}

#[cfg(target_os = "linux")]
#[tauri::command]
async fn camera_networks() -> Result<camera_wifi::Networks, String> {
    spawn_blocking(camera_wifi::networks)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ClockResult {
    /// The camera's new time in seconds since the Unix epoch, if it reports one.
    unix_time: Option<i64>,
    error: Option<String>,
    /// Set when this computer could not return to its previous network.
    warning: Option<String>,
}

/// Joins the camera's network, sets its clock and returns to the current one.
#[cfg(target_os = "linux")]
#[tauri::command]
async fn set_camera_clock(
    network: String,
    password: Option<String>,
    utc_offset: i32,
) -> Result<ClockResult, String> {
    spawn_blocking(move || {
        let (result, warning) = camera_wifi::on_network(&network, password.as_deref(), || {
            camera_clock::sync(camera_clock::DEFAULT_ADDRESS.parse()?, utc_offset)
        });
        let (unix_time, error) = match result {
            Ok(clock) => (clock.map(|clock| clock.unix_time), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        ClockResult {
            unix_time,
            error,
            warning,
        }
    })
    .await
    .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
async fn camera_networks() -> Result<(), String> {
    Err("Setting the camera clock is supported on Linux.".into())
}

#[cfg(not(target_os = "linux"))]
#[tauri::command]
async fn set_camera_clock() -> Result<ClockResult, String> {
    Err("Setting the camera clock is supported on Linux.".into())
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
async fn panorama_preview(
    path: String,
    edits: Option<stitching::Edits>,
) -> Result<library::Preview, String> {
    let edits = edits.unwrap_or_default();
    spawn_blocking(move || library::panorama_preview(PathBuf::from(path), edits))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn cover_logo(path: PathBuf) -> Result<String, String> {
    spawn_blocking(move || library::cover_logo(path))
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
            #[cfg(target_os = "linux")]
            theme::watch(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            launch_target,
            desktop_theme,
            mounted_sources,
            mount_device,
            eject_device,
            camera_networks,
            set_camera_clock,
            list_folder,
            photo_preview,
            photo_metadata,
            photo_thumbnail,
            panorama_preview,
            cover_logo,
            video_metadata,
            video_thumbnail,
            open_video,
            close_video,
            originals::list_originals,
            originals::copy_originals,
            export::export_batch,
            export::save_view,
            export::cancel_export,
            export::open_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running Orbit");
}
