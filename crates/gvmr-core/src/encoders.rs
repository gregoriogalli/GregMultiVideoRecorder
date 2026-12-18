//! Codifica video: copia diretta o encoder hardware della scheda video.

use serde::{Deserialize, Serialize};

use crate::{ffmpeg, Result};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum VideoCodec {
    /// Salva lo stream della camera cosi com'e (MJPEG o H.264): zero CPU,
    /// qualita piena, file grandi in MJPEG. Il default per molte camere.
    Copy,
    /// Un encoder di FFmpeg, es. `h264_videotoolbox`, `h264_nvenc`.
    Encoder(String),
}

/// Encoder hardware da provare, in ordine di preferenza per sistema.
pub fn candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["hevc_videotoolbox", "h264_videotoolbox"]
    } else if cfg!(target_os = "windows") {
        &["h264_nvenc", "hevc_nvenc", "h264_qsv", "hevc_qsv", "h264_amf", "hevc_amf", "h264_mf", "hevc_mf"]
    } else {
        &["h264_nvenc", "hevc_nvenc", "h264_vaapi", "hevc_vaapi", "h264_qsv", "hevc_qsv"]
    }
}

/// Encoder software di riserva presenti nelle build LGPL di FFmpeg.
pub const SOFTWARE_FALLBACK: &[&str] = &["libopenh264", "mpeg4"];

/// Opzioni da aggiungere per un encoder (qualita costante dove possibile).
pub fn encoder_args(name: &str) -> Vec<String> {
    let a: &[&str] = match name {
        n if n.ends_with("_videotoolbox") => &["-q:v", "65", "-realtime", "1", "-allow_sw", "0"],
        n if n.ends_with("_nvenc") => &["-preset", "p4", "-rc", "vbr", "-cq", "21", "-b:v", "0"],
        n if n.ends_with("_qsv") => &["-global_quality", "22", "-look_ahead", "0"],
        n if n.ends_with("_amf") => &["-quality", "balanced", "-rc", "cqp", "-qp_i", "21", "-qp_p", "23"],
        n if n.ends_with("_mf") => &["-hw_encoding", "1", "-rate_control", "quality", "-quality", "70"],
        n if n.ends_with("_vaapi") => &["-qp", "22"],
        "libopenh264" => &["-b:v", "12M"],
        "mpeg4" => &["-q:v", "3"],
        _ => &[],
    };
    a.iter().map(|s| s.to_string()).collect()
}

/// Opzioni prima dell'ingresso e filtro necessari: gli encoder vogliono
/// 4:2:0, mentre MJPEG decodificato e 4:2:2; VAAPI vuole i frame in GPU.
pub fn hw_setup(name: &str) -> (Vec<String>, String) {
    if name.ends_with("_vaapi") {
        (vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()], "format=nv12,hwupload".into())
    } else if name.ends_with("_qsv") {
        (vec![], "format=nv12".into())
    } else {
        (vec![], "format=yuv420p".into())
    }
}

/// Nomi degli encoder video compilati in questo FFmpeg.
pub fn compiled() -> Result<Vec<String>> {
    let text = ffmpeg::run_collect(&["-encoders"])?;
    Ok(parse_encoders(&text))
}

pub fn parse_encoders(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let mut parts = l.split_whitespace();
            let flags = parts.next()?;
            let name = parts.next()?;
            (flags.len() == 6 && flags.starts_with('V') && name != "=").then(|| name.to_string())
        })
        .collect()
}

/// Prova davvero l'encoder su pochi fotogrammi: un encoder compilato non e
/// detto che funzioni (scheda video o driver assenti).
pub fn works(name: &str) -> bool {
    let (pre, filter) = hw_setup(name);
    let mut args: Vec<String> = pre;
    args.extend(
        ["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=0.2"]
            .iter()
            .map(|s| s.to_string()),
    );
    args.extend(["-vf".into(), filter]);
    args.extend(["-c:v".into(), name.into()]);
    args.extend(encoder_args(name));
    args.extend(["-f".into(), "null".into(), "-".into()]);
    match ffmpeg::command() {
        Ok(mut cmd) => cmd
            .args(&args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// Encoder utilizzabili su questa macchina: prima gli hardware funzionanti,
/// poi i software di riserva.
pub fn available() -> Result<Vec<String>> {
    let compiled = compiled()?;
    let mut out: Vec<String> = candidates()
        .iter()
        .filter(|c| compiled.iter().any(|n| n == *c))
        .filter(|c| works(c))
        .map(|c| c.to_string())
        .collect();
    out.extend(SOFTWARE_FALLBACK.iter().filter(|c| compiled.iter().any(|n| n == *c)).map(|c| c.to_string()));
    Ok(out)
}

pub fn is_hardware(name: &str) -> bool {
    ["_videotoolbox", "_nvenc", "_qsv", "_amf", "_mf", "_vaapi"].iter().any(|s| name.ends_with(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_encoder_list() {
        let text = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n V....D libopenh264          OpenH264 H.264\n V....D h264_nvenc           NVIDIA NVENC H.264 encoder\n A....D aac                  AAC\n";
        assert_eq!(parse_encoders(text), vec!["libopenh264", "h264_nvenc"]);
    }

    #[test]
    fn hardware_names() {
        assert!(is_hardware("h264_videotoolbox"));
        assert!(!is_hardware("libopenh264"));
    }
}
