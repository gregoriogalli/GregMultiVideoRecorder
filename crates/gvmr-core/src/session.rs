//! Registrazione: un processo FFmpeg per sorgente, avviati insieme e fermati
//! insieme; poi la finalizzazione con timecode.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::monitor::{spawn_reader, Sink};
use crate::plan::{ffmpeg_args, raw_path, Plan, Preview, Track};
use crate::{ffmpeg, timecode, Error, Result, SourceKind};

struct Running {
    track: Track,
    raw: PathBuf,
    log: PathBuf,
    child: Child,
    stdin: Option<ChildStdin>,
}

/// Lancia FFmpeg per una traccia: registra in `out` se c'e, e manda anteprima
/// o livello a `sink` se c'e.
fn spawn_track(
    track: &Track,
    out: Option<&Path>,
    log: &Path,
    sample_rate: u32,
    sink: Option<&Sink>,
    preview: Preview,
) -> Result<Running> {
    let fresh = crate::devices::current_avf_device(&track.source).map(|device| {
        let mut t = track.clone();
        t.source.input.device = device;
        t
    });
    let track = fresh.as_ref().unwrap_or(track);
    let args = ffmpeg_args(track, out, sample_rate, sink.map(|_| preview));
    let mut cmd = ffmpeg::command()?;
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(if sink.is_some() { Stdio::piped() } else { Stdio::null() })
        .stderr(File::create(log)?);
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take();
    if let (Some(sink), Some(stdout)) = (sink, child.stdout.take()) {
        spawn_reader(track.source.kind, track.source.id.clone(), stdout, sink.clone());
    }
    Ok(Running { track: track.clone(), raw: out.map(Path::to_path_buf).unwrap_or_default(), log: log.to_path_buf(), child, stdin })
}

/// Chiede a ogni FFmpeg di chiudere ("q"), aspetta fino a `wait`, poi termina chi resta.
fn stop_all(running: &mut [Running], wait: Duration) {
    for r in running.iter_mut() {
        if let Some(mut stdin) = r.stdin.take() {
            let _ = stdin.write_all(b"q\n");
        }
    }
    let deadline = Instant::now() + wait;
    for r in running.iter_mut() {
        loop {
            match r.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = r.child.kill();
                    let _ = r.child.wait();
                    break;
                }
            }
        }
    }
}

fn status_of(r: &mut Running) -> TrackStatus {
    let exited = r.child.try_wait().ok().flatten().map(|s| s.code().unwrap_or(-1));
    TrackStatus {
        source_id: r.track.source.id.clone(),
        name: r.track.source.label().to_string(),
        file: r.raw.clone(),
        bytes: std::fs::metadata(&r.raw).map(|m| m.len()).unwrap_or(0),
        exited,
        last_log: last_line(&r.log),
    }
}

fn preview_for(track: &Track, focus: Option<&str>) -> Preview {
    if focus == Some(track.source.id.as_str()) { Preview::LARGE } else { Preview::SMALL }
}

/// Solo anteprime e livelli, senza registrare: un processo per sorgente.
pub struct Monitor {
    running: Vec<Running>,
    sample_rate: u32,
    sink: Sink,
    focus: Option<String>,
}

fn monitor_log(i: usize) -> PathBuf {
    let dir = std::env::temp_dir().join("GregMultiVideoRecorder");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("anteprima-{i}.log"))
}

impl Monitor {
    /// Le sorgenti che non si aprono non fermano le altre: lo dice `status()`.
    pub fn start(tracks: &[Track], sample_rate: u32, sink: Sink, focus: Option<&str>) -> Monitor {
        let running = tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| spawn_track(t, None, &monitor_log(i), sample_rate, Some(&sink), preview_for(t, focus)).ok())
            .collect();
        Monitor { running, sample_rate, sink, focus: focus.map(str::to_string) }
    }

    /// Cambia la camera ingrandita: riapre solo le due camere coinvolte.
    pub fn set_focus(&mut self, focus: Option<&str>) {
        let old = self.focus.take();
        self.focus = focus.map(str::to_string);
        for i in 0..self.running.len() {
            let id = self.running[i].track.source.id.clone();
            let involved = old.as_deref() == Some(id.as_str()) || focus == Some(id.as_str());
            if !involved || self.running[i].track.source.kind != SourceKind::Video {
                continue;
            }
            stop_all(std::slice::from_mut(&mut self.running[i]), Duration::from_secs(2));
            let track = self.running[i].track.clone();
            if let Ok(r) = spawn_track(&track, None, &monitor_log(i), self.sample_rate, Some(&self.sink), preview_for(&track, focus)) {
                self.running[i] = r;
            }
        }
    }

    pub fn status(&mut self) -> Vec<TrackStatus> {
        self.running.iter_mut().map(status_of).collect()
    }

    pub fn stop(mut self) {
        stop_all(&mut self.running, Duration::from_secs(3));
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        stop_all(&mut self.running, Duration::from_secs(2));
    }
}

