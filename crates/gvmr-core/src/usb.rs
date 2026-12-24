//! Mappa USB e stima della banda.
//!
//! Le webcam UVC usano trasferimenti isocroni: il driver riserva banda sul bus
//! all'apertura dello stream, in base alla dimensione massima del pacchetto che
//! la camera chiede, non ai dati che poi manda davvero. Per questo due camere
//! USB 2.0 sullo stesso bus spesso non partono insieme anche in MJPEG: ognuna
//! puo riservare fino a 3 x 1024 byte per microframe (24,6 MB/s), e il bus
//! High Speed ne concede circa l'80% (circa 48 MB/s) ai trasferimenti periodici.

use serde::{Deserialize, Serialize};

use crate::{Source, SourceKind, VideoMode};

/// Banda per i trasferimenti periodici (isocroni), in byte al secondo.
pub fn periodic_budget(speed_mbps: u32) -> f64 {
    let bits = speed_mbps as f64 * 1_000_000.0;
    let share = if speed_mbps >= 5000 { 0.9 } else { 0.8 };
    // USB 3 perde circa il 20% per la codifica 8b/10b (5 Gbit/s) o 128b/132b (10 Gbit/s).
    let coding = match speed_mbps {
        s if s >= 10000 => 128.0 / 132.0,
        s if s >= 5000 => 0.8,
        _ => 1.0,
    };
    bits * coding * share / 8.0
}

/// Massimo che un endpoint isocrono High Speed puo riservare: 3 x 1024 byte ogni 125 µs.
pub const HS_ISO_MAX: f64 = 3.0 * 1024.0 * 8000.0;

/// Byte al secondo stimati che lo stream occupa sul cavo.
pub fn stream_rate(mode: &VideoMode) -> f64 {
    let px = mode.width as f64 * mode.height as f64;
    let fps = mode.fps.unwrap_or(30.0) as f64;
    let bytes_per_px = match normalize_format(&mode.format).as_str() {
        "YUYV" | "UYVY" | "YUY2" => 2.0,
        "NV12" | "I420" | "YV12" => 1.5,
        "RGB3" | "BGR3" | "RGB24" => 3.0,
        // Compressi: stima prudente per immagini da webcam.
        "MJPG" => 0.35,
        "H264" | "HEVC" | "H265" => 0.05,
        _ => 2.0,
    };
    px * bytes_per_px * fps
}

/// Banda che il driver riserva sul bus: lo stream piu un margine, ma per una
/// camera High Speed mai meno di quanto chiede di solito per i compressi.
pub fn reserved_rate(mode: &VideoMode, speed_mbps: u32) -> f64 {
    let rate = stream_rate(mode) * 1.15;
    if speed_mbps == 480 {
        let compressed = matches!(normalize_format(&mode.format).as_str(), "MJPG" | "H264" | "HEVC" | "H265");
        // Molte camere MJPEG scelgono comunque l'alternate setting piu alto.
        let floor = if compressed { HS_ISO_MAX * 0.5 } else { 0.0 };
        rate.max(floor).min(HS_ISO_MAX)
    } else {
        rate
    }
}

pub fn normalize_format(format: &str) -> String {
    let f = format.trim().to_ascii_uppercase();
    match f.as_str() {
        "MJPEG" | "MJPG" | "JPEG" | "DMB1" => "MJPG".into(),
        "AVC1" | "H.264" => "H264".into(),
        "420V" | "420F" => "NV12".into(),
        "2VUY" => "UYVY".into(),
        "YUVS" | "YUY2" => "YUYV".into(),
        _ => f,
    }
}

/// True se il formato arriva gia compresso dalla camera.
pub fn is_compressed(format: &str) -> bool {
    matches!(normalize_format(format).as_str(), "MJPG" | "H264" | "HEVC" | "H265")
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Ok,
    /// Oltre il 75%: puo funzionare, ma senza margine.
    Tight,
    /// Oltre il 100%: almeno una camera non partira o perdera fotogrammi.
    Saturated,
    /// Non sappiamo su che bus sta (Windows e Mac per ora, o camere non USB).
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BusLoad {
    pub controller: String,
    pub bus: String,
    pub speed_mbps: Option<u32>,
    pub sources: Vec<String>,
    /// Byte al secondo riservati.
    pub reserved: f64,
    /// Byte al secondo disponibili per i trasferimenti periodici.
    pub budget: f64,
    pub level: Level,
}

impl BusLoad {
    pub fn percent(&self) -> f64 {
        if self.budget > 0.0 { self.reserved / self.budget * 100.0 } else { 0.0 }
    }
}

/// Una sorgente scelta con il modo video che vogliamo usare.
pub struct Selected<'a> {
    pub source: &'a Source,
    pub mode: Option<&'a VideoMode>,
}

