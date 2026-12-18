use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("FFmpeg non trovato: {0}")]
    FfmpegMissing(String),
    #[error("errore di FFmpeg: {0}")]
    Ffmpeg(String),
    #[error("sorgente non trovata: {0}")]
    SourceNotFound(String),
    #[error("registrazione gia in corso")]
    AlreadyRecording,
    #[error("nessuna registrazione in corso")]
    NotRecording,
    #[error("errore della camera: {0}")]
    Camera(#[from] gregcam_core::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
