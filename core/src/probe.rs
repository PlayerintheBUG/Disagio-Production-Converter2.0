use crate::model::StreamKind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ProbeError {
    #[error("Failed to run ffprobe: {0}")]
    Io(#[from] std::io::Error),
    #[error("ffprobe failed with exit code: {0}, stderr: {1}")]
    ProcessFailed(i32, String),
    #[error("Failed to parse ffprobe json output: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaStream {
    pub index: usize,
    pub kind: StreamKind,
    pub is_attached_pic: bool,
    pub codec_name: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub pix_fmt: Option<String>,
    pub fps: Option<f64>,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub duration_s: Option<f64>,
    /// Bitrate del singolo flusso in bit/s (`bit_rate` o tag `BPS` di ffprobe).
    #[serde(default)]
    pub bit_rate: Option<u64>,
    /// Bit per campione (audio) o per componente (video), se noti.
    #[serde(default)]
    pub bits_per_sample: Option<u32>,
    /// Numero di fotogrammi dichiarato (utile per riconoscere le immagini animate).
    #[serde(default)]
    pub nb_frames: Option<u64>,
    /// Trasferimento colore (es. `smpte2084` = HDR10/PQ, `arib-std-b67` = HLG).
    #[serde(default)]
    pub color_transfer: Option<String>,
    #[serde(default)]
    pub color_primaries: Option<String>,
    #[serde(default)]
    pub color_space: Option<String>,
    /// Intervallo dei livelli: `tv` (limitato) o `pc` (pieno).
    #[serde(default)]
    pub color_range: Option<String>,
    /// Frequenza esatta come frazione (es. 24000/1001), da `r_frame_rate` o,
    /// se inaffidabile (video a frequenza variabile), da `avg_frame_rate`.
    #[serde(default)]
    pub frame_rate: Option<(u32, u32)>,
    /// Rotazione in gradi da applicare per la visione (telefoni): 0, 90, 180, 270.
    #[serde(default)]
    pub rotation: u32,
    /// Proporzioni del pixel se diverse da 1:1 (DVD, SVCD…).
    #[serde(default)]
    pub sample_aspect: Option<(u32, u32)>,
    /// `true` se il video è interlacciato (DVD, TV, videocamere).
    #[serde(default)]
    pub interlaced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub file: PathBuf,
    pub duration_s: Option<f64>,
    pub format_name: Option<String>,
    pub bit_rate: Option<u64>,
    /// Dimensione del file in byte (campo `size` di ffprobe).
    #[serde(default)]
    pub size_bytes: Option<u64>,
    pub streams: Vec<MediaStream>,
}

impl ProbeResult {
    pub fn video_streams(&self) -> Vec<&MediaStream> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Video).collect()
    }

    pub fn audio_streams(&self) -> Vec<&MediaStream> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Audio).collect()
    }

    pub fn subtitle_streams(&self) -> Vec<&MediaStream> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Subtitle).collect()
    }

    pub fn stream_by_index(&self, index: usize) -> Option<&MediaStream> {
        self.streams.iter().find(|s| s.index == index)
    }
}

// Low-level serde structs for ffprobe JSON format
#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    format: Option<FfprobeFormat>,
}

#[derive(Deserialize)]
struct FfprobeStream {
    index: usize,
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    r_frame_rate: Option<String>,
    avg_frame_rate: Option<String>,
    channels: Option<u32>,
    sample_rate: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
    bits_per_raw_sample: Option<String>,
    bits_per_sample: Option<u32>,
    nb_frames: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    color_space: Option<String>,
    color_range: Option<String>,
    sample_aspect_ratio: Option<String>,
    field_order: Option<String>,
    #[serde(default)]
    side_data_list: Vec<serde_json::Value>,
    #[serde(default)]
    disposition: Option<HashMap<String, i32>>,
    #[serde(default)]
    tags: Option<HashMap<String, String>>,
}

#[derive(Deserialize)]
struct FfprobeFormat {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
    size: Option<String>,
}

fn parse_frame_rate(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 2 {
        let num: f64 = parts[0].parse().ok()?;
        let den: f64 = parts[1].parse().ok()?;
        if den > 0.0 {
            return Some(num / den);
        }
    } else if let Ok(val) = s.parse::<f64>() {
        if val > 0.0 {
            return Some(val);
        }
    }
    None
}

