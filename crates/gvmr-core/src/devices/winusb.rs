//! Posizione USB su Windows, dall'albero dei dispositivi (cfgmgr32):
//! percorso di posizione ("PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(2)#USB(1)")
//! per controller e porte, e velocita negoziata chiesta all'hub.

use crate::UsbLocation;

/// Controller e porte da un percorso di posizione di Windows.
/// "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(2)#USB(1)" -> ("PCIROOT(0)#PCI(1400)", "2.1").
pub fn parse_location_path(path: &str) -> Option<(String, String)> {
    let (controller, rest) = path.split_once("#USBROOT(")?;
    let ports: Vec<&str> = rest
        .split('#')
        .filter_map(|seg| seg.strip_prefix("USB(").and_then(|s| s.strip_suffix(')')))
        .collect();
    if ports.is_empty() {
        return None;
    }
    Some((controller.to_string(), ports.join(".")))
}

/// Posizione completa: USB 2 e USB 3 sullo stesso controller hanno bande separate.
pub fn location(path: &str, speed_mbps: Option<u32>) -> Option<UsbLocation> {
    let (controller, port_path) = parse_location_path(path)?;
    let lane = if speed_mbps.unwrap_or(480) >= 5000 { "ss" } else { "hs" };
    // Nome breve per l'interfaccia: l'ultimo tratto PCI identifica il controller.
    let short = controller.rsplit('#').next().unwrap_or(&controller).to_string();
    Some(UsbLocation { bus: format!("{short}-{lane}"), controller, port_path, speed_mbps })
}

/// Id di istanza dal DevicePath di DirectShow:
/// `\\?\usb#vid_0fd9&pid_0078&mi_00#7&1a2b&0&0000#{guid}\global` -> `USB\VID_0FD9&PID_0078&MI_00\7&1A2B&0&0000`.
pub fn instance_id_from_path(path: &str) -> Option<String> {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    let p = p.split("#{").next()?;
    if !p.contains('#') {
        return None;
    }
    Some(p.replace('#', "\\").to_uppercase())
}

#[cfg(target_os = "windows")]
pub use sys::{camera_location, usb_devices, UsbDevice};

