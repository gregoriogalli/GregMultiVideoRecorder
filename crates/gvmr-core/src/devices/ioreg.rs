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
        let l = line.trim_start_matches(|c: char| c == '|' || c.is_whitespace()).trim();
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
/// `nth`: quale prendere quando piu camere hanno lo stesso modello e lo stesso seriale.
pub fn find_camera<'a>(camera_id: &str, nth: usize, all: &'a [IoregDevice]) -> Option<&'a IoregDevice> {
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
    all.iter().filter(same).filter(|d| d.serial.as_deref() == Some(tail)).nth(nth).or_else(|| all.iter().find(same))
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

    /// Estratto vero di MacGreg (21/12/2026): le proprieta dei nodi con fratelli
    /// iniziano con "| | |", da togliere tutto prima di leggerle.
    const MACGREG: &str = r#"+-o Root  <class IORegistryEntry, id 0x100000100, retain 37>
  | {
  | }
  +-o AppleT8122USBXHCI@02000000  <class AppleT8122USBXHCI, id 0x100000409, registered, matched, active, busy 0 (1890 ms), retain 635>
  | | {
  | |   "locationID" = 33554432
  | | }
  | +-o USB3.1 Hub@02200000  <class IOUSBHostDevice, id 0x10001b9d8, registered, matched, active, busy 0 (1615 ms), retain 35>
  | | | {
  | | |   "USB Product Name" = "USB3.1 Hub"
  | | |   "idVendor" = 1507
  | | |   "Device Speed" = 3
  | | |   "idProduct" = 1574
  | | |   "locationID" = 35651584
  | | | }
  | | +-o USB 10/100/1000 LAN@02230000  <class IOUSBHostDevice, id 0x10001ba04, registered, matched, active, busy 0 (257 ms), retain 160>
  | | |   {
  | | |     "USB Serial Number" = "DF13EC1AC314CF33"
  | | |     "USB Product Name" = "USB 10_100_1000 LAN"
  | | |     "idVendor" = 3034
  | | |     "Device Speed" = 3
  | | |     "idProduct" = 33107
  | | |     "locationID" = 35848192
  | | |   }
  | | +-o 12MP U3 Camera@02210000  <class IOUSBHostDevice, id 0x10001ba24, registered, matched, active, busy 0 (249 ms), retain 357>
  | | |   {
  | | |     "idProduct" = 25975
  | | |     "USB Product Name" = "12MP U3 Camera"
  | | |     "locationID" = 35717120
  | | |     "Device Speed" = 3
  | | |     "idVendor" = 13028
  | | |     "USB Serial Number" = "2601230002"
  | | |   }
  | | +-o Elgato Facecam@02240000  <class IOUSBHostDevice, id 0x10001ca75, registered, matched, active, busy 0 (723 ms), retain 34>
  | |     {
  | |       "idProduct" = 120
  | |       "USB Product Name" = "Elgato Facecam"
  | |       "locationID" = 35913728
  | |       "Device Speed" = 3
  | |       "idVendor" = 4057
  | |       "USB Serial Number" = "FWB32013X5YQ"
  | |     }
  | +-o USB2.1 Hub@02100000  <class IOUSBHostDevice, id 0x10001b9ec, registered, matched, active, busy 0 (261 ms), retain 33>
  |   | {
  |   |   "idProduct" = 1552
  |   |   "locationID" = 34603008
  |   |   "USB Product Name" = "USB2.1 Hub"
  |   |   "Device Speed" = 2
  |   |   "idVendor" = 1507
  |   | }
  |   +-o Depstech webcam mic@02120000  <class IOUSBHostDevice, id 0x10001c940, registered, matched, active, busy 0 (85 ms), retain 31>
  |       {
  |         "idProduct" = 25446
  |         "USB Product Name" = "Depstech webcam mic"
  |         "locationID" = 34734080
  |         "Device Speed" = 2
  |         "idVendor" = 14853
  |         "USB Serial Number" = "SN0001"
  |       }
  +-o AppleT8122USBXHCI@01000000  <class AppleT8122USBXHCI, id 0x10000040d, registered, matched, active, busy 0 (8715 ms), retain 379>
  |   {
  |     "locationID" = 16777216
  |   }
  +-o AppleT8122USBXHCI@00000000  <class AppleT8122USBXHCI, id 0x1000003b3, registered, matched, active, busy 0 (22 ms), retain 25>
      {
        "locationID" = 0
      }"#;

    #[test]
    fn reads_macgreg_tree() {
        let d = parse(MACGREG);
        let cam = find_camera("usb:32e4:6577:2601230002", 0, &d).unwrap();
        let loc = location_of(cam, &d).unwrap();
        assert_eq!((loc.bus.as_str(), loc.port_path.as_str(), loc.speed_mbps), ("02-ss", "2.1", Some(5000)));
        let mic = d.iter().find(|x| x.name == "Depstech webcam mic").unwrap();
        assert_eq!(location_of(mic, &d).unwrap().bus, "02-hs");
    }

    #[test]
    fn finds_camera_by_gregcam_id() {
        let d = parse(SAMPLE);
        assert_eq!(find_camera("usb:0c45:1234:SN0001", 0, &d).unwrap().name, "12MP USB3 Camera");
        assert_eq!(find_camera("usb:0fd9:0078:loc02130000", 0, &d).unwrap().name, "Elgato Facecam");
    }
}
