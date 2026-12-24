//! Comandi dell'app: elenco sorgenti, mappa USB, registrazione.

use std::path::PathBuf;
use std::sync::Mutex;

use gvmr_core::encoders::VideoCodec;
use gvmr_core::plan::{Plan, Track};
use base64::Engine;
use gvmr_core::monitor::{MonitorEvent, Sink};
use gvmr_core::session::{self, Manifest, Monitor, Recorder, TrackStatus};
use gvmr_core::usb::{self, BusLoad, Selected};
use gvmr_core::{devices, Source, VideoMode};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Default)]
struct AppState {
    recorder: Mutex<Option<Recorder>>,
    sources: Mutex<Vec<Source>>,
    /// Encoder funzionanti, trovati una volta all'avvio.
    encoders: Mutex<Option<Vec<String>>>,
    /// Anteprime e livelli quando non si registra.
    monitor: Mutex<Option<Monitor>>,
    /// Camera ingrandita.
    focus: Mutex<Option<String>>,
}

#[derive(Serialize, Clone)]
struct PreviewEvent {
    source_id: String,
    /// JPEG in base64, pronto per un data: URL.
    jpeg: String,
}

#[derive(Serialize, Clone)]
struct LevelEvent {
    source_id: String,
    peak_db: f32,
    rms_db: f32,
}

/// Inoltra anteprime e livelli all'interfaccia come eventi.
fn sink(app: &AppHandle) -> Sink {
    let app = app.clone();
    std::sync::Arc::new(move |ev| match ev {
        MonitorEvent::Frame { source_id, jpeg } => {
            let jpeg = base64::engine::general_purpose::STANDARD.encode(jpeg);
            let _ = app.emit("preview", PreviewEvent { source_id, jpeg });
        }
        MonitorEvent::Level { source_id, peak_db, rms_db } => {
            let _ = app.emit("level", LevelEvent { source_id, peak_db, rms_db });
        }
    })
}

fn tracks_for(state: &AppState, choices: &[Choice], codec: &VideoCodec) -> Vec<Track> {
    let fallback = state.encoders.lock().unwrap().as_ref().and_then(|l| l.first().cloned());
    let sources = state.sources.lock().unwrap();
    choices
        .iter()
        .filter_map(|c| {
            let mut source = sources.iter().find(|s| s.id == c.source_id)?.clone();
            source.nickname = c.nickname.clone();
            Some(Track {
                source,
                mode: c.mode.clone(),
                codec: codec.clone(),
                gregcam_profile: c.gregcam_profile.clone(),
                fallback_encoder: fallback.clone(),
            })
        })
        .collect()
}

/// Apre tutte le sorgenti per anteprime e livelli (riavvia se gia aperte).
#[tauri::command]
async fn start_monitor(app: AppHandle, state: State<'_, AppState>, choices: Vec<Choice>) -> CmdResult<()> {
    if state.recorder.lock().unwrap().is_some() {
        return Ok(());
    }
    let old = state.monitor.lock().unwrap().take();
    let tracks = tracks_for(&state, &choices, &VideoCodec::Copy);
    let focus = state.focus.lock().unwrap().clone();
    let sink = sink(&app);
    let monitor = tauri::async_runtime::spawn_blocking(move || {
        if let Some(m) = old {
            m.stop();
        }
        Monitor::start(&tracks, 48_000, sink, focus.as_deref())
    })
    .await
    .map_err(err)?;
    *state.monitor.lock().unwrap() = Some(monitor);
    Ok(())
}

#[tauri::command]
async fn stop_monitor(state: State<'_, AppState>) -> CmdResult<()> {
    let old = state.monitor.lock().unwrap().take();
    if let Some(m) = old {
        tauri::async_runtime::spawn_blocking(move || m.stop()).await.map_err(err)?;
    }
    Ok(())
}

