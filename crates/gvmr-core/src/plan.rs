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
    folder.join(format!("{}.{ext}", file_stem(index, &track.source.name)))
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn fps_arg(fps: f32) -> String {
    if (fps - fps.round()).abs() < 0.01 { format!("{}", fps.round() as u32) } else { format!("{fps:.3}") }
}

/// Su Mac AVFoundation consegna sempre frame decompressi: niente copia diretta.
pub fn effective_codec(track: &Track) -> VideoCodec {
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

/// Argomenti di FFmpeg (senza il nome del programma) per una traccia.
pub fn ffmpeg_args(track: &Track, out: &Path, sample_rate: u32) -> Vec<String> {
    let mut a = s(&["-hide_banner", "-loglevel", "warning", "-y"]);
    let input = &track.source.input;
    match track.source.kind {
        SourceKind::Video => {
            let codec = effective_codec(track);
            if let VideoCodec::Encoder(name) = &codec {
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
            a.extend(["-i".into(), device]);
            // Base dei tempi al millesimo (come il MKV): con -copyts e l'ora di sistema
            // la base 1/fps arrotonderebbe due fotogrammi vicini allo stesso istante;
            // vfr scarta solo i rari fotogrammi con lo stesso millesimo.
            a.extend(s(&["-map", "0:v:0", "-copyts", "-fps_mode", "vfr", "-enc_time_base", "1/1000"]));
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
        }
        SourceKind::Audio => {
            a.extend(s(&["-thread_queue_size", "1024", "-use_wallclock_as_timestamps", "1", "-f", &input.format]));
            match input.format.as_str() {
                "alsa" => a.extend(["-sample_rate".into(), sample_rate.to_string()]),
                "dshow" => a.extend(s(&["-audio_buffer_size", "50"])),
                _ => {}
            }
            let device = if input.format == "dshow" { format!("audio={}", input.device) } else { input.device.clone() };
            a.extend(["-i".into(), device]);
            // aresample async: allunga o accorcia di pochissimo l'audio per seguire
            // l'orologio di sistema, cosi un microfono USB col suo quarzo non deriva.
            a.extend(s(&["-map", "0:a:0", "-copyts", "-af"]));
            a.push(format!("aresample={sample_rate}:async=1000"));
            a.extend(s(&["-c:a", "pcm_s24le"]));
        }
    }
    a.extend(s(&["-f", "matroska"]));
    a.push(out.display().to_string());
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
        let a = ffmpeg_args(&t, Path::new("/tmp/01.mkv"), 48000).join(" ");
        assert!(a.contains("-use_wallclock_as_timestamps 1 -f v4l2 -input_format mjpeg -video_size 1920x1080 -framerate 30 -i /dev/video0"));
        assert!(a.contains("-copyts"));
        assert!(a.contains("-c:v copy"));
        assert!(a.ends_with("-f matroska /tmp/01.mkv"));
    }

    #[test]
    fn dshow_hardware() {
        let t = track("dshow", "WEB CAM", SourceKind::Video, mjpeg(), VideoCodec::Encoder("h264_nvenc".into()));
        let a = ffmpeg_args(&t, Path::new("o.mkv"), 48000).join(" ");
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
    fn audio_resamples_on_wallclock() {
        let t = track("alsa", "plughw:CARD=Yeti,DEV=0", SourceKind::Audio, None, VideoCodec::Copy);
        let a = ffmpeg_args(&t, Path::new("o.mka"), 48000).join(" ");
        assert!(a.contains("-use_wallclock_as_timestamps 1 -f alsa -sample_rate 48000 -i plughw:CARD=Yeti,DEV=0"));
        assert!(a.contains("aresample=48000:async=1000"));
        assert!(a.contains("pcm_s24le"));
    }

    #[test]
    fn stems() {
        assert_eq!(file_stem(0, "Microfono (Yeti)"), "01 Microfono _Yeti_");
    }
}
