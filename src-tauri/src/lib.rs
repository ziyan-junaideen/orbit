mod export;
mod library;
pub mod stitching;

use std::path::PathBuf;
use tauri::async_runtime::spawn_blocking;

#[tauri::command]
async fn mounted_sources() -> Result<Vec<library::Source>, String> {
    spawn_blocking(library::mounted_sources)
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(export::ExportState::default())
        .invoke_handler(tauri::generate_handler![
            mounted_sources,
            list_folder,
            photo_preview,
            photo_metadata,
            photo_thumbnail,
            panorama_preview,
            export::export_batch,
            export::cancel_export
        ])
        .run(tauri::generate_context!())
        .expect("error while running Orbit");
}
