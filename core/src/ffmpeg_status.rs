//! Controllo di ffmpeg e ffprobe: ci sono? di che versione? con quali codificatori?

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct FfmpegStatus {
    /// Versione di ffmpeg; `None` se non c'è o non parte.
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    /// Codificatori compilati in questo ffmpeg (vuoto se non è stato possibile chiederlo).
    pub encoders: HashSet<String>,
}

impl FfmpegStatus {
    pub fn is_ready(&self) -> bool {
        self.ffmpeg.is_some() && self.ffprobe.is_some()
    }
}

pub fn check(ffmpeg: &Path, ffprobe: &Path) -> FfmpegStatus {
    FfmpegStatus {
        ffmpeg: version(ffmpeg),
        ffprobe: version(ffprobe),
        encoders: crate::catalog::query_available_ffmpeg_encoders_with(ffmpeg).unwrap_or_default(),
    }
}

/// La versione che il programma dichiara (`ffmpeg version n9.1 Copyright…` → `n9.1`).
fn version(program: &Path) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(["-hide_banner", "-version"]);
    crate::hide_console_window(&mut cmd);
    let o = cmd.output().ok().filter(|o| o.status.success())?;
    parse_version(&String::from_utf8_lossy(&o.stdout))
}

fn parse_version(text: &str) -> Option<String> {
    let mut words = text.lines().next()?.split_whitespace();
    let is_ours = words.next().is_some_and(|w| w.starts_with("ff"));
    (is_ours && words.next() == Some("version")).then(|| words.next().unwrap_or("?").to_string())
}

/// Il comando per installare ffmpeg su questo sistema, se si riesce a capirlo.
pub fn install_command() -> Option<&'static str> {
    if cfg!(windows) {
        return Some("winget install Gyan.FFmpeg");
    }
    if cfg!(target_os = "macos") {
        return Some("brew install ffmpeg");
    }
    install_command_for(&std::fs::read_to_string("/etc/os-release").unwrap_or_default())
}

/// Sceglie il comando dalla famiglia della distribuzione (`ID` e `ID_LIKE` di os-release).
fn install_command_for(os_release: &str) -> Option<&'static str> {
    let families: Vec<String> = os_release
        .lines()
        .filter_map(|l| l.strip_prefix("ID=").or_else(|| l.strip_prefix("ID_LIKE=")))
        .flat_map(|v| v.trim_matches('"').split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .collect();
    let is = |names: &[&str]| families.iter().any(|f| names.contains(&f.as_str()));
    if is(&["arch"]) {
        Some("sudo pacman -S ffmpeg")
    } else if is(&["debian", "ubuntu"]) {
        Some("sudo apt install ffmpeg")
    } else if is(&["fedora", "rhel"]) {
        Some("sudo dnf install ffmpeg-free")
    } else if is(&["suse", "opensuse"]) {
        Some("sudo zypper install ffmpeg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line() {
        assert_eq!(parse_version("ffmpeg version n9.1 Copyright (c) 2000-2026\nbuilt with").as_deref(), Some("n9.1"));
        assert_eq!(parse_version("ffprobe version 7.1.1-1ubuntu2 Copyright").as_deref(), Some("7.1.1-1ubuntu2"));
        assert_eq!(parse_version("altro programma 1.0"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn install_command_follows_the_distribution() {
        let cachy = "NAME=\"CachyOS Linux\"\nID=cachyos\nID_LIKE=arch\n";
        assert_eq!(install_command_for(cachy), Some("sudo pacman -S ffmpeg"));
        assert_eq!(install_command_for("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"), Some("sudo apt install ffmpeg"));
        assert_eq!(install_command_for("ID=fedora\n"), Some("sudo dnf install ffmpeg-free"));
        assert_eq!(install_command_for("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"), Some("sudo zypper install ffmpeg"));
        assert_eq!(install_command_for("ID=nixos\n"), None);
    }

    #[test]
    fn missing_programs_are_reported() {
        let s = check(Path::new("/non/esiste/ffmpeg"), Path::new("/non/esiste/ffprobe"));
        assert!(!s.is_ready() && s.encoders.is_empty());
        let s = check(Path::new("ffmpeg"), Path::new("ffprobe"));
        assert!(s.is_ready() && s.encoders.contains("aac"), "{:?}", s.ffmpeg);
    }
}
