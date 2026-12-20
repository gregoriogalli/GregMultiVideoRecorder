//! GregMultiVideoRecorder core: trova camere e microfoni, li raggruppa per
//! controller USB, stima la banda e registra ogni sorgente in un file separato
//! con FFmpeg, con timestamp presi dallo stesso orologio di sistema.
//!
//! Flusso di una registrazione:
//! 1. `devices::list_sources()` elenca camere (via gregcam-core) e microfoni.
//! 2. `usb::check()` stima la banda per bus USB e segnala i bus saturi.
//! 3. `session::Recorder::start()` lancia un processo FFmpeg per sorgente,
//!    tutti con `-use_wallclock_as_timestamps` e `-copyts`: i file MKV
//!    registrati portano l'ora assoluta di ogni fotogramma.
//! 4. `session::finalize()` rimuxa senza ricodifica: MOV con timecode e WAV
//!    con `time_reference` (BWF), così DaVinci Resolve o Premiere li
//!    sincronizzano da soli per timecode.

pub mod devices;
pub mod encoders;
mod error;
pub mod ffmpeg;
pub mod model;
pub mod monitor;
pub mod plan;
pub mod session;
pub mod timecode;
pub mod usb;

pub use error::{Error, Result};
pub use model::{AudioFormat, InputSpec, Source, SourceKind, UsbLocation, VideoMode};

/// Ri-esporta la libreria di GregCam: controlli UVC e profili delle camere.
pub use gregcam_core;