/// Legge una frazione `a/b` o `a:b` con termini positivi.
fn parse_ratio(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once(['/', ':'])?;
    let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (a > 0 && b > 0).then_some((a, b))
}

/// Frequenza da usare quando serve un ritmo costante. `r_frame_rate` è quella
/// giusta per quasi tutti i file, ma nei video a frequenza variabile può essere
/// enorme (es. 90000/1): in quel caso vale la media.
fn pick_frame_rate(r: Option<&str>, avg: Option<&str>) -> Option<(u32, u32)> {
    let value = |f: (u32, u32)| f.0 as f64 / f.1 as f64;
    let r = r.and_then(parse_ratio);
    let avg = avg.and_then(parse_ratio);
    match (r, avg) {
        (Some(r), Some(a)) if value(r) > 121.0 && value(r) > value(a) * 1.5 => Some(a),
        (Some(r), _) if value(r) <= 1000.0 => Some(r),
        (_, a) => a,
    }
}

/// Rotazione di visione (0/90/180/270) dalla matrice di visualizzazione.
fn display_rotation(side_data: &[serde_json::Value]) -> u32 {
    side_data
        .iter()
        .find_map(|d| d.get("rotation").and_then(|r| r.as_f64()))
        .map(|deg| ((((-deg / 90.0).round() as i64) * 90).rem_euclid(360)) as u32)
        .unwrap_or(0)
}

pub fn probe_file(path: &Path) -> Result<ProbeResult, ProbeError> {
    probe_file_with_program(Path::new("ffprobe"), path)
}

