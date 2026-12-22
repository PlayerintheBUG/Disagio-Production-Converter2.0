//! Modulo per il calcolo della dimensione stimata del file di output.
//!
//! Questo modulo fornisce funzionalita per calcolare la dimensione approssimativa
//! del file convertito, suddivisa per stream audio e video.

use crate::catalog::Catalog;
use crate::model::{CodecConfig, Job, OutStream, StreamKind};
use crate::probe::ProbeResult;
use std::collections::HashMap;
use crate::trf;

/// Dimensione stimata per tipologia di stream
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamSizeEstimate {
    /// Dimensione in bytes
    pub bytes: u64,
    /// Dimensione in KB
    pub kb: f64,
    /// Dimensione in MB
    pub mb: f64,
    /// Dimensione in GB
    pub gb: f64,
}

impl StreamSizeEstimate {
    pub fn new(bytes: u64) -> Self {
        Self {
            bytes,
            kb: bytes as f64 / 1024.0,
            mb: bytes as f64 / (1024.0 * 1024.0),
            gb: bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        }
    }

    /// Formatta la dimensione in modo leggibile
    pub fn format(&self) -> String {
        if self.gb >= 1.0 {
            format!("{:.2} GB", self.gb)
        } else if self.mb >= 1.0 {
            format!("{:.2} MB", self.mb)
        } else if self.kb >= 1.0 {
            format!("{:.2} KB", self.kb)
        } else {
            format!("{} B", self.bytes)
        }
    }

    /// Formatta la dimensione in modo compatto (es: "1.23 GB")
    pub fn format_short(&self) -> String {
        if self.gb >= 1.0 {
            format!("{:.2} GB", self.gb)
        } else if self.mb >= 1.0 {
            format!("{:.2} MB", self.mb)
        } else {
            format!("{:.2} KB", self.kb)
        }
    }
}

/// Dimensione stimata totale con suddivisione per tipo
#[derive(Debug, Clone, Copy, Default)]
pub struct EstimatedSize {
    /// Dimensione stimata per stream video
    pub video: StreamSizeEstimate,
    /// Dimensione stimata per stream audio
    pub audio: StreamSizeEstimate,
    /// Dimensione stimata per stream sottotitoli
    pub subtitle: StreamSizeEstimate,
    /// Dimensione totale
    pub total: StreamSizeEstimate,
    /// Incertezza tipica della stima, in percentuale (copia ±3%, bitrate fisso ±8%,
    /// CRF/CQ ±35%).
    pub uncertainty_pct: u8,
}

impl EstimatedSize {
    pub fn new(video_bytes: u64, audio_bytes: u64, subtitle_bytes: u64) -> Self {
        Self {
            video: StreamSizeEstimate::new(video_bytes),
            audio: StreamSizeEstimate::new(audio_bytes),
            subtitle: StreamSizeEstimate::new(subtitle_bytes),
            total: StreamSizeEstimate::new(video_bytes + audio_bytes + subtitle_bytes),
            uncertainty_pct: 0,
        }
    }

    /// Formatta la stima completa
    pub fn format(&self) -> String {
        let mut parts = Vec::new();
        if self.video.bytes > 0 {
            parts.push(format!("Video: {}", self.video.format()));
        }
        if self.audio.bytes > 0 {
            parts.push(format!("Audio: {}", self.audio.format()));
        }
        if self.subtitle.bytes > 0 {
            parts.push(trf!("Sottotitoli: {}", "Subtitles: {}", self.subtitle.format()));
        }
        parts.push(trf!("Totale: {}", "Total: {}", self.total.format()));
        parts.join(" | ")
    }

    /// Formatta in modo compatto per l'interfaccia
    pub fn format_compact(&self) -> String {
        let mut parts = Vec::new();
        if self.video.bytes > 0 {
            parts.push(format!("Video ~{}", self.video.format_short()));
        }
        if self.audio.bytes > 0 {
            parts.push(format!("Audio ~{}", self.audio.format_short()));
        }
        if self.subtitle.bytes > 0 {
            parts.push(trf!("Sottotitoli ~{}", "Subtitles ~{}", self.subtitle.format_short()));
        }
        let mut total = trf!("Totale ~{}", "Total ~{}", self.total.format_short());
        if self.uncertainty_pct > 0 {
            total.push_str(&format!(" (±{}%)", self.uncertainty_pct));
        }
        parts.push(total);
        parts.join(" + ")
    }
}

