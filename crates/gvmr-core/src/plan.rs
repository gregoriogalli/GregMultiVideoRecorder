//! Dal "cosa registrare" agli argomenti di FFmpeg, una riga di comando per sorgente.
//!
//! Ogni processo legge l'ora di sistema per ogni pacchetto
//! (`-use_wallclock_as_timestamps 1`) e la conserva (`-copyts`) in un MKV:
//! robusto se il computer si spegne a meta, e con l'ora assoluta dentro.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::encoders::{self, VideoCodec};
use crate::usb::normalize_format;
use crate::{Source, SourceKind, VideoMode};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Track {
    pub source: Source,
    /// Solo video: modo richiesto alla camera.
    pub mode: Option<VideoMode>,
    pub codec: VideoCodec,
    /// Profilo di GregCam da applicare alla camera prima di partire.
    #[serde(default)]
    pub gregcam_profile: Option<String>,
    /// Encoder da usare quando la copia diretta non e possibile (camera non
    /// compressa o Mac). Di solito il primo di `encoders::available()`.
    #[serde(default)]
    pub fallback_encoder: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Plan {
    /// Cartella della sessione (viene creata).
    pub folder: PathBuf,
    pub tracks: Vec<Track>,
    /// Frequenza di tutti i file audio.
    #[serde(default = "default_rate")]
    pub sample_rate: u32,
}

fn default_rate() -> u32 {
    48_000
}

/// Nome file leggibile e sicuro: "01 Elgato Facecam".
pub fn file_stem(index: usize, name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' })
        .collect();
    format!("{:02} {}", index + 1, clean.trim())
}

pub fn raw_path(folder: &Path, index: usize, track: &Track) -> PathBuf {
    let ext = if track.source.kind == SourceKind::Video { "mkv" } else { "mka" };
    folder.join(format!("{}.{ext}", file_stem(index, track.source.label())))
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn fps_arg(fps: f32) -> String {
    if (fps - fps.round()).abs() < 0.01 { format!("{}", fps.round() as u32) } else { format!("{fps:.3}") }
}

/// Su Mac AVFoundation consegna sempre frame decompressi: niente copia diretta.
pub fn effective_codec(track: &Track) -> VideoCodec {
    match chosen_codec(track) {
        VideoCodec::Encoder(name) if name.starts_with("h264_") && too_big_for_h264(track) => {
            // Oltre 4096x2304 molti encoder H.264 hardware (VideoToolbox in testa)
            // rifiutano il fotogramma: HEVC arriva a 8192x4320.
            VideoCodec::Encoder(name.replacen("h264_", "hevc_", 1))
        }
        c => c,
    }
}

/// Fotogramma oltre il limite comune degli encoder H.264 hardware (4096x2304).
fn too_big_for_h264(track: &Track) -> bool {
    track.mode.as_ref().is_some_and(|m| m.width > 4096 || m.height > 2304)
}

fn chosen_codec(track: &Track) -> VideoCodec {
    let fallback = || VideoCodec::Encoder(track.fallback_encoder.clone().unwrap_or_else(|| default_encoder().into()));
    match (&track.codec, track.source.input.format.as_str()) {
        (VideoCodec::Copy, "avfoundation") => {
            VideoCodec::Encoder(track.fallback_encoder.clone().unwrap_or_else(|| "h264_videotoolbox".into()))
        }
        // Uno stream non compresso copiato riempirebbe il disco: lo comprimiamo.
        (VideoCodec::Copy, _) if !track.mode.as_ref().is_some_and(|m| crate::usb::is_compressed(&m.format)) => fallback(),
        (c, _) => c.clone(),
    }
}

/// Encoder presente in ogni build di FFmpeg, anche LGPL.
pub fn default_encoder() -> &'static str {
    "mpeg4"
}

/// Anteprima di una camera: JPEG su stdout a questa larghezza e frequenza.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub width: u32,
    pub fps: u32,
}

impl Preview {
    /// Miniatura per tenere d'occhio tutte le camere.
    pub const SMALL: Preview = Preview { width: 480, fps: 6 };
    /// Camera ingrandita, per regolare fuoco ed esposizione.
    pub const LARGE: Preview = Preview { width: 1280, fps: 15 };
}
/// Livello audio: mono a 16 kHz, 16 bit, su stdout.
pub const METER_RATE: u32 = 16_000;

