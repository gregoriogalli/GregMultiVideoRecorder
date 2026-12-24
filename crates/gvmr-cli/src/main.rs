//! `gvmr`: prova i pezzi di GregMultiVideoRecorder senza interfaccia.
//!
//!   gvmr list                      camere e microfoni
//!   gvmr usb                       mappa USB e banda con i modi migliori
//!   gvmr encoders                  encoder video utilizzabili
//!   gvmr monitor 5                 anteprime e livelli per 5 secondi (conta i fotogrammi)
//!   gvmr record 10 [id ...]        registra 10 secondi (tutte le sorgenti se nessun id)
//!       --out CARTELLA  --codec copy|NOME  --keep-raw  --nick ID=NICKNAME (ripetibile)
//!
//! Con GVMR_DEMO=1 compaiono sorgenti finte generate da FFmpeg.

use std::path::PathBuf;
use std::time::Duration;

use gvmr_core::encoders::VideoCodec;
use gvmr_core::plan::{Plan, Track};
use gvmr_core::usb::{self, Selected};
use gvmr_core::{devices, session, Source, SourceKind};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("list") => list(),
        Some("usb") => usb_map(),
        Some("encoders") => encoders(),
        Some("record") => record(&args[1..]),
        Some("monitor") => monitor(&args[1..]),
        _ => {
            eprintln!("uso: gvmr list | usb | encoders | record SECONDI [id ...] [--out CARTELLA] [--codec copy|NOME] [--keep-raw] [--nick ID=NICKNAME]");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("errore: {e}");
        std::process::exit(1);
    }
}

fn default_mode(s: &Source) -> Option<gvmr_core::VideoMode> {
    usb::best_mode_within(&s.modes, 24.0, usb::periodic_budget(480))
        .or_else(|| gvmr_core::gregcam_core::best_mode(&s.modes).as_ref().and_then(|b| s.modes.iter().find(|m| *m == b)))
        .cloned()
}

fn list() -> gvmr_core::Result<()> {
    for s in devices::list_sources()? {
        let kind = if s.kind == SourceKind::Video { "video" } else { "audio" };
        println!("[{kind}] {}  ({})", s.name, s.id);
        println!("        ffmpeg: -f {} -i {}", s.input.format, s.input.device);
        if let Some(u) = &s.usb {
            println!("        usb: controller {} bus {} porte {} {:?} Mbit/s", u.controller, u.bus, u.port_path, u.speed_mbps);
        }
        if let Some(m) = default_mode(&s) {
            println!("        modo consigliato: {}x{} {:?} fps {}", m.width, m.height, m.fps, m.format);
        }
    }
    Ok(())
}

fn usb_map() -> gvmr_core::Result<()> {
    let sources = devices::list_sources()?;
    let modes: Vec<Option<gvmr_core::VideoMode>> = sources.iter().map(default_mode).collect();
    let sel: Vec<Selected> = sources.iter().zip(&modes).map(|(s, m)| Selected { source: s, mode: m.as_ref() }).collect();
    for load in usb::check(&sel) {
        println!(
            "{} {}  {:?} Mbit/s  {:.0}%  {:?}",
            if load.controller.is_empty() { "?" } else { &load.controller },
            load.bus,
            load.speed_mbps,
            load.percent(),
            load.level
        );
        for id in &load.sources {
            println!("    {id}");
        }
    }
    Ok(())
}

fn encoders() -> gvmr_core::Result<()> {
    println!("{}", gvmr_core::ffmpeg::version()?);
    for e in gvmr_core::encoders::available()? {
        let hw = if gvmr_core::encoders::is_hardware(&e) { "hardware" } else { "software" };
        println!("{e}  ({hw})");
    }
    Ok(())
}