pub fn probe_file_with_program(ffprobe_bin: &Path, path: &Path) -> Result<ProbeResult, ProbeError> {
    let mut cmd = Command::new(ffprobe_bin);
    crate::hide_console_window(&mut cmd);
    let output = cmd
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            "-i",
        ])
        .arg(path)
        .output()?;

    if !output.status.success() {
        let code = output.status.code().unwrap_or(-1);
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(ProbeError::ProcessFailed(code, err));
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout)?;

    let mut duration_s = None;
    let mut format_name = None;
    let mut bit_rate = None;
    let mut size_bytes = None;

    if let Some(f) = parsed.format {
        size_bytes = f.size.as_deref().and_then(|v| v.parse::<u64>().ok());
        format_name = f.format_name;
        if let Some(dur_str) = f.duration {
            duration_s = dur_str.parse::<f64>().ok();
        }
        if let Some(br_str) = f.bit_rate {
            bit_rate = br_str.parse::<u64>().ok();
        }
    }

    let streams = parsed
        .streams
        .into_iter()
        .map(|s| {
            let is_attached_pic = s
                .disposition
                .as_ref()
                .and_then(|d| d.get("attached_pic"))
                .map(|&v| v == 1)
                .unwrap_or(false);

            let kind = if is_attached_pic {
                StreamKind::CoverArt
            } else {
                match s.codec_type.as_deref() {
                    Some("video") => StreamKind::Video,
                    Some("audio") => StreamKind::Audio,
                    Some("subtitle") => StreamKind::Subtitle,
                    Some("attachment") => StreamKind::Attachment,
                    Some("data") => StreamKind::Data,
                    _ => StreamKind::Data,
                }
            };

            let fps = s
                .avg_frame_rate
                .as_deref()
                .and_then(parse_frame_rate)
                .or_else(|| s.r_frame_rate.as_deref().and_then(parse_frame_rate));

            let sample_rate = s.sample_rate.as_deref().and_then(|r| r.parse::<u32>().ok());
            let stream_duration = s.duration.as_deref().and_then(|d| d.parse::<f64>().ok());

            let mut language = None;
            let mut title = None;
            let mut tag_bps: Option<u64> = None;
            if let Some(tags) = s.tags {
                let mut lang_val = None;
                let mut language_val = None;
                for (k, v) in tags {
                    let k_lower = k.to_lowercase();
                    if k_lower == "language" {
                        language_val = Some(v);
                    } else if k_lower == "lang" {
                        lang_val = Some(v);
                    } else if k_lower == "title" {
                        title = Some(v);
                    } else if k_lower == "bps" || k_lower.starts_with("bps-") {
                        // Matroska: tag statistici scritti da mkvmerge/ffmpeg
                        if tag_bps.is_none() {
                            tag_bps = v.trim().parse::<u64>().ok();
                        }
                    }
                }
                language = language_val.or(lang_val);
            }

            MediaStream {
                index: s.index,
                kind,
                is_attached_pic,
                codec_name: s.codec_name,
                width: s.width,
                height: s.height,
                pix_fmt: s.pix_fmt,
                fps,
                channels: s.channels,
                sample_rate,
                language,
                title,
                duration_s: stream_duration,
                bit_rate: s
                    .bit_rate
                    .as_deref()
                    .and_then(|b| b.parse::<u64>().ok())
                    .filter(|&b| b > 0)
                    .or(tag_bps),
                bits_per_sample: s
                    .bits_per_raw_sample
                    .as_deref()
                    .and_then(|b| b.parse::<u32>().ok())
                    .or(s.bits_per_sample)
                    .filter(|b| *b > 0),
                nb_frames: s.nb_frames.as_deref().and_then(|n| n.parse::<u64>().ok()),
                color_transfer: s.color_transfer,
                color_primaries: s.color_primaries,
                color_space: s.color_space,
                color_range: s.color_range,
                frame_rate: pick_frame_rate(s.r_frame_rate.as_deref(), s.avg_frame_rate.as_deref()),
                rotation: display_rotation(&s.side_data_list),
                sample_aspect: s
                    .sample_aspect_ratio
                    .as_deref()
                    .and_then(parse_ratio)
                    .filter(|(a, b)| a != b),
                interlaced: matches!(s.field_order.as_deref(), Some("tt" | "bb" | "tb" | "bt")),
            }
        })
        .collect();

    Ok(ProbeResult {
        file: path.to_path_buf(),
        duration_s,
        format_name,
        bit_rate,
        size_bytes,
        streams,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pick_frame_rate() {
        assert_eq!(pick_frame_rate(Some("24000/1001"), Some("24000/1001")), Some((24000, 1001)));
        // frequenza variabile: r_frame_rate è la base dei tempi, non la frequenza
        assert_eq!(pick_frame_rate(Some("90000/1"), Some("2997/100")), Some((2997, 100)));
        assert_eq!(pick_frame_rate(Some("120/1"), Some("120/1")), Some((120, 1)));
        assert_eq!(pick_frame_rate(Some("0/0"), Some("25/1")), Some((25, 1)));
        assert_eq!(pick_frame_rate(None, Some("0/0")), None);
    }

    #[test]
    fn test_display_rotation() {
        let m = |r: f64| vec![serde_json::json!({"side_data_type": "Display Matrix", "rotation": r})];
        assert_eq!(display_rotation(&m(-90.0)), 90);
        assert_eq!(display_rotation(&m(90.0)), 270);
        assert_eq!(display_rotation(&m(180.0)), 180);
        assert_eq!(display_rotation(&[]), 0);
    }

    #[test]
    fn test_probe_synthetic_file() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let sample_path = temp_dir.path().join("test_sample.mkv");

        // Generate a 1-second sample using ffmpeg lavfi
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
                "-y",
                "-hide_banner",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=320x240:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=1:frequency=440",
                "-c:v",
                "ffv1",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&sample_path);
        crate::hide_console_window(&mut cmd);
        let status = cmd.status().expect("ffmpeg lavfi execution failed");

        assert!(status.success(), "Failed to generate synthetic test file");

        let probe = probe_file(&sample_path).expect("probe_file failed");
        assert_eq!(probe.streams.len(), 2);
        assert_eq!(probe.video_streams().len(), 1);
        assert_eq!(probe.audio_streams().len(), 1);

        let v = probe.video_streams()[0];
        assert_eq!(v.width, Some(320));
        assert_eq!(v.height, Some(240));
        assert_eq!(v.fps, Some(25.0));

        let a = probe.audio_streams()[0];
        assert_eq!(a.channels, Some(1));
    }
}