/// Estrae il bitrate da un parametro, cercando vari nomi possibili
fn extract_bitrate_from_params(params: &HashMap<String, serde_json::Value>) -> Option<u64> {
    // Nomi comuni per il parametro bitrate
    let bitrate_keys = [
        "bitrate", "b", "b_v", "b:a", "video_bitrate", "audio_bitrate", "target_bitrate", "abr", "vbr",
    ];

    for key in &bitrate_keys {
        if let Some(value) = params.get(*key) {
            if let Some(num) = value.as_f64() {
                // Numeri piccoli = kbps (valori da interfaccia), grandi = bit/s.
                if num >= 10_000.0 {
                    return Some(num as u64);
                } else if num > 1.0 {
                    return Some((num * 1000.0) as u64);
                }
            } else if let Some(str_val) = value.as_str() {
                if let Ok(parsed) = parse_bitrate_string(str_val) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

/// Parsa stringhe di bitrate come "1000k", "1M", "500K", "2000", etc.
fn parse_bitrate_string(s: &str) -> Result<u64, ()> {
    let s = s.trim().to_lowercase();

    if s.ends_with('k') || s.ends_with("kbps") || s.ends_with("kbit") {
        let num_str = s.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
        if let Ok(num) = num_str.parse::<f64>() {
            Ok((num * 1000.0) as u64)
        } else {
            Err(())
        }
    } else if s.ends_with('m') || s.ends_with("mbps") || s.ends_with("mbit") {
        let num_str = s.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
        if let Ok(num) = num_str.parse::<f64>() {
            Ok((num * 1_000_000.0) as u64)
        } else {
            Err(())
        }
    } else if s.ends_with('g') || s.ends_with("gbps") || s.ends_with("gbit") {
        let num_str = s.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ');
        if let Ok(num) = num_str.parse::<f64>() {
            Ok((num * 1_000_000_000.0) as u64)
        } else {
            Err(())
        }
    } else if let Ok(num) = s.parse::<f64>() {
        // Come ffmpeg: un numero senza suffisso è in bit/s.
        Ok(num as u64)
    } else {
        Err(())
    }
}

/// Bitrate predefiniti per codec comuni (in bps)
fn get_default_bitrate_for_codec(codec_id: &str) -> Option<u64> {
    let codec_lower = codec_id.to_lowercase();

    if codec_lower.contains("x264") || codec_lower.contains("h264") || codec_lower.contains("avc") {
        Some(2_500_000)
    } else if codec_lower.contains("x265") || codec_lower.contains("h265") || codec_lower.contains("hevc") {
        Some(1_500_000)
    } else if codec_lower.contains("libvpx") || codec_lower.contains("vp9") {
        Some(2_000_000)
    } else if codec_lower.contains("libaom") || codec_lower.contains("av1") {
        Some(1_500_000)
    } else if codec_lower.contains("prores") {
        Some(5_000_000)
    } else if codec_lower.contains("dnxhr") || codec_lower.contains("dnxhd") {
        Some(3_000_000)
    } else if codec_lower.contains("mpeg2") || codec_lower.contains("m2v") {
        Some(4_000_000)
    } else if codec_lower.contains("ffv1") {
        Some(3_000_000)
    } else if codec_lower.contains("aac") {
        Some(128_000)
    } else if codec_lower.contains("opus") || codec_lower.contains("libopus") {
        Some(96_000)
    } else if codec_lower.contains("mp3") || codec_lower.contains("libmp3lame") {
        Some(128_000)
    } else if codec_lower.contains("flac") {
        Some(700_000)
    } else if codec_lower.contains("pcm") || codec_lower.contains("wav") {
        Some(1_411_200)
    } else if codec_lower.contains("dsd") {
        Some(2_822_400)
    } else if codec_lower.contains("vorbis") || codec_lower.contains("libvorbis") {
        Some(128_000)
    } else if codec_lower.contains("sub") || codec_lower.contains("srt") || codec_lower.contains("ass") {
        Some(1000)
    } else {
        None
    }
}

/// Incertezza tipica (in %) di ciascun metodo di stima.
const UNC_COPY: f64 = 3.0;
const UNC_BITRATE: f64 = 8.0;
const UNC_MODEL: f64 = 35.0;
const UNC_GUESS: f64 = 50.0;

/// Valore numerico di un parametro (esplicito o predefinito del TOML).
fn param_number(id: &str, params: &HashMap<String, serde_json::Value>, catalog: &Catalog, key: &str) -> Option<f64> {
    match params.get(key) {
        Some(serde_json::Value::Null) => None,
        Some(v) => v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())),
        None => catalog
            .get_codec(id)
            .and_then(|c| c.get_param(key))
            .and_then(|p| p.default.as_ref())
            .and_then(|v| v.as_f64()),
    }
}

/// Stima (bit/s, incertezza %) di un flusso.
fn estimate_stream_bitrate(stream: &OutStream, catalog: &Catalog, probe: Option<&ProbeResult>) -> (f64, f64) {
    let src = probe.and_then(|p| p.stream_by_index(stream.source_index));
    match &stream.codec {
        CodecConfig::Copy => match stream.kind {
            StreamKind::Video => {
                if let Some(b) = src.and_then(|s| s.bit_rate) {
                    (b as f64, UNC_COPY)
                } else if let Some(b) = probe.and_then(crate::quality::source_video_bitrate) {
                    (b, UNC_BITRATE)
                } else {
                    (2_500_000.0, UNC_GUESS)
                }
            }
            StreamKind::Audio => match src {
                Some(s) if s.bit_rate.is_some() => (s.bit_rate.unwrap() as f64, UNC_COPY),
                Some(s) => (crate::quality::audio_stream_bitrate(s), UNC_BITRATE),
                None => (128_000.0, UNC_GUESS),
            },
            _ => (src.and_then(|s| s.bit_rate).map(|b| b as f64).unwrap_or(1_000.0), UNC_COPY),
        },
        CodecConfig::Encode { id, params } => {
            // 1. Bitrate esplicito
            if let Some(b) = extract_bitrate_from_params(params) {
                return (b as f64, UNC_BITRATE);
            }
            let family = crate::quality::codec_family(id);
            match stream.kind {
                StreamKind::Video => {
                    // 2. ProRes/DNxHR: bitrate fissato dal profilo e dalla risoluzione
                    if crate::quality::is_intra_codec(id) {
                        let profile = params
                            .get("profile")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .or_else(|| {
                                catalog
                                    .get_codec(id)
                                    .and_then(|c| c.get_param("profile"))
                                    .and_then(|p| p.default.as_ref())
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                            })
                            .unwrap_or_default();
                        let src_v = probe.and_then(crate::quality::VideoSource::from_probe);
                        let (sw, sh, fps) = src_v.as_ref().map(|v| (v.width, v.height, v.fps)).unwrap_or((1920, 1080, 25.0));
                        let (fw, fh) = crate::batch::dst_dims_from_filters(&stream.filters);
                        let (dw, dh) = crate::batch::output_dims(sw, sh, fw, fh);
                        if let Some(b) = crate::quality::intra_bitrate(id, &profile, dw, dh, fps) {
                            return (b, UNC_MODEL);
                        }
                    }
                    // 3. CRF/CQ → modello di bitrate
                    let key = crate::batch::rate_control_param(id);
                    if let Some(crf) = param_number(id, params, catalog, key) {
                        let src_v = probe.and_then(crate::quality::VideoSource::from_probe);
                        let (sw, sh, fps) = src_v
                            .as_ref()
                            .map(|v| (v.width, v.height, v.fps))
                            .unwrap_or((1920, 1080, 25.0));
                        let (fw, fh) = crate::batch::dst_dims_from_filters(&stream.filters);
                        let (dw, dh) = crate::batch::output_dims(sw, sh, fw, fh);
                        if let Some(model) = crate::quality::estimate_video_bitrate(id, crf, dw, dh, fps) {
                            let model = model * crate::quality::estimate_correction(id);
                            // A CRF costante raramente si supera l'equivalente del sorgente.
                            let capped = src_v
                                .as_ref()
                                .and_then(|v| crate::quality::equivalent_bitrate(v, id, dw, dh))
                                .map(|eq| model.min(eq * 1.2))
                                .unwrap_or(model);
                            return (capped, UNC_MODEL);
                        }
                    }
                    (get_default_bitrate_for_codec(id).unwrap_or(2_500_000) as f64, UNC_GUESS)
                }
                StreamKind::Audio => {
                    let s = src;
                    let ch = s.and_then(|s| s.channels).unwrap_or(2).max(1) as f64;
                    if family == "mp3" {
                        let vbr = params
                            .get("rate_control")
                            .and_then(|v| v.as_str())
                            .map(|v| v == "vbr")
                            .unwrap_or(true);
                        if vbr {
                            let q = param_number(id, params, catalog, "qscale").unwrap_or(2.0) as u32;
                            return (crate::quality::mp3_vbr_kbps(q) as f64 * 1000.0, UNC_BITRATE);
                        }
                    }
                    if family == "flac" || family == "pcm" {
                        let rate = param_number(id, params, catalog, "sample_rate")
                            .or_else(|| s.and_then(|s| s.sample_rate).map(|r| r as f64))
                            .unwrap_or(48_000.0);
                        let pcm = rate * ch * 16.0;
                        return if family == "pcm" { (pcm, UNC_COPY) } else { (pcm * 0.6, UNC_MODEL) };
                    }
                    // Bitrate predefinito del TOML (es. "128k")
                    if let Some(b) = catalog
                        .get_codec(id)
                        .and_then(|c| c.get_param("bitrate"))
                        .and_then(|p| p.default.as_ref())
                        .and_then(|v| v.as_str())
                        .and_then(|v| parse_bitrate_string(v).ok())
                    {
                        return (b as f64, UNC_BITRATE);
                    }
                    (get_default_bitrate_for_codec(id).unwrap_or(128_000) as f64, UNC_GUESS)
                }
                _ => (1_000.0, UNC_GUESS),
            }
        }
    }
}

/// Calcola la dimensione stimata totale per un job
pub fn estimate_job_size(
    job: &Job,
    catalog: &Catalog,
    probe_result: Option<&ProbeResult>,
) -> EstimatedSize {
    estimate_inner(job, catalog, probe_result, true)
}

/// Stima senza la taratura automatica: serve per aggiornare la taratura stessa.
pub fn estimate_job_size_raw(job: &Job, catalog: &Catalog, probe_result: Option<&ProbeResult>) -> u64 {
    estimate_inner(job, catalog, probe_result, false).total.bytes
}

fn estimate_inner(
    job: &Job,
    catalog: &Catalog,
    probe_result: Option<&ProbeResult>,
    calibrate: bool,
) -> EstimatedSize {
    let duration_s = job
        .clip_seconds(probe_result)
        .or_else(|| probe_result.and_then(|p| p.duration_s))
        .unwrap_or(0.0);

    let mut video_bytes: u64 = 0;
    let mut audio_bytes: u64 = 0;
    let mut subtitle_bytes: u64 = 0;
    let mut weighted_unc = 0.0;

    for stream in &job.output.streams {
        if stream.kind == StreamKind::Image {
            continue;
        }
        let (mut bps, unc) = estimate_stream_bitrate(stream, catalog, probe_result);
        if calibrate {
            if let CodecConfig::Encode { id, .. } = &stream.codec {
                bps *= crate::calibration::factor(id);
            }
        }
        let size = (bps * duration_s / 8.0) as u64;
        weighted_unc += size as f64 * unc;

        match stream.kind {
            StreamKind::Video | StreamKind::Image | StreamKind::CoverArt => {
                video_bytes += size;
            }
            StreamKind::Audio => {
                audio_bytes += size;
            }
            StreamKind::Subtitle => {
                subtitle_bytes += size;
            }
            StreamKind::Attachment | StreamKind::Data => {
                video_bytes += size;
            }
        }
    }

    let mut est = EstimatedSize::new(video_bytes, audio_bytes, subtitle_bytes);
    if est.total.bytes > 0 {
        est.uncertainty_pct = (weighted_unc / est.total.bytes as f64).round() as u8;
    }
    est
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stime a qualità costante su NVENC contro i risultati misurati su video
    /// veri (Mbit/s): devono stare entro l'incertezza dichiarata.
    #[test]
    fn test_nvenc_estimates_match_measured_files() {
        let catalog = Catalog::load_default(false);
        // (larghezza, altezza, fps, bitrate sorgente, CQ, reale)
        for (w, h, fps, src, cq, real) in [
            (1920, 1080, 24.0, 17.8, 22, 9.6),
            (3840, 2160, 30.0, 48.5, 25, 28.2),
            (2560, 1440, 60.0, 6.1, 37, 6.4),
        ] {
            let probe = ProbeResult {
                file: "v.mp4".into(),
                duration_s: Some(8.0),
                format_name: None,
                bit_rate: None,
                size_bytes: None,
                streams: vec![crate::probe::MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec_name: Some("h264".into()),
                    width: Some(w),
                    height: Some(h),
                    fps: Some(fps),
                    bit_rate: Some((src * 1e6) as u64),
                    ..Default::default()
                }],
            };
            let mut job = Job::new("v.mp4", "o.mkv");
            let params = HashMap::from([("cq".to_string(), serde_json::json!(cq))]);
            job.output.streams.push(OutStream::new_encode(StreamKind::Video, 0, "hevc_nvenc", params));
            // 8 secondi: i byte stimati coincidono con i bit al secondo
            let est = estimate_job_size_raw(&job, &catalog, Some(&probe)) as f64 / 1e6;
            assert!((est / real - 1.0).abs() < 0.35, "{}x{}: stima {:.1}, reale {}", w, h, est, real);
        }
        assert_eq!(crate::quality::estimate_correction("libx265"), 1.0);
    }
    use crate::model::{OutStream, StreamKind};
    use crate::probe::{MediaStream, ProbeResult};
    use std::path::PathBuf;

    #[test]
    fn test_stream_size_estimate_new() {
        let size = StreamSizeEstimate::new(1_048_576);
        assert_eq!(size.bytes, 1_048_576);
        assert!((size.kb - 1024.0).abs() < 0.01);
        assert!((size.mb - 1.0).abs() < 0.01);
        assert!(size.gb < 0.01);
    }

    #[test]
    fn test_stream_size_estimate_format() {
        let size = StreamSizeEstimate::new(1_048_576);
        assert_eq!(size.format(), "1.00 MB");

        let size = StreamSizeEstimate::new(1_073_741_824);
        assert_eq!(size.format(), "1.00 GB");

        let size = StreamSizeEstimate::new(500);
        assert_eq!(size.format(), "500 B");
    }

    #[test]
    fn test_extract_bitrate_from_params() {
        let mut params = HashMap::new();
        params.insert("bitrate".to_string(), serde_json::Value::from(2000));
        assert_eq!(extract_bitrate_from_params(&params), Some(2_000_000));

        let mut params = HashMap::new();
        params.insert("b".to_string(), serde_json::Value::from(1500));
        assert_eq!(extract_bitrate_from_params(&params), Some(1_500_000));

        let mut params = HashMap::new();
        params.insert("b_v".to_string(), serde_json::Value::from(2500.0));
        assert_eq!(extract_bitrate_from_params(&params), Some(2_500_000));
    }

    #[test]
    fn test_parse_bitrate_string() {
        assert_eq!(parse_bitrate_string("1000k"), Ok(1_000_000));
        assert_eq!(parse_bitrate_string("1M"), Ok(1_000_000));
        assert_eq!(parse_bitrate_string("500K"), Ok(500_000));
        assert_eq!(parse_bitrate_string("2000"), Ok(2000));
        assert_eq!(parse_bitrate_string("128000"), Ok(128_000));
        assert_eq!(parse_bitrate_string("1.5M"), Ok(1_500_000));
    }

    #[test]
    fn test_estimate_job_size_basic() {
        let catalog = Catalog::default();
        let mut job = Job::new("input.mp4", "output.mp4");

        job.output.streams.push(OutStream::new_copy(StreamKind::Video, 0));
        job.output.streams.push(OutStream::new_copy(StreamKind::Audio, 1));

        let probe = ProbeResult {
            file: PathBuf::from("input.mp4"),
            duration_s: Some(60.0),
            format_name: Some("mp4".to_string()),
            bit_rate: Some(3_000_000),
            size_bytes: None,
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec_name: Some("h264".to_string()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec_name: Some("aac".to_string()),
                    ..Default::default()
                },
            ],
        };

        let estimate = estimate_job_size(&job, &catalog, Some(&probe));

        assert!(estimate.total.bytes > 0);
        assert!(estimate.video.bytes > 0);
        assert!(estimate.audio.bytes > 0);
    }
}
