//! Elenco delle sorgenti: camere (da gregcam-core, cosi gli id coincidono con
//! quelli dei profili di GregCam) e ingressi audio.

pub mod ioreg;
pub mod winmodes;
pub mod winusb;
#[cfg(target_os = "linux")]
mod linux;
mod listing;
mod identity;

pub use listing::{parse_avfoundation, parse_dshow, ListedDevice};

use crate::{InputSpec, Result, Source, SourceKind};

/// Camere e microfoni collegati, con modi video e posizione USB se nota.
pub fn list_sources() -> Result<Vec<Source>> {
    let mut out = list_cameras()?;
    out.extend(list_audio()?);
    if std::env::var("GVMR_DEMO").is_ok_and(|v| v == "1") {
        out.extend(demo_sources());
    }
    identity::assign(&mut out);
    Ok(out)
}

/// Sorgenti finte generate da FFmpeg (`GVMR_DEMO=1`): provano tutta la catena
/// senza camere, anche in CI.
pub fn demo_sources() -> Vec<Source> {
    let usb = |bus: &str, port: &str| {
        Some(crate::UsbLocation { controller: "demo".into(), bus: bus.into(), port_path: port.into(), speed_mbps: Some(480) })
    };
    let video = |id: &str, name: &str, color: &str, bus: &str, port: &str| Source {
        id: id.into(),
        kind: SourceKind::Video,
        name: name.into(),
        vendor_id: None,
        product_id: None,
        input: InputSpec { format: "lavfi".into(), device: format!("testsrc2=s=1280x720:r=30,hue=h={color},realtime,settb=1/1000000"), device_number: 0 },
        usb: usb(bus, port),
        modes: vec![crate::VideoMode { width: 1280, height: 720, fps: Some(30.0), format: "YUYV".into() }],
        audio: None,
        key: String::new(),
        position_key: None,
        nickname: None,
    };
    vec![
        video("demo:cam1", "Camera dimostrativa 1", "0", "demo-usb1", "1"),
        video("demo:cam2", "Camera dimostrativa 2", "120", "demo-usb1", "2.1"),
        Source {
            id: "demo:mic1".into(),
            kind: SourceKind::Audio,
            name: "Microfono dimostrativo".into(),
            vendor_id: None,
            product_id: None,
            input: InputSpec { format: "lavfi".into(), device: "sine=frequency=440:sample_rate=48000,arealtime,asettb=1/1000000".into(), device_number: 0 },
            usb: usb("demo-usb2", "1"),
            modes: vec![],
            audio: None,
            key: String::new(),
            position_key: None,
            nickname: None,
        },
    ]
}

pub fn list_cameras() -> Result<Vec<Source>> {
    let cams = gregcam_core::list_cameras()?;
    let listed = ffmpeg_listing(SourceKind::Video);
    let usb_tree = mac_usb_tree();
    let mut out = Vec::new();
    for (i, cam) in cams.iter().enumerate() {
        let mut modes = usb_modes(&cam.id);
        let Some(input) = video_input(cam, i, &cams, &listed) else { continue };
        if input.format == "avfoundation" {
            if let Some(m) = avfoundation_modes(&input.device, &modes) {
                modes = m;
            }
        }
        out.push(Source {
            id: cam.id.clone(),
            kind: SourceKind::Video,
            name: cam.name.clone(),
            vendor_id: cam.vendor_id,
            product_id: cam.product_id,
            // Con lo stesso seriale l'id si ripete: la n-esima camera e l'n-esimo dispositivo USB.
            usb: usb_location(&cam.id, cams[..i].iter().filter(|c| c.id == cam.id).count(), &usb_tree),
            input,
            modes,
            audio: None,
            key: String::new(),
            position_key: None,
            nickname: None,
        });
    }
    if cfg!(target_os = "macos") {
        out.extend(unmatched_avfoundation(&listed, &out, &usb_tree));
    }
    Ok(out)
}

/// Modalita dichiarate dalla camera, una volta sola ciascuna. Su Windows gregcam-core
/// da solo la frequenza predefinita di ogni formato: le altre le legge `winmodes`.
fn usb_modes(camera_id: &str) -> Vec<crate::VideoMode> {
    #[cfg(target_os = "windows")]
    if let Some(modes) = winmodes::video_modes(camera_id) {
        return modes;
    }
    winmodes::dedup(gregcam_core::video_modes(camera_id).unwrap_or_default())
}

