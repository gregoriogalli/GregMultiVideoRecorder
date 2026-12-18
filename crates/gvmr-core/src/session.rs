//! Registrazione: un processo FFmpeg per sorgente, avviati insieme e fermati
//! insieme; poi la finalizzazione con timecode.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::plan::{ffmpeg_args, raw_path, Plan, Track};
use crate::{ffmpeg, timecode, Error, Result, SourceKind};

struct Running {
    track: Track,
    raw: PathBuf,
    child: Child,
    stdin: Option<ChildStdin>,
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
                Ok(errs) => warnings.push(format!("{}: {} controlli non applicati", t.source.name, errs.len())),
                Err(e) => warnings.push(format!("{}: {e}", t.source.name)),
            },
            None => warnings.push(format!("{}: profilo \"{name}\" non trovato", t.source.name)),
        }
    }
    warnings
}

impl Recorder {
    pub fn start(plan: &Plan) -> Result<Self> {
        std::fs::create_dir_all(&plan.folder)?;
        let started_at = chrono::Local::now();
        let mut running = Vec::new();
        for (i, track) in plan.tracks.iter().enumerate() {
            let raw = raw_path(&plan.folder, i, track);
            let log = File::create(raw.with_extension("log"))?;
            let args = ffmpeg_args(track, &raw, plan.sample_rate);
            let spawned = ffmpeg::command().and_then(|mut cmd| {
                cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log);
                cmd.spawn().map_err(Error::from)
            });
            match spawned {
                Ok(mut child) => {
                    let stdin = child.stdin.take();
                    running.push(Running { track: track.clone(), raw, child, stdin });
                }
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
        self.running
            .iter_mut()
            .map(|r| {
                let exited = r.child.try_wait().ok().flatten().map(|s| s.code().unwrap_or(-1));
                TrackStatus {
                    source_id: r.track.source.id.clone(),
                    name: r.track.source.name.clone(),
                    file: r.raw.clone(),
                    bytes: std::fs::metadata(&r.raw).map(|m| m.len()).unwrap_or(0),
                    exited,
                    last_log: last_line(&r.raw.with_extension("log")),
                }
            })
            .collect()
    }

    /// Chiede a ogni FFmpeg di chiudere il file ("q"), aspetta fino a 10
    /// secondi, poi termina chi non ha finito.
    pub fn stop(mut self) -> Result<Vec<(Track, PathBuf)>> {
        for r in &mut self.running {
            if let Some(mut stdin) = r.stdin.take() {
                let _ = stdin.write_all(b"q\n");
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        for r in &mut self.running {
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

fn last_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestTrack {
    pub source_id: String,
    pub name: String,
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
            name: track.source.name.clone(),
            kind: track.source.kind,
            file: raw.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            start_epoch: 0.0,
            timecode: String::new(),
            offset: 0.0,
            error: None,
        };
        let result = start_time(raw).and_then(|start| {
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