/// Raggruppa le sorgenti per bus USB e stima l'occupazione di ciascuno.
/// I microfoni contano poco (meno di 1 MB/s) ma compaiono nel gruppo.
pub fn check(selected: &[Selected]) -> Vec<BusLoad> {
    let mut loads: Vec<BusLoad> = Vec::new();
    for s in selected {
        let (controller, bus, speed) = match &s.source.usb {
            Some(u) => (u.controller.clone(), u.bus.clone(), u.speed_mbps),
            None => (String::new(), String::new(), None),
        };
        let idx = match loads.iter().position(|l| l.controller == controller && l.bus == bus) {
            Some(i) => i,
            None => {
                loads.push(BusLoad {
                    controller,
                    bus,
                    speed_mbps: speed,
                    sources: vec![],
                    reserved: 0.0,
                    budget: speed.map(periodic_budget).unwrap_or(0.0),
                    level: Level::Unknown,
                });
                loads.len() - 1
            }
        };
        let load = &mut loads[idx];
        load.sources.push(s.source.id.clone());
        let speed = load.speed_mbps.unwrap_or(480);
        load.reserved += match (s.source.kind, s.mode) {
            (SourceKind::Video, Some(m)) => reserved_rate(m, speed),
            (SourceKind::Video, None) => HS_ISO_MAX * 0.5,
            (SourceKind::Audio, _) => 48_000.0 * 2.0 * 3.0, // 2 canali a 24 bit
        };
    }
    for l in &mut loads {
        l.level = if l.bus.is_empty() || l.speed_mbps.is_none() {
            Level::Unknown
        } else {
            let p = l.percent();
            if p > 100.0 { Level::Saturated } else if p > 75.0 { Level::Tight } else { Level::Ok }
        };
    }
    loads
}

/// Fra i modi di una camera, il migliore che sta in `max_rate` byte/s:
/// preferisce i formati compressi, poi la risoluzione piu alta, poi gli fps.
pub fn best_mode_within(modes: &[VideoMode], min_fps: f32, max_rate: f64) -> Option<&VideoMode> {
    modes
        .iter()
        .filter(|m| m.fps.unwrap_or(30.0) >= min_fps && stream_rate(m) <= max_rate)
        .max_by(|a, b| {
            let key = |m: &VideoMode| (is_compressed(&m.format), m.width as u64 * m.height as u64);
            key(a).cmp(&key(b)).then(a.fps.unwrap_or(0.0).total_cmp(&b.fps.unwrap_or(0.0)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputSpec, UsbLocation};

    fn cam(id: &str, bus: &str, speed: u32) -> Source {
        Source {
            id: id.into(),
            kind: SourceKind::Video,
            name: id.into(),
            vendor_id: None,
            product_id: None,
            input: InputSpec { format: "v4l2".into(), device: format!("/dev/{id}"), device_number: 0 },
            usb: Some(UsbLocation {
                controller: "0000:00:14.0".into(),
                bus: bus.into(),
                port_path: "1".into(),
                speed_mbps: Some(speed),
            }),
            modes: vec![],
            audio: None,
            key: String::new(),
            position_key: None,
            nickname: None,
        }
    }

    fn mode(w: u32, h: u32, fps: f32, f: &str) -> VideoMode {
        VideoMode { width: w, height: h, fps: Some(fps), format: f.into() }
    }

    #[test]
    fn yuyv_1080p_does_not_fit_usb2() {
        let m = mode(1920, 1080, 30.0, "YUYV");
        assert!(stream_rate(&m) > periodic_budget(480));
    }

    #[test]
    fn two_mjpeg_cams_on_usb2_are_tight_or_worse() {
        let a = cam("a", "usb1", 480);
        let b = cam("b", "usb1", 480);
        let m = mode(1920, 1080, 30.0, "MJPG");
        let loads = check(&[Selected { source: &a, mode: Some(&m) }, Selected { source: &b, mode: Some(&m) }]);
        assert_eq!(loads.len(), 1);
        assert_ne!(loads[0].level, Level::Ok);
    }

    #[test]
    fn three_mjpeg_cams_on_usb2_saturate() {
        let cams: Vec<Source> = ["a", "b", "c"].iter().map(|i| cam(i, "usb1", 480)).collect();
        let m = mode(1920, 1080, 30.0, "MJPG");
        let sel: Vec<Selected> = cams.iter().map(|c| Selected { source: c, mode: Some(&m) }).collect();
        assert_eq!(check(&sel)[0].level, Level::Saturated);
    }

    #[test]
    fn separate_buses_are_separate_groups() {
        let a = cam("a", "usb1", 480);
        let b = cam("b", "usb3", 480);
        let m = mode(1280, 720, 30.0, "MJPG");
        let loads = check(&[Selected { source: &a, mode: Some(&m) }, Selected { source: &b, mode: Some(&m) }]);
        assert_eq!(loads.len(), 2);
        assert!(loads.iter().all(|l| l.level == Level::Ok));
    }

    #[test]
    fn prefers_compressed_modes() {
        let modes = vec![mode(1920, 1080, 5.0, "YUYV"), mode(1920, 1080, 30.0, "MJPG"), mode(640, 480, 30.0, "YUYV")];
        let best = best_mode_within(&modes, 25.0, periodic_budget(480)).unwrap();
        assert_eq!(best.format, "MJPG");
    }

    #[test]
    fn formats_are_normalized() {
        assert_eq!(normalize_format("mjpeg"), "MJPG");
        assert_eq!(normalize_format("yuy2"), "YUYV");
        assert!(is_compressed("H264"));
    }
}
