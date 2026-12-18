//! Modello comune delle sorgenti, uguale su tutte le piattaforme.

use serde::{Deserialize, Serialize};

pub use gregcam_core::VideoMode;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Video,
    Audio,
}

/// Come FFmpeg apre la sorgente: `-f <format> ... -i <device>`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct InputSpec {
    /// `v4l2`, `alsa`, `dshow`, `avfoundation`
    pub format: String,
    /// Percorso o nome del dispositivo come lo vuole FFmpeg.
    pub device: String,
    /// Solo dshow: indice tra dispositivi con lo stesso nome (`-video_device_number`).
    #[serde(default)]
    pub device_number: u32,
}

/// Posizione nell'albero USB. Le sorgenti con lo stesso `bus` condividono la banda.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UsbLocation {
    /// Controller (es. PCI `0000:00:14.0` su Linux, locationID alto su Mac).
    pub controller: String,
    /// Bus logico che condivide la banda (es. `usb1`).
    pub bus: String,
    /// Porte dalla radice al dispositivo, es. `2.3` = porta 3 dell'hub sulla porta 2.
    pub port_path: String,
    /// Velocita negoziata in Mbit/s (12, 480, 5000, 10000).
    pub speed_mbps: Option<u32>,
}

impl UsbLocation {
    /// Numero di hub attraversati.
    pub fn hub_depth(&self) -> usize {
        self.port_path.matches('.').count()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Source {
    /// Identificativo stabile. Per le camere e lo stesso id di GregCam,
    /// cosi si possono applicare i suoi profili.
    pub id: String,
    pub kind: SourceKind,
    pub name: String,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub input: InputSpec,
    pub usb: Option<UsbLocation>,
    /// Solo video: modi dichiarati dalla camera.
    #[serde(default)]
    pub modes: Vec<VideoMode>,
    /// Solo audio: formato predefinito, se noto.
    #[serde(default)]
    pub audio: Option<AudioFormat>,
}
