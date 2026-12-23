use crate::catalog::Catalog;
use crate::model::{AudioRule, CodecConfig, Job, JobTemplate, SubtitleRule, VideoRule};
use crate::validate::paths_refer_to_same_file;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::i18n::tr;
use crate::trf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    Other,
}

impl MediaKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            MediaKind::Video => "Video",
            MediaKind::Audio => "Audio",
            MediaKind::Image => tr("Immagine", "Image"),
            MediaKind::Other => tr("Altro", "Other"),
        }
    }
}

/// Estensioni riconosciute come video.
pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "mov", "avi", "webm", "m4v", "ts", "m2ts", "mts", "wmv", "flv", "vob", "ogv", "mpg", "mpeg",
    "m2v", "3gp", "3g2", "mxf", "divx", "asf", "rm", "rmvb", "f4v",
];
/// Estensioni riconosciute come audio.
pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "wav", "opus", "m4a", "ogg", "oga", "aac", "wma", "aif", "aiff", "alac", "ape", "wv", "dsf", "dff",
    "ac3", "eac3", "dts", "mka", "caf", "tta", "mp2", "amr",
];
/// Estensioni riconosciute come immagini.
pub const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "bmp", "tiff", "tif", "gif", "tga", "heic", "heif", "hif", "avif", "jxl", "apng",
];
/// Foto RAW delle fotocamere: ffmpeg non sa svilupparle (niente bilanciamento del bianco né
/// profilo colore) e ne tirerebbe fuori immagini scure e con i colori sbagliati.
pub const RAW_EXTS: &[&str] = &[
    "dng", "raw", "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "raf", "rw2", "orf", "pef", "srw", "x3f",
    "3fr", "iiq", "erf", "kdc", "dcr", "mrw", "rwl",
];