/// Camere che macOS vede ma GregCam no (il nome USB e diverso da quello di
/// AVFoundation, o la camera non espone i controlli UVC): si registrano lo
/// stesso, senza controlli ne posizione USB.
fn unmatched_avfoundation(listed: &[ListedDevice], found: &[Source], usb_tree: &[ioreg::IoregDevice]) -> Vec<Source> {
    listed
        .iter()
        .filter(|d| d.kind == SourceKind::Video)
        .filter(|d| !found.iter().any(|s| s.input.device == avf_video_device(d, listed)))
        .map(|d| {
            let device = avf_video_device(d, listed);
            Source {
                id: format!("avf:{}", d.name),
                kind: SourceKind::Video,
                name: d.name.clone(),
                vendor_id: None,
                product_id: None,
                // Il nome USB puo essere piu lungo ("Depstech webcam mic" per "Depstech webcam").
                usb: usb_tree
                    .iter()
                    .filter(|u| !u.controller && !u.name.is_empty())
                    .filter(|u| u.name == d.name || u.name.starts_with(&d.name))
                    .nth(rank(d, listed) as usize)
                    .and_then(|u| ioreg::location_of(u, usb_tree)),
                modes: avfoundation_modes(&device, &[]).unwrap_or_default(),
                input: InputSpec { format: "avfoundation".into(), device, device_number: rank(d, listed) },
                audio: None,
                key: String::new(),
                position_key: None,
                nickname: None,
            }
        })
        .collect()
}

/// Un nome che compare una volta sola tra i dispositivi dello stesso tipo e senza ":".
/// FFmpeg legge come indice un nome che inizia con una cifra ("12MP U3 Camera" -> 12)
/// e confronta solo l'inizio del nome: in quei casi si usa l'indice.
fn avf_unique(d: &ListedDevice, listed: &[ListedDevice]) -> bool {
    !d.name.contains(':')
        && !d.name.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c.is_whitespace())
        && listed.iter().filter(|x| x.kind == d.kind && x.name.starts_with(&d.name)).count() == 1
}

/// Quanti dispositivi con lo stesso nome vengono prima di questo nell'elenco.
#[allow(dead_code)]
fn rank(d: &ListedDevice, listed: &[ListedDevice]) -> u32 {
    listed.iter().filter(|x| x.kind == d.kind && x.name == d.name && x.index < d.index).count() as u32
}

/// Camera di AVFoundation per FFmpeg: per nome quando e univoco, perche l'ordine
/// dei dispositivi puo cambiare tra un processo e l'altro (su MacGreg la FaceTime
/// e passata dall'indice 1 allo 0), altrimenti per indice.
#[allow(dead_code)]
fn avf_video_device(d: &ListedDevice, listed: &[ListedDevice]) -> String {
    if avf_unique(d, listed) { format!("{}:none", d.name) } else { format!("{}:none", d.index) }
}

/// Su Mac la camera si apre solo nelle modalita che AVFoundation espone, spesso
/// meno di quelle dichiarate via USB (una 12 MP puo fermarsi a 1920x1080).
/// Le chiediamo a FFmpeg con una modalita impossibile: risponde con l'elenco vero.
/// Il formato sul filo resta quello USB della stessa misura, per la stima di banda.
fn avfoundation_modes(device: &str, usb_modes: &[crate::VideoMode]) -> Option<Vec<crate::VideoMode>> {
    let text = crate::ffmpeg::run_collect(&[
        "-hide_banner", "-f", "avfoundation", "-video_size", "1x1", "-framerate", "1", "-i", device,
    ])
    .ok()?;
    let found = listing::parse_avfoundation_modes(&text);
    if found.is_empty() {
        return None;
    }
    let any_compressed = usb_modes.iter().any(|m| crate::usb::is_compressed(&m.format));
    Some(
        found
            .into_iter()
            .map(|(width, height, fps)| {
                let same = || usb_modes.iter().filter(|m| m.width == width && m.height == height);
                let format = same()
                    .find(|m| crate::usb::is_compressed(&m.format))
                    .or_else(|| same().next())
                    .map(|m| m.format.clone())
                    .unwrap_or_else(|| if any_compressed { "MJPG".into() } else { "YUYV".into() });
                crate::VideoMode { width, height, fps: Some(fps), format }
            })
            .collect(),
    )
}

