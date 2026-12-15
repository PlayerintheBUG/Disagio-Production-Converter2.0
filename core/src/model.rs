use std::collections::HashMap;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StreamKind {
    #[default]
    Video,
    Audio,
    Subtitle,
    Image,
    CoverArt,
    Attachment,
    Data,
}

impl StreamKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamKind::Video => "video",
            StreamKind::Audio => "audio",
            StreamKind::Subtitle => "subtitle",
            StreamKind::Image => "image",
            StreamKind::CoverArt => "coverart",
            StreamKind::Attachment => "attachment",
            StreamKind::Data => "data",
        }
    }

    pub fn ffmpeg_specifier(&self) -> &'static str {
        match self {
            StreamKind::Video | StreamKind::Image | StreamKind::CoverArt => "v",
            StreamKind::Audio => "a",
            StreamKind::Subtitle => "s",
            StreamKind::Attachment => "t",
            StreamKind::Data => "d",
        }
    }

    pub fn is_video(&self) -> bool {
        matches!(self, StreamKind::Video | StreamKind::Image | StreamKind::CoverArt)
    }

    pub fn is_cover_art(&self) -> bool {
        matches!(self, StreamKind::CoverArt)
    }

    pub fn is_audio(&self) -> bool {
        matches!(self, StreamKind::Audio)
    }

    pub fn is_subtitle(&self) -> bool {
        matches!(self, StreamKind::Subtitle)
    }

    pub fn is_media(&self) -> bool {
        matches!(
            self,
            StreamKind::Video
                | StreamKind::Audio
                | StreamKind::Subtitle
                | StreamKind::Image
                | StreamKind::CoverArt
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
}

impl Input {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            start_time: None,
            duration: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum CodecConfig {
    Copy,
    Encode {
        id: String,
        #[serde(default)]
        params: HashMap<String, serde_json::Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutStream {
    pub kind: StreamKind,
    pub source_index: usize,
    pub codec: CodecConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<String>,
    /// Immagine animata (GIF/APNG/WebP): niente `-frames:v 1`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
}

impl OutStream {
    pub fn new_copy(kind: StreamKind, source_index: usize) -> Self {
        Self {
            kind,
            source_index,
            codec: CodecConfig::Copy,
            filters: Vec::new(),
            animated: false,
        }
    }

    pub fn new_encode(
        kind: StreamKind,
        source_index: usize,
        codec_id: impl Into<String>,
        params: HashMap<String, serde_json::Value>,
    ) -> Self {
        Self {
            kind,
            source_index,
            codec: CodecConfig::Encode {
                id: codec_id.into(),
                params,
            },
            filters: Vec::new(),
            animated: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default)]
    pub streams: Vec<OutStream>,
}

impl Output {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            format: None,
            streams: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub input: Input,
    pub output: Output,
    /// Avvisi nati preparando il lavoro (tracce saltate, conversioni automatiche...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl Job {
    pub fn new(input_path: impl Into<PathBuf>, output_path: impl Into<PathBuf>) -> Self {
        Self {
            input: Input::new(input_path),
            output: Output::new(output_path),
            warnings: Vec::new(),
        }
    }
}

/// Cosa fare di una traccia di sottotitoli verso un certo contenitore.
#[derive(Debug, Clone, PartialEq)]
pub enum SubtitlePlan {
    Copy,
    /// Converti con questo encoder (id del catalogo).
    Encode(&'static str),
    /// Salta la traccia, con il motivo.
    Skip(String),
}

/// Sottotitoli a immagini (non convertibili in testo senza OCR).
pub fn is_bitmap_subtitle(codec: &str) -> bool {
    matches!(codec, "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub" | "dvb_teletext")
}

/// Decide copia/conversione/salto di una traccia di sottotitoli per il contenitore `out_ext`.
pub fn subtitle_plan(src_codec: &str, out_ext: &str) -> SubtitlePlan {
    let bitmap = is_bitmap_subtitle(src_codec);
    let target = |copy_if: &[&str], enc: &'static str| {
        if copy_if.contains(&src_codec) {
            SubtitlePlan::Copy
        } else if bitmap {
            SubtitlePlan::Skip(format!(
                "sottotitoli a immagini ({}) non convertibili per .{}: usa MKV per conservarli",
                src_codec, out_ext
            ))
        } else {
            SubtitlePlan::Encode(enc)
        }
    };
    match out_ext {
        "mkv" | "mka" => {
            if src_codec == "mov_text" {
                SubtitlePlan::Encode("srt")
            } else {
                SubtitlePlan::Copy
            }
        }
        "mp4" | "m4v" | "mov" => target(&["mov_text"], "mov_text"),
        "webm" => target(&["webvtt"], "webvtt"),
        "srt" => target(&["subrip"], "srt"),
        "ass" | "ssa" => target(&["ass", "ssa"], "ass"),
        "vtt" => target(&["webvtt"], "webvtt"),
        other => SubtitlePlan::Skip(format!("il formato .{} non supporta i sottotitoli", other)),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoRule {
    pub codec_id: String,
    #[serde(default)]
    pub params: HashMap<String, serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum AudioRule {
    #[default]
    CopyAll,
    EncodeAll {
        codec_id: String,
        params: HashMap<String, serde_json::Value>,
    },
    EncodeFirstCopyRest {
        codec_id: String,
        params: HashMap<String, serde_json::Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum SubtitleRule {
    #[default]
    Ignore,
    CopyCompatible,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct JobTemplate {
    pub video_rule: Option<VideoRule>,
    pub audio_rule: AudioRule,
    pub subtitle_rule: SubtitleRule,
    pub copy_cover_art: bool,
    #[serde(default)]
    pub video_quality: crate::batch::QualityMode,
    #[serde(default)]
    pub audio_quality: crate::batch::AudioQualityMode,
    #[serde(default)]
    pub options: ProcessingOptions,
}

/// Opzioni di elaborazione aggiuntive (trasparenza, animazioni...), comuni a batch e file singolo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessingOptions {
    /// Colore che sostituisce la trasparenza quando il formato di uscita non la supporta
    /// (JPEG, AVIF, BMP, video...). Formato `#RRGGBB`.
    pub background_color: String,
    /// Conserva le animazioni di GIF/APNG/WebP se il formato di uscita le supporta.
    pub keep_animation: bool,
    /// Lingue audio da tenere (codici ISO separati da virgola, es. `ita,eng`); vuoto = tutte.
    pub audio_languages: String,
    /// Lingue dei sottotitoli da tenere; vuoto = tutte.
    pub subtitle_languages: String,
    /// Gestione dei video HDR (HDR10/HLG).
    pub hdr_mode: HdrMode,
}

/// Cosa fare con un sorgente HDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HdrMode {
    /// Conserva l'HDR se l'encoder di uscita lavora a 10 bit, altrimenti converti in SDR.
    #[default]
    Auto,
    /// Conserva sempre l'HDR (10 bit + metadati colore), se possibile.
    Keep,
    /// Converti sempre in SDR (tone mapping), per schermi e lettori normali.
    ToneMap,
}

/// Sorgente HDR (PQ/HDR10 o HLG)?
pub fn is_hdr_source(stream: &crate::probe::MediaStream) -> bool {
    matches!(stream.color_transfer.as_deref(), Some("smpte2084") | Some("arib-std-b67"))
}

/// Formato pixel a 10 bit con cui un encoder può conservare l'HDR (None = non può).
pub fn hdr_pix_fmt(codec_id: &str) -> Option<&'static str> {
    match codec_id {
        "libx265" | "libsvtav1" | "libaom-av1" | "libvpx-vp9" => Some("yuv420p10le"),
        "hevc_nvenc" | "av1_nvenc" => Some("p010le"),
        "prores_ks" | "prores_aw" => Some("yuv422p10le"),
        _ => None,
    }
}

/// Filtro di tone mapping HDR → SDR (BT.709) con zscale (libzimg).
pub const TONEMAP_FILTER: &str =
    "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p";

/// Applica la gestione HDR a un flusso video in uscita. Ritorna un avviso da mostrare, se serve.
pub fn apply_hdr(
    out_stream: &mut OutStream,
    src: &crate::probe::MediaStream,
    opts: &ProcessingOptions,
) -> Option<String> {
    if !is_hdr_source(src) {
        return None;
    }
    let CodecConfig::Encode { ref id, ref mut params } = out_stream.codec else {
        return None; // copia: l'HDR resta com'è
    };
    let trc = src.color_transfer.clone().unwrap_or_default();
    let kind = if trc == "arib-std-b67" { "HLG" } else { "HDR10" };
    let ten_bit = if out_stream.kind == StreamKind::Image { None } else { hdr_pix_fmt(id) };
    let keep = match opts.hdr_mode {
        HdrMode::ToneMap => false,
        HdrMode::Keep | HdrMode::Auto => ten_bit.is_some(),
    };
    if keep {
        params.insert("pix_fmt".to_string(), serde_json::json!(ten_bit.unwrap()));
        out_stream.filters.push(format!(
            "setparams=color_primaries=bt2020:color_trc={}:colorspace=bt2020nc",
            trc
        ));
        return Some(format!("{} conservato ({} a 10 bit con metadati BT.2020)", kind, id));
    }
    let id = id.clone();
    if !crate::catalog::has_ffmpeg_filter("zscale") {
        return Some(format!(
            "⚠ sorgente {}: {} non può conservarlo e questo ffmpeg non ha zscale per convertirlo in SDR: i colori appariranno slavati",
            kind, id
        ));
    }
    // Il tone mapping va prima di ridimensionamenti e upload hardware.
    out_stream.filters.insert(0, TONEMAP_FILTER.to_string());
    if opts.hdr_mode == HdrMode::Keep {
        Some(format!("{} convertito in SDR: {} non supporta i 10 bit", kind, id))
    } else {
        Some(format!("{} convertito in SDR (tone mapping) per {}", kind, id))
    }
}

/// La lingua della traccia è tra quelle indicate? (`ita,eng`; accetta anche `it`, `en`.)
/// Le tracce senza lingua (`und`) passano sempre, per non perdere l'unica traccia presente.
pub fn language_matches(lang: Option<&str>, wanted: &str) -> bool {
    let lang = lang.unwrap_or("und").to_ascii_lowercase();
    if lang == "und" || lang.is_empty() {
        return true;
    }
    wanted
        .split([',', ' ', ';'])
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .any(|w| lang == w || lang.starts_with(&w) || iso639_2to1(&lang) == Some(w.as_str()))
}

fn iso639_2to1(code: &str) -> Option<&'static str> {
    Some(match code {
        "ita" => "it",
        "eng" => "en",
        "fra" | "fre" => "fr",
        "deu" | "ger" => "de",
        "spa" => "es",
        "por" => "pt",
        "jpn" => "ja",
        "zho" | "chi" => "zh",
        "rus" => "ru",
        "kor" => "ko",
        "nld" | "dut" => "nl",
        "pol" => "pl",
        "ara" => "ar",
        _ => return None,
    })
}

impl Default for ProcessingOptions {
    fn default() -> Self {
        Self {
            background_color: "#FFFFFF".to_string(),
            keep_animation: true,
            audio_languages: String::new(),
            subtitle_languages: String::new(),
            hdr_mode: HdrMode::Auto,
        }
    }
}

/// Il formato pixel ha un canale alfa (trasparenza)?
pub fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let p = pix_fmt.to_ascii_lowercase();
    p.starts_with("yuva")
        || p.starts_with("rgba")
        || p.starts_with("bgra")
        || p.starts_with("argb")
        || p.starts_with("abgr")
        || p.starts_with("gbrap")
        || p.starts_with("ya8")
        || p.starts_with("ya16")
        || p == "pal8"
}

/// Codec di uscita in grado di conservare la trasparenza.
pub fn codec_keeps_alpha(codec_id: &str) -> bool {
    matches!(codec_id, "png" | "apng" | "libwebp" | "tiff" | "jxl" | "gif" | "ffv1" | "qtrle")
}

/// Codec/formati di uscita che supportano l'animazione.
pub fn codec_supports_animation(codec_id: &str) -> bool {
    matches!(codec_id, "gif" | "apng" | "libwebp")
}

/// `#RRGGBB` → `0xRRGGBB` per i filtri ffmpeg (bianco se non valido).
pub fn ffmpeg_color(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("0x{}", h.to_ascii_uppercase())
    } else {
        "0xFFFFFF".to_string()
    }
}

/// Filtro che appiattisce la trasparenza sopra un fondo pieno del colore indicato.
pub fn flatten_alpha_filter(hex: &str) -> String {
    format!(
        "split[ffgui_fg][ffgui_b];[ffgui_b]drawbox=c={}@1:t=fill[ffgui_bg];[ffgui_bg][ffgui_fg]overlay=format=auto",
        ffmpeg_color(hex)
    )
}

/// Estensioni di uscita trattate come immagine.
pub fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff" | "avif" | "gif" | "apng" | "jxl")
}

/// Applica trasparenza (colore di sfondo) e animazione a un flusso video/immagine in uscita.
pub fn apply_image_options(
    out_stream: &mut OutStream,
    src: &crate::probe::MediaStream,
    out_ext: &str,
    opts: &ProcessingOptions,
) {
    let CodecConfig::Encode { ref id, .. } = out_stream.codec else {
        return;
    };
    let id = id.clone();
    let has_alpha = src.pix_fmt.as_deref().map(pix_fmt_has_alpha).unwrap_or(false);
    let flatten = flatten_alpha_filter(&opts.background_color);
    if has_alpha && !codec_keeps_alpha(&id) && !out_stream.filters.iter().any(|f| f.contains("ffgui_bg")) {
        out_stream.filters.insert(0, flatten);
    }
    if out_stream.kind == StreamKind::Image {
        // PNG statico non anima: per conservare l'animazione serve .apng
        let target_animates = codec_supports_animation(&id) && out_ext != "png";
        out_stream.animated = opts.keep_animation && target_animates && is_animated_source(src);
    }
}

/// Il flusso sorgente è un'immagine animata (più di un fotogramma)?
pub fn is_animated_source(stream: &crate::probe::MediaStream) -> bool {
    let codec = stream.codec_name.as_deref().unwrap_or("");
    let anim_codec = matches!(codec, "gif" | "apng" | "webp" | "webp_anim");
    anim_codec && stream.nb_frames.map(|n| n > 1).unwrap_or(codec == "webp_anim" || codec == "apng")
}

impl JobTemplate {
    pub fn instantiate(
        &self,
        input_path: &std::path::Path,
        output_path: &std::path::Path,
        streams: &[crate::probe::MediaStream],
    ) -> Job {
        let mut job = Job::new(input_path, output_path);
        let out_ext = output_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        let mut video_count = 0;
        let mut audio_count = 0;

        // Lingue audio: se nessuna traccia corrisponde si tengono tutte (mai un file muto per errore).
        let audio_ok = |st: &crate::probe::MediaStream| {
            self.options.audio_languages.trim().is_empty()
                || language_matches(st.language.as_deref(), &self.options.audio_languages)
        };
        let any_audio_match = streams.iter().any(|st| st.kind == StreamKind::Audio && audio_ok(st));
        if !any_audio_match && streams.iter().any(|st| st.kind == StreamKind::Audio) {
            job.warnings.push(format!(
                "Nessuna traccia audio nelle lingue «{}»: tenute tutte",
                self.options.audio_languages
            ));
        }

        for stream in streams {
            match stream.kind {
                StreamKind::Video => {
                    video_count += 1;
                    if video_count == 1 {
                        if let Some(ref v_rule) = self.video_rule {
                            let mut out_stream = match v_rule.codec_id.as_str() {
                                "copy" => OutStream::new_copy(StreamKind::Video, stream.index),
                                codec_id => OutStream::new_encode(
                                    StreamKind::Video,
                                    stream.index,
                                    codec_id,
                                    v_rule.params.clone(),
                                ),
                            };

                            if let Some(ref scale) = v_rule.scale_preset {
                                if scale == "1080p (altezza 1080)" || scale == "1080p (1920x1080)" || scale == "1080p" {
                                    out_stream.filters.push("scale=-2:'min(1080,ih)'".into());
                                } else if scale == "720p (altezza 720)" || scale == "720p (1280x720)" || scale == "720p" {
                                    out_stream.filters.push("scale=-2:'min(720,ih)'".into());
                                } else if scale == "480p (altezza 480)" || scale == "480p (854x480)" || scale == "480p" {
                                    out_stream.filters.push("scale=-2:'min(480,ih)'".into());
                                } else if scale == "Personalizzato" {
                                    if let (Some(w), Some(h)) = (v_rule.custom_width, v_rule.custom_height) {
                                        // Ensure even dimensions required by x264/x265 yuv420p
                                        let w_even = ((w / 2) * 2).max(2);
                                        let h_even = ((h / 2) * 2).max(2);
                                        out_stream.filters.push(format!("scale={}:{}", w_even, h_even));
                                    }
                                }
                            }

                            // Uscita immagine (jpg/png/webp...): un solo fotogramma, salvo animazioni.
                            if is_image_ext(&out_ext) {
                                out_stream.kind = StreamKind::Image;
                            }
                            apply_image_options(&mut out_stream, stream, &out_ext, &self.options);
                            if let Some(w) = apply_hdr(&mut out_stream, stream, &self.options) {
                                job.warnings.push(w);
                            }
                            job.output.streams.push(out_stream);
                        }
                    }
                }
                StreamKind::Audio => {
                    if any_audio_match && !audio_ok(stream) {
                        continue;
                    }
                    audio_count += 1;
                    match &self.audio_rule {
                        AudioRule::CopyAll => {
                            job.output.streams.push(OutStream::new_copy(StreamKind::Audio, stream.index));
                        }
                        AudioRule::EncodeAll { codec_id, params } => {
                            job.output.streams.push(OutStream::new_encode(
                                StreamKind::Audio,
                                stream.index,
                                codec_id,
                                params.clone(),
                            ));
                        }
                        AudioRule::EncodeFirstCopyRest { codec_id, params } => {
                            if audio_count == 1 {
                                job.output.streams.push(OutStream::new_encode(
                                    StreamKind::Audio,
                                    stream.index,
                                    codec_id,
                                    params.clone(),
                                ));
                            } else {
                                job.output.streams.push(OutStream::new_copy(StreamKind::Audio, stream.index));
                            }
                        }
                    }
                }
                StreamKind::Subtitle => {
                    if self.subtitle_rule == SubtitleRule::CopyCompatible {
                        let src_codec = stream.codec_name.as_deref().unwrap_or("");
                        if !self.options.subtitle_languages.is_empty()
                            && !language_matches(stream.language.as_deref(), &self.options.subtitle_languages)
                        {
                            continue;
                        }
                        match subtitle_plan(src_codec, &out_ext) {
                            SubtitlePlan::Copy => {
                                job.output.streams.push(OutStream::new_copy(StreamKind::Subtitle, stream.index));
                            }
                            SubtitlePlan::Encode(id) => {
                                job.output.streams.push(OutStream::new_encode(
                                    StreamKind::Subtitle,
                                    stream.index,
                                    id,
                                    HashMap::new(),
                                ));
                                job.warnings.push(format!(
                                    "Sottotitoli #{} convertiti da {} a {} (richiesto da .{})",
                                    stream.index, src_codec, id, out_ext
                                ));
                            }
                            SubtitlePlan::Skip(reason) => {
                                job.warnings.push(format!("Sottotitoli #{} saltati: {}", stream.index, reason));
                            }
                        }
                    }
                }
                StreamKind::CoverArt => {
                    if self.copy_cover_art {
                        let caps = crate::containers::container_caps(&out_ext);
                        if caps.cover_art {
                            job.output.streams.push(OutStream::new_copy(StreamKind::CoverArt, stream.index));
                        }
                    }
                }
                StreamKind::Attachment => {
                    let caps = crate::containers::container_caps(&out_ext);
                    if caps.attachments {
                        job.output.streams.push(OutStream::new_copy(StreamKind::Attachment, stream.index));
                    }
                }
                _ => {}
            }
        }

        job
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::MediaStream;

    #[test]
    fn test_scale_preset_min_ih() {
        let mut template = JobTemplate::default();
        template.video_rule = Some(VideoRule {
            codec_id: "libx264".to_string(),
            params: std::collections::HashMap::new(),
            scale_preset: Some("1080p (altezza 1080)".to_string()),
            custom_width: None,
            custom_height: None,
        });

        let streams = vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec_name: Some("h264".to_string()),
                width: Some(3840),
                height: Some(2160),
                ..Default::default()
            }
        ];

        let job = template.instantiate(std::path::Path::new("in.mp4"), std::path::Path::new("out.mp4"), &streams);
        assert_eq!(job.output.streams[0].filters, vec!["scale=-2:'min(1080,ih)'"]);
    }

    #[test]
    fn test_scale_custom_forces_even_dimensions() {
        let mut template = JobTemplate::default();
        template.video_rule = Some(VideoRule {
            codec_id: "libx264".to_string(),
            params: std::collections::HashMap::new(),
            scale_preset: Some("Personalizzato".to_string()),
            custom_width: Some(1921),
            custom_height: Some(1081),
        });

        let streams = vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec_name: Some("h264".to_string()),
                width: Some(1920),
                height: Some(1080),
                ..Default::default()
            }
        ];

        let job = template.instantiate(std::path::Path::new("in.mp4"), std::path::Path::new("out.mp4"), &streams);
        assert_eq!(job.output.streams[0].filters, vec!["scale=1920:1080"]);
    }
}

