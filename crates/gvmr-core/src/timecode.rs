//! Timecode dall'ora del giorno: tutti i file di una sessione hanno il
//! timecode dell'istante reale del loro primo fotogramma o campione.

use chrono::{DateTime, Local, TimeZone, Timelike};

/// Fotogrammi interi per il timecode non drop-frame (29,97 -> 30).
pub fn tc_rate(fps: f64) -> u32 {
    (fps.round() as u32).max(1)
}

/// Timecode `HH:MM:SS:FF` per un istante espresso in secondi dalla mezzanotte.
pub fn from_seconds_of_day(secs: f64, fps: f64) -> String {
    let rate = tc_rate(fps) as u64;
    let total_frames = (secs * rate as f64).floor() as u64;
    let ff = total_frames % rate;
    let total_secs = total_frames / rate;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        (total_secs / 3600) % 24,
        (total_secs / 60) % 60,
        total_secs % 60,
        ff
    )
}

pub fn local(epoch_secs: f64) -> DateTime<Local> {
    let secs = epoch_secs.floor() as i64;
    let nanos = ((epoch_secs - secs as f64) * 1e9) as u32;
    Local.timestamp_opt(secs, nanos).single().unwrap_or_else(Local::now)
}

pub fn seconds_of_day(t: &DateTime<Local>) -> f64 {
    t.num_seconds_from_midnight() as f64 + t.nanosecond() as f64 / 1e9
}

/// Timecode locale di un istante in secondi Unix.
pub fn from_epoch(epoch_secs: f64, fps: f64) -> String {
    from_seconds_of_day(seconds_of_day(&local(epoch_secs)), fps)
}

/// `time_reference` del Broadcast WAV: campioni dalla mezzanotte.
pub fn bwf_time_reference(epoch_secs: f64, sample_rate: u32) -> u64 {
    (seconds_of_day(&local(epoch_secs)) * sample_rate as f64).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timecode() {
        assert_eq!(from_seconds_of_day(0.0, 30.0), "00:00:00:00");
        assert_eq!(from_seconds_of_day(3661.5, 30.0), "01:01:01:15");
        assert_eq!(from_seconds_of_day(45296.04, 25.0), "12:34:56:01");
        assert_eq!(tc_rate(29.97), 30);
    }
}
