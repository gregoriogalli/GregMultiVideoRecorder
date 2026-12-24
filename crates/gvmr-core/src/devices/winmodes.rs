//! Modalita video su Windows, con tutte le frequenze che la camera accetta.
//!
//! DirectShow descrive ogni formato con una frequenza predefinita (di solito la
//! massima) e un intervallo: fermarsi alla predefinita nasconde, per esempio, i
//! 30 fps di una camera che arriva a 120. L'elenco esatto lo da
//! `IAMVideoControl::GetFrameRateList`.

use crate::VideoMode;

/// Frequenze comuni, proposte quando la camera dichiara solo un intervallo.
const COMMON: [f32; 12] = [240.0, 200.0, 120.0, 100.0, 90.0, 60.0, 50.0, 30.0, 25.0, 24.0, 15.0, 10.0];

fn to_fps(interval: i64) -> f32 {
    (10_000_000f64 / interval as f64) as f32
}

/// Frequenze di un formato, dalla piu alta. Gli intervalli sono in unita da 100 ns:
/// `default` e quello predefinito, `min`..`max` l'intervallo dichiarato, `list`
/// l'elenco della camera (vuoto se non lo da). Fuori da `min`..`max` FFmpeg
/// rifiuta la frequenza, quindi non la offriamo.
pub fn frame_rates(default: i64, min: i64, max: i64, list: &[i64]) -> Vec<f32> {
    let ranged = min > 0 && max >= min;
    let mut out: Vec<f32> = Vec::new();
    if default > 0 {
        out.push(to_fps(default));
    }
    out.extend(list.iter().filter(|&&i| i > 0 && (!ranged || (min..=max).contains(&i))).map(|&i| to_fps(i)));
    if list.is_empty() && ranged {
        out.extend([to_fps(min), to_fps(max)]);
        out.extend(COMMON.iter().filter(|&&f| (min..=max).contains(&((10_000_000f64 / f as f64) as i64))));
    }
    out.sort_by(|a, b| b.total_cmp(a));
    out.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    out
}

/// Toglie i doppioni: molte camere dichiarano ogni formato due volte
/// (VIDEOINFOHEADER e VIDEOINFOHEADER2) e FFmpeg sceglie da solo quale usare.
pub fn dedup(modes: Vec<VideoMode>) -> Vec<VideoMode> {
    let same_fps = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < 0.01,
        (a, b) => a == b,
    };
    let mut out: Vec<VideoMode> = Vec::new();
    for m in modes {
        if !out.iter().any(|o| o.width == m.width && o.height == m.height && o.format == m.format && same_fps(o.fps, m.fps)) {
            out.push(m);
        }
    }
    out
}

#[cfg(target_os = "windows")]
pub use sys::video_modes;

#[cfg(target_os = "windows")]
mod sys {
    use super::{dedup, frame_rates};
    use crate::VideoMode;
    use windows::core::{Interface, HSTRING};
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Media::DirectShow::{
        IAMStreamConfig, IAMVideoControl, IBaseFilter, IPin, PINDIR_OUTPUT, VIDEO_STREAM_CONFIG_CAPS,
    };
    use windows::Win32::Media::MediaFoundation::{
        AM_MEDIA_TYPE, FORMAT_VideoInfo, FORMAT_VideoInfo2, VIDEOINFOHEADER, VIDEOINFOHEADER2,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CreateBindCtx, IMoniker, MkParseDisplayName, COINIT_MULTITHREADED,
    };

    /// Modalita della camera con questo DevicePath (l'id di GregCam).
    /// `None` se non si riesce a leggerle: resta l'elenco di gregcam-core.
    pub fn video_modes(camera_id: &str) -> Option<Vec<VideoMode>> {
        if !camera_id.starts_with(r"\\?\") {
            return None;
        }
        // SAFETY: chiamate COM su interfacce possedute qui; i puntatori restituiti da
        // DirectShow si controllano prima dell'uso e si liberano una volta sola.
        unsafe {
            // Se il thread e gia inizializzato in altro modo va bene lo stesso.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let filter = open(camera_id)?;
            let pin = capture_pin(&filter)?;
            let modes = pin_modes(&filter, &pin)?;
            (!modes.is_empty()).then(|| dedup(modes))
        }
    }

    unsafe fn open(camera_id: &str) -> Option<IBaseFilter> {
        let ctx = CreateBindCtx(0).ok()?;
        let name = HSTRING::from(format!("@device:pnp:{camera_id}"));
        let (mut eaten, mut moniker) = (0u32, None::<IMoniker>);
        MkParseDisplayName(&ctx, &name, &mut eaten, &mut moniker).ok()?;
        moniker?.BindToObject::<_, _, IBaseFilter>(&ctx, None).ok()
    }

    /// Il primo pin di uscita configurabile e quello di cattura.
    unsafe fn capture_pin(filter: &IBaseFilter) -> Option<IPin> {
        let pins = filter.EnumPins().ok()?;
        loop {
            let mut slot: [Option<IPin>; 1] = [None];
            let mut fetched = 0u32;
            if pins.Next(&mut slot, Some(&mut fetched)).is_err() || fetched == 0 {
                return None;
            }
            let pin = slot[0].take()?;
            if pin.QueryDirection().ok() == Some(PINDIR_OUTPUT) && pin.cast::<IAMStreamConfig>().is_ok() {
                return Some(pin);
            }
        }
    }