pub struct Recorder {
    pub folder: PathBuf,
    pub started_at: chrono::DateTime<chrono::Local>,
    sample_rate: u32,
    running: Vec<Running>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TrackStatus {
    pub source_id: String,
    pub name: String,
    pub file: PathBuf,
    pub bytes: u64,
    /// None mentre registra, Some(codice) se il processo e terminato.
    pub exited: Option<i32>,
    /// Ultima riga del log di FFmpeg, per capire cosa e andato storto.
    pub last_log: Option<String>,
}

/// Applica i profili di GregCam richiesti. Gli errori non fermano la registrazione.
pub fn apply_gregcam_profiles(tracks: &[Track]) -> Vec<String> {
    let mut warnings = Vec::new();
    let wanted: Vec<&Track> = tracks.iter().filter(|t| t.gregcam_profile.is_some()).collect();
    if wanted.is_empty() {
        return warnings;
    }
    let store = match gregcam_core::ProfileStore::load() {
        Ok(s) => s,
        Err(e) => return vec![format!("profili di GregCam non leggibili: {e}")],
    };
    for t in wanted {
        let name = t.gregcam_profile.as_deref().unwrap_or_default();
        match store.for_camera(&t.source.id).find(|p| p.name == name) {
            Some(p) => match gregcam_core::apply(&t.source.id, &p.values) {
                Ok(errs) if errs.is_empty() => {}
                Ok(errs) => warnings.push(format!("{}: {} controlli non applicati", t.source.label(), errs.len())),
                Err(e) => warnings.push(format!("{}: {e}", t.source.label())),
            },
            None => warnings.push(format!("{}: profilo \"{name}\" non trovato", t.source.label())),
        }
    }
    warnings
}

impl Recorder {
    /// Con `sink` le camere mandano anche l'anteprima e i microfoni il livello.
    /// `focus`: la camera ingrandita, con l'anteprima grande.
    pub fn start(plan: &Plan, sink: Option<Sink>, focus: Option<&str>) -> Result<Self> {
        std::fs::create_dir_all(&plan.folder)?;
        let started_at = chrono::Local::now();
        let mut running = Vec::new();
        for (i, track) in plan.tracks.iter().enumerate() {
            let raw = raw_path(&plan.folder, i, track);
            match spawn_track(track, Some(&raw), &raw.with_extension("log"), plan.sample_rate, sink.as_ref(), preview_for(track, focus)) {
                Ok(r) => running.push(r),
                Err(e) => {
                    // Se una sorgente non parte fermiamo tutto: meglio saperlo subito.
                    let mut r = Recorder { folder: plan.folder.clone(), started_at, sample_rate: plan.sample_rate, running };
                    r.kill_all();
                    return Err(e);
                }
            }
        }
        Ok(Recorder { folder: plan.folder.clone(), started_at, sample_rate: plan.sample_rate, running })
    }

    pub fn status(&mut self) -> Vec<TrackStatus> {
        self.running.iter_mut().map(status_of).collect()
    }

