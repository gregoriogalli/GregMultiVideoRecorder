//! Mac: posizione USB dal registro IOKit (`ioreg -p IOUSB -l -w0`).
//!
//! Il `locationID` di un dispositivo USB e 0xCCPPPPPP: il byte alto indica il
//! controller (sui Mac Apple Silicon ogni porta USB-C ha il suo), poi una cifra
//! esadecimale per porta lungo la catena di hub, finche non arriva uno zero.

use crate::UsbLocation;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IoregDevice {
    pub name: String,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub serial: Option<String>,
    pub location: Option<u32>,
    /// Codice di "Device Speed": 0 low, 1 full, 2 high, 3 super, 4 super plus.
    pub speed: Option<u32>,
    /// Nodo controller (XHCI) invece di un dispositivo.
    pub controller: bool,
}

fn num(v: &str) -> Option<u64> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix("0x") { u64::from_str_radix(h, 16).ok() } else { v.parse().ok() }
}

pub fn parse(text: &str) -> Vec<IoregDevice> {
    let mut out: Vec<IoregDevice> = Vec::new();
    for line in text.lines() {
        if let Some(pos) = line.find("+-o ") {
            let rest = &line[pos + 4..];
            let name = rest.split('@').next().unwrap_or(rest).trim().to_string();
            let controller = rest.contains("XHCI") || rest.contains("EHCI");
            let location = rest.split('@').nth(1).and_then(|r| r.split_whitespace().next()).and_then(|h| u32::from_str_radix(h, 16).ok());
            out.push(IoregDevice { name, controller, location, ..Default::default() });
            continue;
        }
        let Some(dev) = out.last_mut() else { continue };
        let l = line.trim().trim_start_matches('|').trim();
        let Some((k, v)) = l.split_once(" = ") else { continue };
        let k = k.trim().trim_matches('"');
        let v = v.trim();
        match k {
            "idVendor" => dev.vendor_id = num(v).map(|n| n as u16),
            "idProduct" => dev.product_id = num(v).map(|n| n as u16),
            "locationID" => dev.location = num(v).map(|n| n as u32),
            "Device Speed" => dev.speed = num(v).map(|n| n as u32),
            "USB Serial Number" | "kUSBSerialNumberString" => dev.serial = Some(v.trim_matches('"').to_string()),
            "USB Product Name" | "kUSBProductString" => dev.name = v.trim_matches('"').to_string(),
            _ => {}
        }
    }
    out
}

pub fn speed_mbps(code: u32) -> u32 {
    match code {
        0 => 1,
        1 => 12,
        2 => 480,
        3 => 5000,
        _ => 10000,
    }
}

/// Porte dal locationID: 0x01230000 -> "2.3".
pub fn port_path(location: u32) -> String {
    let mut ports = Vec::new();
    for shift in (0..6).rev() {
        let p = (location >> (shift * 4)) & 0xF;
        if p == 0 {
            break;
        }
        ports.push(p.to_string());
    }
    ports.join(".")
}

pub fn location_of(dev: &IoregDevice, all: &[IoregDevice]) -> Option<UsbLocation> {
    let loc = dev.location?;
    let ctl = loc >> 24;
    let controller = all
        .iter()
        .find(|c| c.controller && c.location.is_some_and(|l| l >> 24 == ctl))
        .map(|c| c.name.clone())
        .unwrap_or_else(|| format!("controller {ctl:02x}"));
    let speed = dev.speed.map(speed_mbps);
    // USB 2 e USB 3 sullo stesso controller hanno bande separate.
    let bus = format!("{ctl:02x}-{}", if speed.unwrap_or(480) >= 5000 { "ss" } else { "hs" });
    Some(UsbLocation { controller, bus, port_path: port_path(loc & 0x00FF_FFFF), speed_mbps: speed })
}

/// Trova la camera di GregCam ("usb:vid:pid:seriale" o "usb:vid:pid:locXXXXXXXX").
pub fn find_camera<'a>(camera_id: &str, all: &'a [IoregDevice]) -> Option<&'a IoregDevice> {
    let mut parts = camera_id.strip_prefix("usb:")?.splitn(3, ':');
    let vid = u16::from_str_radix(parts.next()?, 16).ok()?;
    let pid = u16::from_str_radix(parts.next()?, 16).ok()?;
    let tail = parts.next().unwrap_or("");
    let same = |d: &&IoregDevice| d.vendor_id == Some(vid) && d.product_id == Some(pid);
    if let Some(loc) = tail.strip_prefix("loc").and_then(|h| u32::from_str_radix(h, 16).ok()) {
        if let Some(d) = all.iter().filter(same).find(|d| d.location == Some(loc)) {
            return Some(d);
        }
    }
    all.iter().filter(same).find(|d| d.serial.as_deref() == Some(tail)).or_else(|| all.iter().find(same))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"+-o Root  <class IORegistryEntry, id 0x100000100, retain 28>
  +-o AppleT8112USBXHCI@01000000  <class AppleT8112USBXHCI, id 0x100000abc, registered>
  | +-o 12MP USB3 Camera@01100000  <class IOUSBHostDevice, id 0x100000def, registered>
  |     {
  |       "idProduct" = 4660
  |       "USB Product Name" = "12MP USB3 Camera"
  |       "locationID" = 17825792
  |       "idVendor" = 3141
  |       "Device Speed" = 3
  |       "USB Serial Number" = "SN0001"
  |     }
  +-o AppleT8112USBXHCI@02000000  <class AppleT8112USBXHCI, id 0x100000aaa, registered>
  | +-o USB2.0 Hub@02100000  <class IOUSBHostDevice>
  |   +-o Elgato Facecam@02130000  <class IOUSBHostDevice>
  |       {
  |         "idVendor" = 4057
  |         "idProduct" = 120
  |         "locationID" = 34799616
  |         "Device Speed" = 2
  |       }
"#;

    #[test]
    fn parses_tree() {
        let d = parse(SAMPLE);
        let cam = d.iter().find(|x| x.name == "12MP USB3 Camera").unwrap();
        assert_eq!(cam.location, Some(0x0110_0000));
        assert_eq!(cam.serial.as_deref(), Some("SN0001"));
        let loc = location_of(cam, &d).unwrap();
        assert_eq!(loc.controller, "AppleT8112USBXHCI");
        assert_eq!(loc.bus, "01-ss");
        assert_eq!(loc.port_path, "1");
        assert_eq!(loc.speed_mbps, Some(5000));
        let face = d.iter().find(|x| x.name == "Elgato Facecam").unwrap();
        let l2 = location_of(face, &d).unwrap();
        assert_eq!(l2.port_path, "1.3");
        assert_eq!(l2.hub_depth(), 1);
        assert_eq!(l2.speed_mbps, Some(480));
    }

    #[test]
    fn finds_camera_by_gregcam_id() {
        let d = parse(SAMPLE);
        assert_eq!(find_camera("usb:0c45:1234:SN0001", &d).unwrap().name, "12MP USB3 Camera");
        assert_eq!(find_camera("usb:0fd9:0078:loc02130000", &d).unwrap().name, "Elgato Facecam");
    }
}
