//! Id unici e chiavi stabili delle sorgenti.
//!
//! Molte webcam economiche hanno tutte lo stesso seriale ("SN0001") o nessuno: due
//! camere gemelle ricevono allora lo stesso id (Mac) o si scambiano il collegamento
//! in /dev/v4l/by-id a ogni riavvio (Linux). Le distingue solo la porta USB.
//! Su Windows l'id e il DevicePath, gia diverso per ogni camera.

use crate::{Source, SourceKind};

/// Riempie `key` e `position_key` e rende unici gli id ripetuti (il secondo diventa "id#2").
pub fn assign(sources: &mut [Source]) {
    let ids: Vec<String> = sources.iter().map(|s| s.id.clone()).collect();
    let positions: Vec<Option<String>> = sources.iter().map(position_key).collect();
    let twins: Vec<bool> = (0..sources.len()).map(|i| is_twin(i, sources)).collect();
    for (i, s) in sources.iter_mut().enumerate() {
        let before = ids[..i].iter().filter(|id| **id == ids[i]).count();
        if before > 0 {
            s.id = format!("{}#{}", ids[i], before + 1);
        }
        let unique = positions.iter().filter(|p| **p == positions[i]).count() == 1;
        s.position_key = positions[i].clone().filter(|_| unique);
        s.key = s.position_key.clone().filter(|_| twins[i]).unwrap_or_else(|| s.id.clone());
    }
}

fn position_key(s: &Source) -> Option<String> {
    if s.kind != SourceKind::Video {
        return None;
    }
    let usb = s.usb.as_ref()?;
    let model = match (s.vendor_id, s.product_id) {
        (Some(v), Some(p)) => format!("{v:04x}:{p:04x}"),
        _ => s.name.clone(),
    };
    Some(format!("pos:{model}@{}", usb.stable_position()))
}

/// Una camera che l'id da solo non distingue in modo affidabile da un'altra.
fn is_twin(i: usize, all: &[Source]) -> bool {
    let s = &all[i];
    let no_link = |x: &Source| x.id.starts_with("/dev/video");
    s.kind == SourceKind::Video
        && (no_link(s)
            || all.iter().enumerate().any(|(j, o)| {
                let same_model = s.vendor_id.is_some() && (o.vendor_id, o.product_id) == (s.vendor_id, s.product_id);
                j != i && o.kind == SourceKind::Video && (o.id == s.id || (same_model && no_link(o)))
            }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputSpec, UsbLocation};

    fn cam(id: &str, bus: &str, port: &str) -> Source {
        Source {
            id: id.into(),
            kind: SourceKind::Video,
            name: "WEB CAM".into(),
            vendor_id: Some(0x1b3f),
            product_id: Some(0x1147),
            input: InputSpec { format: "x".into(), device: "x".into(), device_number: 0 },
            usb: Some(UsbLocation { controller: "0000:00:14.0".into(), bus: bus.into(), port_path: port.into(), speed_mbps: Some(480) }),
            modes: vec![],
            audio: None,
            key: String::new(),
            position_key: None,
            nickname: None,
        }
    }

    #[test]
    fn distinct_serials_use_the_id() {
        let mut s = [cam("usb:1b3f:1147:A", "01-hs", "1"), cam("usb:1b3f:1147:B", "01-hs", "2")];
        assign(&mut s);
        assert_eq!(s[0].key, "usb:1b3f:1147:A");
        assert_eq!(s[1].key, "usb:1b3f:1147:B");
    }

    #[test]
    fn same_serial_uses_the_port() {
        let mut s = [cam("usb:1b3f:1147:SN0001", "01-hs", "1"), cam("usb:1b3f:1147:SN0001", "01-hs", "2")];
        assign(&mut s);
        assert_eq!(s[0].id, "usb:1b3f:1147:SN0001");
        assert_eq!(s[1].id, "usb:1b3f:1147:SN0001#2");
        assert_eq!(s[0].key, "pos:1b3f:1147@01-hs/1");
        assert_eq!(s[1].key, "pos:1b3f:1147@01-hs/2");
    }

    #[test]
    fn linux_twins_survive_a_reboot() {
        let link = "/dev/v4l/by-id/usb-WEB_CAM-video-index0";
        let mut a = [cam(link, "usb1", "1"), cam("/dev/video2", "usb1", "2")];
        // Dopo il riavvio il collegamento passa all'altra camera e il bus cambia numero.
        let mut b = [cam("/dev/video0", "usb3", "1"), cam(link, "usb3", "2")];
        assign(&mut a);
        assign(&mut b);
        assert_eq!(a[0].key, b[0].key);
        assert_eq!(a[1].key, b[1].key);
        assert_ne!(a[0].key, a[1].key);
    }

    #[test]
    fn unknown_position_falls_back_to_the_id() {
        let mut s = [cam("avf:WEB CAM", "", ""), cam("avf:WEB CAM", "", "")];
        s.iter_mut().for_each(|c| c.usb = None);
        assign(&mut s);
        assert_eq!((s[0].key.as_str(), s[1].key.as_str()), ("avf:WEB CAM", "avf:WEB CAM#2"));
    }
}
