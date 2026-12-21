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

/// Modalita che AVFoundation accetta davvero per una camera, lette dall'errore
/// che FFmpeg stampa quando gli si chiede una modalita impossibile:
/// "  1920x1080@[15.000000 30.000000]fps" (intervallo continuo) o
/// "  1280x720@[60.000240 60.000240]fps" (frequenza fissa, una riga per frequenza).
/// Restituisce (larghezza, altezza, fps) una volta per ogni frequenza massima distinta.
/// Su Mac sono spesso diverse da quelle dichiarate dalla camera via USB.
pub fn parse_avfoundation_modes(text: &str) -> Vec<(u32, u32, f32)> {
    // Righe in blocchi, un blocco per formato di AVFoundation: dentro un blocco le
    // frequenze scendono, quindi una frequenza che sale (o un'altra misura) apre un blocco nuovo.
    let mut blocks: Vec<(u32, u32, Vec<f32>)> = Vec::new();
    for line in text.lines() {
        let l = strip_prefix(line);
        let Some((size, rest)) = l.split_once("@[") else { continue };
        let Some((w, h)) = size.trim().split_once('x') else { continue };
        let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) else { continue };
        let Some(range) = rest.split(']').next() else { continue };
        let Some(max) = range.split_whitespace().filter_map(|v| v.parse::<f32>().ok()).reduce(f32::max) else { continue };
        match blocks.last_mut() {
            Some(b) if b.0 == w && b.1 == h && b.2.last().is_some_and(|&p| max < p - 0.01) => b.2.push(max),
            _ => blocks.push((w, h, vec![max])),
        }
    }
    // FFmpeg (7.1, configure_video_device) usa l'ULTIMO formato con quella misura: una
    // frequenza che esiste solo in un formato precedente fa fallire l'apertura.
    // Si offrono quindi solo le frequenze dell'ultimo blocco di ogni misura.
    let mut out: Vec<(u32, u32, f32)> = Vec::new();
    for (i, (w, h, rates)) in blocks.iter().enumerate() {
        if blocks[i + 1..].iter().any(|b| b.0 == *w && b.1 == *h) {
            continue;
        }
        for &r in rates {
            if !out.iter().any(|m| m.0 == *w && m.1 == *h && (m.2 - r).abs() < 0.01) {
                out.push((*w, *h, r));
            }
        }
    }
    out
}

#[cfg(test)]
mod avf_mode_tests {
    use super::*;

    #[test]
    fn reads_supported_modes() {
        let text = "[avfoundation @ 0x759b020000] Selected framerate (60.000000) is not supported by the device.
[avfoundation @ 0x759b020000] Supported modes:
[avfoundation @ 0x759b020000]   1920x1080@[15.000000 30.000000]fps
[avfoundation @ 0x759b020000]   1280x720@[15.000000 30.000000]fps
[avfoundation @ 0x759b020000]   640x480@[15.000000 30.000000]fps
[in#0 @ 0x759ac10000] Error opening input: Input/output error";
        assert_eq!(parse_avfoundation_modes(text), vec![(1920, 1080, 30.0), (1280, 720, 30.0), (640, 480, 30.0)]);
        // 12MP U3 Camera su MacGreg: frequenze fisse, ripetute per due formati.
        let fixed = "[avfoundation @ 0x77a4c20000]   1280x720@[120.000480 120.000480]fps
[avfoundation @ 0x77a4c20000]   1280x720@[30.000030 30.000030]fps
[avfoundation @ 0x77a4c20000]   1280x720@[120.000480 120.000480]fps
[avfoundation @ 0x77a4c20000]   3840x2160@[30.000030 30.000030]fps";
        let m = parse_avfoundation_modes(fixed);
        assert_eq!(m.len(), 2);
        // Il secondo blocco di 1280x720 (solo 120) e l'ultimo: FFmpeg usera quello.
        assert_eq!(m[0], (1280, 720, 120.00048));
        // 3264x2448 su MacGreg: il 30 c'e solo nel primo formato, quindi non si offre.
        let big = "  3264x2448@[30.000030 30.000030]fps
  3264x2448@[25.000000 25.000000]fps
  3264x2448@[20.000000 20.000000]fps
  3264x2448@[15.000015 15.000015]fps
  3264x2448@[20.000000 20.000000]fps
  3264x2448@[15.000015 15.000015]fps";
        let rates: Vec<u32> = parse_avfoundation_modes(big).iter().map(|m| m.2.round() as u32).collect();
        assert_eq!(rates, vec![20, 15]);
    }
}