/// Ingrandisce una camera (anteprima a 1280 pixel). Durante una registrazione
/// la qualita dell'anteprima cambia dalla registrazione successiva.
#[tauri::command]
async fn set_focus(state: State<'_, AppState>, source_id: Option<String>) -> CmdResult<()> {
    *state.focus.lock().unwrap() = source_id.clone();
    let monitor = state.monitor.lock().unwrap().take();
    if let Some(mut m) = monitor {
        let m = tauri::async_runtime::spawn_blocking(move || {
            m.set_focus(source_id.as_deref());
            m
        })
        .await
        .map_err(err)?;
        *state.monitor.lock().unwrap() = Some(m);
    }
    Ok(())
}

/// Sorgenti che non si sono aperte durante l'anteprima, con l'ultimo messaggio di FFmpeg.
#[tauri::command]
fn monitor_status(state: State<'_, AppState>) -> Vec<TrackStatus> {
    state.monitor.lock().unwrap().as_mut().map(|m| m.status()).unwrap_or_default()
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
    /// Nome dato dall'utente alla camera: finisce nei nomi dei file.
    #[serde(default)]
    nickname: Option<String>,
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
async fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    choices: Vec<Choice>,
    folder: String,
    codec: VideoCodec,
) -> CmdResult<Started> {
    if state.recorder.lock().unwrap().is_some() {
        return Err(gvmr_core::Error::AlreadyRecording.to_string());
    }
    // Le camere non si aprono due volte: chiudiamo l'anteprima e la riprende chi registra.
    let old = state.monitor.lock().unwrap().take();
    if let Some(m) = old {
        tauri::async_runtime::spawn_blocking(move || m.stop()).await.map_err(err)?;
    }
    let tracks = tracks_for(&state, &choices, &codec);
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
    let focus = state.focus.lock().unwrap().clone();
    let r = Recorder::start(&plan, Some(sink(&app)), focus.as_deref()).map_err(err)?;
    let folder = r.folder.display().to_string();
    *state.recorder.lock().unwrap() = Some(r);
    // I microfoni che non registrano restano sull'indicatore; le camere non attive restano chiuse.
    let others: Vec<Choice> = {
        let sources = state.sources.lock().unwrap();
        sources
            .iter()
            .filter(|s| s.kind == gvmr_core::SourceKind::Audio && !choices.iter().any(|c| c.source_id == s.id))
            .map(|s| Choice { source_id: s.id.clone(), mode: None, gregcam_profile: None, nickname: None })
            .collect()
    };
    if !others.is_empty() {
        let tracks = tracks_for(&state, &others, &VideoCodec::Copy);
        *state.monitor.lock().unwrap() = Some(Monitor::start(&tracks, 48_000, sink(&app), focus.as_deref()));
    }
    Ok(Started { folder, warnings })
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Option<Vec<TrackStatus>> {
    state.recorder.lock().unwrap().as_mut().map(|r| r.status())
}

#[tauri::command]
async fn stop_recording(state: State<'_, AppState>) -> CmdResult<Manifest> {
    let others = state.monitor.lock().unwrap().take();
    if let Some(m) = others {
        tauri::async_runtime::spawn_blocking(move || m.stop()).await.map_err(err)?;
    }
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
            start_monitor,
            stop_monitor,
            set_focus,
            monitor_status,
        ])
        .on_window_event(|window, event| {
            // Chiudere la finestra durante una registrazione la ferma in modo pulito.
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                let state = window.state::<AppState>();
                if let Some(m) = state.monitor.lock().unwrap().take() {
                    m.stop();
                }
                let rec = state.recorder.lock().unwrap().take();
                if let Some(rec) = rec {
                    let rate = rec.sample_rate();
                    let folder = rec.folder.clone();
                    if let Ok(recorded) = rec.stop() {
                        let _ = session::finalize(&folder, &recorded, rate, false);
                    }
                }
                // E un registratore: chiusa la finestra non resta nulla in esecuzione
                // (su Mac altrimenti l'app restava nel Dock con le camere chiuse).
                window.app_handle().exit(0);
            }
        })
        .run(tauri::generate_context!())
        .expect("errore all'avvio di GregMultiVideoRecorder");
}