pub fn list_audio() -> Result<Vec<Source>> {
    #[cfg(target_os = "linux")]
    {
        linux::list_audio()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let format = if cfg!(target_os = "macos") { "avfoundation" } else { "dshow" };
        #[cfg(not(target_os = "windows"))]
        let usb_tree = mac_usb_tree();
        #[cfg(target_os = "windows")]
        let win_usb = winusb::usb_devices();
        let listed = ffmpeg_listing(SourceKind::Audio);
        Ok(listed
            .iter()
            .map(|d| Source {
                // Un microfono USB si riconosce dal nome del prodotto:
                // "Microfono (Insta360 X4)" contiene "Insta360 X4".
                #[cfg(target_os = "windows")]
                usb: win_usb
                    .iter()
                    .filter(|u| u.name.len() >= 3)
                    .find(|u| d.name.contains(&u.name))
                    .and_then(|u| u.location.clone()),
                #[cfg(not(target_os = "windows"))]
                usb: usb_tree
                    .iter()
                    .filter(|u| !u.controller && !u.name.is_empty())
                    .find(|u| d.name.contains(&u.name) || u.name.contains(&d.name))
                    .and_then(|u| ioreg::location_of(u, &usb_tree)),
                id: format!("audio:{}", d.alt_name.clone().unwrap_or_else(|| d.name.clone())),
                kind: SourceKind::Audio,
                name: d.name.clone(),
                vendor_id: None,
                product_id: None,
                input: InputSpec {
                    format: format.into(),
                    device: if format == "avfoundation" {
                        // Per nome: l'ordine dei dispositivi di AVFoundation puo cambiare tra un avvio e l'altro.
                        if avf_unique(d, &listed) { format!(":{}", d.name) } else { format!(":{}", d.index) }
                    } else {
                        d.alt_name.clone().unwrap_or(d.name.clone())
                    },
                    // Per dshow no: il nome alternativo e gia univoco.
                    device_number: if format == "avfoundation" { rank(d, &listed) } else { 0 },
                },
                modes: vec![],
                audio: None,
                key: String::new(),
                position_key: None,
                nickname: None,
            })
            .collect())
    }
}

/// Indice AVFoundation da usare adesso per una sorgente aperta per indice.
/// L'ordine dei dispositivi cambia tra un processo FFmpeg e l'altro: un indice
/// letto all'avvio puo indicare un'altra camera quando la si riapre (per esempio
/// ingrandendo l'anteprima). Restituisce il dispositivo per `-i` aggiornato.
pub fn current_avf_device(source: &Source) -> Option<String> {
    if source.input.format != "avfoundation" || !by_index(&source.input.device) {
        return None;
    }
    let listed = ffmpeg_listing(source.kind);
    refresh_avf_index(&source.input.device, &source.name, source.input.device_number, &listed)
}

fn by_index(device: &str) -> bool {
    let i = device.strip_suffix(":none").or_else(|| device.strip_prefix(':')).unwrap_or("");
    !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit())
}

fn refresh_avf_index(device: &str, name: &str, rank: u32, listed: &[ListedDevice]) -> Option<String> {
    let (video, idx) = match device.split_once(':') {
        Some((i, "none")) => (true, i),
        Some(("", i)) => (false, i),
        _ => return None,
    };
    idx.parse::<u32>().ok()?;
    // Con due camere dallo stesso nome si conserva il loro ordine: gli indici
    // si spostano quando compare o sparisce un altro dispositivo.
    let d = listed.iter().filter(|d| d.name == name).nth(rank as usize)?;
    Some(if video { format!("{}:none", d.index) } else { format!(":{}", d.index) })
}

/// Dispositivi come li vede FFmpeg (serve su Windows e Mac per i nomi giusti).
fn ffmpeg_listing(kind: SourceKind) -> Vec<ListedDevice> {
    let text = if cfg!(target_os = "windows") {
        crate::ffmpeg::run_collect(&["-list_devices", "true", "-f", "dshow", "-i", "dummy"]).map(|t| parse_dshow(&t))
    } else if cfg!(target_os = "macos") {
        crate::ffmpeg::run_collect(&["-f", "avfoundation", "-list_devices", "true", "-i", ""]).map(|t| parse_avfoundation(&t))
    } else {
        Ok(vec![])
    };
    text.unwrap_or_default().into_iter().filter(|d| d.kind == kind).collect()
}