pub fn is_raw_ext(ext: &str) -> bool {
    RAW_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

pub fn is_image_ext(ext: &str) -> bool {
    let e = ext.to_lowercase();
    IMAGE_EXTS.contains(&e.as_str())
}

pub fn detect_media_kind(path: &Path) -> MediaKind {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if is_video_ext(ext) {
        MediaKind::Video
    } else if is_audio_ext(ext) {
        MediaKind::Audio
    } else if is_image_ext(ext) {
        MediaKind::Image
    } else {
        MediaKind::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QualityTier {
    High,
    #[default]
    Medium,
    Low,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SizeCap {
    Megabytes(f64),
    PercentReduction(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AutoOptions {
    pub size_cap: Option<SizeCap>,
    pub use_bpp_probe: bool,
}

/// Modalità di determinazione della qualità video.
/// `Manual` = usa i parametri scelti dall'utente nel pannello del codec (comportamento originale).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum QualityMode {
    #[default]
    Manual,
    Preset(QualityTier),
    Fixed { param_id: String, value: f64 },
    Auto(AutoOptions),
}

/// Modalità di determinazione del bitrate audio.
/// `Manual` = usa il bitrate scelto dall'utente; `Auto` = calcolato dai canali sorgente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioQualityMode {
    #[default]
    Manual,
    Auto,
}

impl QualityMode {
    /// Auto "stessa qualità del sorgente", con analisi del sorgente attiva.
    pub fn auto_default() -> Self {
        QualityMode::Auto(AutoOptions {
            size_cap: None,
            use_bpp_probe: true,
        })
    }

    pub fn label(&self) -> String {
        match self {
            QualityMode::Manual => tr("Manuale (parametri codec)", "Manual (codec parameters)").to_string(),
            QualityMode::Preset(QualityTier::High) => tr("Preset: Alta", "Preset: High").to_string(),
            QualityMode::Preset(QualityTier::Medium) => tr("Preset: Media", "Preset: Medium").to_string(),
            QualityMode::Preset(QualityTier::Low) => tr("Preset: Bassa", "Preset: Low").to_string(),
            QualityMode::Fixed { value, .. } => trf!("Fissa: {}", "Fixed: {}", value),
            QualityMode::Auto(opts) => match &opts.size_cap {
                Some(SizeCap::Megabytes(mb)) => format!("Auto: max {} MB", mb),
                Some(SizeCap::PercentReduction(pct)) => format!("Auto: -{}%", pct),
                None => tr("Auto (stessa qualità del sorgente)", "Auto (same quality as source)").to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedQuality {
    pub cq: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    pub extra_params: HashMap<String, serde_json::Value>,
    pub summary: String,
    /// Qualcosa che l'utente deve sapere prima di avviare (es. limite troppo stretto).
    #[serde(default)]
    pub warning: Option<String>,
}

/// Id del parametro di controllo qualità (rate control) per famiglia di encoder.
pub fn rate_control_param(codec_id: &str) -> &'static str {
    if crate::quality::is_qscale_encoder(codec_id) {
        "qscale"
    } else if codec_id == "vp9_vaapi" {
        "global_quality"
    } else if codec_id.ends_with("_vulkan") {
        "qp"
    } else if codec_id.ends_with("_nvenc") {
        "cq"
    } else if codec_id.ends_with("_vaapi") {
        "qp"
    } else if codec_id.ends_with("_qsv") {
        "global_quality"
    } else if codec_id.ends_with("_amf") {
        "qp_i"
    } else {
        "crf"
    }
}

fn crf_max_for(codec_id: &str) -> i32 {
    crate::quality::quality_max(codec_id)
}

/// Chiavi dei parametri di rate control da neutralizzare in modalità bitrate.
const RATE_CONTROL_KEYS: &[&str] = &["crf", "cq", "qp", "global_quality", "qp_i", "qp_p", "qscale"];

/// Formato pixel richiesto da un profilo intra (DNxHR LB/SQ/HQ accettano solo 8 bit).
fn intra_pix_fmt(codec_id: &str, profile: &str) -> &'static str {
    match (codec_id.starts_with("prores"), profile) {
        (true, "4444" | "4444xq") => "yuva444p10le",
        (true, _) => "yuv422p10le",
        (false, "dnxhr_hqx") => "yuv422p10le",
        (false, "dnxhr_444") => "yuv444p10le",
        (false, _) => "yuv422p",
    }
}

/// Ciò che serve sapere del lavoro per rispettare un limite di dimensione.
#[derive(Debug, Clone, Copy, Default)]
pub struct SizeContext {
    pub source_bytes: Option<u64>,
    /// Bitrate di tutte le tracce audio in uscita, sommate.
    pub audio_kbps: Option<u32>,
    /// Durata del pezzo da convertire, se è stato impostato un taglio.
    pub clip_s: Option<f64>,
}

/// Quanto spazio resta al video dentro un limite di dimensione.
struct SizeBudget {
    limit_bytes: f64,
    seconds: f64,
    audio_bps: f64,
    /// Bit/s per il video, tolti audio e struttura del file (può essere negativo).
    video_bps: f64,
}

const MB: f64 = 1024.0 * 1024.0;

impl SizeContext {
    /// `None` se manca la durata, o la dimensione del sorgente per una riduzione in %.
    fn budget(&self, cap: &SizeCap, full_duration_s: Option<f64>) -> Option<SizeBudget> {
        let full = full_duration_s.filter(|s| *s > 0.0)?;
        let seconds = self.clip_s.filter(|s| *s > 0.0).unwrap_or(full);
        let limit_bytes = match cap {
            SizeCap::Megabytes(mb) if *mb > 0.0 => mb * MB,
            SizeCap::Megabytes(_) => return None,
            SizeCap::PercentReduction(pct) => {
                let source = self.source_bytes.filter(|s| *s > 0)? as f64;
                source * (seconds / full) * (1.0 - pct.clamp(0.0, 99.0) / 100.0)
            }
        };
        let audio_bps = self.audio_kbps.unwrap_or(0) as f64 * 1000.0;
        // Il contenitore spende qualche byte per ogni pacchetto (circa 10 kbit/s); il 2% è
        // margine per l'imprecisione dei codificatori, che in più all'inizio riempiono il loro
        // buffer: su NVENC pesa circa mezzo secondo, molto per un video breve (misurato).
        let video_bps = limit_bytes * 8.0 * 0.98 / (seconds + 0.5) - audio_bps - 10_000.0;
        Some(SizeBudget { limit_bytes, seconds, audio_bps, video_bps })
    }
}

impl SizeBudget {
    /// Dimensione del file (in MB) con questo bitrate video.
    fn megabytes_at(&self, video_bps: f64) -> f64 {
        (video_bps + self.audio_bps) * self.seconds / 8.0 / MB
    }

    fn limit_text(&self) -> String {
        megabytes_text(self.limit_bytes / MB)
    }
}

/// `8,5 MB`, `120 MB`
fn megabytes_text(mb: f64) -> String {
    if mb < 10.0 && (mb - mb.round()).abs() > 0.05 {
        let s = format!("{:.1}", mb);
        if crate::i18n::is_english() {
            format!("{} MB", s)
        } else {
            format!("{} MB", s.replace('.', ","))
        }
    } else {
        format!("{:.0} MB", mb)
    }
}

/// Qualità per i codec intra (ProRes/DNxHR): profilo automatico o da livello, con tetto di
/// dimensione rispettato scendendo di profilo.
fn resolve_intra_quality(
    mode: &QualityMode,
    probe: Option<&crate::probe::ProbeResult>,
    dst_width: Option<u32>,
    dst_height: Option<u32>,
    codec_id: &str,
    size: SizeContext,
) -> ResolvedQuality {
    use crate::quality::{auto_intra_profile, intra_bitrate, intra_profiles, Tier, VideoSource};
    let mut extra_params = HashMap::new();
    let src_stream = probe.and_then(|p| p.video_streams().first().copied());
    let src_codec = src_stream.and_then(|s| s.codec_name.clone()).unwrap_or_default();
    let pix = src_stream.and_then(|s| s.pix_fmt.clone()).unwrap_or_default();
    let deep = pix.contains("10") || pix.contains("12") || pix.contains("16")
        || src_stream.map(crate::model::is_hdr_source).unwrap_or(false);
    let alpha = crate::model::pix_fmt_has_alpha(&pix) && pix != "pal8";
    let src = probe.and_then(VideoSource::from_probe);
    let (sw, sh, fps) = src.as_ref().map(|v| (v.width, v.height, v.fps)).unwrap_or((1920, 1080, 25.0));
    let (dw, dh) = output_dims(sw, sh, dst_width, dst_height);
    let full_duration = probe.and_then(|p| p.duration_s);
    let duration_s = size.clip_s.or(full_duration).unwrap_or(0.0);
    let mut warning = None;

    let tier = match mode {
        QualityMode::Preset(QualityTier::High) => Some(Tier::High),
        QualityMode::Preset(QualityTier::Medium) => Some(Tier::Medium),
        QualityMode::Preset(QualityTier::Low) => Some(Tier::Low),
        _ => None,
    };
    let mut profile = auto_intra_profile(codec_id, &src_codec, deep, alpha, tier);
    let mut note = if tier.is_some() {
        tr("livello scelto", "chosen tier").to_string()
    } else if alpha {
        tr("sorgente con trasparenza", "source with transparency").to_string()
    } else if deep {
        tr("sorgente 10 bit/HDR", "10-bit/HDR source").to_string()
    } else {
        trf!("sorgente {}: profilo già oltre la sua qualità", "{} source: profile already above its quality", if src_codec.is_empty() { "?" } else { &src_codec })
    };

    // Limite di dimensione: scendi di profilo finché si sta sotto.
    if let QualityMode::Auto(AutoOptions { size_cap: Some(cap), .. }) = mode {
        if let Some(budget) = size.budget(cap, full_duration) {
            let profiles = intra_profiles(codec_id);
            let start = profiles.iter().position(|(p, _)| *p == profile).unwrap_or(0);
            let bitrate = |p: &str| intra_bitrate(codec_id, p, dw, dh, fps).unwrap_or(f64::MAX);
            let fit = profiles[..=start].iter().rev().find(|(p, _)| bitrate(p) <= budget.video_bps);
            match fit {
                Some((p, _)) if *p != profile => {
                    note = trf!("{}; profilo ridotto per stare nel limite", "{}; profile reduced to fit the limit", note);
                    profile = p;
                }
                Some(_) => note = trf!("{}; limite rispettato", "{}; limit respected", note),
                None => {
                    profile = profiles[0].0;
                    warning = Some(trf!(
                        "Il limite di {} non si può rispettare con {}: anche il profilo più leggero occupa ~{}. Per un file piccolo scegli H.264 o HEVC.",
                        "The limit of {} cannot be met with {}: even the lightest profile takes ~{}. For a small file choose H.264 or HEVC.",
                        budget.limit_text(),
                        codec_id,
                        megabytes_text(budget.megabytes_at(bitrate(profile)))
                    ));
                }
            }
        }
    }

    for key in RATE_CONTROL_KEYS {
        extra_params.insert(key.to_string(), serde_json::Value::Null);
    }
    extra_params.insert("profile".to_string(), serde_json::json!(profile));
    extra_params.insert("pix_fmt".to_string(), serde_json::json!(intra_pix_fmt(codec_id, profile)));
    let bps = intra_bitrate(codec_id, profile, dw, dh, fps);
    let kbps = bps.map(|b| (b / 1000.0).round() as u32);
    let size_txt = bps
        .filter(|_| duration_s > 0.0)
        .map(|b| format!(", ~{:.0} MB", b * duration_s / 8.0 / 1024.0 / 1024.0))
        .unwrap_or_default();
    ResolvedQuality {
        cq: None,
        bitrate_kbps: kbps,
        extra_params,
        summary: trf!(
            "{} profilo {} (~{:.0} Mbps{}; {})",
            "{} profile {} (~{:.0} Mbps{}; {})",
            if tier.is_some() { tr("Livello", "Tier") } else { "AUTO" },
            profile,
            bps.unwrap_or(0.0) / 1_000_000.0,
            size_txt,
            note
        ),
        warning,
    }
}

pub fn resolve_quality(
    mode: &QualityMode,
    probe: Option<&crate::probe::ProbeResult>,
    dst_width: Option<u32>,
    dst_height: Option<u32>,
    codec_id: &str,
    size: SizeContext,
) -> ResolvedQuality {
    let mut extra_params = HashMap::new();

    // ProRes / DNxHR: niente CRF, la qualità si sceglie col profilo.
    if !crate::quality::intra_profiles(codec_id).is_empty()
        && matches!(mode, QualityMode::Auto(_) | QualityMode::Preset(_))
    {
        return resolve_intra_quality(mode, probe, dst_width, dst_height, codec_id, size);
    }

    match mode {
        QualityMode::Manual => ResolvedQuality {
            cq: None,
            bitrate_kbps: None,
            extra_params,
            summary: tr("Manuale", "Manual").to_string(),
            warning: None,
        },
        QualityMode::Fixed { param_id, value } => {
            let param_id = if param_id.is_empty() {
                rate_control_param(codec_id).to_string()
            } else {
                param_id.clone()
            };
            let clamped = (*value as i32).clamp(0, crf_max_for(codec_id)) as u32;
            if param_id == "qp_i" {
                extra_params.insert("rc".to_string(), serde_json::json!("cqp"));
                extra_params.insert("qp_p".to_string(), serde_json::json!(clamped));
            }
            extra_params.insert(param_id.clone(), serde_json::json!(clamped));
            ResolvedQuality {
                cq: Some(clamped),
                bitrate_kbps: None,
                extra_params,
                summary: trf!("Fissa ({} {})", "Fixed ({} {})", param_id.to_uppercase(), clamped),
                warning: None,
            }
        }
        QualityMode::Preset(tier) => {
            let q_tier = match tier {
                QualityTier::High => crate::quality::Tier::High,
                QualityTier::Medium => crate::quality::Tier::Medium,
                QualityTier::Low => crate::quality::Tier::Low,
            };
            let cq_val = crate::quality::base_quality(codec_id, q_tier).clamp(0, crf_max_for(codec_id)) as u32;
            let param_key = insert_quality_param(&mut extra_params, codec_id, cq_val);

            let tier_label = match tier {
                QualityTier::High => tr("Alta", "High"),
                QualityTier::Medium => tr("Media", "Medium"),
                QualityTier::Low => tr("Bassa", "Low"),
            };
            ResolvedQuality {
                cq: Some(cq_val),
                bitrate_kbps: None,
                extra_params,
                summary: format!("{} ({} {})", tier_label, param_key.to_uppercase(), cq_val),
                warning: None,
            }
        }
        QualityMode::Auto(opts) => {
            use crate::quality::{auto_video_crf, min_bpp, VideoSource};

            let src = probe.and_then(VideoSource::from_probe).unwrap_or(VideoSource {
                codec: String::new(),
                width: 1920,
                height: 1080,
                fps: 25.0,
                bitrate_bps: None,
            });
            let (dst_w, dst_h) = output_dims(src.width, src.height, dst_width, dst_height);

            // 1. Stessa qualità del sorgente con il nuovo encoder.
            let decision = auto_video_crf(&src, codec_id, dst_w, dst_h, opts.use_bpp_probe);
            let crf = decision.crf.clamp(0, crf_max_for(codec_id)) as u32;
            let expected_txt = decision
                .expected_bps
                .map(|b| b * crate::quality::estimate_correction(codec_id))
                .map(|b| trf!(", ~{:.1} Mbps attesi", ", ~{:.1} Mbps expected", b / 1_000_000.0))
                .unwrap_or_default();
            let detail = decision.notes.join("; ");

            // 2. Il limite di dimensione è un MASSIMO: si scende di qualità solo se serve, ma
            //    allora lo si rispetta davvero (un file troppo grande non serve a chi lo chiede).
            let mut cap_note = String::new();
            let mut warning = None;
            if let Some(cap) = &opts.size_cap {
                let Some(budget) = size.budget(cap, probe.and_then(|p| p.duration_s)) else {
                    let param_key = insert_quality_param(&mut extra_params, codec_id, crf);
                    return ResolvedQuality {
                        cq: Some(crf),
                        bitrate_kbps: None,
                        extra_params,
                        summary: trf!("AUTO stessa qualità del sorgente → {} {}{} ({})", "AUTO same quality as source → {} {}{} ({})", param_key.to_uppercase(), crf, expected_txt, detail),
                        warning: Some(tr("Limite di dimensione ignorato: non si conosce la durata o la dimensione del file", "Size limit ignored: the duration or the file size is unknown").to_string()),
                    };
                };
                let limit = budget.limit_text();
                if decision.expected_bps.is_some_and(|e| e <= budget.video_bps * 0.9) {
                    if supports_vbv_cap(codec_id) {
                        let mut kbps = (budget.video_bps / 1000.0) as u32;
                        let mut buffer = kbps * 2;
                        // NVENC: il tetto non deve superare quello del livello,
                        // e un buffer più grande alzerebbe il livello.
                        if let Some(max) = crate::quality::nvenc_max_rate_kbps(codec_id, dst_w, dst_h, src.fps) {
                            kbps = kbps.min(max);
                            buffer = kbps;
                        }
                        extra_params.insert("maxrate".to_string(), serde_json::json!(format!("{}k", kbps)));
                        extra_params.insert("bufsize".to_string(), serde_json::json!(format!("{}k", buffer)));
                    }
                    cap_note = trf!("; limite di {} rispettato senza ridurre la qualità", "; limit of {} met without reducing quality", limit);
                } else {
                    // Bitrate sotto il quale la qualità non è più accettabile
                    let decent = |w: u32, h: u32| min_bpp(codec_id) * w as f64 * h as f64 * src.fps;
                    let need_bps = decent(dst_w, dst_h);
                    let need = megabytes_text(budget.megabytes_at(need_bps));
                    let video_bps = if budget.video_bps <= 0.0 {
                        warning = Some(trf!(
                            "Il limite di {} non si può rispettare: il solo audio occupa ~{}. Scegli un audio più leggero.",
                            "The limit of {} cannot be met: the audio alone takes ~{}. Choose a smaller audio format.",
                            limit,
                            megabytes_text(budget.megabytes_at(0.0))
                        ));
                        need_bps
                    } else {
                        if budget.video_bps < need_bps * 0.9 {
                            let scaled = |h: u32| (dst_w as f64 * h as f64 / dst_h as f64) as u32;
                            let smaller: Vec<u32> = [1080, 720, 480].into_iter().filter(|h| *h < dst_h).collect();
                            let better = smaller.iter().find(|h| decent(scaled(**h), **h) <= budget.video_bps).or(smaller.last());
                            warning = Some(trf!(
                                "Con un limite di {} la qualità sarà bassa: a {}×{} servono almeno ~{}.{}",
                                "With a limit of {} the quality will be low: at {}×{} at least ~{} is needed.{}",
                                limit,
                                dst_w,
                                dst_h,
                                need,
                                better.map(|h| trf!(" Riducendo la risoluzione a {}p verrà meglio.", " Reducing the resolution to {}p will help.", h)).unwrap_or_default()
                            ));
                        }
                        budget.video_bps
                    };
                    let kbps = (video_bps / 1000.0).floor().max(1.0) as u32;
                    // In modalità bitrate il CRF/CQ va neutralizzato (Value::Null
                    // sopprime l'emissione del default del TOML nel builder).
                    for key in RATE_CONTROL_KEYS {
                        extra_params.insert(key.to_string(), serde_json::Value::Null);
                    }
                    extra_params.insert("b_v".to_string(), serde_json::json!(format!("{}k", kbps)));
                    if codec_id.ends_with("_nvenc") || codec_id.ends_with("_amf") {
                        extra_params.insert("rc".to_string(), serde_json::json!("cbr"));
                    } else if supports_vbv_cap(codec_id) {
                        // Senza un tetto ai picchi il bitrate medio può sfuggire sui video brevi.
                        extra_params.insert("maxrate".to_string(), serde_json::json!(format!("{}k", kbps + kbps / 2)));
                        extra_params.insert("bufsize".to_string(), serde_json::json!(format!("{}k", kbps * 2)));
                    }
                    if codec_id.ends_with("_vulkan") {
                        extra_params.insert("rc_mode".to_string(), serde_json::json!("vbr"));
                    }
                    return ResolvedQuality {
                        cq: None,
                        bitrate_kbps: Some(kbps),
                        extra_params,
                        summary: trf!(
                            "AUTO bitrate {} kbps (qualità ridotta per il limite di {}; a qualità piena sarebbe CRF {}{})",
                            "AUTO bitrate {} kbps (quality reduced to meet the limit of {}; at full quality it would be CRF {}{})",
                            kbps, limit, crf, expected_txt
                        ),
                        warning,
                    };
                }
            }

            let param_key = insert_quality_param(&mut extra_params, codec_id, crf);
            ResolvedQuality {
                cq: Some(crf),
                bitrate_kbps: None,
                extra_params,
                summary: trf!(
                    "AUTO stessa qualità del sorgente → {} {}{} ({}{})",
                    "AUTO same quality as source → {} {}{} ({}{})",
                    param_key.to_uppercase(),
                    crf,
                    expected_txt,
                    detail,
                    cap_note
                ),
                warning,
            }
        }
    }
}

/// Scrive il valore di qualità nel parametro giusto per la famiglia di encoder.
/// Ritorna l'id del parametro usato.
fn insert_quality_param(extra: &mut HashMap<String, serde_json::Value>, codec_id: &str, val: u32) -> &'static str {
    let key = rate_control_param(codec_id);
    if key == "qp_i" {
        extra.insert("rc".to_string(), serde_json::json!("cqp"));
        extra.insert("qp_p".to_string(), serde_json::json!(val));
    }
    if key == "cq" {
        extra.insert("rc".to_string(), serde_json::json!("vbr"));
    }
    if codec_id.ends_with("_vulkan") {
        extra.insert("rc_mode".to_string(), serde_json::json!("cqp"));
    }
    if codec_id == "libvpx-vp9" {
        // Con libvpx il CRF vale solo con -b:v 0 (qualità costante pura)
        extra.insert("b_v".to_string(), serde_json::json!("0"));
    }
    extra.insert(key.to_string(), serde_json::json!(val));
    key
}

/// Encoder che accettano `-maxrate/-bufsize` insieme al CRF (CRF "con tetto").
fn supports_vbv_cap(codec_id: &str) -> bool {
    matches!(codec_id, "libx264" | "libx265" | "libvpx-vp9" | "mpeg2video" | "hevc_nvenc" | "h264_nvenc")
}

/// Dimensioni di uscita a partire da quelle del sorgente e dai lati imposti dal filtro scala.
/// I filtri `min(N,ih)` non ingrandiscono mai: il lato resta al massimo quello sorgente.
pub fn output_dims(src_w: u32, src_h: u32, dst_w: Option<u32>, dst_h: Option<u32>) -> (u32, u32) {
    let src_w = src_w.max(2);
    let src_h = src_h.max(2);
    match (dst_w, dst_h) {
        (Some(w), Some(h)) => (w.max(2), h.max(2)),
        (None, Some(h)) => {
            let h = h.min(src_h).max(2);
            ((src_w as f64 * h as f64 / src_h as f64).round() as u32, h)
        }
        (Some(w), None) => {
            let w = w.min(src_w).max(2);
            (w, (src_h as f64 * w as f64 / src_w as f64).round() as u32)
        }
        (None, None) => (src_w, src_h),
    }
}

/// Bitrate audio consigliato (kbps) in base al codec di destinazione e ai canali sorgente.
/// `None` per i codec dove non c'è nulla da calcolare (es. FLAC lossless o codec sconosciuti).
pub fn resolve_audio_bitrate(codec_id: &str, channels: u32) -> Option<u32> {
    let ch = channels.max(1);
    match codec_id {
        "libopus" => Some((ch * 64).clamp(64, 320)),
        "aac" => Some((ch * 64).clamp(64, 384)),
        "libmp3lame" => Some(if ch <= 1 { 96 } else { 192 }),
        _ => None,
    }
}

/// Estrae le dimensioni di destinazione dai filtri `scale` presenti sul flusso.
/// Ritorna `(larghezza, altezza)` dove un lato proporzionale (`-2` o `min(N,ih)`) è `None`.
pub fn dst_dims_from_filters(filters: &[String]) -> (Option<u32>, Option<u32>) {
    let scale = filters.iter().find(|f| f.starts_with("scale="));
    let Some(scale) = scale else {
        return (None, None);
    };

    let parse_side = |s: &str| -> Option<u32> {
        let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok()
    };

    let parts: Vec<&str> = scale["scale=".len()..].split(':').collect();
    let w = parts.first().and_then(|s| {
        if s.trim() == "-2" || s.trim() == "-1" {
            None
        } else {
            parse_side(s)
        }
    });
    let h = parts.get(1).and_then(|s| {
        if s.trim() == "-2" || s.trim() == "-1" {
            None
        } else {
            parse_side(s)
        }
    });
    (w, h)
}

/// Applica le modalità di qualità (video + audio + immagini) a un job già istanziato.
/// Usato sia dal pannello del file singolo che dal motore batch.
/// Ritorna le righe di riepilogo da mostrare nei log.
///
/// In modalità Auto l'obiettivo è sempre **la stessa qualità del sorgente**:
/// * stesso formato (es. AAC → AAC, H.264 → H.264 senza ridimensionare) → copia senza perdita;
/// * formato diverso → il minimo di bit che il nuovo codec richiede per eguagliare il sorgente;
/// * un eventuale tetto di dimensione è solo un massimo.
pub fn apply_quality_to_job(
    job: &mut Job,
    video_mode: &QualityMode,
    audio_mode: &AudioQualityMode,
    probe: Option<&crate::probe::ProbeResult>,
    src_file_size: Option<u64>,
) -> Vec<String> {
    use crate::model::StreamKind;
    use crate::quality::{auto_audio, auto_image, AudioAutoDecision, AudioSource};

    let mut summaries = Vec::new();
    let mut alerts = Vec::new();
    let clip_s = job.clip_seconds(probe);
    let src_stream = |index: usize, kind: StreamKind| {
        probe.and_then(|p| p.streams.iter().find(|s| s.index == index && (s.kind == kind || kind == StreamKind::Image)))
    };

    // --- Audio ---
    let mut audio_kbps = 0; // di tutte le tracce, per il limite di dimensione
    for stream in job.output.streams.iter_mut() {
        if stream.kind != StreamKind::Audio {
            continue;
        }
        let mut expected = None;
        let src_audio = src_stream(stream.source_index, StreamKind::Audio);
        let mut make_copy = false;
        let has_filters = !stream.filters.is_empty();
        let downmixed = stream.filters.iter().any(|f| f == crate::model::DOWNMIX_FILTER);
        match &mut stream.codec {
            CodecConfig::Encode { id, params } => match audio_mode {
                AudioQualityMode::Auto => {
                    let mut src = src_audio.map(AudioSource::from_stream).unwrap_or(AudioSource {
                        bits_per_sample: None,
                        codec: String::new(),
                        channels: 2,
                        sample_rate: None,
                        bitrate_bps: None,
                    });
                    if downmixed {
                        // Il bitrate va scelto per lo stereo risultante, non per il 5.1 di partenza.
                        if let Some(b) = src.bitrate_bps {
                            src.bitrate_bps = Some(b * 2.0 / src.channels.max(2) as f64);
                        }
                        src.channels = 2;
                    }
                    // Con filtri (volume/downmix) la copia non è possibile: si ricodifica.
                    match auto_audio(&src, id, !has_filters) {
                        AudioAutoDecision::Copy { summary } => {
                            make_copy = true;
                            summaries.push(format!("Audio → AUTO {}", summary));
                        }
                        AudioAutoDecision::Encode { params: p, expected_kbps, summary } => {
                            // Il bitrate fisso non serve più se si passa al VBR (MP3) e viceversa.
                            if p.iter().any(|(k, _)| k == "qscale") {
                                params.remove("bitrate");
                            }
                            for (k, v) in p {
                                params.insert(k, v);
                            }
                            summaries.push(trf!("Audio → AUTO stessa qualità: {}", "Audio → AUTO same quality: {}", summary));
                            expected = expected_kbps;
                        }
                    }
                }
                AudioQualityMode::Manual => {}
            },
            CodecConfig::Copy => {}
        }
        if make_copy {
            stream.codec = CodecConfig::Copy;
        }
        audio_kbps += expected.unwrap_or_else(|| audio_output_kbps(&stream.codec, src_audio));
    }

    if *video_mode == QualityMode::Manual {
        summaries.extend(keep_bit_depths(job, probe, false));
        lift_nvenc_ceiling(job, probe);
        return summaries;
    }

    // --- Video e immagini ---
    for stream in job.output.streams.iter_mut() {
        if stream.kind != StreamKind::Video && stream.kind != StreamKind::Image {
            continue;
        }
        let src_v = src_stream(stream.source_index, StreamKind::Video);
        let src_codec = src_v.and_then(|s| s.codec_name.clone()).unwrap_or_default();
        let CodecConfig::Encode { id, params } = &mut stream.codec else {
            continue;
        };

        // Immagini: parametri che conservano la qualità del sorgente.
        if stream.kind == StreamKind::Image {
            if matches!(video_mode, QualityMode::Auto(_)) {
                let (p, summary) = auto_image(&src_codec, id);
                for (k, v) in p {
                    params.insert(k, v);
                }
                summaries.push(trf!("Immagine → AUTO {}", "Image → AUTO {}", summary));
            }
            continue;
        }

        // Video, stesso formato e nessun ridimensionamento: la copia è a qualità identica.
        if let QualityMode::Auto(opts) = video_mode {
            let same_family = !src_codec.is_empty()
                && crate::quality::codec_family(&src_codec) == crate::quality::codec_family(id)
                && crate::quality::codec_family(id) != "other";
            let fits_cap = match &opts.size_cap {
                None => true,
                Some(SizeCap::Megabytes(mb)) => src_file_size.map(|s| (s as f64) <= mb * 1024.0 * 1024.0).unwrap_or(false),
                Some(SizeCap::PercentReduction(_)) => false,
            };
            // setparams (metadati HDR) non altera l'immagine: non impedisce la copia.
            let only_metadata_filters = stream.filters.iter().all(|f| f.starts_with("setparams="));
            // H.264 si sceglie perché si legge ovunque, ma a 10 bit o 4:2:2 telefoni e TV non lo
            // aprono: quello va ricodificato, a meno che non si sia scelto proprio quel formato.
            let src_pix = src_v.and_then(|s| s.pix_fmt.as_deref()).unwrap_or("yuv420p");
            let plays_everywhere = crate::quality::codec_family(id) != "h264"
                || matches!(src_pix, "yuv420p" | "yuvj420p" | "nv12")
                || params.get("pix_fmt").and_then(|v| v.as_str()) == Some(src_pix);
            if same_family && only_metadata_filters && fits_cap && plays_everywhere {
                summaries.push(trf!(
                    "Video → AUTO sorgente già in {} alla stessa risoluzione: copia senza perdita (nessuna ricodifica)",
                    "Video → AUTO source already in {} at the same resolution: lossless copy (no re-encode)",
                    src_codec
                ));
                stream.codec = CodecConfig::Copy;
                stream.filters.clear();
                continue;
            }
        }

        let (dst_w, dst_h) = dst_dims_from_filters(&stream.filters);
        let size = SizeContext { source_bytes: src_file_size, audio_kbps: Some(audio_kbps), clip_s };
        let resolved = resolve_quality(video_mode, probe, dst_w, dst_h, id, size);
        for (k, v) in resolved.extra_params {
            params.insert(k, v);
        }
        alerts.extend(resolved.warning);
        summaries.push(format!("Video ({}) → {}", id, resolved.summary));
    }

    summaries.extend(keep_bit_depths(job, probe, matches!(video_mode, QualityMode::Auto(_))));
    lift_nvenc_ceiling(job, probe);
    job.alerts.extend(alerts);
    summaries
}

/// Bitrate (kbps) di una traccia audio in uscita, quando non è l'Auto a deciderlo.
fn audio_output_kbps(codec: &CodecConfig, src: Option<&crate::probe::MediaStream>) -> u32 {
    let CodecConfig::Encode { id, params } = codec else {
        return src.map(|s| (crate::quality::audio_stream_bitrate(s) / 1000.0) as u32).unwrap_or(192);
    };
    let text = |key: &str| params.get(key).and_then(|v| v.as_str());
    let channels = src.and_then(|s| s.channels).unwrap_or(2).max(1);
    if crate::quality::is_lossless_audio(id) {
        let rate = text("sample_rate").and_then(|r| r.parse::<u32>().ok()).or(src.and_then(|s| s.sample_rate)).unwrap_or(48_000);
        let digits: String = text("bits").unwrap_or("16").chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
        let pcm = rate as f64 * channels as f64 * digits.parse::<f64>().unwrap_or(16.0) / 1000.0;
        let packed = if crate::quality::codec_family(id) == "pcm" { 1.0 } else { 0.65 };
        return (pcm * packed) as u32;
    }
    text("bitrate")
        .and_then(|s| s.trim_end_matches('k').parse::<u32>().ok())
        .or_else(|| params.get("qscale").and_then(|v| v.as_u64()).map(|q| crate::quality::mp3_vbr_kbps(q as u32)))
        .or_else(|| resolve_audio_bitrate(id, channels))
        .unwrap_or(192)
}

/// Applica [`crate::model::keep_bit_depth`] a ogni traccia video ricodificata.
fn keep_bit_depths(job: &mut Job, probe: Option<&crate::probe::ProbeResult>, auto: bool) -> Vec<String> {
    let Some(probe) = probe else {
        return Vec::new();
    };
    job.output
        .streams
        .iter_mut()
        .filter_map(|s| {
            let src = probe.stream_by_index(s.source_index)?;
            crate::model::keep_bit_depth(s, src, auto)
        })
        .collect()
}

/// Dichiara a NVENC un tetto di bitrate adatto alla risoluzione quando si lavora
/// a qualità costante (vedi [`crate::quality::nvenc_max_rate_kbps`]). Un valore
/// scelto dall'utente, o dal limite di dimensione, non viene toccato.
fn lift_nvenc_ceiling(job: &mut Job, probe: Option<&crate::probe::ProbeResult>) {
    use crate::model::StreamKind;
    for stream in job.output.streams.iter_mut().filter(|s| s.kind == StreamKind::Video) {
        let Some(src) = probe.and_then(|p| p.stream_by_index(stream.source_index)) else {
            continue;
        };
        let (Some(w), Some(h)) = (src.width, src.height) else {
            continue;
        };
        let (dst_w, dst_h) = dst_dims_from_filters(&stream.filters);
        let (w, h) = output_dims(w, h, dst_w, dst_h);
        let exact = src.frame_rate.map(|(n, d)| n as f64 / d.max(1) as f64).unwrap_or(0.0);
        let fps = src.fps.unwrap_or(0.0).max(exact);
        let CodecConfig::Encode { id, params } = &mut stream.codec else {
            continue;
        };
        let text = |key: &str| params.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let constant_quality = matches!(text("rc").as_str(), "" | "vbr") && text("tune") != "lossless";
        let (own_max, own_buffer) = (!text("maxrate").is_empty(), !text("bufsize").is_empty());
        if !constant_quality || own_max {
            continue;
        }
        if let Some(kbps) = crate::quality::nvenc_max_rate_kbps(id, w, h, fps) {
            let value = serde_json::json!(format!("{}k", kbps));
            if !own_buffer {
                params.insert("bufsize".to_string(), value.clone());
            }
            params.insert("maxrate".to_string(), value);
        }
    }
}

/// Nome di un profilo da mostrare. Nei dati (e nei preset salvati) resta quello italiano.
pub fn profile_display_name(name: &str) -> String {
    for (it, en) in [("Audio ", "Audio "), ("Immagini ", "Images ")] {
        if let Some(format) = name.strip_prefix(it) {
            return format!("{}{}", crate::i18n::tr(it, en), crate::i18n::lookup(format));
        }
    }
    crate::i18n::lookup(name).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanState {
    New,
    ExistsSkip,
    ExistsOverwrite,
    Renamed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CollisionPolicy {
    #[default]
    Skip,
    Rename,
    Overwrite,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub input: PathBuf,
    pub output: PathBuf,
    pub state: PlanState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
}

/// Standalone batch profile defining video, audio, and subtitle conversion rules
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchProfile {
    pub name: String,
    pub target_container: String,
    pub video_rule: Option<VideoRule>,
    pub audio_rule: AudioRule,
    pub subtitle_rule: SubtitleRule,
    pub copy_cover_art: bool,
    #[serde(default)]
    pub video_quality: QualityMode,
    #[serde(default)]
    pub audio_quality: AudioQualityMode,
    #[serde(default)]
    pub options: crate::model::ProcessingOptions,
}

impl BatchProfile {
    /// Compatibilità: `true` = prova NVENC. Preferisci `default_video_with`, che usa l'encoder
    /// effettivamente rilevato.
    pub fn default_video(gpu: bool) -> Self {
        Self::default_video_with(if gpu { Some("hevc_nvenc") } else { None })
    }

    /// Valori di partenza sensati per un encoder GPU (gli id esistono nei TOML dei codec).
    fn gpu_default_params(codec_id: &str) -> std::collections::HashMap<String, serde_json::Value> {
        let mut p = std::collections::HashMap::new();
        if codec_id.ends_with("_nvenc") {
            p.insert("rc".to_string(), serde_json::json!("vbr"));
            p.insert("cq".to_string(), serde_json::json!(24));
            p.insert("preset".to_string(), serde_json::json!("p5"));
        } else if codec_id.ends_with("_vaapi") {
            p.insert("qp".to_string(), serde_json::json!(24));
        } else if codec_id.ends_with("_qsv") {
            p.insert("global_quality".to_string(), serde_json::json!(24));
            p.insert("preset".to_string(), serde_json::json!("medium"));
        }
        // AMF e altri: valori predefiniti del TOML
        p
    }

    /// Profilo video standard. `gpu_codec` = encoder GPU REALMENTE disponibile (dal rilevamento), se c'è.
    pub fn default_video_with(gpu_codec: Option<&str>) -> Self {
        let (codec, params) = match gpu_codec {
            Some(id) => (id.to_string(), Self::gpu_default_params(id)),
            None => {
                let mut p = std::collections::HashMap::new();
                p.insert("crf".to_string(), serde_json::json!(23));
                p.insert("preset".to_string(), serde_json::json!("medium"));
                ("libx264".to_string(), p)
            }
        };

        Self {
            name: "Video Standard".to_string(),
            target_container: "mp4".to_string(),
            video_rule: Some(VideoRule {
                codec_id: codec,
                params,
                scale_preset: None,
                custom_width: None,
                custom_height: None,
            }),
            audio_rule: AudioRule::EncodeAll {
                codec_id: "aac".to_string(),
                params: {
                    let mut p = std::collections::HashMap::new();
                    p.insert("bitrate".to_string(), serde_json::json!("128k"));
                    p
                },
            },
            subtitle_rule: SubtitleRule::CopyCompatible,
            copy_cover_art: true,
            video_quality: QualityMode::auto_default(),
            audio_quality: AudioQualityMode::Auto,
            options: Default::default(),
        }
    }

    pub fn default_audio() -> Self {
        Self::audio_profile("opus")
    }

    /// Formati audio offerti nel batch: (estensione, id codec, etichetta).
    pub const AUDIO_FORMATS: &'static [(&'static str, &'static str, &'static str)] = &[
        ("opus", "libopus", "Opus (consigliato)"),
        ("m4a", "aac", "AAC / M4A (compatibile)"),
        ("mp3", "libmp3lame", "MP3 (universale)"),
        ("flac", "flac", "FLAC (senza perdita)"),
        ("ogg", "libvorbis", "Vorbis / OGG"),
        ("ac3", "ac3", "AC-3 (Dolby Digital)"),
        ("m4a", "alac", "ALAC (Apple Lossless)"),
        ("wav", "pcm_s16le", "WAV (non compresso)"),
    ];

    /// Profilo "solo audio" per il formato scelto, con qualità automatica.
    /// `format` può essere l'id del codec (es. `alac`) o l'estensione (es. `m4a` = AAC).
    pub fn audio_profile(format: &str) -> Self {
        let (ext, codec, label) = Self::AUDIO_FORMATS
            .iter()
            .copied()
            .find(|(_, c, _)| *c == format)
            .or_else(|| Self::AUDIO_FORMATS.iter().copied().find(|(e, _, _)| *e == format))
            .unwrap_or(Self::AUDIO_FORMATS[0]);
        let mut p = std::collections::HashMap::new();
        match codec {
            "libopus" => {
                p.insert("bitrate".to_string(), serde_json::json!("128k"));
            }
            "aac" => {
                p.insert("bitrate".to_string(), serde_json::json!("192k"));
            }
            "libmp3lame" => {
                p.insert("rate_control".to_string(), serde_json::json!("vbr"));
                p.insert("qscale".to_string(), serde_json::json!(2));
            }
            "flac" => {
                p.insert("compression_level".to_string(), serde_json::json!(8));
            }
            "libvorbis" => {
                p.insert("bitrate".to_string(), serde_json::json!("160k"));
            }
            "ac3" => {
                p.insert("bitrate".to_string(), serde_json::json!("448k"));
            }
            _ => {}
        }
        Self {
            name: format!("Audio {}", label),
            target_container: ext.to_string(),
            video_rule: None,
            audio_rule: AudioRule::EncodeAll {
                codec_id: codec.to_string(),
                params: p,
            },
            subtitle_rule: SubtitleRule::Ignore,
            copy_cover_art: false, // Opus muxer rejects cover art streams
            video_quality: QualityMode::Manual,
            audio_quality: AudioQualityMode::Auto,
            options: Default::default(),
        }
    }

    /// Codec audio usato dal profilo (se ricodifica).
    pub fn audio_codec(&self) -> Option<&str> {
        match &self.audio_rule {
            AudioRule::CopyAll => None,
            AudioRule::EncodeAll { codec_id, .. } | AudioRule::EncodeFirstCopyRest { codec_id, .. } => Some(codec_id),
        }
    }

    /// Formati immagine offerti nel batch: (estensione, id codec, etichetta).
    pub const IMAGE_FORMATS: &'static [(&'static str, &'static str, &'static str)] = &[
        ("webp", "libwebp", "WebP (consigliato)"),
        ("jpg", "mjpeg", "JPEG (universale)"),
        ("png", "png", "PNG (senza perdita)"),
        ("avif", "avif", "AVIF (molto piccolo)"),
        ("jxl", "jxl", "JPEG XL"),
        ("tif", "tiff", "TIFF (stampa)"),
        ("gif", "gif", "GIF (animazioni)"),
        ("apng", "apng", "APNG (PNG animato)"),
        ("bmp", "bmp", "BMP"),
    ];

    /// Profilo immagini per il formato scelto, con qualità automatica.
    pub fn image_profile(format: &str) -> Self {
        let (ext, codec, label) = Self::IMAGE_FORMATS
            .iter()
            .copied()
            .find(|(e, c, _)| *e == format || *c == format)
            .unwrap_or(Self::IMAGE_FORMATS[0]);
        Self {
            name: format!("Immagini {}", label),
            target_container: ext.to_string(),
            video_rule: Some(VideoRule {
                codec_id: codec.to_string(),
                params: std::collections::HashMap::new(),
                scale_preset: None,
                custom_width: None,
                custom_height: None,
            }),
            audio_rule: AudioRule::CopyAll,
            subtitle_rule: SubtitleRule::Ignore,
            copy_cover_art: false,
            video_quality: QualityMode::auto_default(),
            audio_quality: AudioQualityMode::Auto,
            options: Default::default(),
        }
    }

    pub fn archive_video(gpu_codec: Option<&str>) -> Self {
        let (codec, params) = match gpu_codec {
            Some(id) => (id.to_string(), Self::gpu_default_params(id)),
            None => {
                let mut p = std::collections::HashMap::new();
                p.insert("crf".to_string(), serde_json::json!(24));
                p.insert("preset".to_string(), serde_json::json!("medium"));
                ("libx265".to_string(), p)
            }
        };

        Self {
            name: "Video Archivio (HEVC/MKV)".to_string(),
            target_container: "mkv".to_string(),
            video_rule: Some(VideoRule {
                codec_id: codec,
                params,
                scale_preset: None,
                custom_width: None,
                custom_height: None,
            }),
            audio_rule: AudioRule::EncodeAll {
                codec_id: "libopus".to_string(),
                params: {
                    let mut p = std::collections::HashMap::new();
                    p.insert("bitrate".to_string(), serde_json::json!("128k"));
                    p
                },
            },
            subtitle_rule: SubtitleRule::CopyCompatible,
            copy_cover_art: true,
            video_quality: QualityMode::auto_default(),
            audio_quality: AudioQualityMode::Auto,
            options: Default::default(),
        }
    }

    pub fn compatible_video(gpu_codec: Option<&str>) -> Self {
        let (codec, params) = match gpu_codec {
            Some(id) => (id.to_string(), Self::gpu_default_params(id)),
            None => {
                let mut p = std::collections::HashMap::new();
                p.insert("crf".to_string(), serde_json::json!(21));
                p.insert("preset".to_string(), serde_json::json!("medium"));
                ("libx264".to_string(), p)
            }
        };

        Self {
            name: "Video Compatibile (H.264/MP4)".to_string(),
            target_container: "mp4".to_string(),
            video_rule: Some(VideoRule {
                codec_id: codec,
                params,
                scale_preset: None,
                custom_width: None,
                custom_height: None,
            }),
            audio_rule: AudioRule::EncodeAll {
                codec_id: "aac".to_string(),
                params: {
                    let mut p = std::collections::HashMap::new();
                    p.insert("bitrate".to_string(), serde_json::json!("128k"));
                    p
                },
            },
            subtitle_rule: SubtitleRule::CopyCompatible,
            copy_cover_art: true,
            video_quality: QualityMode::auto_default(),
            audio_quality: AudioQualityMode::Auto,
            options: Default::default(),
        }
    }

    pub fn default_image() -> Self {
        Self::image_profile("webp")
    }

    pub fn describe(&self, catalog: &Catalog) -> ProfileSummary {
        let mut lines = Vec::new();
        let mut warnings = Vec::new();

        let caps = crate::containers::container_caps(&self.target_container);

        if let Some(ref v) = self.video_rule {
            let codec_label = catalog.get_codec(&v.codec_id).map(|c| crate::i18n::lookup(&c.label)).unwrap_or(&v.codec_id);
            let hw_badge = if catalog.get_codec(&v.codec_id).map(|c| c.hw.is_some()).unwrap_or(false) {
                "⚡ GPU"
            } else {
                "🖥 CPU"
            };
            let scale = v.scale_preset.as_deref().map(|s| crate::i18n::lookup(s)).unwrap_or(tr("originale", "original"));
            lines.push(trf!(
                "Video: {} ({}) · Risoluzione: {} · Contenitore: .{}",
                "Video: {} ({}) · Resolution: {} · Container: .{}",
                codec_label, hw_badge, scale, self.target_container
            ));

            if !caps.video {
                warnings.push(trf!(
                    "Il contenitore .{} non supporta flussi video!",
                    "The .{} container does not support video streams!",
                    self.target_container
                ));
            }
        } else {
            lines.push(trf!(
                "Video: Nessuno (solo audio/altri flussi) · Contenitore: .{}",
                "Video: None (audio/other streams only) · Container: .{}",
                self.target_container
            ));
        }

        match &self.audio_rule {
            AudioRule::CopyAll => {
                lines.push(tr("Audio: Copia traccia originale", "Audio: Copy original track").to_string());
            }
            AudioRule::EncodeAll { codec_id, params } => {
                let codec_label = catalog.get_codec(codec_id).map(|c| crate::i18n::lookup(&c.label)).unwrap_or(codec_id);
                let br = params.get("bitrate").and_then(|v| v.as_str()).unwrap_or(tr("predefinito", "default"));
                lines.push(format!("Audio: {} (bitrate {})", codec_label, br));
            }
            AudioRule::EncodeFirstCopyRest { codec_id, params } => {
                let codec_label = catalog.get_codec(codec_id).map(|c| crate::i18n::lookup(&c.label)).unwrap_or(codec_id);
                let br = params.get("bitrate").and_then(|v| v.as_str()).unwrap_or(tr("predefinito", "default"));
                lines.push(trf!("Audio: Primo flusso {} ({}), altri in copia", "Audio: First stream {} ({}), others copied", codec_label, br));
            }
        }

        match self.subtitle_rule {
            SubtitleRule::Ignore => {
                lines.push(tr("Sottotitoli: Ignora", "Subtitles: Ignore").to_string());
            }
            SubtitleRule::CopyCompatible => {
                lines.push(tr("Sottotitoli: Copia compatibili", "Subtitles: Copy compatible").to_string());
                if !caps.subtitles {
                    warnings.push(trf!(
                        "Il contenitore .{} non supporta tracce di sottotitoli!",
                        "The .{} container does not support subtitle tracks!",
                        self.target_container
                    ));
                }
            }
        }

        if self.video_quality != QualityMode::Manual {
            lines.push(trf!("Qualità video: {}", "Video quality: {}", self.video_quality.label()));
        }
        if self.audio_quality == AudioQualityMode::Auto && !matches!(self.audio_rule, AudioRule::CopyAll) {
            lines.push(tr("Audio: Auto, stessa qualità del sorgente (copia se il formato è già quello)", "Audio: Auto, same quality as source (copy if the format is already the same)").to_string());
        }

        ProfileSummary { lines, warnings }
    }

    pub fn to_job_template(&self) -> JobTemplate {
        JobTemplate {
            video_rule: self.video_rule.clone(),
            audio_rule: self.audio_rule.clone(),
            subtitle_rule: self.subtitle_rule.clone(),
            copy_cover_art: self.copy_cover_art,
            video_quality: self.video_quality.clone(),
            audio_quality: self.audio_quality,
            options: self.options.clone(),
        }
    }
}

pub fn format_batch_output_name(
    template: &str,
    stem: &str,
    codec_id: &str,
    quality_label: &str,
    res_label: &str,
    index: usize,
) -> String {
    let mut out = if template.is_empty() {
        "{nome}".to_string()
    } else {
        template.to_string()
    };

    out = out.replace("{nome}", stem);
    out = out.replace("{codec}", codec_id);
    out = out.replace("{qualita}", quality_label);
    out = out.replace("{risoluzione}", res_label);
    out = out.replace("{n}", &index.to_string());
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OnErrorPolicy {
    #[default]
    Continue,
    Stop,
    RetryOnce,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceSettings {
    pub folder: PathBuf,
    pub recursive: bool,
    pub active_exts: HashSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DestSettings {
    pub folder: Option<PathBuf>,
    pub subfolder_name: String,
    pub keep_tree: bool,
    pub naming_template: String,
    pub collision_policy: CollisionPolicy,
    pub copy_other_files: bool,
}

impl Default for DestSettings {
    fn default() -> Self {
        Self {
            folder: None,
            subfolder_name: tr("Convertiti", "Converted").to_string(),
            keep_tree: true,
            naming_template: "{nome}".to_string(),
            collision_policy: CollisionPolicy::Rename,
            copy_other_files: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunOptions {
    pub parallel_jobs: usize,
    pub max_gpu_sessions: usize,
    pub on_error: OnErrorPolicy,
    /// Crea il file di log e quello di informazioni del batch.
    pub generate_report: bool,
    /// Controlla ogni file prodotto (durata, tracce, coda decodificabile).
    #[serde(default = "default_true")]
    pub verify_outputs: bool,
    /// Misura la qualità rispetto al sorgente (SSIM/VMAF) per i video.
    #[serde(default)]
    pub quality_check: crate::verify::QualityCheck,
}

fn default_true() -> bool {
    true
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            parallel_jobs: 2,
            max_gpu_sessions: 2,
            on_error: OnErrorPolicy::Continue,
            generate_report: true,
            verify_outputs: true,
            quality_check: crate::verify::QualityCheck::Off,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchProfileOverride {
    pub exclude: bool,
    pub profile: Option<BatchProfile>,
}

/// Quali file elabora il batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BatchScope {
    /// Tutti i tipi, ognuno con le sue regole.
    #[default]
    All,
    /// Solo i video (con le loro tracce audio).
    Video,
    /// Solo i file audio.
    Audio,
    /// Solo le immagini.
    Image,
}

impl BatchScope {
    pub fn includes(&self, kind: MediaKind) -> bool {
        match self {
            BatchScope::All => true,
            BatchScope::Video => kind == MediaKind::Video,
            BatchScope::Audio => kind == MediaKind::Audio,
            BatchScope::Image => kind == MediaKind::Image,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            BatchScope::All => tr("Tutto, regole per tipo", "Everything, rules by type"),
            BatchScope::Video => "Video",
            BatchScope::Audio => tr("Solo audio", "Audio only"),
            BatchScope::Image => tr("Immagini", "Images"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchSettings {
    #[serde(default)]
    pub scope: BatchScope,
    pub source: SourceSettings,
    pub dest: DestSettings,
    pub profiles: BTreeMap<MediaKind, BatchProfile>,
    pub overrides: HashMap<PathBuf, BatchProfileOverride>,
    pub run: RunOptions,
}

/// Preset del batch salvato dall'utente: regole per tipo, ambito e opzioni di esecuzione.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchPreset {
    pub name: String,
    pub scope: BatchScope,
    pub profiles: BTreeMap<MediaKind, BatchProfile>,
    #[serde(default)]
    pub run: Option<RunOptions>,
    #[serde(default)]
    pub naming_template: Option<String>,
    #[serde(default)]
    pub subfolder_name: Option<String>,
}

impl BatchPreset {
    pub fn from_settings(name: &str, s: &BatchSettings) -> Self {
        Self {
            name: name.trim().to_string(),
            scope: s.scope,
            profiles: s.profiles.clone(),
            run: Some(s.run.clone()),
            naming_template: Some(s.dest.naming_template.clone()),
            subfolder_name: Some(s.dest.subfolder_name.clone()),
        }
    }

    /// Applica il preset alle impostazioni correnti (cartelle di origine/destinazione restano).
    pub fn apply_to(&self, s: &mut BatchSettings) {
        s.scope = self.scope;
        for (k, v) in &self.profiles {
            s.profiles.insert(*k, v.clone());
        }
        if let Some(run) = &self.run {
            let (pj, gpu) = (s.run.parallel_jobs, s.run.max_gpu_sessions);
            s.run = run.clone();
            s.run.parallel_jobs = pj;
            s.run.max_gpu_sessions = gpu;
        }
        if let Some(t) = &self.naming_template {
            s.dest.naming_template = t.clone();
        }
        if let Some(t) = &self.subfolder_name {
            s.dest.subfolder_name = t.clone();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchPlanItem {
    pub input: PathBuf,
    pub output: PathBuf,
    pub media_kind: MediaKind,
    pub assigned_profile_name: String,
    pub state: PlanState,
    pub input_size_bytes: u64,
    pub estimated_output_bytes: u64,
    pub is_copy_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchPlan {
    pub items: Vec<BatchPlanItem>,
    pub total_input_bytes: u64,
    pub total_estimated_output_bytes: u64,
    pub available_dest_space_bytes: Option<u64>,
    pub video_count: usize,
    pub audio_count: usize,
    pub image_count: usize,
    pub other_count: usize,
    pub skipped_count: usize,
    /// File multimediali ignorati perché fuori dalla sezione scelta.
    #[serde(default)]
    pub out_of_scope_count: usize,
    /// Foto RAW trovate: non si convertono (vedi [`RAW_EXTS`]).
    #[serde(default)]
    pub raw_count: usize,
}

pub fn plan_batch(
    settings: &BatchSettings,
    _probe_cache: Option<&HashMap<PathBuf, crate::probe::ProbeResult>>,
) -> BatchPlan {
    let src = &settings.source.folder;
    let out_dest = settings.dest.folder.clone().unwrap_or_else(|| {
        src.join(&settings.dest.subfolder_name)
    });
    let out_dest_abs = out_dest.canonicalize().unwrap_or_else(|_| out_dest.clone());

    let mut used_output_paths = HashSet::new();
    let mut plan_items = Vec::new();

    let mut total_input_bytes: u64 = 0;
    let mut total_estimated_output_bytes: u64 = 0;
    let mut video_count = 0;
    let mut audio_count = 0;
    let mut image_count = 0;
    let mut other_count = 0;
    let mut skipped_count = 0;
    let mut out_of_scope_count = 0;
    let mut raw_count = 0;

    let walker = WalkDir::new(src)
        .max_depth(if settings.source.recursive { usize::MAX } else { 1 })
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if let Ok(canon) = e.path().canonicalize() {
                if canon == out_dest_abs || canon.starts_with(&out_dest_abs) {
                    return false;
                }
            } else if e.path() == out_dest {
                return false;
            }
            let file_name = e.file_name().to_string_lossy();
            if file_name.starts_with('.') && file_name.len() > 1 {
                return false;
            }
            true
        });

    let mut matching_paths = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path().to_path_buf();
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();

        if is_raw_ext(&ext) {
            raw_count += 1;
        }

        // Check active extension filter. I file non multimediali non sono tra le estensioni
        // attive: con «copia anche gli altri file» vanno presi comunque.
        let copied_as_is = settings.dest.copy_other_files && detect_media_kind(&p) == MediaKind::Other;
        if !settings.source.active_exts.is_empty()
            && !copied_as_is
            && !settings.source.active_exts.iter().any(|allowed| allowed.eq_ignore_ascii_case(&ext))
        {
            continue;
        }

        matching_paths.push(p);
    }
    matching_paths.sort();

    for (idx, p) in matching_paths.into_iter().enumerate() {
        let rel = match p.strip_prefix(src) {
            Ok(r) => r,
            Err(_) => continue,
        };

        let media_kind = detect_media_kind(&p);
        let input_size = p.metadata().map(|m| m.len()).unwrap_or(0);
        total_input_bytes += input_size;

        match media_kind {
            MediaKind::Video => video_count += 1,
            MediaKind::Audio => audio_count += 1,
            MediaKind::Image => image_count += 1,
            MediaKind::Other => other_count += 1,
        }

        if media_kind != MediaKind::Other && !settings.scope.includes(media_kind) {
            out_of_scope_count += 1;
            continue;
        }

        let is_excluded = settings.overrides.get(&p).map(|o| o.exclude).unwrap_or(false);
        if is_excluded {
            skipped_count += 1;
            continue;
        }

        if media_kind == MediaKind::Other && !settings.dest.copy_other_files {
            skipped_count += 1;
            continue;
        }

        let assigned_profile = settings
            .overrides
            .get(&p)
            .and_then(|o| o.profile.clone())
            .or_else(|| settings.profiles.get(&media_kind).cloned());

        let target_ext = if let Some(ref prof) = assigned_profile {
            prof.target_container.clone()
        } else {
            p.extension().and_then(|e| e.to_str()).unwrap_or("").to_string()
        };

        let src_ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let is_copy_only = media_kind == MediaKind::Other
            || assigned_profile
                .as_ref()
                .map(|pr| {
                    (pr.video_rule.is_none() && matches!(pr.audio_rule, AudioRule::CopyAll))
                        || (media_kind == MediaKind::Image && image_kept_as_is(pr, &src_ext))
                })
                .unwrap_or(false);

        let parent_rel = if settings.dest.keep_tree {
            rel.parent().unwrap_or_else(|| Path::new("")).to_path_buf()
        } else {
            PathBuf::new()
        };

        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let codec_id = assigned_profile
            .as_ref()
            .and_then(|pr| pr.video_rule.as_ref().map(|v| v.codec_id.clone()))
            .unwrap_or_else(|| "copy".to_string());

        let formatted_stem = format_batch_output_name(
            &settings.dest.naming_template,
            stem,
            &codec_id,
            "std",
            "orig",
            idx + 1,
        );

        let mut target_path = out_dest.join(parent_rel).join(format!("{}.{}", formatted_stem, target_ext));

        let is_same_as_input = paths_refer_to_same_file(&target_path, &p);
        let exists_on_disk = target_path.exists();
        let exists_in_plan = used_output_paths.contains(&target_path);

        let mut state = PlanState::New;
        let parent = target_path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();

        if is_same_as_input {
            let mut counter = 2;
            let mut candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
            while candidate.exists() || used_output_paths.contains(&candidate) {
                counter += 1;
                candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
            }
            target_path = candidate;
            state = PlanState::Renamed;
        } else if exists_in_plan || exists_on_disk {
            match settings.dest.collision_policy {
                CollisionPolicy::Skip => {
                    state = PlanState::ExistsSkip;
                    skipped_count += 1;
                }
                CollisionPolicy::Overwrite => {
                    if exists_in_plan {
                        let mut counter = 2;
                        let mut candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
                        while candidate.exists() || used_output_paths.contains(&candidate) {
                            counter += 1;
                            candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
                        }
                        target_path = candidate;
                        state = PlanState::Renamed;
                    } else {
                        state = PlanState::ExistsOverwrite;
                    }
                }
                CollisionPolicy::Rename => {
                    let mut counter = 2;
                    let mut candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
                    while candidate.exists() || used_output_paths.contains(&candidate) {
                        counter += 1;
                        candidate = parent.join(format!("{} ({}).{}", formatted_stem, counter, target_ext));
                    }
                    target_path = candidate;
                    state = PlanState::Renamed;
                }
            }
        }

        used_output_paths.insert(target_path.clone());

        let estimated_output = if state == PlanState::ExistsSkip {
            0
        } else if is_copy_only {
            input_size
        } else if let Some(ref prof) = assigned_profile {
            estimate_plan_output(prof, media_kind, &src_ext, input_size)
        } else {
            input_size
        };
        total_estimated_output_bytes += estimated_output;

        let profile_name = assigned_profile.map(|p| p.name).unwrap_or_else(|| "Copia diretta".to_string());

        plan_items.push(BatchPlanItem {
            input: p,
            output: target_path,
            media_kind,
            assigned_profile_name: profile_name,
            state,
            input_size_bytes: input_size,
            estimated_output_bytes: estimated_output,
            is_copy_only,
        });
    }

    let available_dest_space = get_available_space_bytes(&out_dest);

    BatchPlan {
        items: plan_items,
        total_input_bytes,
        total_estimated_output_bytes,
        available_dest_space_bytes: available_dest_space,
        video_count,
        audio_count,
        image_count,
        other_count,
        skipped_count,
        out_of_scope_count,
        raw_count,
    }
}

/// Immagine già nel formato richiesto e in Auto: si copia (ricodificarla perderebbe qualità).
fn image_kept_as_is(prof: &BatchProfile, src_ext: &str) -> bool {
    let Some(ref v) = prof.video_rule else {
        return false;
    };
    matches!(prof.video_quality, QualityMode::Auto(_))
        && v.scale_preset.is_none()
        && crate::quality::image_family_from_ext(src_ext) == crate::quality::codec_family(&v.codec_id)
}

/// Fattore di dimensione approssimativo di un preset di scala (sorgenti tipicamente 1080p).
fn scale_size_factor(scale: Option<&str>) -> f64 {
    match scale {
        Some(s) if s.starts_with("1080") => 0.85,
        Some(s) if s.starts_with("720") => 0.55,
        Some(s) if s.starts_with("480") => 0.3,
        _ => 1.0,
    }
}

/// Stima veloce (senza probe) della dimensione di uscita di un file del piano.
/// Usa il modello di efficienza dei codec: è un ordine di grandezza (±40%), non una promessa.
pub fn estimate_plan_output(prof: &BatchProfile, kind: MediaKind, src_ext: &str, input_size: u64) -> u64 {
    use crate::quality::*;
    let size = input_size as f64;
    let est = match kind {
        MediaKind::Video => {
            let Some(ref v) = prof.video_rule else {
                return input_size;
            };
            if v.codec_id == "copy" {
                return input_size;
            }
            let src_codec = guess_video_codec_from_ext(src_ext);
            let scale = scale_size_factor(v.scale_preset.as_deref());
            let auto = matches!(prof.video_quality, QualityMode::Auto(_));
            let mut est = if is_intra_codec(&v.codec_id) {
                // ProRes/DNxHR: file molto più grandi del sorgente compresso (nessun limite a 1.6x)
                size * (video_efficiency(src_codec) / video_efficiency(&v.codec_id)) * scale
            } else if auto && v.scale_preset.is_none() && codec_family(src_codec) == codec_family(&v.codec_id) {
                size
            } else {
                let ratio = (video_efficiency(src_codec) / video_efficiency(&v.codec_id)).min(1.6);
                size * ratio * scale * if auto { 0.95 } else { 0.9 }
            };
            est *= crate::calibration::factor(&v.codec_id);
            if let QualityMode::Auto(ref opts) = prof.video_quality {
                match opts.size_cap {
                    Some(SizeCap::Megabytes(mb)) => est = est.min(mb * 1024.0 * 1024.0),
                    Some(SizeCap::PercentReduction(pct)) => est = est.min(size * (1.0 - pct.clamp(0.0, 99.0) / 100.0)),
                    None => {}
                }
            }
            est
        }
        MediaKind::Audio => {
            let Some(dst) = prof.audio_codec() else {
                return input_size;
            };
            let (src_codec, src_kbps) = guess_audio_from_ext(src_ext);
            let dst_kbps = if codec_family(dst) == "flac" {
                if codec_family(src_codec) == "flac" {
                    src_kbps
                } else if codec_family(src_codec) == "pcm" {
                    src_kbps * 0.55
                } else {
                    900.0
                }
            } else if prof.audio_quality == AudioQualityMode::Auto {
                let src = AudioSource {
                    bits_per_sample: None,
                    codec: src_codec.to_string(),
                    channels: 2,
                    sample_rate: None,
                    bitrate_bps: Some(src_kbps * 1000.0),
                };
                match auto_audio(&src, dst, true) {
                    AudioAutoDecision::Copy { .. } => src_kbps,
                    AudioAutoDecision::Encode { expected_kbps, .. } => expected_kbps.map(|k| k as f64).unwrap_or(src_kbps),
                }
            } else {
                let params = match &prof.audio_rule {
                    AudioRule::EncodeAll { params, .. } | AudioRule::EncodeFirstCopyRest { params, .. } => Some(params),
                    AudioRule::CopyAll => None,
                };
                let br = params
                    .and_then(|p| p.get("bitrate"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.trim_end_matches('k').parse::<f64>().ok());
                let q = params.and_then(|p| p.get("qscale")).and_then(|v| v.as_u64());
                match (codec_family(dst), br, q) {
                    ("mp3", _, Some(q)) => mp3_vbr_kbps(q as u32) as f64,
                    (_, Some(b), _) => b,
                    _ => 160.0,
                }
            };
            size * (dst_kbps / src_kbps)
        }
        MediaKind::Image => {
            let Some(ref v) = prof.video_rule else {
                return input_size;
            };
            size * image_size_ratio(src_ext, codec_family(&v.codec_id))
        }
        MediaKind::Other => size,
    };
    est.max(0.0) as u64
}

pub fn discover_extensions(src: &Path, recursive: bool) -> Vec<(String, usize)> {
    if !src.exists() || !src.is_dir() {
        return Vec::new();
    }
    let mut ext_counts: HashMap<String, usize> = HashMap::new();
    let walker = WalkDir::new(src)
        .max_depth(if recursive { usize::MAX } else { 1 })
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !name.starts_with('.') || name.len() <= 1
        });

    for entry in walker.flatten() {
        if entry.file_type().is_file() {
            if let Some(ext) = entry.path().extension().and_then(|e| e.to_str()) {
                let ext_lower = ext.to_lowercase();
                *ext_counts.entry(ext_lower).or_insert(0) += 1;
            }
        }
    }

    let mut list: Vec<(String, usize)> = ext_counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

pub fn scan_and_plan_batch(settings: &BatchSettings) -> (Vec<(String, usize)>, BatchPlan) {
    let exts = discover_extensions(&settings.source.folder, settings.source.recursive);
    let plan = plan_batch(settings, None);
    (exts, plan)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReportItem {
    pub input: PathBuf,
    pub output: PathBuf,
    pub profile: String,
    pub duration_s: Option<f64>,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub timestamp: String,
    pub total_files: usize,
    pub succeeded_files: usize,
    pub failed_files: usize,
    pub items: Vec<BatchReportItem>,
}

impl BatchReport {
    pub fn write_json(&self, path: &Path) -> Result<(), std::io::Error> {
        let content = serde_json::to_string_pretty(self).map_err(|e| std::io::Error::other(e.to_string()))?;
        std::fs::write(path, content)
    }

    pub fn write_csv(&self, path: &Path) -> Result<(), std::io::Error> {
        use std::io::Write;
        let mut file = std::fs::File::create(path)?;
        writeln!(file, "input,output,profile,duration_s,input_bytes,output_bytes,exit_code,error")?;
        for item in &self.items {
            writeln!(
                file,
                "\"{}\",\"{}\",\"{}\",{},{},{},{},\"{}\"",
                item.input.display(),
                item.output.display(),
                item.profile,
                item.duration_s.unwrap_or(0.0),
                item.input_bytes,
                item.output_bytes,
                item.exit_code.unwrap_or(-1),
                item.error.as_deref().unwrap_or(""),
            )?;
        }
        Ok(())
    }
}

pub fn is_audio_ext(ext: &str) -> bool {
    let e = ext.to_lowercase();
    AUDIO_EXTS.contains(&e.as_str())
}

pub fn is_video_ext(ext: &str) -> bool {
    let e = ext.to_lowercase();
    VIDEO_EXTS.contains(&e.as_str())
}

/// Plan folder conversion from source directory to target destination.
/// Respects subdirectories, extension filtering, deterministic file sorting, and collision resolution.
pub fn plan_folder(
    src: &Path,
    out_dest: &Path,
    exts: &[&str],
    new_ext: &str,
    keep_tree: bool,
    collision_policy: CollisionPolicy,
) -> Vec<PlanItem> {
    plan_folder_smart(src, out_dest, exts, new_ext, None, keep_tree, collision_policy)
}

/// Plan folder conversion with optional distinct extensions for video and audio files (Smart mode)
pub fn plan_folder_smart(
    src: &Path,
    out_dest: &Path,
    exts: &[&str],
    video_ext: &str,
    audio_ext: Option<&str>,
    keep_tree: bool,
    collision_policy: CollisionPolicy,
) -> Vec<PlanItem> {
    let mut items = Vec::new();
    let mut used_output_paths: HashSet<PathBuf> = HashSet::new();

    // Canonicalize out_dest if possible to reliably filter it out
    let out_dest_abs = out_dest.canonicalize().unwrap_or_else(|_| out_dest.to_path_buf());

    let walker = WalkDir::new(src)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }

            // Exclude output folder if located inside source
            if let Ok(canon) = e.path().canonicalize() {
                if canon == out_dest_abs || canon.starts_with(&out_dest_abs) {
                    return false;
                }
            } else if e.path() == out_dest {
                return false;
            }

            // Exclude hidden files / directories
            let file_name = e.file_name().to_string_lossy();
            if file_name.starts_with('.') && file_name.len() > 1 {
                return false;
            }

            true
        });

    // Collect and sort matching files deterministically by path (B5)
    let mut matching_paths: Vec<PathBuf> = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }

        let p = entry.path();
        let matches_ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| exts.iter().any(|allowed| allowed.eq_ignore_ascii_case(ext)))
            .unwrap_or(false);

        if matches_ext {
            matching_paths.push(p.to_path_buf());
        }
    }
    matching_paths.sort();

    for p in matching_paths {
        let rel = match p.strip_prefix(src) {
            Ok(r) => r,
            Err(_) => continue,
        };

        let target_rel = if keep_tree {
            rel.to_path_buf()
        } else {
            PathBuf::from(rel.file_name().unwrap_or(rel.as_os_str()))
        };

        let file_ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        let target_ext = if let Some(a_ext) = audio_ext {
            if is_audio_ext(file_ext) {
                a_ext
            } else {
                video_ext
            }
        } else {
            video_ext
        };

        let mut target_path = out_dest.join(target_rel);
        target_path.set_extension(target_ext);

        let parent = target_path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        let stem = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output")
            .to_string();

        let mut state = PlanState::New;

        // Check if destination is the same file as input, or exists on disk, or was planned
        let is_same_as_input = paths_refer_to_same_file(&target_path, &p);
        let exists_on_disk = target_path.exists();
        let exists_in_plan = used_output_paths.contains(&target_path);

        if is_same_as_input {
            // NEVER overwrite the input file itself, even under Overwrite policy!
            let mut counter = 2;
            let mut candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
            while candidate.exists() || used_output_paths.contains(&candidate) {
                counter += 1;
                candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
            }
            target_path = candidate;
            state = PlanState::Renamed;
        } else if exists_in_plan || exists_on_disk {
            match collision_policy {
                CollisionPolicy::Skip => {
                    state = PlanState::ExistsSkip;
                }
                CollisionPolicy::Overwrite => {
                    if exists_in_plan {
                        // Internal plan collision: two inputs targeting same output file! (B6)
                        // Even with Overwrite, two files in the same batch must never target the same file.
                        let mut counter = 2;
                        let mut candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
                        while candidate.exists() || used_output_paths.contains(&candidate) {
                            counter += 1;
                            candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
                        }
                        target_path = candidate;
                        state = PlanState::Renamed;
                    } else {
                        state = PlanState::ExistsOverwrite;
                    }
                }
                CollisionPolicy::Rename => {
                    let mut counter = 2;
                    let mut candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
                    while candidate.exists() || used_output_paths.contains(&candidate) {
                        counter += 1;
                        candidate = parent.join(format!("{} ({}).{}", stem, counter, target_ext));
                    }
                    target_path = candidate;
                    state = PlanState::Renamed;
                }
            }
        }

        used_output_paths.insert(target_path.clone());
        items.push(PlanItem {
            input: p,
            output: target_path,
            state,
        });
    }

    items
}

/// Estimate free space in bytes at the given path, traversing to the first existing ancestor (B4).
#[cfg(unix)]
pub fn get_available_space_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::mem::MaybeUninit;

    let mut current = path.to_path_buf();
    while !current.exists() {
        if let Some(parent) = current.parent() {
            current = parent.to_path_buf();
        } else {
            break;
        }
    }

    let c_path = CString::new(current.to_string_lossy().as_bytes()).ok()?;
    let mut stat: MaybeUninit<libc::statvfs> = MaybeUninit::uninit();

    unsafe {
        if libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) == 0 {
            let stat = stat.assume_init();
            #[allow(clippy::unnecessary_cast)]
            let free_blocks = stat.f_bavail as u64;
            #[allow(clippy::unnecessary_cast)]
            let block_size = stat.f_frsize as u64;
            Some(free_blocks * block_size)
        } else {
            None
        }
    }
}

#[cfg(windows)]
pub fn get_available_space_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    let mut current = path.to_path_buf();
    while !current.exists() {
        if let Some(parent) = current.parent() {
            current = parent.to_path_buf();
        } else {
            break;
        }
    }

    let mut wide: Vec<u16> = current.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut free_bytes_available: u64 = 0;
    let mut total_number_of_bytes: u64 = 0;
    let mut total_number_of_free_bytes: u64 = 0;

    extern "system" {
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;
    }

    let ret = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_bytes_available,
            &mut total_number_of_bytes,
            &mut total_number_of_free_bytes,
        )
    };

    if ret != 0 {
        Some(free_bytes_available)
    } else {
        None
    }
}

#[cfg(not(any(unix, windows)))]
pub fn get_available_space_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_plan_folder_tree_and_collisions() {
        let src_dir = tempdir().unwrap();
        let src = src_dir.path();

        // Create sample files
        let sub = src.join("subdir");
        std::fs::create_dir_all(&sub).unwrap();

        std::fs::write(src.join("clip1.mkv"), b"123").unwrap();
        std::fs::write(src.join("clip1.mp4"), b"456").unwrap(); // Name collision for mp4 conversion
        std::fs::write(sub.join("clip2.mov"), b"789").unwrap();
        std::fs::write(src.join(".hidden.mkv"), b"hidden").unwrap(); // Hidden file

        let out_dir = src.join("convertiti");
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("already.mp4"), b"000").unwrap(); // Output dir content

        let exts = ["mkv", "mp4", "mov"];
        let plan = plan_folder(src, &out_dir, &exts, "mp4", true, CollisionPolicy::Rename);

        // Hidden file and out_dir contents must be excluded
        assert_eq!(plan.len(), 3);

        // Check that collision clip1.mkv vs clip1.mp4 was resolved with (2)
        let outputs: Vec<String> = plan
            .iter()
            .map(|p| p.output.file_name().unwrap().to_str().unwrap().to_string())
            .collect();

        assert!(outputs.contains(&"clip1.mp4".to_string()));
        assert!(outputs.contains(&"clip1 (2).mp4".to_string()));
        assert!(outputs.contains(&"clip2.mp4".to_string()));

        // Check relative folder preserved
        let clip2_item = plan.iter().find(|p| p.input.ends_with("clip2.mov")).unwrap();
        assert!(clip2_item.output.ends_with("subdir/clip2.mp4"));
    }

    #[test]
    fn test_plan_folder_smart_audio_and_video() {
        let src_dir = tempdir().unwrap();
        let src = src_dir.path();

        std::fs::write(src.join("film.mkv"), b"video").unwrap();
        std::fs::write(src.join("song.flac"), b"audio").unwrap();

        let out_dir = src.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();

        let exts = ["mkv", "flac"];
        let plan = plan_folder_smart(
            src,
            &out_dir,
            &exts,
            "mp4",
            Some("opus"),
            false,
            CollisionPolicy::Skip,
        );

        assert_eq!(plan.len(), 2);
        let film = plan.iter().find(|p| p.input.ends_with("film.mkv")).unwrap();
        let song = plan.iter().find(|p| p.input.ends_with("song.flac")).unwrap();

        assert_eq!(film.output.extension().unwrap().to_str().unwrap(), "mp4");
        assert_eq!(song.output.extension().unwrap().to_str().unwrap(), "opus");
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    use crate::catalog::Catalog;
    use std::collections::HashMap;

    fn check_profile(profile: &BatchProfile, catalog: &Catalog) {
        let mut rules: Vec<(&str, &HashMap<String, serde_json::Value>)> = Vec::new();
        if let Some(v) = &profile.video_rule {
            rules.push((v.codec_id.as_str(), &v.params));
        }
        if let AudioRule::EncodeAll { codec_id, params } = &profile.audio_rule {
            rules.push((codec_id.as_str(), params));
        }
        for (codec_id, params) in rules {
            let def = catalog
                .get_codec(codec_id)
                .unwrap_or_else(|| panic!("codec '{}' assente dal catalogo", codec_id));
            for (key, value) in params {
                let p = def
                    .params
                    .iter()
                    .find(|p| &p.id == key)
                    .unwrap_or_else(|| panic!("{}: il parametro '{}' non esiste nel TOML", codec_id, key));
                if let (Some(choices), Some(s)) = (&p.choices, value.as_str()) {
                    assert!(
                        choices.iter().any(|c| c == s),
                        "{}: valore '{}' non valido per '{}' (ammessi: {:?})",
                        codec_id, s, key, choices
                    );
                }
            }
        }
    }

    #[test]
    fn i_profili_predefiniti_usano_parametri_che_esistono() {
        let catalog = Catalog::load_default(false);
        check_profile(&BatchProfile::default_audio(), &catalog);
        check_profile(&BatchProfile::default_video_with(None), &catalog);
        for gpu in ["hevc_nvenc", "hevc_vaapi", "hevc_qsv", "hevc_amf"] {
            check_profile(&BatchProfile::default_video_with(Some(gpu)), &catalog);
        }
    }

    #[test]
    fn test_resolve_quality_tiers() {
        let q_med = resolve_quality(&QualityMode::Preset(QualityTier::Medium), None, None, None, "libx264", SizeContext::default());
        assert_eq!(q_med.cq, Some(21));

        let q_high = resolve_quality(&QualityMode::Preset(QualityTier::High), None, None, None, "libx264", SizeContext::default());
        assert_eq!(q_high.cq, Some(17));

        let q_low = resolve_quality(&QualityMode::Preset(QualityTier::Low), None, None, None, "libx264", SizeContext::default());
        assert_eq!(q_low.cq, Some(25));
    }

    #[test]
    fn test_resolve_quality_auto_size_cap_nvenc_uses_b_v_and_cbr() {
        use crate::probe::ProbeResult;
        let probe = ProbeResult {
            file: PathBuf::from("video.mp4"),
            duration_s: Some(60.0),
            format_name: Some("mov,mp4".to_string()),
            bit_rate: Some(10_000_000),
            size_bytes: None,
            streams: vec![],
        };
        let auto_opts = AutoOptions {
            size_cap: Some(SizeCap::Megabytes(40.0)),
            use_bpp_probe: false,
        };
        let res = resolve_quality(
            &QualityMode::Auto(auto_opts),
            Some(&probe),
            None,
            None,
            "hevc_nvenc",
            SizeContext { source_bytes: None, audio_kbps: Some(128), clip_s: None },
        );

        assert!(res.bitrate_kbps.is_some());
        assert_eq!(res.extra_params.get("b_v"), Some(&serde_json::json!(format!("{}k", res.bitrate_kbps.unwrap()))));
        assert_eq!(res.extra_params.get("rc"), Some(&serde_json::json!("cbr")));
        assert_eq!(res.extra_params.get("cq"), Some(&serde_json::Value::Null));
    }

    /// Lavoro con una traccia video `codec` da una sorgente `w`×`h` a `fps`.
    fn nvenc_job(codec: &str, w: u32, h: u32, fps: u32, params: &[(&str, serde_json::Value)]) -> (Job, crate::probe::ProbeResult) {
        use crate::model::{OutStream, StreamKind};
        let probe = crate::probe::ProbeResult {
            file: PathBuf::from("video.mkv"),
            duration_s: Some(60.0),
            format_name: None,
            bit_rate: Some(40_000_000),
            size_bytes: None,
            streams: vec![crate::probe::MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec_name: Some("prores".into()),
                width: Some(w),
                height: Some(h),
                fps: Some(fps as f64),
                ..Default::default()
            }],
        };
        let mut job = Job::new("video.mkv", "out.mkv");
        let params = params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        job.output.streams.push(OutStream::new_encode(StreamKind::Video, 0, codec, params));
        (job, probe)
    }

    /// (maxrate, bufsize) dopo aver applicato la qualità.
    fn ceiling(job: &mut Job, probe: &crate::probe::ProbeResult, mode: &QualityMode) -> (Option<String>, Option<String>) {
        apply_quality_to_job(job, mode, &AudioQualityMode::Manual, Some(probe), Some(300_000_000));
        let CodecConfig::Encode { params, .. } = &job.output.streams[0].codec else { panic!("copia inattesa") };
        let get = |k: &str| params.get(k).and_then(|v| v.as_str()).map(String::from);
        (get("maxrate"), get("bufsize"))
    }

    /// In ogni modalità a qualità costante NVENC riceve un tetto adatto alla
    /// risoluzione: senza, la scheda si limita da sola (11 Mbit/s in Full HD).
    #[test]
    fn test_nvenc_constant_quality_gets_explicit_ceiling() {
        let some = |s: &str| (Some(s.to_string()), Some(s.to_string()));
        let modes = [
            QualityMode::Manual,
            QualityMode::Preset(QualityTier::High),
            QualityMode::Fixed { param_id: String::new(), value: 16.0 },
            QualityMode::Auto(AutoOptions::default()),
        ];
        for mode in &modes {
            let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &[]);
            assert_eq!(ceiling(&mut job, &probe, mode), some("50000k"), "{:?}", mode);
            let (mut job, probe) = nvenc_job("hevc_nvenc", 3840, 2160, 50, &[]);
            assert_eq!(ceiling(&mut job, &probe, mode), some("160000k"), "{:?}", mode);
            let (mut job, probe) = nvenc_job("h264_nvenc", 1920, 1080, 25, &[]);
            assert_eq!(ceiling(&mut job, &probe, mode), some("62500k"), "{:?}", mode);
        }
        // conta la risoluzione di uscita, non quella del sorgente
        let (mut job, probe) = nvenc_job("hevc_nvenc", 3840, 2160, 25, &[]);
        job.output.streams[0].filters.push("scale=-2:'min(1080,ih)'".into());
        assert_eq!(ceiling(&mut job, &probe, &QualityMode::Preset(QualityTier::Medium)), some("50000k"));
    }

    #[test]
    fn test_nvenc_ceiling_respects_user_and_other_modes() {
        let mode = QualityMode::Manual;
        let none = (None, None);
        let v = |s: &str| serde_json::json!(s);
        // scelto dall'utente: resta; il buffer si completa soltanto se manca il tetto
        let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &[("maxrate", v("8M"))]);
        assert_eq!(ceiling(&mut job, &probe, &mode), (Some("8M".into()), None));
        let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &[("bufsize", v("20M"))]);
        assert_eq!(ceiling(&mut job, &probe, &mode), (Some("50000k".into()), Some("20M".into())));
        // bitrate fisso, QP fisso, senza perdita e altri encoder non hanno il problema
        for params in [[("rc", v("cbr"))], [("rc", v("constqp"))], [("tune", v("lossless"))]] {
            let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &params);
            assert_eq!(ceiling(&mut job, &probe, &mode), none, "{:?}", params);
        }
        for codec in ["av1_nvenc", "libx265", "hevc_vaapi"] {
            let (mut job, probe) = nvenc_job(codec, 1920, 1080, 25, &[]);
            assert_eq!(ceiling(&mut job, &probe, &mode), none, "{}", codec);
        }
    }

    /// Con un limite di dimensione il tetto è quello del limite: prima il file
    /// restava piccolo solo perché la scheda si limitava da sola.
    #[test]
    fn test_nvenc_size_limit_becomes_real_ceiling() {
        // 200 MB in 60 s ≈ 27 Mbit/s: ampio per la qualità automatica in Full HD
        let limit = |mb: f64| QualityMode::Auto(AutoOptions { size_cap: Some(SizeCap::Megabytes(mb)), use_bpp_probe: true });
        let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &[]);
        let (max, buffer) = ceiling(&mut job, &probe, &limit(200.0));
        let kbps: u32 = max.clone().unwrap().trim_end_matches('k').parse().unwrap();
        assert!((26_000..28_000).contains(&kbps), "{}", kbps);
        assert_eq!(max, buffer);
        // limite enorme: vale comunque il massimo del livello
        let (mut job, probe) = nvenc_job("hevc_nvenc", 1920, 1080, 25, &[]);
        assert_eq!(ceiling(&mut job, &probe, &limit(5000.0)).0.as_deref(), Some("50000k"));
    }

    /// Prova vera sulla scheda (`cargo test -- --ignored`): a CQ basso un video
    /// pieno di dettagli deve superare i 10-11 Mbit/s a cui si fermava.
    #[test]
    #[ignore = "serve una scheda NVIDIA"]
    fn test_nvenc_real_encode_is_not_capped() {
        let dir = tempfile::tempdir().unwrap();
        let (src, out) = (dir.path().join("s.mkv"), dir.path().join("o.mkv"));
        let run = |args: &[String]| {
            let o = std::process::Command::new("ffmpeg").args(args).output().expect("ffmpeg");
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        let gen = "-v error -y -f lavfi -i testsrc2=s=1920x1080:r=30:d=3,noise=alls=14:allf=t,format=yuv420p -c:v libx264 -preset ultrafast -qp 4";
        run(&gen.split(' ').map(String::from).chain([src.to_string_lossy().into_owned()]).collect::<Vec<_>>());
        let probe = crate::probe::probe_file(&src).unwrap();
        for (codec, old) in [("hevc_nvenc", 11.5), ("h264_nvenc", 21.0)] {
            let mut job = Job::new(&src, &out);
            job.output.streams.push(crate::model::OutStream::new_encode(crate::model::StreamKind::Video, 0, codec, HashMap::new()));
            let mode = QualityMode::Fixed { param_id: String::new(), value: 16.0 };
            apply_quality_to_job(&mut job, &mode, &AudioQualityMode::Manual, Some(&probe), None);
            run(&crate::builder::CommandBuilder::build(&job, &Catalog::load_default(false)));
            let mbit = std::fs::metadata(&out).unwrap().len() as f64 * 8.0 / 3.0 / 1e6;
            assert!(mbit > old * 1.5, "{}: {:.1} Mbit/s, ancora limitato", codec, mbit);
        }
    }

    #[test]
    fn test_resolve_quality_auto_amf_uses_cqp() {
        let res = resolve_quality(&QualityMode::Auto(AutoOptions::default()), None, None, None, "hevc_amf", SizeContext::default());
        assert_eq!(res.extra_params.get("rc"), Some(&serde_json::json!("cqp")));
        assert_eq!(res.extra_params.get("qp_i"), res.extra_params.get("qp_p"));
        assert_eq!(res.cq, res.extra_params.get("qp_i").and_then(|v| v.as_u64()).map(|v| v as u32));
    }

    #[test]
    fn test_resolve_quality_auto_percent_cap_requires_source_size() {
        use crate::probe::ProbeResult;
        let probe = ProbeResult {
            file: PathBuf::from("video.mp4"),
            duration_s: Some(60.0),
            format_name: None,
            bit_rate: None,
            size_bytes: None,
            streams: vec![],
        };
        let auto_opts = AutoOptions {
            size_cap: Some(SizeCap::PercentReduction(30.0)),
            use_bpp_probe: false,
        };

        // Senza dimensione sorgente il cap non è applicabile: fallback su CQ, non su bitrate minimo
        let res = resolve_quality(
            &QualityMode::Auto(auto_opts.clone()),
            Some(&probe),
            None,
            None,
            "libx264",
            SizeContext { source_bytes: None, audio_kbps: None, clip_s: None },
        );
        assert!(res.bitrate_kbps.is_none());
        assert!(res.warning.is_some_and(|w| w.contains("Limite di dimensione ignorato")));

        // Con la dimensione sorgente il tetto (70 MB) è largo per la qualità piena:
        // resta il CRF, con maxrate/bufsize come rete di sicurezza.
        let res = resolve_quality(
            &QualityMode::Auto(auto_opts),
            Some(&probe),
            None,
            None,
            "libx264",
            SizeContext { source_bytes: Some(100 * 1024 * 1024), audio_kbps: None, clip_s: None },
        );
        assert!(res.bitrate_kbps.is_none(), "{}", res.summary);
        assert!(res.cq.is_some());
        // 70 MB * 8 * 0.97 / 60 s ≈ 9492 kbps
        let maxrate = res.extra_params.get("maxrate").and_then(|v| v.as_str()).expect("maxrate");
        let kbps: u32 = maxrate.trim_end_matches('k').parse().unwrap();
        assert!(kbps > 9000 && kbps < 10000, "maxrate = {}", maxrate);
        assert!(res.summary.contains("rispettato senza ridurre la qualità"));
    }

    #[test]
    fn test_resolve_quality_auto_bpp_probe_respected() {
        use crate::probe::{MediaStream, ProbeResult};
        let probe_at = |bps: u64| ProbeResult {
            file: PathBuf::from("video.mp4"),
            duration_s: Some(60.0),
            format_name: None,
            bit_rate: Some(bps),
            size_bytes: None,
            streams: vec![MediaStream {
                index: 0,
                kind: crate::model::StreamKind::Video,
                codec_name: Some("h264".to_string()),
                width: Some(1920),
                height: Some(1080),
                fps: Some(24.0),
                ..Default::default()
            }],
        };
        let auto = |bpp: bool, probe: &ProbeResult| {
            resolve_quality(
                &QualityMode::Auto(AutoOptions { size_cap: None, use_bpp_probe: bpp }),
                Some(probe),
                None,
                None,
                "libx264",
            SizeContext { source_bytes: None, audio_kbps: None, clip_s: None },
        )
            .cq
            .unwrap()
        };

        let rich = probe_at(40_000_000);
        let starved = probe_at(1_500_000);
        // Senza analisi: livello "trasparente" della tabella (x264 = 19).
        assert_eq!(auto(false, &rich), 19);
        // Sorgente ricca: un filo più di qualità.
        assert!(auto(true, &rich) < auto(false, &rich));
        // Sorgente già molto compressa: CRF più alto, non serve copiarne gli artefatti.
        assert!(auto(true, &starved) > auto(false, &starved));
    }

    #[test]
    fn test_resolve_quality_manual_is_noop() {
        let res = resolve_quality(&QualityMode::Manual, None, None, None, "libx264", SizeContext::default());
        assert!(res.extra_params.is_empty());
    }

    #[test]
    fn test_apply_quality_to_job_end_to_end() {
        use crate::model::{CodecConfig, Job, OutStream, StreamKind};
        use crate::probe::{MediaStream, ProbeResult};
        use std::collections::HashMap;

        let probe = ProbeResult {
            file: PathBuf::from("in.mkv"),
            duration_s: Some(60.0),
            format_name: None,
            bit_rate: Some(8_000_000),
            size_bytes: None,
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    width: Some(3840),
                    height: Some(2160),
                    fps: Some(60.0),
                    pix_fmt: Some("yuv420p10le".to_string()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    channels: Some(6),
                    ..Default::default()
                },
            ],
        };

        let mut job = Job::new("in.mkv", "out.mkv");
        job.output.streams.push(OutStream::new_encode(
            StreamKind::Video,
            0,
            "libx265",
            HashMap::new(),
        ));
        job.output
            .streams
            .push(OutStream::new_encode(StreamKind::Audio, 1, "aac", HashMap::new()));

        let summaries = apply_quality_to_job(
            &mut job,
            &QualityMode::Auto(AutoOptions { size_cap: None, use_bpp_probe: true }),
            &AudioQualityMode::Auto,
            Some(&probe),
            None,
        );

        // audio, video e i 10 bit conservati
        assert_eq!(summaries.len(), 3, "{:?}", summaries);
        let v = &job.output.streams[0];
        let CodecConfig::Encode { params, .. } = &v.codec else {
            panic!("video encode atteso");
        };
        assert_eq!(params.get("pix_fmt"), Some(&serde_json::json!("yuv420p10le")));
        // 4K60 a soli ~7,6 Mbps video (sorgente molto compressa): base 22, ris +2, fps +1,
        // sorgente +4 → 28 (somma limitata a +6); il limite "equivalente del sorgente"
        // alza fino a +8 → CRF 36. Mai più bit di quanti ne abbia il sorgente.
        assert_eq!(params.get("crf"), Some(&serde_json::json!(36)));

        let a = &job.output.streams[1];
        let CodecConfig::Encode { id, params } = &a.codec else {
            panic!("audio encode atteso");
        };
        assert_eq!(id, "aac");
        // 5.1 da sorgente di formato ignoto → AAC trasparente, massimo disponibile 320k
        assert_eq!(params.get("bitrate"), Some(&serde_json::json!("320k")));
    }

    #[test]
    fn test_dst_dims_from_filters() {
        assert_eq!(dst_dims_from_filters(&["scale=-2:'min(1080,ih)'".to_string()]), (None, Some(1080)));
        assert_eq!(dst_dims_from_filters(&["scale=-2:720".to_string()]), (None, Some(720)));
        assert_eq!(dst_dims_from_filters(&["scale=1920:1080".to_string()]), (Some(1920), Some(1080)));
        assert_eq!(dst_dims_from_filters(&[]), (None, None));
    }

    #[test]
    fn test_resolve_quality_auto_size_cap() {
        use crate::probe::ProbeResult;
        let probe = ProbeResult {
            file: PathBuf::from("video.mp4"),
            duration_s: Some(60.0), // 60 seconds
            format_name: Some("mov,mp4".to_string()),
            bit_rate: Some(10_000_000),
            size_bytes: None,
            streams: vec![],
        };

        // 50 MB target on a 60s file:
        let auto_opts = AutoOptions {
            size_cap: Some(SizeCap::Megabytes(50.0)),
            use_bpp_probe: false,
        };
        let res = resolve_quality(
            &QualityMode::Auto(auto_opts),
            Some(&probe),
            Some(1920),
            Some(1080),
            "libx264",
            SizeContext { source_bytes: Some(100 * 1024 * 1024), audio_kbps: None, clip_s: None },
        );

        assert!(res.bitrate_kbps.is_some());
        let kbps = res.bitrate_kbps.unwrap();
        // 50MB * 8 * 1024 * 1024 = 419,430,400 bits. minus audio (192,000 * 60 = 11,520,000) = 407,910,400 bits.
        // / 60 / 1000 = ~6798 kbps.
        assert!(kbps > 6000 && kbps < 7500);
        assert!(res.summary.contains("AUTO bitrate"));
    }

    /// 60 secondi di Full HD a 30 fps, con le tracce audio indicate (kbit/s).
    fn full_hd_probe(audio_kbps: &[u64]) -> crate::probe::ProbeResult {
        use crate::model::StreamKind;
        use crate::probe::MediaStream;
        let video = MediaStream {
            kind: StreamKind::Video,
            codec_name: Some("prores".into()),
            width: Some(1920),
            height: Some(1080),
            fps: Some(30.0),
            bit_rate: Some(120_000_000),
            ..Default::default()
        };
        let audio = audio_kbps.iter().enumerate().map(|(i, k)| MediaStream {
            index: i + 1,
            kind: StreamKind::Audio,
            codec_name: Some("ac3".into()),
            channels: Some(6),
            bit_rate: Some(k * 1000),
            ..Default::default()
        });
        crate::probe::ProbeResult {
            file: PathBuf::from("video.mov"),
            duration_s: Some(60.0),
            format_name: None,
            bit_rate: None,
            size_bytes: None,
            streams: std::iter::once(video).chain(audio).collect(),
        }
    }

    /// Bitrate video scelto e avvisi, con un limite in MB e l'audio copiato.
    fn limited(probe: &crate::probe::ProbeResult, codec: &str, mb: f64, edit: impl Fn(&mut Job)) -> (Option<u32>, Vec<String>) {
        use crate::model::{OutStream, StreamKind};
        let mut job = Job::new("video.mov", "out.mkv");
        for s in &probe.streams {
            job.output.streams.push(match s.kind {
                StreamKind::Video => OutStream::new_encode(s.kind, s.index, codec, HashMap::new()),
                _ => OutStream::new_copy(s.kind, s.index),
            });
        }
        edit(&mut job);
        let mode = QualityMode::Auto(AutoOptions { size_cap: Some(SizeCap::Megabytes(mb)), use_bpp_probe: true });
        apply_quality_to_job(&mut job, &mode, &AudioQualityMode::Auto, Some(probe), None);
        let issues = crate::validate::validate_job(&job, &Catalog::load_default(false));
        assert!(!issues.iter().any(|i| i.message.contains("sconosciuto")), "avvisi senza senso: {:?}", issues);
        let CodecConfig::Encode { params, .. } = &job.output.streams[0].codec else { panic!() };
        let b_v = params.get("b_v").and_then(|v| v.as_str()).and_then(|s| s.trim_end_matches('k').parse().ok());
        (b_v, job.alerts)
    }

    #[test]
    fn size_limit_is_respected_even_when_tight() {
        let probe = full_hd_probe(&[192]);
        // 10 MB in 60 s sono 1398 kbit/s: tolti audio e contenitore ne restano circa 1168
        let (kbps, warnings) = limited(&probe, "libx264", 10.0, |_| {});
        assert!((1100..1200).contains(&kbps.unwrap()), "{:?}", kbps);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("limite di 10 MB") && warnings[0].contains("~15 MB") && warnings[0].contains("720p"), "{}", warnings[0]);
        // limite comodo: nessun avviso
        let (_, warnings) = limited(&probe, "libx264", 40.0, |_| {});
        assert!(warnings.is_empty(), "{:?}", warnings);
    }

    #[test]
    fn size_limit_counts_every_audio_track_and_the_cut() {
        let one = limited(&full_hd_probe(&[448]), "libx265", 20.0, |_| {}).0.unwrap();
        let two = limited(&full_hd_probe(&[448, 448]), "libx265", 20.0, |_| {}).0.unwrap();
        assert!((one - two).abs_diff(448) <= 1, "{} e {}", one, two);
        // Un taglio di 15 s ha a disposizione tutto lo spazio: quattro volte i bit al secondo.
        let probe = full_hd_probe(&[]);
        let whole = limited(&probe, "libx265", 8.0, |_| {}).0.unwrap();
        let cut = limited(&probe, "libx265", 8.0, |j| (j.input.start_time, j.input.duration) = (Some(10.0), Some(15.0))).0.unwrap();
        assert!((3.8..4.2).contains(&(cut as f64 / whole as f64)), "{} contro {}", cut, whole);
    }

    #[test]
    fn size_limit_smaller_than_the_audio_is_explained() {
        let (_, warnings) = limited(&full_hd_probe(&[640, 640]), "hevc_nvenc", 5.0, |_| {});
        assert!(warnings[0].contains("il solo audio occupa ~9,2 MB"), "{:?}", warnings);
        let (_, warnings) = limited(&full_hd_probe(&[]), "prores_ks", 5.0, |_| {});
        assert!(warnings[0].contains("H.264 o HEVC"), "{:?}", warnings);
    }

    #[test]
    fn test_plan_batch_naming_and_tree() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src");
        let sub = src.join("season1");
        std::fs::create_dir_all(&sub).unwrap();

        std::fs::write(sub.join("ep01.mkv"), b"video1").unwrap();
        std::fs::write(sub.join("ep02.mkv"), b"video2").unwrap();
        std::fs::write(src.join("track.flac"), b"audio").unwrap();
        std::fs::write(src.join("cover.jpg"), b"image").unwrap();

        let out_dir = temp.path().join("dest");

        let mut profiles = BTreeMap::new();
        profiles.insert(MediaKind::Video, BatchProfile::archive_video(None));
        profiles.insert(MediaKind::Audio, BatchProfile::default_audio());

        let settings = BatchSettings {
            scope: BatchScope::All,
            source: SourceSettings {
                folder: src.clone(),
                recursive: true,
                active_exts: HashSet::new(),
            },
            dest: DestSettings {
                folder: Some(out_dir.clone()),
                subfolder_name: "Convertiti".to_string(),
                keep_tree: true,
                naming_template: "{nome}_{codec}".to_string(),
                collision_policy: CollisionPolicy::Rename,
                copy_other_files: true,
            },
            profiles,
            overrides: HashMap::new(),
            run: RunOptions::default(),
        };

        let plan = plan_batch(&settings, None);
        assert_eq!(plan.video_count, 2);
        assert_eq!(plan.audio_count, 1);
        assert_eq!(plan.image_count, 1);

        let ep01 = plan.items.iter().find(|i| i.input.ends_with("ep01.mkv")).unwrap();
        assert_eq!(ep01.output.parent().unwrap().file_name().unwrap(), "season1");
        assert_eq!(ep01.output.file_name().unwrap(), "ep01_libx265.mkv");
    }

    #[test]
    fn test_batch_report_serialization() {
        let temp = tempfile::tempdir().unwrap();
        let json_path = temp.path().join("report.json");
        let csv_path = temp.path().join("report.csv");

        let report = BatchReport {
            timestamp: "2026-11-09T12:00:00Z".to_string(),
            total_files: 1,
            succeeded_files: 1,
            failed_files: 0,
            items: vec![
                BatchReportItem {
                    input: PathBuf::from("/in/video.mkv"),
                    output: PathBuf::from("/out/video.mp4"),
                    profile: "Video Standard".to_string(),
                    duration_s: Some(12.5),
                    input_bytes: 1000,
                    output_bytes: 600,
                    exit_code: Some(0),
                    error: None,
                }
            ],
        };

        report.write_json(&json_path).expect("write_json");
        report.write_csv(&csv_path).expect("write_csv");

        assert!(json_path.exists());
        assert!(csv_path.exists());
        let csv_content = std::fs::read_to_string(&csv_path).unwrap();
        assert!(csv_content.contains("/in/video.mkv"));
        assert!(csv_content.contains("Video Standard"));
    }
}