    /// Chiede a ogni FFmpeg di chiudere il file, aspetta fino a 10 secondi,
    /// poi termina chi non ha finito.
    pub fn stop(mut self) -> Result<Vec<(Track, PathBuf)>> {
        stop_all(&mut self.running, Duration::from_secs(10));
        Ok(self.running.drain(..).map(|r| (r.track, r.raw)).collect())
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn kill_all(&mut self) {
        for r in &mut self.running {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.kill_all();
    }
}

/// La riga del log di FFmpeg che spiega meglio un errore: la prima che dice
/// cosa non va (modalita non supportata, dispositivo occupato...), altrimenti l'ultima.
fn last_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    explain(&text)
}

fn explain(text: &str) -> Option<String> {
    let clean = |l: &str| {
        let l = l.trim();
        // Toglie il prefisso "[avfoundation @ 0x...]".
        match (l.starts_with('['), l.find(']')) {
            (true, Some(i)) => l[i + 1..].trim().to_string(),
            _ => l.to_string(),
        }
    };
    const TELLING: &[&str] = &["not supported", "Could not", "failed", "busy", "denied", "No such", "Cannot", "Invalid"];
    text.lines()
        .find(|l| TELLING.iter().any(|k| l.contains(k)) && !l.contains("Selected pixel format"))
        .or_else(|| text.lines().rev().find(|l| !l.trim().is_empty()))
        .map(clean)
}

#[cfg(test)]
mod explain_tests {
    #[test]
    fn picks_the_telling_line() {
        let log = "[avfoundation @ 0x1] Selected pixel format (yuv420p) is not supported by the input device.
[avfoundation @ 0x1] Selected framerate (60.000000) is not supported by the device.
[in#0 @ 0x2] Error opening input: Input/output error
Error opening input files: Input/output error";
        assert_eq!(super::explain(log).unwrap(), "Selected framerate (60.000000) is not supported by the device.");
        assert_eq!(super::explain("a\nError opening input files: X\n").unwrap(), "Error opening input files: X");
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestTrack {
    pub source_id: String,
    /// Nickname se c'e, altrimenti il nome del dispositivo.
    pub name: String,
    /// Nome del dispositivo dato dal sistema.
    #[serde(default)]
    pub device: String,
    pub kind: SourceKind,
    pub file: String,
    /// Ora Unix del primo fotogramma o campione.
    pub start_epoch: f64,
    pub timecode: String,
    /// Secondi di ritardo rispetto alla traccia partita per prima.
    pub offset: f64,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub app: String,
    pub started_at: String,
    pub tracks: Vec<ManifestTrack>,
}

/// Ora di inizio scritta nel file da `-copyts`.
pub fn start_time(file: &Path) -> Result<f64> {
    let out = std::process::Command::new(ffmpeg::locate_probe()?)
        .args(["-v", "error", "-show_entries", "format=start_time", "-of", "default=nw=1:nk=1"])
        .arg(file)
        .output()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .map_err(|_| Error::Ffmpeg(format!("ora di inizio non leggibile in {}", file.display())))
}

/// Rimuxa senza ricodificare: MOV con timecode per il video, WAV BWF per
/// l'audio. Scrive `sessione.json` con orari e scostamenti.
pub fn finalize(folder: &Path, recorded: &[(Track, PathBuf)], sample_rate: u32, keep_raw: bool) -> Result<Manifest> {
    let mut tracks = Vec::new();
    for (track, raw) in recorded {
        let fps = track.mode.as_ref().and_then(|m| m.fps).unwrap_or(30.0) as f64;
        let mut entry = ManifestTrack {
            source_id: track.source.id.clone(),
            name: track.source.label().to_string(),
            device: track.source.name.clone(),
            kind: track.source.kind,
            file: raw.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            start_epoch: 0.0,
            timecode: String::new(),
            offset: 0.0,
            error: None,
        };
        let result = start_time(raw)
            .map_err(|e| match last_line(&raw.with_extension("log")) {
                // L'ultima riga del log di FFmpeg spiega quasi sempre perche il file e vuoto.
                Some(l) => Error::Ffmpeg(format!("nessun fotogramma registrato ({l})")),
                None => e,
            })
            .and_then(|start| {
            entry.start_epoch = start;
            let out = match track.source.kind {
                SourceKind::Video => {
                    let tc = timecode::from_epoch(start, fps);
                    entry.timecode = tc.clone();
                    let out = raw.with_extension("mov");
                    let mut args: Vec<String> = ["-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
                    args.push(raw.display().to_string());
                    args.extend(["-map", "0", "-c", "copy", "-movflags", "+faststart", "-timecode"].iter().map(|s| s.to_string()));
                    args.push(tc);
                    if matches!(&crate::plan::effective_codec(track), crate::encoders::VideoCodec::Encoder(n) if n.starts_with("hevc")) {
                        args.extend(["-tag:v".into(), "hvc1".into()]);
                    }
                    args.push(out.display().to_string());
                    run(&args)?;
                    out
                }
                SourceKind::Audio => {
                    let t = timecode::local(start);
                    entry.timecode = timecode::from_epoch(start, 30.0);
                    let out = raw.with_extension("wav");
                    let mut args: Vec<String> = ["-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
                    args.push(raw.display().to_string());
                    args.extend(["-c:a", "pcm_s24le", "-rf64", "auto", "-write_bext", "1", "-metadata"].iter().map(|s| s.to_string()));
                    args.push(format!("time_reference={}", timecode::bwf_time_reference(start, sample_rate)));
                    args.push("-metadata".into());
                    args.push(format!("origination_date={}", t.format("%Y-%m-%d")));
                    args.push("-metadata".into());
                    args.push(format!("origination_time={}", t.format("%H:%M:%S")));
                    args.push(out.display().to_string());
                    run(&args)?;
                    out
                }
            };
            entry.file = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !keep_raw {
                let _ = std::fs::remove_file(raw);
            }
            Ok(())
        });
        if let Err(e) = result {
            entry.error = Some(e.to_string());
        }
        tracks.push(entry);
    }
    let first = tracks.iter().filter(|t| t.error.is_none()).map(|t| t.start_epoch).fold(f64::INFINITY, f64::min);
    for t in tracks.iter_mut().filter(|t| t.error.is_none()) {
        t.offset = t.start_epoch - first;
    }
    let manifest = Manifest {
        app: format!("GregMultiVideoRecorder {}", env!("CARGO_PKG_VERSION")),
        started_at: tracks
            .iter()
            .find(|t| t.error.is_none())
            .map(|t| timecode::local(first.min(t.start_epoch)).to_rfc3339())
            .unwrap_or_default(),
        tracks,
    };
    std::fs::write(folder.join("sessione.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(manifest)
}

fn run(args: &[String]) -> Result<()> {
    let out = ffmpeg::command()?.args(args).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Ffmpeg(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

/// Nome della cartella di sessione: "2026-12-18 19-05-12".
pub fn session_folder_name(t: &chrono::DateTime<chrono::Local>) -> String {
    t.format("%Y-%m-%d %H-%M-%S").to_string()
}