fn record(args: &[String]) -> gvmr_core::Result<()> {
    let secs: u64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(10);
    let mut ids = Vec::new();
    let mut out = std::env::current_dir()?;
    let mut codec = VideoCodec::Copy;
    let mut keep_raw = false;
    let mut nicks: Vec<(String, String)> = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = PathBuf::from(it.next().cloned().unwrap_or_default()),
            "--codec" => {
                codec = match it.next().map(String::as_str) {
                    Some("copy") | None => VideoCodec::Copy,
                    Some(n) => VideoCodec::Encoder(n.into()),
                }
            }
            "--keep-raw" => keep_raw = true,
            "--nick" => nicks.extend(it.next().and_then(|v| v.rsplit_once('=')).map(|(i, n)| (i.to_string(), n.to_string()))),
            id => ids.push(id.to_string()),
        }
    }
    let sources: Vec<Source> = devices::list_sources()?
        .into_iter()
        .filter(|s| ids.is_empty() || ids.contains(&s.id))
        .map(|mut s| {
            s.nickname = nicks.iter().find(|(id, _)| *id == s.id).map(|(_, n)| n.clone());
            s
        })
        .collect();
    if sources.is_empty() {
        eprintln!("nessuna sorgente");
        return Ok(());
    }
    let fallback = gvmr_core::encoders::available()?.into_iter().next();
    let now = chrono::Local::now();
    let plan = Plan {
        folder: out.join(session::session_folder_name(&now)),
        tracks: sources
            .iter()
            .map(|s| Track { source: s.clone(), mode: default_mode(s), codec: codec.clone(), gregcam_profile: None, fallback_encoder: fallback.clone() })
            .collect(),
        sample_rate: 48_000,
    };
    println!("registro {secs} s in {}", plan.folder.display());
    let mut rec = session::Recorder::start(&plan, None, None)?;
    let mut reported = std::collections::HashSet::new();
    for _ in 0..secs {
        std::thread::sleep(Duration::from_secs(1));
        for st in rec.status() {
            if let Some(code) = st.exited {
                if reported.insert(st.source_id.clone()) {
                    eprintln!("{} si e fermato ({code}): {}", st.name, st.last_log.unwrap_or_default());
                }
            }
        }
    }
    let rate = rec.sample_rate();
    let folder = rec.folder.clone();
    let recorded = rec.stop()?;
    let manifest = session::finalize(&folder, &recorded, rate, keep_raw)?;
    println!("{}", serde_json::to_string_pretty(&manifest)?);
    Ok(())
}

fn monitor(args: &[String]) -> gvmr_core::Result<()> {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    let secs: u64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(5);
    let sources = devices::list_sources()?;
    let tracks: Vec<Track> = sources
        .iter()
        .map(|s| Track { source: s.clone(), mode: default_mode(s), codec: VideoCodec::Copy, gregcam_profile: None, fallback_encoder: None })
        .collect();
    type Stats = BTreeMap<String, (usize, usize, f32)>;
    let stats: Arc<Mutex<Stats>> = Default::default();
    let st = stats.clone();
    let sink: gvmr_core::monitor::Sink = Arc::new(move |ev| {
        let mut m = st.lock().unwrap();
        match ev {
            gvmr_core::monitor::MonitorEvent::Frame { source_id, jpeg } => {
                let e = m.entry(source_id).or_default();
                e.0 += 1;
                e.1 = jpeg.len();
            }
            gvmr_core::monitor::MonitorEvent::Level { source_id, peak_db, .. } => {
                let e = m.entry(source_id).or_default();
                e.0 += 1;
                e.2 = peak_db;
            }
        }
    });
    let focus = sources.iter().find(|s| s.kind == SourceKind::Video).map(|s| s.id.clone());
    let mut mon = session::Monitor::start(&tracks, 48_000, sink, focus.as_deref());
    std::thread::sleep(Duration::from_secs(secs));
    for st in mon.status() {
        if let Some(code) = st.exited {
            eprintln!("{} non disponibile ({code}): {}", st.name, st.last_log.unwrap_or_default());
        }
    }
    mon.stop();
    for (id, (n, bytes, peak)) in stats.lock().unwrap().iter() {
        println!("{id}: {n} eventi, ultimo JPEG {bytes} byte, picco {peak:.1} dBFS");
    }
    Ok(())
}