#[cfg(test)]
mod auto_batch_tests {
    use super::*;
    use crate::builder::CommandBuilder;
    use crate::catalog::Catalog;

    fn ffmpeg(args: &[&str]) -> bool {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]).args(args);
        crate::hide_console_window(&mut cmd);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    }

    /// Esegue un profilo batch su un file vero: probe → template → qualità → ffmpeg.
    fn run_profile(prof: &BatchProfile, input: &Path, output: &Path) -> Vec<String> {
        let catalog = Catalog::load_default(false);
        let probe = crate::probe::probe_file(input).expect("probe");
        let template = prof.to_job_template();
        let mut job = template.instantiate(input, output, &probe.streams);
        let lines = apply_quality_to_job(&mut job, &template.video_quality, &template.audio_quality, Some(&probe), None);
        let issues = crate::validate::validate_job(&job, &catalog);
        assert!(!issues.iter().any(|i| i.is_error()), "{:?}", issues);
        let args = CommandBuilder::build_with_options(&job, &catalog, None, None);
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error"]).args(&args);
        crate::hide_console_window(&mut cmd);
        assert!(cmd.status().unwrap().success(), "ffmpeg fallito: {:?}", args);
        lines
    }

    #[test]
    fn scope_filters_media_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        for f in ["a.mkv", "b.flac", "c.png", "d.txt"] {
            std::fs::write(src.join(f), b"x").unwrap();
        }
        let mut profiles = BTreeMap::new();
        profiles.insert(MediaKind::Video, BatchProfile::archive_video(None));
        profiles.insert(MediaKind::Audio, BatchProfile::default_audio());
        profiles.insert(MediaKind::Image, BatchProfile::default_image());
        let mut settings = BatchSettings {
            scope: BatchScope::Audio,
            source: SourceSettings { folder: src, recursive: false, active_exts: HashSet::new() },
            dest: DestSettings { copy_other_files: false, ..Default::default() },
            profiles,
            overrides: HashMap::new(),
            run: RunOptions::default(),
        };
        let plan = plan_batch(&settings, None);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].media_kind, MediaKind::Audio);
        assert_eq!(plan.out_of_scope_count, 2);

        settings.scope = BatchScope::All;
        let plan = plan_batch(&settings, None);
        assert_eq!(plan.items.len(), 3);
        // L'immagine non è più una "copia con estensione cambiata".
        let img = plan.items.iter().find(|i| i.media_kind == MediaKind::Image).unwrap();
        assert!(!img.is_copy_only);
        assert_eq!(img.output.extension().unwrap(), "webp");
    }

    /// Un sorgente a 10 bit non deve perdere sfumature con «stessa qualità».
    #[test]
    fn real_ten_bit_video_stays_ten_bit() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("hi10.mkv");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "gradients=s=320x240:r=10:d=1:n=3",
            "-c:v", "libx264", "-pix_fmt", "yuv420p10le", src.to_str().unwrap(),
        ]));
        let out = temp.path().join("out.mkv");
        let lines = run_profile(&BatchProfile::archive_video(None), &src, &out);
        let p = crate::probe::probe_file(&out).unwrap();
        assert_eq!(p.streams[0].pix_fmt.as_deref(), Some("yuv420p10le"), "{:?}", lines);
        // H.264 passa a 8 bit, perché a 10 telefoni e TV non lo leggono (nemmeno copiato), e lo dice.
        let out = temp.path().join("out.mp4");
        let lines = run_profile(&BatchProfile::compatible_video(None), &src, &out);
        let p = crate::probe::probe_file(&out).unwrap();
        assert_eq!(p.streams[0].pix_fmt.as_deref(), Some("yuv420p"));
        assert!(lines.iter().any(|l| l.contains("da 10 a 8 bit")), "{:?}", lines);
    }

    #[test]
    fn bit_depth_respects_the_user_outside_auto() {
        use crate::model::StreamKind;
        let probe = crate::probe::ProbeResult {
            file: "in.mkv".into(),
            duration_s: Some(10.0),
            format_name: None,
            bit_rate: None,
            size_bytes: None,
            streams: vec![crate::probe::MediaStream {
                kind: StreamKind::Video,
                codec_name: Some("vp9".into()),
                width: Some(1920),
                height: Some(1080),
                fps: Some(24.0),
                pix_fmt: Some("yuv420p10le".into()),
                ..Default::default()
            }],
        };
        let pix = |codec: &str, chosen: Option<&str>, mode: &QualityMode| {
            let params = chosen.map(|c| ("pix_fmt".to_string(), serde_json::json!(c))).into_iter().collect();
            let mut job = Job::new("in.mkv", "out.mkv");
            job.output.streams.push(crate::model::OutStream::new_encode(StreamKind::Video, 0, codec, params));
            apply_quality_to_job(&mut job, mode, &AudioQualityMode::Auto, Some(&probe), None);
            let CodecConfig::Encode { params, .. } = &job.output.streams[0].codec else { panic!("copia inattesa") };
            params.get("pix_fmt").and_then(|v| v.as_str()).map(str::to_string)
        };
        let auto = QualityMode::auto_default();
        assert_eq!(pix("hevc_nvenc", None, &auto).as_deref(), Some("p010le"));
        assert_eq!(pix("libsvtav1", None, &QualityMode::Manual).as_deref(), Some("yuv420p10le"));
        assert_eq!(pix("hevc_nvenc", Some("yuv420p"), &auto).as_deref(), Some("p010le"), "Auto = stessa qualità");
        assert_eq!(pix("hevc_nvenc", Some("yuv420p"), &QualityMode::Manual).as_deref(), Some("yuv420p"), "scelto a mano");
        assert_eq!(pix("libx265", Some("yuv444p10le"), &auto).as_deref(), Some("yuv444p10le"));
        assert_eq!(pix("h264_nvenc", None, &auto), None);
    }

    /// Foto da iPhone (HEIC a riquadri, girata): deve uscire intera e dritta, non un angolo.
    #[test]
    fn real_tiled_heic_becomes_a_whole_photo() {
        let photo = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/riquadri.heic");
        let temp = tempfile::tempdir().unwrap();
        for fmt in ["png", "jpg", "webp"] {
            let out = temp.path().join(format!("foto.{}", fmt));
            run_profile(&BatchProfile::image_profile(fmt), &photo, &out);
            let p = crate::probe::probe_file(&out).unwrap();
            assert_eq!((p.streams[0].width, p.streams[0].height), (Some(200), Some(300)), "{}", fmt);
        }
        // I colori agli angoli dicono se i riquadri sono al loro posto e la rotazione è giusta:
        // l'originale ha rosso, verde, blu, giallo; girato di 90° diventa blu, rosso, giallo, verde.
        let raw = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i", temp.path().join("foto.png").to_str().unwrap()])
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            .output()
            .unwrap()
            .stdout;
        let pixel = |x: usize, y: usize| {
            let i = (y * 200 + x) * 3;
            (raw[i] as i32, raw[i + 1] as i32, raw[i + 2] as i32)
        };
        let corners = [
            (pixel(8, 8), (40, 80, 230)),
            (pixel(191, 8), (230, 40, 40)),
            (pixel(8, 291), (240, 220, 40)),
            (pixel(191, 291), (40, 200, 40)),
        ];
        for (got, want) in corners {
            let distance = (got.0 - want.0).abs().max((got.1 - want.1).abs()).max((got.2 - want.2).abs());
            assert!(distance < 25, "ottenuto {:?}, atteso {:?}", got, want);
        }
    }

    #[test]
    fn raw_photos_are_counted_but_not_converted() {
        let temp = tempfile::tempdir().unwrap();
        for f in ["a.jpg", "b.dng", "c.NEF", "d.srt"] {
            std::fs::write(temp.path().join(f), b"x").unwrap();
        }
        let known = VIDEO_EXTS.iter().chain(AUDIO_EXTS).chain(IMAGE_EXTS).map(|e| e.to_string()).collect();
        let mut settings = BatchSettings {
            scope: BatchScope::Image,
            source: SourceSettings { folder: temp.path().to_path_buf(), recursive: true, active_exts: known },
            dest: DestSettings { copy_other_files: false, ..Default::default() },
            profiles: [(MediaKind::Image, BatchProfile::default_image())].into(),
            overrides: HashMap::new(),
            run: RunOptions::default(),
        };
        let names = |plan: &BatchPlan| {
            plan.items.iter().map(|i| i.input.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>()
        };
        let plan = plan_batch(&settings, None);
        assert_eq!(names(&plan), ["a.jpg"]);
        assert_eq!(plan.raw_count, 2);
        // Con «copia anche gli altri file» RAW e sottotitoli si copiano, intatti.
        settings.dest.copy_other_files = true;
        let plan = plan_batch(&settings, None);
        assert_eq!(names(&plan), ["a.jpg", "b.dng", "c.NEF", "d.srt"]);
        assert!(plan.items.iter().skip(1).all(|i| i.is_copy_only));
        assert_eq!(plan.raw_count, 2);
    }

    #[test]
    fn same_format_image_is_kept_as_is() {
        let prof = BatchProfile::image_profile("jpg");
        assert!(image_kept_as_is(&prof, "jpeg"));
        assert!(!image_kept_as_is(&prof, "png"));
    }

    #[test]
    fn default_profiles_are_auto() {
        assert!(matches!(BatchProfile::archive_video(None).video_quality, QualityMode::Auto(_)));
        assert_eq!(BatchProfile::archive_video(None).audio_quality, AudioQualityMode::Auto);
        assert_eq!(BatchProfile::default_audio().audio_quality, AudioQualityMode::Auto);
        assert!(matches!(BatchProfile::default_image().video_quality, QualityMode::Auto(_)));
    }

    #[test]
    fn real_conversions_images_and_audio() {
        let temp = tempfile::tempdir().unwrap();
        let png = temp.path().join("pic.png");
        assert!(ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=320x240", "-frames:v", "1", png.to_str().unwrap()]));

        // PNG → WebP Auto: senza perdita
        let webp = temp.path().join("pic.webp");
        let lines = run_profile(&BatchProfile::image_profile("webp"), &png, &webp);
        assert!(lines.iter().any(|l| l.contains("senza perdita")), "{:?}", lines);
        let p = crate::probe::probe_file(&webp).unwrap();
        assert_eq!(p.streams[0].codec_name.as_deref(), Some("webp"));

        // PNG → JPEG
        let jpg = temp.path().join("pic.jpg");
        run_profile(&BatchProfile::image_profile("jpg"), &png, &jpg);
        let p = crate::probe::probe_file(&jpg).unwrap();
        assert_eq!(p.streams[0].codec_name.as_deref(), Some("mjpeg"));

        // WAV 48 kHz → FLAC / AAC / MP3 / Opus in Auto: frequenza conservata dove possibile
        let wav = temp.path().join("tone.wav");
        assert!(ffmpeg(&["-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000", "-ac", "2", wav.to_str().unwrap()]));
        for (fmt, codec, rate) in [("flac", "flac", 48_000), ("m4a", "aac", 48_000), ("mp3", "mp3", 48_000), ("opus", "opus", 48_000)] {
            let out = temp.path().join(format!("tone.{}", fmt));
            run_profile(&BatchProfile::audio_profile(fmt), &wav, &out);
            let p = crate::probe::probe_file(&out).unwrap();
            let a = &p.streams[0];
            assert_eq!(a.codec_name.as_deref(), Some(codec), "{}", fmt);
            assert_eq!(a.sample_rate, Some(rate), "{}", fmt);
        }

        // MP3 → MP3 in Auto: copia senza ricodifica
        let mp3 = temp.path().join("tone.mp3");
        let again = temp.path().join("again.mp3");
        let lines = run_profile(&BatchProfile::audio_profile("mp3"), &mp3, &again);
        assert!(lines.iter().any(|l| l.contains("copia senza perdita")), "{:?}", lines);
    }

    #[test]
    fn real_conversions_video() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("clip.mp4");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=2:size=320x240:rate=25",
            "-f", "lavfi", "-i", "sine=duration=2:sample_rate=48000",
            "-c:v", "libx264", "-crf", "28", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "128k",
            src.to_str().unwrap(),
        ]));

        // H.264 → HEVC (archivio): ricodifica con CRF calcolato, audio AAC → Opus
        let out = temp.path().join("clip.mkv");
        let lines = run_profile(&BatchProfile::archive_video(None), &src, &out);
        assert!(lines.iter().any(|l| l.contains("AUTO stessa qualità del sorgente → CRF")), "{:?}", lines);
        let p = crate::probe::probe_file(&out).unwrap();
        assert_eq!(p.video_streams()[0].codec_name.as_deref(), Some("hevc"));
        assert_eq!(p.audio_streams()[0].codec_name.as_deref(), Some("opus"));

        // H.264 → H.264 (compatibile): video e audio copiati, nessuna perdita
        let out = temp.path().join("clip_same.mp4");
        let lines = run_profile(&BatchProfile::compatible_video(None), &src, &out);
        assert!(lines.iter().any(|l| l.contains("copia senza perdita (nessuna ricodifica)")), "{:?}", lines);
        assert!(lines.iter().any(|l| l.contains("Audio → AUTO stesso formato")), "{:?}", lines);
    }

    fn video_profile(codec: &str, container: &str, audio: &str) -> BatchProfile {
        let mut p = BatchProfile::archive_video(None);
        p.target_container = container.to_string();
        if let Some(ref mut v) = p.video_rule {
            v.codec_id = codec.to_string();
            v.params.clear();
        }
        p.audio_rule = AudioRule::EncodeAll { codec_id: audio.to_string(), params: HashMap::new() };
        p.subtitle_rule = crate::model::SubtitleRule::Ignore;
        p
    }

    #[test]
    fn real_conversions_new_codecs() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("clip.mp4");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=1:size=320x240:rate=25",
            "-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-ac", "2",
            src.to_str().unwrap(),
        ]));
        for (codec, container, audio, v_name, a_name) in [
            ("libvpx-vp9", "webm", "libvorbis", "vp9", "vorbis"),
            ("libaom-av1", "mkv", "eac3", "av1", "eac3"),
            ("mpeg2video", "mpg", "mp2", "mpeg2video", "mp2"),
            ("mpeg4", "avi", "ac3", "mpeg4", "ac3"),
            ("libxvid", "mkv", "alac", "mpeg4", "alac"),
        ] {
            let out = temp.path().join(format!("out_{}.{}", codec, container));
            let lines = run_profile(&video_profile(codec, container, audio), &src, &out);
            let p = crate::probe::probe_file(&out).unwrap();
            assert_eq!(p.video_streams()[0].codec_name.as_deref(), Some(v_name), "{}: {:?}", codec, lines);
            assert_eq!(p.audio_streams()[0].codec_name.as_deref(), Some(a_name), "{}: {:?}", codec, lines);
        }

        // Immagini: AVIF, JPEG XL, TIFF, BMP, GIF, APNG
        let png = temp.path().join("pic.png");
        assert!(ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=160x120", "-frames:v", "1", png.to_str().unwrap()]));
        for (ext, name) in [("avif", "av1"), ("jxl", "jpegxl"), ("tif", "tiff"), ("bmp", "bmp"), ("gif", "gif"), ("apng", "apng")] {
            let mut prof = BatchProfile::image_profile("webp");
            prof.target_container = ext.to_string();
            let codec = match ext {
                "tif" => "tiff",
                other => other,
            };
            prof.video_rule.as_mut().unwrap().codec_id = codec.to_string();
            let out = temp.path().join(format!("pic.{}", ext));
            run_profile(&prof, &png, &out);
            let p = crate::probe::probe_file(&out).unwrap();
            let got = p.streams[0].codec_name.as_deref();
            // Un APNG di un solo fotogramma è a tutti gli effetti un PNG.
            assert!(got == Some(name) || (ext == "apng" && got == Some("png")), "{}: {:?}", ext, got);
        }
    }

    #[test]
    fn real_alpha_flatten_and_animation() {
        let temp = tempfile::tempdir().unwrap();
        // PNG trasparente con un quadrato blu al centro
        let png = temp.path().join("alpha.png");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "color=red@0.0:s=64x64,format=rgba",
            "-f", "lavfi", "-i", "color=blue:s=32x32,format=rgba",
            "-filter_complex", "[0][1]overlay=16:16", "-frames:v", "1", png.to_str().unwrap(),
        ]));
        let mut prof = BatchProfile::image_profile("jpg");
        prof.options.background_color = "#00FF00".to_string();
        let jpg = temp.path().join("alpha.jpg");
        run_profile(&prof, &png, &jpg);
        let pixel = |path: &std::path::Path, x: u32, y: u32| -> Vec<u8> {
            let out = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-i", path.to_str().unwrap(), "-vf", &format!("crop=1:1:{}:{}", x, y)])
                .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
                .output()
                .unwrap();
            out.stdout
        };
        let corner = pixel(&jpg, 0, 0);
        assert!(corner[1] > 200 && corner[0] < 60 && corner[2] < 60, "sfondo non verde: {:?}", corner);
        let center = pixel(&jpg, 32, 32);
        assert!(center[2] > 200 && center[1] < 60, "centro non blu: {:?}", center);

        // GIF animata → WebP / APNG / GIF: l'animazione resta; → PNG: un fotogramma
        let gif = temp.path().join("anim.gif");
        assert!(ffmpeg(&["-f", "lavfi", "-i", "testsrc=d=1:s=64x64:r=5", gif.to_str().unwrap()]));
        let frames = |path: &std::path::Path| -> u32 {
            let out = std::process::Command::new("ffprobe")
                .args(["-v", "error", "-count_frames", "-select_streams", "v:0"])
                .args(["-show_entries", "stream=nb_read_frames", "-of", "csv=p=0", path.to_str().unwrap()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
        };
        for (fmt, expect) in [("webp", 5), ("apng", 5), ("png", 1)] {
            let prof = BatchProfile::image_profile(fmt);
            let out = temp.path().join(format!("anim_out.{}", fmt));
            run_profile(&prof, &gif, &out);
            assert_eq!(frames(&out), expect, "{}", fmt);
        }
        let mut still = BatchProfile::image_profile("webp");
        still.options.keep_animation = false;
        let out = temp.path().join("still.webp");
        run_profile(&still, &gif, &out);
        assert_eq!(frames(&out), 1);
    }

    #[test]
    fn real_subtitles_converted_per_container() {
        let temp = tempfile::tempdir().unwrap();
        let srt = temp.path().join("s.srt");
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:00,800\nCiao\n\n").unwrap();
        let mkv = temp.path().join("src.mkv");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=25",
            "-f", "lavfi", "-i", "sine=duration=1",
            "-f", "lavfi", "-i", "sine=duration=1:frequency=880",
            "-i", srt.to_str().unwrap(),
            "-map", "0", "-map", "1", "-map", "2", "-map", "3",
            "-metadata:s:a:0", "language=ita", "-metadata:s:a:1", "language=eng",
            "-c:v", "libx264", "-c:a", "aac", "-c:s", "srt", mkv.to_str().unwrap(),
        ]));
        let sub_codec = |p: &Path| {
            crate::probe::probe_file(p)
                .unwrap()
                .streams
                .iter()
                .find(|s| s.kind == crate::model::StreamKind::Subtitle)
                .and_then(|s| s.codec_name.clone())
        };
        for (codec, ext, expect) in [("libx264", "mp4", "mov_text"), ("libvpx-vp9", "webm", "webvtt")] {
            let mut prof = video_profile(codec, ext, if ext == "webm" { "libopus" } else { "aac" });
            prof.subtitle_rule = crate::model::SubtitleRule::CopyCompatible;
            let out = temp.path().join(format!("o.{}", ext));
            run_profile(&prof, &mkv, &out);
            assert_eq!(sub_codec(&out).as_deref(), Some(expect), "{}", ext);
        }
        // mov_text (mp4) → mkv: diventa SRT
        let mut prof = video_profile("libx264", "mkv", "aac");
        prof.subtitle_rule = crate::model::SubtitleRule::CopyCompatible;
        let back = temp.path().join("back.mkv");
        run_profile(&prof, &temp.path().join("o.mp4"), &back);
        assert_eq!(sub_codec(&back).as_deref(), Some("subrip"));

        // Lingue: solo l'audio inglese
        prof.options.audio_languages = "en".to_string();
        let eng = temp.path().join("eng.mkv");
        run_profile(&prof, &mkv, &eng);
        let p = crate::probe::probe_file(&eng).unwrap();
        assert_eq!(p.audio_streams().len(), 1);
        assert_eq!(p.audio_streams()[0].language.as_deref(), Some("eng"));
    }

    #[test]
    fn subtitle_plan_rules() {
        use crate::model::{subtitle_plan, SubtitlePlan};
        assert_eq!(subtitle_plan("subrip", "mp4"), SubtitlePlan::Encode("mov_text"));
        assert_eq!(subtitle_plan("ass", "webm"), SubtitlePlan::Encode("webvtt"));
        assert_eq!(subtitle_plan("subrip", "mkv"), SubtitlePlan::Copy);
        assert_eq!(subtitle_plan("subrip", "ass"), SubtitlePlan::Encode("ass"));
        assert!(matches!(subtitle_plan("hdmv_pgs_subtitle", "mp4"), SubtitlePlan::Skip(_)));
        assert_eq!(subtitle_plan("hdmv_pgs_subtitle", "mkv"), SubtitlePlan::Copy);
        assert!(matches!(subtitle_plan("subrip", "avi"), SubtitlePlan::Skip(_)));
    }

    #[test]
    fn real_hdr_keep_and_tonemap() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("hdr.mkv");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=1:size=320x240:rate=25",
            "-vf", "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc",
            "-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=none",
            src.to_str().unwrap(),
        ]));
        let probe = crate::probe::probe_file(&src).unwrap();
        assert!(crate::model::is_hdr_source(probe.video_streams()[0]));

        let mut prof = video_profile("libx265", "mkv", "aac");
        prof.audio_rule = AudioRule::CopyAll;
        let keep = temp.path().join("keep.mkv");
        run_profile(&prof, &src, &keep);
        let v = crate::probe::probe_file(&keep).unwrap();
        let v = v.video_streams()[0].clone();
        assert_eq!(v.color_transfer.as_deref(), Some("smpte2084"));
        assert_eq!(v.pix_fmt.as_deref(), Some("yuv420p10le"));

        if crate::catalog::has_ffmpeg_filter("zscale") {
            let mut prof = video_profile("libx264", "mp4", "aac");
            prof.audio_rule = AudioRule::CopyAll;
            let sdr = temp.path().join("sdr.mp4");
            run_profile(&prof, &src, &sdr);
            let v = crate::probe::probe_file(&sdr).unwrap();
            let v = v.video_streams()[0].clone();
            assert_eq!(v.color_transfer.as_deref(), Some("bt709"));
            assert_eq!(v.pix_fmt.as_deref(), Some("yuv420p"));
        }
    }

    #[test]
    fn real_prores_auto_profile_and_cap() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("h264.mp4");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=2:size=640x360:rate=25",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", src.to_str().unwrap(),
        ]));
        let probe = crate::probe::probe_file(&src).unwrap();
        let auto = resolve_quality(&QualityMode::auto_default(), Some(&probe), None, None, "prores_ks", SizeContext::default());
        assert_eq!(auto.extra_params.get("profile"), Some(&serde_json::json!("standard")), "{}", auto.summary);
        // 640x360@25: standard ≈ 17 Mbps → 2 s ≈ 4 MB. Con un tetto di 2 MB serve LT o Proxy.
        let capped = QualityMode::Auto(AutoOptions { size_cap: Some(SizeCap::Megabytes(2.0)), use_bpp_probe: true });
        let r = resolve_quality(&capped, Some(&probe), None, None, "prores_ks", SizeContext::default());
        let prof = r.extra_params.get("profile").and_then(|v| v.as_str()).unwrap().to_string();
        assert!(prof == "lt" || prof == "proxy", "{}", r.summary);
        let dnx = resolve_quality(&QualityMode::Preset(QualityTier::High), Some(&probe), None, None, "dnxhr", SizeContext::default());
        assert_eq!(dnx.extra_params.get("profile"), Some(&serde_json::json!("dnxhr_hq")));
        assert_eq!(dnx.extra_params.get("pix_fmt"), Some(&serde_json::json!("yuv422p")));

        // Codifica reale ProRes in Auto
        let mut p = video_profile("prores_ks", "mov", "pcm_s16le");
        p.audio_rule = AudioRule::CopyAll;
        let out = temp.path().join("o.mov");
        run_profile(&p, &src, &out);
        let pr = crate::probe::probe_file(&out).unwrap();
        assert_eq!(pr.video_streams()[0].codec_name.as_deref(), Some("prores"));
    }

    #[test]
    fn real_loudnorm_downmix_metadata_cover() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("album");
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("Brano uno.flac");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "sine=duration=2:sample_rate=44100,volume=0.05",
            "-af", "pan=5.1|FL=c0|FR=c0|FC=c0|LFE=c0|BL=c0|BR=c0",
            "-metadata", "comment=da togliere", src.to_str().unwrap(),
        ]));
        let cover = dir.join("cover.jpg");
        assert!(ffmpeg(&["-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1", cover.to_str().unwrap()]));

        for fmt in ["libopus", "libmp3lame", "aac"] {
            let mut prof = BatchProfile::audio_profile(fmt);
            prof.options.downmix_stereo = true;
            prof.options.loudness = crate::model::LoudnessTarget::Podcast;
            prof.options.strip_metadata = true;
            prof.options.title_from_filename = true;
            prof.options.tag_artist = "Artista".to_string();
            prof.options.cover_from_folder = true;
            prof.copy_cover_art = true;
            let out = temp.path().join(format!("out.{}", prof.target_container));
            let lines = run_profile(&prof, &src, &out);
            let p = crate::probe::probe_file(&out).unwrap();
            let a = p.audio_streams()[0].clone();
            assert_eq!(a.channels, Some(2), "{}: {:?}", fmt, lines);
            let tags = std::process::Command::new("ffprobe")
                .args(["-v", "error", "-show_entries", "format_tags:stream_tags", "-of", "default=nw=1", out.to_str().unwrap()])
                .output()
                .unwrap();
            let tags = String::from_utf8_lossy(&tags.stdout).to_lowercase();
            assert!(tags.contains("title=brano uno"), "{}: {}", fmt, tags);
            assert!(tags.contains("artist=artista"), "{}: {}", fmt, tags);
            assert!(!tags.contains("da togliere"), "{}: {}", fmt, tags);
            if fmt != "libopus" {
                assert!(
                    p.streams.iter().any(|s| s.kind == crate::model::StreamKind::CoverArt),
                    "{}: copertina mancante",
                    fmt
                );
            }
            // Volume portato verso -16 LUFS (il sorgente è a ~-33)
            let meas = std::process::Command::new("ffmpeg")
                .args(["-hide_banner", "-nostats", "-i", out.to_str().unwrap(), "-map", "0:a", "-af", "ebur128", "-f", "null", "-"])
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&meas.stderr).to_string();
            let i = err
                .lines()
                .rev()
                .find_map(|l| l.trim().strip_prefix("I:").map(|r| r.trim().trim_end_matches("LUFS").trim().parse::<f64>()))
                .and_then(|r| r.ok())
                .unwrap();
            assert!((i - -16.0).abs() < 3.0, "{}: loudness {}", fmt, i);
        }
    }

    #[test]
    fn real_verify_and_quality() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src.mp4");
        assert!(ffmpeg(&[
            "-f", "lavfi", "-i", "testsrc=duration=4:size=320x240:rate=25",
            "-f", "lavfi", "-i", "sine=duration=4",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", src.to_str().unwrap(),
        ]));
        let prof = video_profile("libx264", "mkv", "aac");
        let out = temp.path().join("out.mkv");
        run_profile(&prof, &src, &out);
        let probe = crate::probe::probe_file(&src).unwrap();
        let job = prof.to_job_template().instantiate(&src, &out, &probe.streams);
        let ff = Path::new("ffmpeg");
        let fp = Path::new("ffprobe");
        let ok = crate::verify::verify_output(ff, fp, &out, &job, &probe);
        assert!(ok.is_ok(), "{:?}", ok);

        // File troncato: la verifica deve fallire
        let bytes = std::fs::read(&out).unwrap();
        let cut = temp.path().join("cut.mkv");
        std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
        assert!(crate::verify::verify_output(ff, fp, &cut, &job, &probe).is_err());

        let q = crate::verify::measure_quality(ff, &out, &job, &probe, crate::verify::QualityCheck::Ssim).unwrap();
        assert!(q.starts_with("SSIM"), "{}", q);
        if crate::catalog::has_ffmpeg_filter("libvmaf") {
            let q = crate::verify::measure_quality(ff, &out, &job, &probe, crate::verify::QualityCheck::Vmaf).unwrap();
            assert!(q.starts_with("VMAF"), "{}", q);
        }
    }

    #[test]
    fn batch_preset_roundtrip() {
        let mut settings = BatchSettings::default();
        settings.scope = BatchScope::Audio;
        let mut a = BatchProfile::audio_profile("flac");
        a.options.loudness = crate::model::LoudnessTarget::Podcast;
        settings.profiles.insert(MediaKind::Audio, a.clone());
        settings.run.quality_check = crate::verify::QualityCheck::Ssim;
        let preset = BatchPreset::from_settings("Musica FLAC", &settings);
        let json = serde_json::to_string(&preset).unwrap();
        let back: BatchPreset = serde_json::from_str(&json).unwrap();
        let mut other = BatchSettings::default();
        other.run.parallel_jobs = 7;
        back.apply_to(&mut other);
        assert_eq!(other.scope, BatchScope::Audio);
        assert_eq!(other.profiles.get(&MediaKind::Audio), Some(&a));
        assert_eq!(other.run.quality_check, crate::verify::QualityCheck::Ssim);
        assert_eq!(other.run.parallel_jobs, 7, "il parallelismo resta quello della macchina");
    }
}
