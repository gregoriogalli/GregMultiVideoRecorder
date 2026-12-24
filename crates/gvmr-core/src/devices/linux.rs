//! Linux: microfoni da ALSA e posizione USB da sysfs.

use std::path::{Path, PathBuf};

use crate::{AudioFormat, InputSpec, Result, Source, SourceKind, UsbLocation};

/// Da un percorso sysfs di dispositivo (es. `/sys/class/video4linux/video0/device`)
/// ricava controller, bus, porte e velocita.
pub fn usb_location(sys_device: &Path) -> Option<UsbLocation> {
    let real = std::fs::canonicalize(sys_device).ok()?;
    parse_sysfs_path(&real, |p| std::fs::read_to_string(p).ok())
}

/// Esempio: `/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/1-2.3:1.0`
/// -> controller `0000:00:14.0`, bus `usb1`, porte `2.3`.
pub fn parse_sysfs_path(real: &Path, read: impl Fn(&Path) -> Option<String>) -> Option<UsbLocation> {
    let parts: Vec<&str> = real.iter().filter_map(|c| c.to_str()).collect();
    let bus_pos = parts.iter().position(|p| p.starts_with("usb") && p[3..].parse::<u32>().is_ok())?;
    let controller = if bus_pos > 0 { parts[bus_pos - 1].to_string() } else { String::new() };
    let bus = parts[bus_pos].to_string();
    // L'ultimo componente "N-a.b.c" senza ":" e il dispositivo USB.
    let dev_pos = parts.iter().rposition(|p| p.contains('-') && !p.contains(':') && p.split('-').next().is_some_and(|n| n.parse::<u32>().is_ok()))?;
    let port_path = parts[dev_pos].split_once('-')?.1.to_string();
    let dev_dir: PathBuf = parts[..=dev_pos].iter().collect::<PathBuf>();
    let speed_mbps = read(&Path::new("/").join(&dev_dir).join("speed"))
        .and_then(|s| s.trim().parse::<f32>().ok())
        .map(|s| s as u32);
    Some(UsbLocation { controller, bus, port_path, speed_mbps })
}

/// Ingressi di registrazione da `/proc/asound/pcm`.
pub fn list_audio() -> Result<Vec<Source>> {
    let pcm = std::fs::read_to_string("/proc/asound/pcm").unwrap_or_default();
    let mut out = Vec::new();
    for (card, dev, name) in parse_pcm(&pcm) {
        let card_id = std::fs::read_to_string(format!("/proc/asound/card{card}/id"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| card.to_string());
        let long = std::fs::read_to_string(format!("/proc/asound/card{card}/usbid")).ok();
        let (vendor_id, product_id) = long
            .as_deref()
            .and_then(|s| s.trim().split_once(':'))
            .map(|(v, p)| (u16::from_str_radix(v, 16).ok(), u16::from_str_radix(p, 16).ok()))
            .unwrap_or((None, None));
        out.push(Source {
            id: format!("alsa:{card_id}:{dev}"),
            kind: SourceKind::Audio,
            name,
            vendor_id,
            product_id,
            // plughw converte formato e frequenza se il microfono non da 48 kHz.
            input: InputSpec { format: "alsa".into(), device: format!("plughw:CARD={card_id},DEV={dev}"), device_number: 0 },
            usb: usb_location(Path::new(&format!("/sys/class/sound/card{card}/device"))),
            modes: vec![],
            audio: Some(AudioFormat { sample_rate: 48_000, channels: 2 }),
            key: String::new(),
            position_key: None,
            nickname: None,
        });
    }
    Ok(out)
}

/// Righe come `01-00: USB Audio : USB Audio : capture 1` -> (1, 0, "USB Audio").
pub fn parse_pcm(text: &str) -> Vec<(u32, u32, String)> {
    text.lines()
        .filter(|l| l.contains("capture"))
        .filter_map(|l| {
            let (ids, rest) = l.split_once(':')?;
            let (c, d) = ids.trim().split_once('-')?;
            let name = rest.split(':').next()?.trim().to_string();
            Some((c.parse().ok()?, d.parse().ok()?, name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sysfs_path() {
        let p = Path::new("/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/1-2.3:1.0");
        let loc = parse_sysfs_path(p, |f| (f == Path::new("/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2.3/speed")).then(|| "480\n".into())).unwrap();
        assert_eq!(loc.controller, "0000:00:14.0");
        assert_eq!(loc.bus, "usb1");
        assert_eq!(loc.port_path, "2.3");
        assert_eq!(loc.speed_mbps, Some(480));
        assert_eq!(loc.hub_depth(), 1);
    }

    #[test]
    fn pcm() {
        let t = "00-00: ALC257 Analog : ALC257 Analog : playback 1 : capture 1\n00-03: HDMI 0 : HDMI 0 : playback 1\n02-00: USB Audio : USB Audio : capture 1\n";
        assert_eq!(parse_pcm(t), vec![(0, 0, "ALC257 Analog".into()), (2, 0, "USB Audio".into())]);
    }
}
