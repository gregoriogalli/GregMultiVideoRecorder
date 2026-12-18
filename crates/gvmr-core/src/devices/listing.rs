//! Lettura delle liste di dispositivi che stampa FFmpeg (dshow e avfoundation).

use crate::SourceKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedDevice {
    pub kind: SourceKind,
    pub name: String,
    /// dshow: "@device_pnp_..." univoco anche con nomi uguali.
    pub alt_name: Option<String>,
    /// avfoundation: indice da usare in `-i`.
    pub index: u32,
}

/// Togli il prefisso "[dshow @ 0x...]" o "[in#0 @ ...]".
fn strip_prefix(line: &str) -> &str {
    let l = line.trim();
    if l.starts_with('[') {
        if let Some(end) = l.find(']') {
            return l[end + 1..].trim();
        }
    }
    l
}

pub fn parse_dshow(text: &str) -> Vec<ListedDevice> {
    let mut out: Vec<ListedDevice> = Vec::new();
    let mut section: Option<SourceKind> = None; // formato vecchio a sezioni
    for line in text.lines() {
        let l = strip_prefix(line);
        if l.starts_with("DirectShow video devices") {
            section = Some(SourceKind::Video);
            continue;
        }
        if l.starts_with("DirectShow audio devices") {
            section = Some(SourceKind::Audio);
            continue;
        }
        if let Some(rest) = l.strip_prefix("Alternative name") {
            let alt = rest.trim().trim_matches('"').to_string();
            if let Some(last) = out.last_mut() {
                last.alt_name = Some(alt);
            }
            continue;
        }
        if !l.starts_with('"') {
            continue;
        }
        let Some(end) = l[1..].find('"') else { continue };
        let name = l[1..1 + end].to_string();
        let tail = &l[2 + end..];
        let kind = if tail.contains("(video)") {
            Some(SourceKind::Video)
        } else if tail.contains("(audio)") {
            Some(SourceKind::Audio)
        } else if tail.contains("(none)") {
            None
        } else {
            section
        };
        let Some(kind) = kind else { continue };
        let index = out.iter().filter(|d| d.kind == kind).count() as u32;
        out.push(ListedDevice { kind, name, alt_name: None, index });
    }
    out
}

pub fn parse_avfoundation(text: &str) -> Vec<ListedDevice> {
    let mut out = Vec::new();
    let mut section = None;
    for line in text.lines() {
        let l = strip_prefix(line);
        if l.starts_with("AVFoundation video devices") {
            section = Some(SourceKind::Video);
            continue;
        }
        if l.starts_with("AVFoundation audio devices") {
            section = Some(SourceKind::Audio);
            continue;
        }
        let (Some(kind), Some(rest)) = (section, l.strip_prefix('[')) else { continue };
        let Some(end) = rest.find(']') else { continue };
        let Ok(index) = rest[..end].parse::<u32>() else { continue };
        let name = rest[end + 1..].trim().to_string();
        // Le "Capture screen" non sono camere.
        if kind == SourceKind::Video && name.starts_with("Capture screen") {
            continue;
        }
        out.push(ListedDevice { kind, name, alt_name: None, index });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dshow_new_format() {
        let t = r#"[dshow @ 000001] "Elgato Facecam" (video)
[dshow @ 000001]   Alternative name "@device_pnp_\\?\usb#vid_0fd9&pid_0078&mi_00#7&1#{65e8773d}\global"
[dshow @ 000001] "WEB CAM" (video)
[dshow @ 000001]   Alternative name "@device_pnp_\\?\usb#vid_1b3f&pid_1147"
[dshow @ 000001] "Microfono (Yeti)" (audio)
[dshow @ 000001]   Alternative name "@device_cm_{33D9A762}\wave_{ABC}"
dummy: Immediate exit requested"#;
        let d = parse_dshow(t);
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].name, "Elgato Facecam");
        assert!(d[0].alt_name.as_deref().unwrap().starts_with("@device_pnp_"));
        assert_eq!(d[2].kind, SourceKind::Audio);
        assert_eq!(d[2].index, 0);
    }

    #[test]
    fn dshow_old_format() {
        let t = "[dshow @ 0] DirectShow video devices (some may be both video and audio devices)\n[dshow @ 0]  \"Cam\"\n[dshow @ 0] DirectShow audio devices\n[dshow @ 0]  \"Mic\"\n";
        let d = parse_dshow(t);
        assert_eq!(d.iter().map(|x| x.kind).collect::<Vec<_>>(), vec![SourceKind::Video, SourceKind::Audio]);
    }

    #[test]
    fn avfoundation() {
        let t = "[AVFoundation indev @ 0x1] AVFoundation video devices:\n[AVFoundation indev @ 0x1] [0] Elgato Facecam\n[AVFoundation indev @ 0x1] [1] Capture screen 0\n[AVFoundation indev @ 0x1] AVFoundation audio devices:\n[AVFoundation indev @ 0x1] [0] Yeti Stereo Microphone\n[AVFoundation indev @ 0x1] [1] MacBook Pro Microphone\n";
        let d = parse_avfoundation(t);
        assert_eq!(d.len(), 3);
        assert_eq!(d[2].name, "MacBook Pro Microphone");
        assert_eq!(d[2].index, 1);
    }
}
