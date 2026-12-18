//! Comandi dell'app: elenco sorgenti, mappa USB, registrazione.

use std::path::PathBuf;
use std::sync::Mutex;

use gvmr_core::encoders::VideoCodec;
use gvmr_core::plan::{Plan, Track};
use gvmr_core::session::{self, Manifest, Recorder, TrackStatus};
use gvmr_core::usb::{self, BusLoad, Selected};
use gvmr_core::{devices, Source, VideoMode};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

#[derive(Default)]
struct AppState {
    recorder: Mutex<Option<Recorder>>,
    sources: Mutex<Vec<Source>>,
    /// Encoder funzionanti, trovati una volta all'avvio.
    encoders: Mutex<Option<Vec<String>>>,
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl ToString) -> String {
    e.to_string()
}

#[tauri::command]
async fn list_sources(state: State<'_, AppState>) -> CmdResult<Vec<Source>> {
    let sources = tauri::async_runtime::spawn_blocking(devices::list_sources).await.map_err(err)?.map_err(err)?;
    *state.sources.lock().unwrap() = sources.clone();
    Ok(sources)
}

/// Una sorgente scelta dall'interfaccia.
#[derive(Deserialize, Serialize, Clone, Debug)]
struct Choice {
    source_id: String,
    mode: Option<VideoMode>,
    #[serde(default)]
    gregcam_profile: Option<String>,
}

#[tauri::command]
fn usb_check(state: State<'_, AppState>, choices: Vec<Choice>) -> Vec<BusLoad> {
    let sources = state.sources.lock().unwrap();
    let sel: Vec<Selected> = choices
        .iter()
        .filter_map(|c| {
            let source = sources.iter().find(|s| s.id == c.source_id)?;
            Some(Selected { source, mode: c.mode.as_ref() })
        })
        .collect();
    usb::check(&sel)
}

/// Il modo consigliato: compresso, il piu grande che lascia spazio sul bus USB 2.
#[tauri::command]
fn suggested_mode(state: State<'_, AppState>, source_id: String, min_fps: f32) -> Option<VideoMode> {
    let sources = state.sources.lock().unwrap();
    let s = sources.iter().find(|s| s.id == source_id)?;
    usb::best_mode_within(&s.modes, min_fps, usb::HS_ISO_MAX).cloned()
}

#[tauri::command]
async fn encoders(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    if let Some(list) = state.encoders.lock().unwrap().clone() {
        return Ok(list);
    }
    let list = tauri::async_runtime::spawn_blocking(gvmr_core::encoders::available).await.map_err(err)?.map_err(err)?;
    *state.encoders.lock().unwrap() = Some(list.clone());
    Ok(list)
}

#[tauri::command]
fn ffmpeg_version() -> CmdResult<String> {
    gvmr_core::ffmpeg::version().map_err(err)
}

/// Nomi dei profili di GregCam salvati per questa camera.
#[tauri::command]
fn gregcam_profiles(camera_id: String) -> Vec<String> {
    gvmr_core::gregcam_core::ProfileStore::load()
        .map(|s| s.for_camera(&camera_id).map(|p| p.name.clone()).collect())
        .unwrap_or_default()
}

#[tauri::command]
fn default_folder() -> String {
    dirs::video_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("GregMultiVideoRecorder")
        .display()
        .to_string()
}

#[derive(Serialize)]
struct Started {
    folder: String,
    warnings: Vec<String>,
}

#[tauri::command]
fn start_recording(
    state: State<'_, AppState>,
    choices: Vec<Choice>,
    folder: String,
    codec: VideoCodec,
) -> CmdResult<Started> {
    let mut rec = state.recorder.lock().unwrap();
    if rec.is_some() {
        return Err(gvmr_core::Error::AlreadyRecording.to_string());
    }
    let fallback = state.encoders.lock().unwrap().as_ref().and_then(|l| l.first().cloned());
    let sources = state.sources.lock().unwrap();
    let tracks: Vec<Track> = choices
        .iter()
        .filter_map(|c| {
            let source = sources.iter().find(|s| s.id == c.source_id)?.clone();
            Some(Track { source, mode: c.mode.clone(), codec: codec.clone(), gregcam_profile: c.gregcam_profile.clone(), fallback_encoder: fallback.clone() })
        })
        .collect();
    if tracks.is_empty() {
        return Err("Nessuna sorgente selezionata".into());
    }
    let warnings = session::apply_gregcam_profiles(&tracks);
    let now = chrono::Local::now();
    let plan = Plan {
        folder: PathBuf::from(folder).join(session::session_folder_name(&now)),
        tracks,
        sample_rate: 48_000,
    };
    let r = Recorder::start(&plan).map_err(err)?;
    let folder = r.folder.display().to_string();
    *rec = Some(r);
    Ok(Started { folder, warnings })
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Option<Vec<TrackStatus>> {
    state.recorder.lock().unwrap().as_mut().map(|r| r.status())
}

#[tauri::command]
async fn stop_recording(state: State<'_, AppState>) -> CmdResult<Manifest> {
    let rec = state.recorder.lock().unwrap().take().ok_or_else(|| gvmr_core::Error::NotRecording.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let rate = rec.sample_rate();
        let folder = rec.folder.clone();
        let recorded = rec.stop()?;
        session::finalize(&folder, &recorded, rate, false)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            list_sources,
            usb_check,
            suggested_mode,
            encoders,
            ffmpeg_version,
            gregcam_profiles,
            default_folder,
            start_recording,
            recording_status,
            stop_recording,
        ])
        .on_window_event(|window, event| {
            // Chiudere la finestra durante una registrazione la ferma in modo pulito.
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                let state = window.state::<AppState>();
                let rec = state.recorder.lock().unwrap().take();
                if let Some(rec) = rec {
                    let rate = rec.sample_rate();
                    let folder = rec.folder.clone();
                    if let Ok(recorded) = rec.stop() {
                        let _ = session::finalize(&folder, &recorded, rate, false);
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("errore all'avvio di GregMultiVideoRecorder");
}