    unsafe fn pin_modes(filter: &IBaseFilter, pin: &IPin) -> Option<Vec<VideoMode>> {
        let config = pin.cast::<IAMStreamConfig>().ok()?;
        let control = filter.cast::<IAMVideoControl>().ok();
        let (mut count, mut size) = (0i32, 0i32);
        config.GetNumberOfCapabilities(&mut count, &mut size).ok()?;
        if size as usize != std::mem::size_of::<VIDEO_STREAM_CONFIG_CAPS>() {
            return None;
        }
        let mut modes = Vec::new();
        for i in 0..count {
            let mut caps = VIDEO_STREAM_CONFIG_CAPS::default();
            let mut mt: *mut AM_MEDIA_TYPE = std::ptr::null_mut();
            if config.GetStreamCaps(i, &mut mt, &mut caps as *mut _ as *mut u8).is_err() || mt.is_null() {
                continue;
            }
            if let Some((width, height, default)) = frame_format(&*mt) {
                let list = control.as_ref().map(|c| rate_list(c, pin, i, width, height)).unwrap_or_default();
                // Il sottotipo video ha il FourCC nei primi 4 byte del GUID.
                let format = String::from_utf8_lossy(&(*mt).subtype.data1.to_le_bytes()).trim().to_string();
                let rates = frame_rates(default, caps.MinFrameInterval, caps.MaxFrameInterval, &list);
                let mode = |fps| VideoMode { width: width.unsigned_abs(), height: height.unsigned_abs(), fps, format: format.clone() };
                if rates.is_empty() {
                    modes.push(mode(None));
                }
                modes.extend(rates.into_iter().map(|r| mode(Some(r))));
            }
            if !(*mt).pbFormat.is_null() {
                CoTaskMemFree(Some((*mt).pbFormat as *const _));
            }
            // Rilascia l'eventuale IUnknown del media type, poi la struttura.
            std::mem::ManuallyDrop::drop(&mut (*mt).pUnk);
            CoTaskMemFree(Some(mt as *const _));
        }
        Some(modes)
    }

    /// Larghezza, altezza e intervallo predefinito tra i fotogrammi.
    unsafe fn frame_format(m: &AM_MEDIA_TYPE) -> Option<(i32, i32, i64)> {
        if m.pbFormat.is_null() {
            return None;
        }
        let len = m.cbFormat as usize;
        if m.formattype == FORMAT_VideoInfo && len >= std::mem::size_of::<VIDEOINFOHEADER>() {
            let v = &*(m.pbFormat as *const VIDEOINFOHEADER);
            Some((v.bmiHeader.biWidth, v.bmiHeader.biHeight, v.AvgTimePerFrame))
        } else if m.formattype == FORMAT_VideoInfo2 && len >= std::mem::size_of::<VIDEOINFOHEADER2>() {
            let v = &*(m.pbFormat as *const VIDEOINFOHEADER2);
            Some((v.bmiHeader.biWidth, v.bmiHeader.biHeight, v.AvgTimePerFrame))
        } else {
            None
        }
    }

    /// Intervalli che la camera dichiara per il formato `index` (vuoto se non li da).
    unsafe fn rate_list(control: &IAMVideoControl, pin: &IPin, index: i32, width: i32, height: i32) -> Vec<i64> {
        let (mut n, mut rates) = (0i32, std::ptr::null_mut::<i64>());
        let ok = control.GetFrameRateList(pin, index, SIZE { cx: width, cy: height }, &mut n, &mut rates).is_ok();
        if rates.is_null() {
            return vec![];
        }
        let out = if ok && n > 0 { std::slice::from_raw_parts(rates, n as usize).to_vec() } else { vec![] };
        CoTaskMemFree(Some(rates as *const _));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_rates_are_all_offered() {
        // 120 fps predefiniti, elenco della camera: 120, 60, 30, 15.
        let r = frame_rates(83_333, 83_333, 666_666, &[83_333, 166_666, 333_333, 666_666]);
        assert_eq!(r.iter().map(|f| f.round() as u32).collect::<Vec<_>>(), [120, 60, 30, 15]);
    }

    #[test]
    fn range_without_list_gives_common_rates() {
        let r = frame_rates(83_333, 83_333, 2_000_000, &[]);
        assert_eq!(r.iter().map(|f| f.round() as u32).collect::<Vec<_>>(), [120, 100, 90, 60, 50, 30, 25, 24, 15, 10, 5]);
    }

    #[test]
    fn fixed_rate_stays_alone() {
        assert_eq!(frame_rates(2_000_000, 2_000_000, 2_000_000, &[]), [5.0]);
        assert_eq!(frame_rates(2_000_000, 0, 0, &[]), [5.0]);
        assert!(frame_rates(0, 0, 0, &[]).is_empty());
    }

    #[test]
    fn rates_outside_the_range_are_dropped() {
        let r = frame_rates(333_333, 333_333, 666_666, &[166_666, 333_333, 666_666]);
        assert_eq!(r.iter().map(|f| f.round() as u32).collect::<Vec<_>>(), [30, 15]);
    }

    #[test]
    fn duplicates_are_removed() {
        let m = |fps: f32, f: &str| VideoMode { width: 1920, height: 1080, fps: Some(fps), format: f.into() };
        let out = dedup(vec![m(120.0, "MJPG"), m(120.0005, "MJPG"), m(30.0, "MJPG"), m(30.0, "YUY2")]);
        assert_eq!(out.len(), 3);
    }
}