#[allow(unused_variables)]
fn video_input(
    cam: &gregcam_core::CameraInfo,
    index: usize,
    all: &[gregcam_core::CameraInfo],
    listed: &[ListedDevice],
) -> Option<InputSpec> {
    #[cfg(target_os = "linux")]
    {
        let dev = std::fs::canonicalize(&cam.id).ok()?;
        Some(InputSpec { format: "v4l2".into(), device: dev.display().to_string(), device_number: 0 })
    }
    #[cfg(target_os = "windows")]
    {
        // GregCam usa il DevicePath come id; FFmpeg lo accetta come "nome alternativo".
        let id = cam.id.to_ascii_lowercase();
        if let Some(d) = listed.iter().find(|d| d.alt_name.as_deref().is_some_and(|a| a.to_ascii_lowercase().ends_with(&id))) {
            return Some(InputSpec { format: "dshow".into(), device: d.alt_name.clone()?, device_number: 0 });
        }
        let same_before = all[..index].iter().filter(|c| c.name == cam.name).count() as u32;
        Some(InputSpec { format: "dshow".into(), device: cam.name.clone(), device_number: same_before })
    }
    #[cfg(target_os = "macos")]
    {
        // Stesso nome: si abbinano nell'ordine in cui compaiono.
        let same_before = all[..index].iter().filter(|c| c.name == cam.name).count();
        let d = listed.iter().filter(|d| d.name == cam.name).nth(same_before)?;
        Some(InputSpec { format: "avfoundation".into(), device: avf_video_device(d, listed), device_number: rank(d, listed) })
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

/// Albero USB del Mac (vuoto sugli altri sistemi).
fn mac_usb_tree() -> Vec<ioreg::IoregDevice> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    std::process::Command::new("ioreg")
        .args(["-p", "IOUSB", "-l", "-w0"])
        .output()
        .map(|o| ioreg::parse(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

#[allow(unused_variables)]
fn usb_location(camera_id: &str, nth: usize, mac_tree: &[ioreg::IoregDevice]) -> Option<crate::UsbLocation> {
    #[cfg(target_os = "linux")]
    {
        let dev = std::fs::canonicalize(camera_id).ok()?;
        let name = dev.file_name()?.to_str()?.to_string();
        linux::usb_location(&std::path::Path::new("/sys/class/video4linux").join(name).join("device"))
    }
    #[cfg(target_os = "macos")]
    {
        ioreg::find_camera(camera_id, nth, mac_tree).and_then(|d| ioreg::location_of(d, mac_tree))
    }
    #[cfg(target_os = "windows")]
    {
        winusb::camera_location(camera_id)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

#[cfg(test)]
mod avf_tests {
    use super::*;

    fn dev(name: &str, index: u32) -> ListedDevice {
        ListedDevice { kind: SourceKind::Video, name: name.into(), alt_name: None, index }
    }

    #[test]
    fn index_follows_the_name() {
        let now = [dev("Depstech webcam", 0), dev("12MP U3 Camera", 1), dev("FaceTime", 2)];
        assert_eq!(refresh_avf_index("0:none", "12MP U3 Camera", 0, &now).as_deref(), Some("1:none"));
        assert_eq!(refresh_avf_index(":3", "12MP U3 Camera", 0, &now).as_deref(), Some(":1"));
        assert_eq!(refresh_avf_index("Depstech webcam:none", "Depstech webcam", 0, &now), None);
        assert_eq!(refresh_avf_index("0:none", "Assente", 0, &now), None);
    }

    #[test]
    fn twins_keep_their_order() {
        let before = [dev("WEB CAM", 0), dev("WEB CAM", 1)];
        assert_eq!((rank(&before[0], &before), rank(&before[1], &before)), (0, 1));
        // Compare la FaceTime in testa: ogni gemella segue il proprio indice.
        let now = [dev("FaceTime", 0), dev("WEB CAM", 1), dev("WEB CAM", 2)];
        assert_eq!(refresh_avf_index("0:none", "WEB CAM", 0, &now).as_deref(), Some("1:none"));
        assert_eq!(refresh_avf_index("1:none", "WEB CAM", 1, &now).as_deref(), Some("2:none"));
    }
}
