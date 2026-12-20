//! Anteprime delle camere e livelli dei microfoni.
//!
//! I dati arrivano dallo stdout del processo FFmpeg della sorgente: JPEG uno
//! dopo l'altro per le camere, PCM mono a 16 bit per i microfoni. Un thread
//! per processo li legge e chiama `Sink` con il fotogramma o il livello.

use std::io::Read;
use std::process::ChildStdout;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::plan::METER_RATE;
use crate::SourceKind;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MonitorEvent {
    /// Fotogramma JPEG di anteprima.
    Frame { source_id: String, jpeg: Vec<u8> },
    /// Livello audio degli ultimi 50 ms, in dBFS (0 = massimo, -90 = silenzio).
    Level { source_id: String, peak_db: f32, rms_db: f32 },
}

pub type Sink = Arc<dyn Fn(MonitorEvent) + Send + Sync>;

/// Taglia un flusso di JPEG concatenati: inizio FFD8, fine FFD9. Dentro i dati
/// compressi un byte FF e sempre seguito da 00 o da un marker RST, quindi FFD9
/// compare solo alla fine dell'immagine.
#[derive(Default)]
pub struct JpegSplitter {
    buf: Vec<u8>,
}

impl JpegSplitter {
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(start) = find(&self.buf, &[0xFF, 0xD8], 0) else {
                self.buf.clear();
                break;
            };
            let Some(end) = find(&self.buf, &[0xFF, 0xD9], start + 2) else {
                self.buf.drain(..start);
                break;
            };
            out.push(self.buf[start..end + 2].to_vec());
            self.buf.drain(..end + 2);
        }
        out
    }
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Picco e RMS in dBFS di campioni a 16 bit.
pub fn levels(samples: &[i16]) -> (f32, f32) {
    if samples.is_empty() {
        return (-90.0, -90.0);
    }
    let mut peak = 0f32;
    let mut sum = 0f64;
    for &s in samples {
        let v = s as f32 / 32768.0;
        peak = peak.max(v.abs());
        sum += (v as f64) * (v as f64);
    }
    let rms = (sum / samples.len() as f64).sqrt() as f32;
    let db = |x: f32| if x <= 0.0 { -90.0 } else { (20.0 * x.log10()).max(-90.0) };
    (db(peak), db(rms))
}

/// Legge lo stdout di FFmpeg in un thread finche il processo non lo chiude.
pub fn spawn_reader(kind: SourceKind, source_id: String, mut stdout: ChildStdout, sink: Sink) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = vec![0u8; 64 * 1024];
        match kind {
            SourceKind::Video => {
                let mut split = JpegSplitter::default();
                while let Ok(n) = stdout.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    // Se l'interfaccia resta indietro conta solo l'ultimo fotogramma.
                    if let Some(jpeg) = split.push(&chunk[..n]).pop() {
                        sink(MonitorEvent::Frame { source_id: source_id.clone(), jpeg });
                    }
                }
            }
            SourceKind::Audio => {
                let window = (METER_RATE / 20) as usize; // 50 ms
                let mut pending: Vec<u8> = Vec::new();
                let mut samples: Vec<i16> = Vec::with_capacity(window);
                let mut last = Instant::now();
                let mut held_peak = -90f32;
                while let Ok(n) = stdout.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    pending.extend_from_slice(&chunk[..n]);
                    let whole = pending.len() / 2 * 2;
                    for pair in pending[..whole].chunks_exact(2) {
                        samples.push(i16::from_le_bytes([pair[0], pair[1]]));
                        if samples.len() == window {
                            let (peak, rms) = levels(&samples);
                            held_peak = held_peak.max(peak);
                            samples.clear();
                            // Al massimo 20 aggiornamenti al secondo.
                            if last.elapsed() >= Duration::from_millis(50) {
                                sink(MonitorEvent::Level { source_id: source_id.clone(), peak_db: held_peak, rms_db: rms });
                                held_peak = -90.0;
                                last = Instant::now();
                            }
                        }
                    }
                    pending.drain(..whole);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_concatenated_jpegs_across_chunks() {
        let a = [0xFF, 0xD8, 1, 2, 0xFF, 0x00, 3, 0xFF, 0xD9];
        let b = [0xFF, 0xD8, 9, 0xFF, 0xD9];
        let mut all = a.to_vec();
        all.extend_from_slice(&b);
        let mut s = JpegSplitter::default();
        let first = s.push(&all[..6]);
        assert!(first.is_empty());
        let rest = s.push(&all[6..]);
        assert_eq!(rest, vec![a.to_vec(), b.to_vec()]);
    }

    #[test]
    fn levels_in_dbfs() {
        let full = vec![i16::MAX, i16::MIN, i16::MAX, i16::MIN];
        let (p, r) = levels(&full);
        assert!(p > -0.1 && r > -0.1);
        let (p, _) = levels(&[0, 0, 0]);
        assert_eq!(p, -90.0);
        let half: Vec<i16> = vec![16384; 10];
        assert!((levels(&half).0 + 6.02).abs() < 0.1);
    }
}