/// Argomenti di FFmpeg (senza il nome del programma) per una traccia.
///
/// - `out`: file di registrazione, se si registra.
/// - `monitor`: se c'e, aggiunge una seconda uscita su stdout (anteprima JPEG per le
///   camere, PCM mono per i microfoni), cosi lo stesso processo che apre il
///   dispositivo alimenta schermo e indicatore: una camera non si puo aprire
///   due volte.
pub fn ffmpeg_args(track: &Track, out: Option<&Path>, sample_rate: u32, monitor: Option<Preview>) -> Vec<String> {
    let mut a = s(&["-hide_banner", "-loglevel", "warning", "-y", "-nostats"]);
    let input = &track.source.input;
    match track.source.kind {
        SourceKind::Video => {
            let codec = effective_codec(track);
            if let (Some(_), VideoCodec::Encoder(name)) = (out, &codec) {
                a.extend(encoders::hw_setup(name).0);
            }
            a.extend(s(&["-thread_queue_size", "1024", "-use_wallclock_as_timestamps", "1", "-f", &input.format]));
            let fmt = track.mode.as_ref().map(|m| normalize_format(&m.format));
            match input.format.as_str() {
                "v4l2" => {
                    if let Some(f) = &fmt {
                        let v = match f.as_str() {
                            "MJPG" => "mjpeg",
                            "H264" => "h264",
                            "YUYV" => "yuyv422",
                            "NV12" => "nv12",
                            other => other,
                        };
                        a.extend(s(&["-input_format", &v.to_lowercase()]));
                    }
                }
                "dshow" => {
                    a.extend(s(&["-rtbufsize", "512M"]));
                    match fmt.as_deref() {
                        Some("MJPG") => a.extend(s(&["-vcodec", "mjpeg"])),
                        Some("H264") => a.extend(s(&["-vcodec", "h264"])),
                        Some("YUYV") => a.extend(s(&["-pixel_format", "yuyv422"])),
                        Some("NV12") => a.extend(s(&["-pixel_format", "nv12"])),
                        _ => {}
                    }
                    if input.device_number > 0 {
                        a.extend(["-video_device_number".into(), input.device_number.to_string()]);
                    }
                }
                _ => {}
            }
            if let Some(m) = track.mode.as_ref().filter(|_| input.format != "lavfi") {
                a.extend(["-video_size".into(), format!("{}x{}", m.width, m.height)]);
                if let Some(fps) = m.fps {
                    a.extend(["-framerate".into(), fps_arg(fps)]);
                }
            }
            let device = if input.format == "dshow" { format!("video={}", input.device) } else { input.device.clone() };
            a.extend(["-i".into(), device, "-copyts".into()]);
            if let Some(out) = out {
                // Base dei tempi al millesimo (come il MKV): con -copyts e l'ora di sistema
                // la base 1/fps arrotonderebbe due fotogrammi vicini allo stesso istante;
                // vfr scarta solo i rari fotogrammi con lo stesso millesimo.
                a.extend(s(&["-map", "0:v:0", "-fps_mode", "vfr", "-enc_time_base", "1/1000"]));
                match &codec {
                    VideoCodec::Copy => a.extend(s(&["-c:v", "copy"])),
                    VideoCodec::Encoder(name) => {
                        a.extend(["-vf".into(), encoders::hw_setup(name).1]);
                        a.extend(["-c:v".into(), name.clone()]);
                        a.extend(encoders::encoder_args(name));
                        // Un fotogramma chiave ogni 2 secondi: tagli e sincronia piu facili.
                        let fps = track.mode.as_ref().and_then(|m| m.fps).unwrap_or(30.0);
                        a.extend(["-g".into(), ((fps * 2.0).round() as u32).to_string()]);
                    }
                }
                a.extend(s(&["-f", "matroska"]));
                a.push(out.display().to_string());
            }
            if let Some(p) = monitor {
                a.extend(s(&["-map", "0:v:0", "-vf"]));
                a.push(format!("fps={},scale='min({},iw)':-2", p.fps, p.width));
                a.extend(s(&["-c:v", "mjpeg", "-q:v", "7", "-f", "mjpeg", "pipe:1"]));
            }
        }
        SourceKind::Audio => {
            a.extend(s(&["-thread_queue_size", "1024", "-use_wallclock_as_timestamps", "1", "-f", &input.format]));
            match input.format.as_str() {
                "alsa" => a.extend(["-sample_rate".into(), sample_rate.to_string()]),
                "dshow" => a.extend(s(&["-audio_buffer_size", "50"])),
                _ => {}
            }
            let device = if input.format == "dshow" { format!("audio={}", input.device) } else { input.device.clone() };
            a.extend(["-i".into(), device, "-copyts".into()]);
            if let Some(out) = out {
                // aresample async: allunga o accorcia di pochissimo l'audio per seguire
                // l'orologio di sistema, cosi un microfono USB col suo quarzo non deriva.
                a.extend(s(&["-map", "0:a:0", "-af"]));
                a.push(format!("aresample={sample_rate}:async=1000"));
                a.extend(s(&["-c:a", "pcm_s24le", "-f", "matroska"]));
                a.push(out.display().to_string());
            }
            if monitor.is_some() {
                // Tempi riscritti dal conteggio dei campioni: l'indicatore non ne ha bisogno e
                // con l'ora di sistema il muxer riempirebbe il log di avvisi a ogni pacchetto.
                a.extend(s(&["-map", "0:a:0", "-af", "asetpts=N/SR/TB", "-ac", "1", "-ar"]));
                a.push(METER_RATE.to_string());
                a.extend(s(&["-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"]));
            }
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InputSpec;

    fn track(format: &str, device: &str, kind: SourceKind, mode: Option<VideoMode>, codec: VideoCodec) -> Track {
        Track {
            source: Source {
                id: "x".into(),
                kind,
                name: "Elgato Facecam".into(),
                vendor_id: None,
                product_id: None,
                input: InputSpec { format: format.into(), device: device.into(), device_number: 0 },
                usb: None,
                modes: vec![],
                audio: None,
                key: String::new(),
                position_key: None,
                nickname: None,
            },
            mode,
            codec,
            gregcam_profile: None,
            fallback_encoder: None,
        }
    }

    fn mjpeg() -> Option<VideoMode> {
        Some(VideoMode { width: 1920, height: 1080, fps: Some(30.0), format: "MJPG".into() })
    }

    #[test]
    fn v4l2_copy() {
        let t = track("v4l2", "/dev/video0", SourceKind::Video, mjpeg(), VideoCodec::Copy);
        let a = ffmpeg_args(&t, Some(Path::new("/tmp/01.mkv")), 48000, None).join(" ");
        assert!(a.contains("-use_wallclock_as_timestamps 1 -f v4l2 -input_format mjpeg -video_size 1920x1080 -framerate 30 -i /dev/video0"));
        assert!(a.contains("-i /dev/video0 -copyts"));
        assert!(a.contains("-c:v copy"));
        assert!(a.ends_with("-f matroska /tmp/01.mkv"));
    }

    #[test]
    fn dshow_hardware() {
        let t = track("dshow", "WEB CAM", SourceKind::Video, mjpeg(), VideoCodec::Encoder("h264_nvenc".into()));
        let a = ffmpeg_args(&t, Some(Path::new("o.mkv")), 48000, None).join(" ");
        assert!(a.contains("-vcodec mjpeg"));
        assert!(a.contains("-i video=WEB CAM"));
        assert!(a.contains("-c:v h264_nvenc"));
        assert!(a.contains("-g 60"));
    }

    #[test]
    fn mac_never_copies() {
        let t = track("avfoundation", "0:none", SourceKind::Video, mjpeg(), VideoCodec::Copy);
        assert_eq!(effective_codec(&t), VideoCodec::Encoder("h264_videotoolbox".into()));
    }

    #[test]
    fn big_frames_use_hevc() {
        let mut t = track("avfoundation", "0:none", SourceKind::Video, mjpeg(), VideoCodec::Copy);
        if let Some(m) = t.mode.as_mut() {
            m.width = 4000;
            m.height = 3000;
        }
        assert_eq!(effective_codec(&t), VideoCodec::Encoder("hevc_videotoolbox".into()));
    }

    #[test]
    fn audio_resamples_on_wallclock() {
        let t = track("alsa", "plughw:CARD=Yeti,DEV=0", SourceKind::Audio, None, VideoCodec::Copy);
        let a = ffmpeg_args(&t, Some(Path::new("o.mka")), 48000, None).join(" ");
        assert!(a.contains("-use_wallclock_as_timestamps 1 -f alsa -sample_rate 48000 -i plughw:CARD=Yeti,DEV=0"));
        assert!(a.contains("aresample=48000:async=1000"));
        assert!(a.contains("pcm_s24le"));
    }

    #[test]
    fn monitor_only_and_both() {
        let t = track("v4l2", "/dev/video0", SourceKind::Video, mjpeg(), VideoCodec::Copy);
        let only = ffmpeg_args(&t, None, 48000, Some(Preview::SMALL)).join(" ");
        assert!(!only.contains("matroska"));
        assert!(only.ends_with("-vf fps=6,scale='min(480,iw)':-2 -c:v mjpeg -q:v 7 -f mjpeg pipe:1"));
        let both = ffmpeg_args(&t, Some(Path::new("o.mkv")), 48000, Some(Preview::SMALL)).join(" ");
        assert!(both.find("o.mkv").unwrap() < both.find("pipe:1").unwrap());
        let mic = track("alsa", "plughw:CARD=Yeti,DEV=0", SourceKind::Audio, None, VideoCodec::Copy);
        let m = ffmpeg_args(&mic, None, 48000, Some(Preview::SMALL)).join(" ");
        assert!(m.ends_with("-map 0:a:0 -af asetpts=N/SR/TB -ac 1 -ar 16000 -c:a pcm_s16le -f s16le pipe:1"));
    }

    #[test]
    fn stems() {
        assert_eq!(file_stem(0, "Microfono (Yeti)"), "01 Microfono _Yeti_");
        let mut t = track("v4l2", "/dev/video0", SourceKind::Video, None, VideoCodec::Copy);
        t.source.nickname = Some("Frontale / alta".into());
        assert_eq!(raw_path(Path::new("s"), 1, &t), Path::new("s").join("02 Frontale _ alta.mkv"));
        t.source.nickname = Some("  ".into());
        assert_eq!(raw_path(Path::new("s"), 1, &t), Path::new("s").join("02 Elgato Facecam.mkv"));
    }
}
