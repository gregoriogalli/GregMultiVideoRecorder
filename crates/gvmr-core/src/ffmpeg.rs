//! Dove trovare FFmpeg e come lanciarlo.
//!
//! Ordine: variabile `GVMR_FFMPEG`, poi il binario accanto all'eseguibile
//! (l'app Tauri lo installa li come sidecar), poi il PATH.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::{Error, Result};

const EXE: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

pub fn locate() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("GVMR_FFMPEG") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Ok(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join(EXE);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(EXE);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err(Error::FfmpegMissing("ne accanto all'app ne nel PATH".into()))
}

/// Lo stesso per ffprobe, che sta sempre accanto a ffmpeg.
pub fn locate_probe() -> Result<PathBuf> {
    let ff = locate()?;
    let name = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    let p = ff.with_file_name(name);
    if p.is_file() { Ok(p) } else { Err(Error::FfmpegMissing("ffprobe".into())) }
}

pub fn command() -> Result<Command> {
    let mut cmd = Command::new(locate()?);
    cmd.arg("-hide_banner").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// Lancia FFmpeg e restituisce stdout e stderr insieme (le liste dei
/// dispositivi FFmpeg le scrive su stderr, e termina con errore apposta).
pub fn run_collect(args: &[&str]) -> Result<String> {
    let out = command()?.args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).output()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(text)
}

/// Prima riga di `ffmpeg -version`, es. "ffmpeg version 7.1".
pub fn version() -> Result<String> {
    let text = run_collect(&["-version"])?;
    Ok(text.lines().next().unwrap_or_default().to_string())
}