#[cfg(target_os = "windows")]
mod sys {
    use super::location;
    use crate::UsbLocation;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows::Win32::Devices::Properties::*;
    use windows::Win32::Devices::Usb::*;
    use windows::Win32::Foundation::{CloseHandle, DEVPROPKEY, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;

    /// Un dispositivo USB (non le sue interfacce) con nome e posizione.
    pub struct UsbDevice {
        /// Nome dichiarato dal dispositivo, es. "Insta360 X4".
        pub name: String,
        pub location: Option<UsbLocation>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn locate(instance_id: &str) -> Option<u32> {
        let id = wide(instance_id);
        let mut dev = 0u32;
        let r = unsafe { CM_Locate_DevNodeW(&mut dev, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
        (r == CR_SUCCESS).then_some(dev)
    }

    fn device_id(dev: u32) -> Option<String> {
        let mut buf = [0u16; 512];
        let r = unsafe { CM_Get_Device_IDW(dev, &mut buf, 0) };
        (r == CR_SUCCESS).then(|| from_wide(&buf))
    }

    fn parent(dev: u32) -> Option<u32> {
        let mut p = 0u32;
        let r = unsafe { CM_Get_Parent(&mut p, dev, 0) };
        (r == CR_SUCCESS).then_some(p)
    }

    fn property(dev: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
        let mut kind = DEVPROPTYPE::default();
        let mut size = 0u32;
        unsafe { CM_Get_DevNode_PropertyW(dev, key, &mut kind, None, &mut size, 0) };
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let r = unsafe { CM_Get_DevNode_PropertyW(dev, key, &mut kind, Some(buf.as_mut_ptr()), &mut size, 0) };
        (r == CR_SUCCESS).then_some(buf)
    }

    /// Prima stringa di una proprieta di testo (anche multi-stringa).
    fn string_property(dev: u32, key: &DEVPROPKEY) -> Option<String> {
        let buf = property(dev, key)?;
        let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let s = from_wide(&w);
        (!s.is_empty()).then_some(s)
    }

    /// Velocita negoziata, chiesta all'hub a cui il dispositivo e collegato.
    fn speed(dev: u32) -> Option<u32> {
        let port = property(dev, &DEVPKEY_Device_Address)
            .filter(|b| b.len() >= 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))?;
        let hub_id = wide(&device_id(parent(dev)?)?);
        let guid: GUID = GUID_DEVINTERFACE_USB_HUB;
        let mut len = 0u32;
        let r = unsafe {
            CM_Get_Device_Interface_List_SizeW(&mut len, &guid, PCWSTR(hub_id.as_ptr()), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
        };
        if r != CR_SUCCESS || len < 2 {
            return None;
        }
        let mut list = vec![0u16; len as usize];
        let r = unsafe { CM_Get_Device_Interface_ListW(&guid, PCWSTR(hub_id.as_ptr()), &mut list, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) };
        if r != CR_SUCCESS {
            return None;
        }
        let path = wide(&from_wide(&list));
        let hub = unsafe {
            CreateFileW(PCWSTR(path.as_ptr()), GENERIC_WRITE.0, FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)
        }
        .ok()?;
        let mut info = USB_NODE_CONNECTION_INFORMATION_EX { ConnectionIndex: port, ..Default::default() };
        let size = std::mem::size_of::<USB_NODE_CONNECTION_INFORMATION_EX>() as u32;
        let p = &mut info as *mut _ as *mut core::ffi::c_void;
        let base = unsafe { DeviceIoControl(hub, IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX, Some(p), size, Some(p), size, None, None) }
            .ok()
            .map(|_| info.Speed);
        // La richiesta classica dice "alta velocita" anche per USB 3: la V2 distingue SuperSpeed.
        let mut v2 = USB_NODE_CONNECTION_INFORMATION_EX_V2 {
            ConnectionIndex: port,
            Length: std::mem::size_of::<USB_NODE_CONNECTION_INFORMATION_EX_V2>() as u32,
            ..Default::default()
        };
        v2.SupportedUsbProtocols.ul = 0b111;
        let size2 = v2.Length;
        let p2 = &mut v2 as *mut _ as *mut core::ffi::c_void;
        let flags = unsafe { DeviceIoControl(hub, IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX_V2, Some(p2), size2, Some(p2), size2, None, None) }
            .ok()
            .map(|_| unsafe { v2.Flags.ul });
        unsafe {
            let _ = CloseHandle(hub);
        }
        match (flags, base) {
            (Some(f), _) if f & 0b100 != 0 => Some(10000),
            (Some(f), _) if f & 0b1 != 0 => Some(5000),
            (_, Some(s)) => Some(match s {
                0 => 1,
                1 => 12,
                2 => 480,
                _ => 5000,
            }),
            _ => None,
        }
    }

    fn location_of(dev: u32) -> Option<UsbLocation> {
        let path = string_property(dev, &DEVPKEY_Device_LocationPaths)?;
        location(&path, speed(dev))
    }

    /// Dalla interfaccia video (o audio) risale al dispositivo USB che la contiene.
    fn usb_ancestor(mut dev: u32) -> Option<u32> {
        for _ in 0..6 {
            let id = device_id(dev)?.to_uppercase();
            if id.starts_with("USB\\") && !id.contains("&MI_") && !id.contains("ROOT_HUB") {
                return Some(dev);
            }
            dev = parent(dev)?;
        }
        None
    }

    /// Posizione USB di una camera dal DevicePath di DirectShow (id di GregCam).
    pub fn camera_location(device_path: &str) -> Option<UsbLocation> {
        let id = super::instance_id_from_path(device_path)?;
        location_of(usb_ancestor(locate(&id)?)?)
    }

    /// Tutti i dispositivi USB presenti, per riconoscere i microfoni dal nome.
    pub fn usb_devices() -> Vec<UsbDevice> {
        let filter = wide("USB");
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
        let mut len = 0u32;
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR(filter.as_ptr()), flags) } != CR_SUCCESS || len == 0 {
            return vec![];
        }
        let mut buf = vec![0u16; len as usize];
        if unsafe { CM_Get_Device_ID_ListW(PCWSTR(filter.as_ptr()), &mut buf, flags) } != CR_SUCCESS {
            return vec![];
        }
        buf.split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .filter(|id| !id.to_uppercase().contains("&MI_") && !id.to_uppercase().contains("ROOT_HUB"))
            .filter_map(|id| {
                let dev = locate(&id)?;
                let name = string_property(dev, &DEVPKEY_Device_BusReportedDeviceDesc)?;
                Some(UsbDevice { name, location: location_of(dev) })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_location_paths() {
        assert_eq!(
            parse_location_path("PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(2)#USB(1)"),
            Some(("PCIROOT(0)#PCI(1400)".into(), "2.1".into()))
        );
        assert_eq!(parse_location_path("PCIROOT(0)#PCI(1400)#USBROOT(0)"), None);
        let l = location("PCIROOT(0)#PCI(0801)#PCI(0003)#USBROOT(0)#USB(4)", Some(5000)).unwrap();
        assert_eq!(l.bus, "PCI(0003)-ss");
        assert_eq!(l.port_path, "4");
    }

    #[test]
    fn instance_id_from_directshow_path() {
        assert_eq!(
            instance_id_from_path(r"\\?\usb#vid_0fd9&pid_0078&mi_00#7&1a2b&0&0000#{65e8773d-8f56-11d0-a3b9-00a0c9223196}\global").as_deref(),
            Some(r"USB\VID_0FD9&PID_0078&MI_00\7&1A2B&0&0000")
        );
    }
}
