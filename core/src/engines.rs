//! Motori di upscaling veloci e **opzionali**, alternativi a Video2X:
//!
//! - **ArtCNN**: reti neurali leggere sotto forma di shader, eseguite da
//!   ffmpeg con il filtro `libplacebo` (Vulkan). Vanno su qualsiasi scheda.
//! - **NVIDIA**: RTX Video Super Resolution, solo schede RTX ([`crate::nvvsr`]).
//!
//! I file dei due motori si scaricano a richiesta ([`crate::components`]).
//! Questo modulo descrive le opzioni, costruisce i comandi (visibili nella GUI
//! prima dell'avvio) e lancia l'elaborazione con gli stessi eventi del runner.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use serde::{Deserialize, Serialize};

use crate::batch::QualityTier;
use crate::components::Component;
use crate::model::{subtitle_plan, StreamKind, SubtitlePlan};
use crate::nvvsr::{self, Matrix, VsrJob, VsrPass};
use crate::probe::{MediaStream, ProbeResult};
use crate::quality::{base_quality, nvenc_max_rate_kbps, Tier};
use crate::runner::{Event, ProcessController, ProgressParser, Runner};
use crate::upscaler::{encoder_family, encoder_presets, quality_range, split_args, EncoderFamily};
use crate::i18n::tr;
use crate::trf;

// ================================================================ opzioni ===

/// Motore scelto nella pagina Upscaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpscaleEngine {
    #[default]
    ArtCnn,
    Nvidia,
    Video2x,
}

impl UpscaleEngine {
    pub const ALL: [UpscaleEngine; 3] =
        [UpscaleEngine::ArtCnn, UpscaleEngine::Nvidia, UpscaleEngine::Video2x];

    /// Componente da installare (Video2X è un programma a parte).
    pub fn component(self) -> Option<Component> {
        match self {
            UpscaleEngine::ArtCnn => Some(Component::ArtCnn),
            UpscaleEngine::Nvidia => Some(Component::NvidiaVsr),
            UpscaleEngine::Video2x => None,
        }
    }
}

/// Dimensione della rete ArtCNN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ArtCnnSize {
    /// C4F16: circa quattro volte più veloce, qualità quasi uguale.
    #[default]
    Fast,
    /// C4F32: la più accurata.
    Quality,
}

/// Variante di addestramento di ArtCNN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ArtCnnStyle {
    /// Toglie il rumore e rende più nitido.
    #[default]
    Sharp,
    /// Ingrandisce senza cambiare l'aspetto.
    Neutral,
    /// Toglie il rumore e ammorbidisce.
    Soft,
}

/// Livello del modello NVIDIA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NvQuality {
    Fast,
    #[default]
    High,
    Ultra,
    /// Per sorgenti già pulite: non cerca difetti di compressione da togliere.
    Clean,
}

impl NvQuality {
    pub const ALL: [NvQuality; 4] =
        [NvQuality::Fast, NvQuality::High, NvQuality::Ultra, NvQuality::Clean];

    /// Valore di `QualityLevel` nelle librerie NVIDIA.
    pub fn level(self) -> u32 {
        match self {
            NvQuality::Fast => 2,
            NvQuality::High => 3,
            NvQuality::Ultra => 4,
            NvQuality::Clean => 18,
        }
    }
}

/// Rifinitura NVIDIA a parità di risoluzione (scala 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NvRefine {
    /// Nitidezza (Deblur NVIDIA).
    #[default]
    Sharpen,
    /// Pulizia (Denoise NVIDIA).
    Clean,
    /// Pulizia e nitidezza insieme, in quest'ordine.
    Both,
}

/// Livelli del modello NVIDIA per la rifinitura, misurati con VMAF NEG: Deblur 12
/// è quello che interviene di più; Denoise 9 pulisce quasi come 11 ed è tre volte
/// più veloce. A metà forza c'è il compromesso migliore.
const NV_DEBLUR: u32 = 12;
const NV_DENOISE: u32 = 9;

/// Valore di `codec` che sceglie da solo la codifica più veloce disponibile.
pub const AUTO_CODEC: &str = "auto";

/// Opzioni dei motori integrati, salvate in `AppSettings.upscale`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpscaleOptions {
    pub engine: UpscaleEngine,
    /// Scala 1-4: 1 lascia la risoluzione invariata (rifinitura).
    pub scale: u32,
    pub artcnn_size: ArtCnnSize,
    pub artcnn_style: ArtCnnStyle,
    pub nv_quality: NvQuality,
    /// Rifinitura NVIDIA con scala 1.
    pub nv_refine: NvRefine,
    /// Nitidezza a scala 1, percentuale 0-100.
    pub nv_sharpen: u32,
    /// Pulizia a scala 1, percentuale 0-100.
    pub nv_clean: u32,
    /// Encoder ffmpeg oppure [`AUTO_CODEC`].
    pub codec: String,
    /// Qualità del file: un livello tarato per ogni encoder, oppure `None` per
    /// il valore manuale in `quality`.
    pub quality_tier: Option<QualityTier>,
    /// Valore manuale tipo CRF (più basso = migliore).
    pub quality: u32,
    /// Preset di velocità ("" = quello consigliato per l'encoder; sempre vuoto
    /// con l'encoder automatico).
    pub preset: String,
    pub copy_audio: bool,
    pub copy_subtitles: bool,
    /// Argomenti ffmpeg aggiunti prima del file di uscita (utenti avanzati).
    pub extra_args: String,
}

impl Default for UpscaleOptions {
    fn default() -> Self {
        Self {
            engine: UpscaleEngine::default(),
            scale: 2,
            artcnn_size: ArtCnnSize::default(),
            artcnn_style: ArtCnnStyle::default(),
            nv_quality: NvQuality::default(),
            nv_refine: NvRefine::default(),
            nv_sharpen: 50,
            nv_clean: 50,
            codec: AUTO_CODEC.into(),
            // Misurato in 4K: indistinguibile dal risultato senza perdita, con
            // file grandi quasi la metà rispetto ad "Alta".
            quality_tier: Some(QualityTier::Medium),
            quality: 20,
            preset: String::new(),
            copy_audio: true,
            copy_subtitles: true,
            extra_args: String::new(),
        }
    }
}

/// Riporta le opzioni in uno stato coerente (file di impostazioni modificati a
/// mano, cambio di encoder).
pub fn normalize(opts: &mut UpscaleOptions) {
    opts.scale = opts.scale.clamp(1, 4);
    opts.nv_sharpen = opts.nv_sharpen.min(100);
    opts.nv_clean = opts.nv_clean.min(100);
    if opts.codec.trim().is_empty() {
        opts.codec = AUTO_CODEC.into();
    }
    if !opts.preset.is_empty() && !encoder_presets(&opts.codec).contains(&opts.preset.as_str()) {
        opts.preset.clear();
    }
    let (min, max) = quality_range(&opts.codec);
    opts.quality = opts.quality.clamp(min, max);
}

/// Shader ArtCNN corrispondente alle opzioni.
pub fn artcnn_shader(size: ArtCnnSize, style: ArtCnnStyle) -> &'static str {
    match (size, style) {
        (ArtCnnSize::Fast, ArtCnnStyle::Sharp) => "ArtCNN_C4F16_DS.glsl",
        (ArtCnnSize::Fast, ArtCnnStyle::Neutral) => "ArtCNN_C4F16.glsl",
        (ArtCnnSize::Fast, ArtCnnStyle::Soft) => "ArtCNN_C4F16_DN.glsl",
        (ArtCnnSize::Quality, ArtCnnStyle::Sharp) => "ArtCNN_C4F32_DS.glsl",
        (ArtCnnSize::Quality, ArtCnnStyle::Neutral) => "ArtCNN_C4F32.glsl",
        (ArtCnnSize::Quality, ArtCnnStyle::Soft) => "ArtCNN_C4F32_DN.glsl",
    }
}

/// Encoder effettivo: con "auto" il primo disponibile tra quelli hardware
/// (l'uscita è spesso in 4K, dove la CPU farebbe da collo di bottiglia).
pub fn resolve_codec(codec: &str, available: impl Fn(&str) -> bool) -> String {
    if codec != AUTO_CODEC {
        return codec.to_string();
    }
    ["hevc_nvenc", "hevc_qsv", "hevc_amf"]
        .into_iter()
        .find(|c| available(c))
        .unwrap_or("libx264")
        .to_string()
}

/// Valore di qualità effettivo per l'encoder scelto.
pub fn effective_quality(opts: &UpscaleOptions, codec: &str) -> u32 {
    let tier = match opts.quality_tier {
        Some(QualityTier::High) => Tier::High,
        Some(QualityTier::Medium) => Tier::Medium,
        Some(QualityTier::Low) => Tier::Low,
        None => return opts.quality,
    };
    base_quality(codec, tier).max(1) as u32
}

/// Preset consigliato: più rapido di quello di Video2X, perché qui il modello
/// è veloce e la codifica non deve rallentarlo.
pub fn default_preset(codec: &str) -> &'static str {
    match encoder_family(codec) {
        EncoderFamily::X264 | EncoderFamily::X265 => "faster",
        EncoderFamily::SvtAv1 => "8",
        // p3 e p4 danno la stessa qualità e lo stesso peso (misurato in 4K),
        // ma p3 è più rapido.
        EncoderFamily::Nvenc => "p3",
        EncoderFamily::Qsv => "medium",
        EncoderFamily::Amf | EncoderFamily::Other => "",
    }
}

// =============================================================== sorgente ===

/// Dati del video sorgente che servono ai motori.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceVideo {
    /// Indice della traccia video nel file.
    pub index: usize,
    /// Dimensioni come si vedono (rotazione dei telefoni già applicata).
    pub width: u32,
    pub height: u32,
    pub rotated: bool,
    pub fps: (u32, u32),
    pub duration_s: Option<f64>,
    pub codec: String,
    pub pix_fmt: String,
    pub ten_bit: bool,
    pub interlaced: bool,
    pub sample_aspect: Option<(u32, u32)>,
    pub full_range: bool,
    pub color_space: Option<String>,
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
}

impl SourceVideo {
    pub fn from_probe(probe: &ProbeResult) -> Option<Self> {
        let v: &MediaStream = probe.video_streams().into_iter().find(|s| !s.is_attached_pic)?;
        let (mut width, mut height) = (v.width.filter(|n| *n > 0)?, v.height.filter(|n| *n > 0)?);
        let rotated = v.rotation != 0;
        let mut sample_aspect = v.sample_aspect;
        if v.rotation % 180 == 90 {
            std::mem::swap(&mut width, &mut height);
            sample_aspect = sample_aspect.map(|(a, b)| (b, a));
        }
        let pix_fmt = v.pix_fmt.clone().unwrap_or_default();
        let known = |s: &Option<String>| s.clone().filter(|s| !matches!(s.as_str(), "unknown" | "reserved" | "unspecified" | ""));
        Some(Self {
            index: v.index,
            width,
            height,
            rotated,
            fps: v.frame_rate.unwrap_or((25, 1)),
            duration_s: probe.duration_s.or(v.duration_s),
            codec: v.codec_name.clone().unwrap_or_default(),
            ten_bit: crate::model::is_high_bit_depth(&pix_fmt),
            full_range: v.color_range.as_deref() == Some("pc") || pix_fmt.starts_with("yuvj"),
            pix_fmt,
            interlaced: v.interlaced,
            sample_aspect,
            color_space: known(&v.color_space),
            color_primaries: known(&v.color_primaries),
            color_transfer: known(&v.color_transfer),
        })
    }

    pub fn is_hdr(&self) -> bool {
        matches!(self.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67"))
    }

    /// Dimensioni elaborate: i formati 4:2:0 vogliono lati pari.
    pub fn even_size(&self) -> (u32, u32) {
        ((self.width & !1).max(2), (self.height & !1).max(2))
    }

    /// Dimensioni del risultato.
    pub fn output_size(&self, scale: u32) -> (u32, u32) {
        let (w, h) = self.even_size();
        (w * scale, h * scale)
    }

    /// Matrice colore: quella dichiarata o, se manca, la convenzione usata dai
    /// lettori (601 per la definizione standard, 709 dall'HD in su).
    pub fn matrix(&self) -> Matrix {
        match self.color_space.as_deref() {
            Some("bt709") => Matrix::Bt709,
            Some("bt2020nc" | "bt2020c") => Matrix::Bt2020,
            Some("smpte170m" | "bt470bg" | "fcc" | "smpte240m") => Matrix::Bt601,
            _ if self.width >= 1280 || self.height > 576 => Matrix::Bt709,
            _ => Matrix::Bt601,
        }
    }

    /// Nome ffmpeg della matrice, da scrivere anche quando il sorgente non la
    /// dichiara: dopo l'ingrandimento un lettore indovinerebbe quella sbagliata.
    fn matrix_name(&self) -> &str {
        match (&self.color_space, self.matrix()) {
            (Some(s), _) if s != "gbr" && s != "rgb" => s,
            (_, Matrix::Bt709) => "bt709",
            (_, Matrix::Bt2020) => "bt2020nc",
            (_, Matrix::Bt601) => "smpte170m",
        }
    }

    /// Filtro `setparams` con i colori conosciuti.
    pub(crate) fn color_params(&self, range: &str) -> String {
        let mut s = format!("setparams=range={}:colorspace={}", range, self.matrix_name());
        if let Some(p) = &self.color_primaries {
            s.push_str(&format!(":color_primaries={}", p));
        }
        if let Some(t) = &self.color_transfer {
            s.push_str(&format!(":color_trc={}", t));
        }
        s
    }
}

/// `true` se la scheda NVIDIA sa decodificare il video lasciandolo in memoria
/// video (condizione del percorso tutto su GPU).
fn nvdec_can_decode(src: &SourceVideo) -> bool {
    match src.codec.as_str() {
        "h264" => matches!(src.pix_fmt.as_str(), "yuv420p" | "yuvj420p"),
        "hevc" | "av1" | "vp9" => {
            matches!(src.pix_fmt.as_str(), "yuv420p" | "yuvj420p" | "yuv420p10le")
        }
        "mpeg2video" | "vc1" | "vp8" => src.pix_fmt == "yuv420p",
        _ => false,
    }
}

// ================================================================ comandi ===

/// Tutto quello che serve per avviare un'elaborazione.
#[derive(Debug, Clone)]
pub struct EngineJob<'a> {
    pub ffmpeg: PathBuf,
    pub input: PathBuf,
    pub output: PathBuf,
    pub probe: &'a ProbeResult,
    pub source: SourceVideo,
    pub options: UpscaleOptions,
    /// Encoder già risolto con [`resolve_codec`].
    pub codec: String,
}

/// Programma e argomenti di un processo.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandSpec {
    /// Riga leggibile, con le virgolette dove servono.
    pub fn display(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.args)
            .map(|a| {
                if a.is_empty() || a.contains(|c: char| c.is_whitespace() || "'\"()[];&|<>*?$".contains(c)) {
                    format!("\"{}\"", a.replace('"', "\\\""))
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl EngineJob<'_> {
    fn output_ext(&self) -> String {
        self.output
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    /// H.264 a 10 bit non si riproduce quasi da nessuna parte: resta a 8 bit.
    fn ten_bit_output(&self) -> bool {
        self.source.ten_bit && !self.codec.contains("264")
    }

    /// Formato dei fotogrammi consegnati all'encoder.
    fn encoder_pix_fmt(&self) -> &'static str {
        let hardware = matches!(
            encoder_family(&self.codec),
            EncoderFamily::Nvenc | EncoderFamily::Qsv | EncoderFamily::Amf
        );
        match (hardware, self.ten_bit_output()) {
            (true, true) => "p010le",
            (true, false) => "nv12",
            (false, true) => "yuv420p10le",
            (false, false) => "yuv420p",
        }
    }

    /// Opzioni dell'encoder video.
    fn video_encoder_args(&self) -> Vec<String> {
        let c = self.codec.as_str();
        let q = effective_quality(&self.options, c).to_string();
        let mut a = strings(&["-c:v", c]);
        match encoder_family(c) {
            EncoderFamily::X264 | EncoderFamily::X265 | EncoderFamily::SvtAv1 => {
                a.extend(strings(&["-crf", &q]));
            }
            EncoderFamily::Nvenc => {
                a.extend(strings(&["-rc", "vbr", "-cq", &q, "-b:v", "0"]));
                // Senza un tetto esplicito la scheda si limita da sola.
                let (w, h) = self.source.output_size(self.options.scale);
                let fps = self.source.fps.0 as f64 / self.source.fps.1.max(1) as f64;
                if let Some(kbps) = nvenc_max_rate_kbps(c, w, h, fps) {
                    let max = format!("{}k", kbps);
                    a.extend(strings(&["-maxrate", &max, "-bufsize", &max]));
                }
            }
            EncoderFamily::Qsv => a.extend(strings(&["-global_quality", &q])),
            EncoderFamily::Amf => a.extend(strings(&["-rc", "cqp", "-qp_i", &q, "-qp_p", &q])),
            EncoderFamily::Other => {}
        }
        let preset = if self.options.preset.is_empty() { default_preset(c) } else { &self.options.preset };
        if !preset.is_empty() {
            a.extend(strings(&["-preset", preset]));
        }
        // Senza questa etichetta i lettori Apple non aprono l'H.265 in MP4/MOV.
        if (c.contains("265") || c.contains("hevc")) && matches!(self.output_ext().as_str(), "mp4" | "mov" | "m4v") {
            a.extend(strings(&["-tag:v", "hvc1"]));
        }
        a
    }

    /// Audio, sottotitoli, allegati, capitoli e metadati presi dall'ingresso
    /// numero `input`. Il secondo valore elenca ciò che non si può conservare.
    fn track_args(&self, input: usize) -> (Vec<String>, Vec<String>) {
        let ext = self.output_ext();
        let (mut a, mut notes) = (Vec::new(), Vec::new());
        if self.options.copy_audio {
            for (n, s) in self.probe.audio_streams().iter().enumerate() {
                a.extend(["-map".to_string(), format!("{}:{}", input, s.index)]);
                let codec = s.codec_name.as_deref().unwrap_or("");
                let copy = audio_fits(codec, &ext);
                a.extend([format!("-c:a:{}", n), if copy { "copy" } else { "aac" }.to_string()]);
                if !copy {
                    a.extend([format!("-b:a:{}", n), "256k".to_string()]);
                    notes.push(trf!("audio {} non ammesso in .{}: convertito in AAC", "audio {} not allowed in .{}: converted to AAC", codec, ext));
                }
            }
        }
        if self.options.copy_subtitles {
            let mut n = 0;
            for s in self.probe.subtitle_streams() {
                let how = match subtitle_plan(s.codec_name.as_deref().unwrap_or(""), &ext) {
                    SubtitlePlan::Copy => "copy",
                    SubtitlePlan::Encode(enc) => enc,
                    SubtitlePlan::Skip(why) => {
                        notes.push(why);
                        continue;
                    }
                };
                a.extend(["-map".to_string(), format!("{}:{}", input, s.index)]);
                a.extend([format!("-c:s:{}", n), how.to_string()]);
                n += 1;
            }
            // I font allegati servono ai sottotitoli ASS.
            if ext == "mkv" {
                let mut fonts = false;
                for s in self.probe.streams.iter().filter(|s| s.kind == StreamKind::Attachment) {
                    a.extend(["-map".to_string(), format!("{}:{}", input, s.index)]);
                    fonts = true;
                }
                if fonts {
                    a.extend(strings(&["-c:t", "copy"]));
                }
            }
        }
        if self.probe.streams.iter().any(|s| s.kind == StreamKind::CoverArt) {
            notes.push(tr("la copertina incorporata non viene conservata", "the embedded cover art is not kept").into());
        }
        if self.options.engine == UpscaleEngine::Nvidia && self.source.is_hdr() {
            notes.push(tr("i metadati di luminosità HDR non vengono conservati: con ArtCNN restano", "HDR brightness metadata is lost: ArtCNN keeps it").into());
        }
        let i = input.to_string();
        a.extend(strings(&["-map_metadata", &i, "-map_chapters", &i]));
        (a, notes)
    }

    /// Avvisi su tracce convertite o tralasciate.
    pub fn notes(&self) -> Vec<String> {
        self.track_args(0).1
    }

    fn tail_args(&self) -> Vec<String> {
        let mut a = split_args(&self.options.extra_args).unwrap_or_default();
        a.push(self.output.to_string_lossy().into_owned());
        a
    }

    fn ffmpeg_command(&self, args: Vec<String>) -> CommandSpec {
        CommandSpec { program: self.ffmpeg.to_string_lossy().into_owned(), args }
    }

    // ------------------------------------------------------------ ArtCNN ----

    /// Passaggi libplacebo con lo shader. La rete raddoppia: per 3× e 4× serve
    /// un secondo passaggio (a 3× il risultato si riduce alla misura voluta);
    /// a 1× si parte da metà lato e il passaggio con shader riporta a W×H.
    fn artcnn_filters(&self, shader: &Path, format: &str) -> String {
        let (w, h) = self.source.even_size();
        let (ow, oh) = self.source.output_size(self.options.scale);
        let path = filter_value(&shader.to_string_lossy());
        let last = format!("libplacebo=w={}:h={}:custom_shader_path={}:format={}", ow, oh, path, format);
        if self.options.scale == 1 {
            // Senza shader: solo dimezza (lati pari, minimo 2). In 4:4:4, così il
            // colore, già a metà risoluzione nei video, non si dimezza ancora.
            let half = if format.contains("10") { "yuv444p10le" } else { "yuv444p" };
            let (hw, hh) = (((w / 2) & !1).max(2), ((h / 2) & !1).max(2));
            format!("libplacebo=w={}:h={}:format={},{}", hw, hh, half, last)
        } else if self.options.scale > 2 {
            format!("libplacebo=w={}:h={}:custom_shader_path={},{}", w * 2, h * 2, path, last)
        } else {
            last
        }
    }

    /// Comandi ArtCNN in ordine di preferenza: il primo tiene tutto sulla
    /// scheda NVIDIA (decodifica, filtro, codifica), l'ultimo va ovunque.
    pub fn artcnn_commands(&self, shader_dir: &Path) -> Vec<CommandSpec> {
        let shader = shader_dir.join(artcnn_shader(self.options.artcnn_size, self.options.artcnn_style));
        let input = self.input.to_string_lossy().into_owned();
        let video_map = format!("0:{}", self.source.index);
        let range = if self.source.full_range { "pc" } else { "tv" };
        let colors = self.source.color_params(range);
        let (iw, ih) = (self.source.width, self.source.height);
        let odd = self.source.even_size() != (iw, ih);

        let finish = |mut a: Vec<String>, filter: String| {
            a.extend(strings(&["-map", &video_map, "-vf", &filter]));
            a.extend(self.video_encoder_args());
            a.extend(self.track_args(0).0);
            a.extend(self.tail_args());
            self.ffmpeg_command(a)
        };
        let mut commands = Vec::new();

        let all_gpu = encoder_family(&self.codec) == EncoderFamily::Nvenc
            && nvdec_can_decode(&self.source)
            && !self.source.rotated
            && !self.source.interlaced
            && !odd;
        if all_gpu {
            let sw = if self.ten_bit_output() { "p010le" } else { "nv12" };
            let a = strings(&[
                "-hide_banner", "-nostats", "-y",
                "-init_hw_device", "cuda=cu:0",
                "-init_hw_device", "vulkan=vk@cu",
                "-filter_hw_device", "vk",
                "-hwaccel", "cuda", "-hwaccel_device", "cu", "-hwaccel_output_format", "cuda",
                "-i", &input,
            ]);
            let f = format!(
                "{},hwupload=derive_device=vulkan,{},hwupload=derive_device=cuda",
                colors,
                self.artcnn_filters(&shader, sw)
            );
            commands.push(finish(a, f));
        }

        let a = strings(&["-hide_banner", "-nostats", "-y", "-init_hw_device", "vulkan", "-i", &input]);
        let mut f = String::new();
        if self.source.interlaced {
            f.push_str("bwdif=mode=send_frame:deint=interlaced,");
        }
        if odd {
            let (w, h) = self.source.even_size();
            f.push_str(&format!("crop={}:{}:0:0,", w, h));
        }
        f.push_str(&format!("{},{}", colors, self.artcnn_filters(&shader, self.encoder_pix_fmt())));
        commands.push(finish(a, f));
        commands
    }

    // ------------------------------------------------------------ NVIDIA ----

    /// Descrizione del lavoro per il processo NVIDIA.
    pub fn nvidia_job(&self, lib_dir: &Path) -> VsrJob {
        let src = &self.source;
        let (iw, ih) = src.even_size();
        let (ow, oh) = src.output_size(self.options.scale);
        let ten_bit = self.ten_bit_output();
        let raw = if ten_bit { "x2bgr10le" } else { "nv12" };
        let fps = format!("{}/{}", src.fps.0, src.fps.1);
        let matrix = src.matrix_name();

        // Decodifica: ritmo costante (i fotogrammi grezzi non portano i tempi),
        // interlacciato risolto, lati pari, colori dichiarati.
        let mut f = Vec::new();
        if src.interlaced {
            f.push("bwdif=mode=send_frame:deint=interlaced".to_string());
        }
        f.push(format!("fps={}:start_time=0", fps));
        if (iw, ih) != (src.width, src.height) {
            f.push(format!("crop={}:{}:0:0", iw, ih));
        }
        f.push(src.color_params(if src.full_range { "pc" } else { "tv" }));
        if ten_bit {
            f.push(format!("scale={}:{}:in_color_matrix={}:flags=accurate_rnd+full_chroma_int", iw, ih, scale_matrix(matrix)));
        }
        f.push(format!("format={}", raw));
        let mut dec = strings(&["-hide_banner", "-loglevel", "error", "-nostdin", "-hwaccel", "cuda", "-i"]);
        dec.push(self.input.to_string_lossy().into_owned());
        dec.extend(["-map".to_string(), format!("0:{}", src.index)]);
        dec.extend(strings(&["-vf", &f.join(","), "-f", "rawvideo", "-pix_fmt", raw, "pipe:1"]));

        // Codifica: i fotogrammi arrivano già ingranditi; tutto il resto
        // (audio, sottotitoli, capitoli) viene dal file originale.
        let mut f = Vec::new();
        if ten_bit {
            f.push(format!(
                "scale=out_color_matrix={}:out_range=tv:flags=accurate_rnd+full_chroma_inp",
                scale_matrix(matrix)
            ));
        }
        f.push(format!("format={}", self.encoder_pix_fmt()));
        f.push(src.color_params("tv"));
        if let Some((a, b)) = src.sample_aspect {
            f.push(format!("setsar={}/{}", a, b));
        }
        let size = format!("{}x{}", ow, oh);
        let mut enc = strings(&[
            "-hide_banner", "-loglevel", "warning", "-nostats", "-y",
            "-f", "rawvideo", "-pix_fmt", raw, "-s", &size, "-framerate", &fps,
            "-i", "pipe:0", "-i",
        ]);
        enc.push(self.input.to_string_lossy().into_owned());
        enc.extend(strings(&["-map", "0:v:0", "-vf", &f.join(",")]));
        enc.extend(self.video_encoder_args());
        enc.extend(self.track_args(1).0);
        enc.extend(self.tail_args());

        let program = self.ffmpeg.to_string_lossy().into_owned();
        let full = |args: Vec<String>| std::iter::once(program.clone()).chain(args).collect::<Vec<_>>();
        VsrJob {
            lib_dir: lib_dir.to_path_buf(),
            decoder: full(dec),
            encoder: full(enc),
            in_width: iw,
            in_height: ih,
            out_width: ow,
            out_height: oh,
            ten_bit,
            matrix: src.matrix(),
            full_range: src.full_range,
            // A scala 1 il modello fa Pulizia/Nitidezza: uscita = ingresso.
            passes: if self.options.scale == 1 {
                let o = &self.options;
                let pass = |quality, strength| VsrPass { quality, strength: strength as f32 / 100.0 };
                match o.nv_refine {
                    NvRefine::Sharpen => vec![pass(NV_DEBLUR, o.nv_sharpen)],
                    NvRefine::Clean => vec![pass(NV_DENOISE, o.nv_clean)],
                    // Prima pulisce, poi definisce i bordi: al contrario la
                    // nitidezza rinforza anche il rumore.
                    NvRefine::Both => vec![pass(NV_DENOISE, o.nv_clean), pass(NV_DEBLUR, o.nv_sharpen)],
                }
            } else {
                vec![VsrPass { quality: self.options.nv_quality.level(), strength: 1.0 }]
            },
            fps: src.fps.0 as f64 / src.fps.1.max(1) as f64,
        }
    }

    /// Comandi mostrati nella GUI (una riga per processo).
    pub fn preview(&self) -> String {
        match self.options.engine {
            UpscaleEngine::ArtCnn => self
                .artcnn_commands(&Component::ArtCnn.dir())
                .first()
                .map(CommandSpec::display)
                .unwrap_or_default(),
            UpscaleEngine::Nvidia => {
                let job = self.nvidia_job(&Component::NvidiaVsr.dir());
                let show = |c: &[String]| {
                    CommandSpec { program: c[0].clone(), args: c[1..].to_vec() }.display()
                };
                trf!(
                    "{}\n  | NVIDIA VSR (livello {}, {}×{} ▶ {}×{})\n  | {}",
                    "{}\n  | NVIDIA VSR (level {}, {}×{} ▶ {}×{})\n  | {}",
                    show(&job.decoder),
                    job.passes.iter().map(|p| {
                        if p.strength < 1.0 {
                            format!("{} {:.0}%", p.quality, p.strength * 100.0)
                        } else {
                            p.quality.to_string()
                        }
                    }).collect::<Vec<_>>().join(" + "),
                    job.in_width,
                    job.in_height,
                    job.out_width,
                    job.out_height,
                    show(&job.encoder)
                )
            }
            UpscaleEngine::Video2x => String::new(),
        }
    }
}

/// Prepara un percorso come valore di un'opzione dentro `-vf`. ffmpeg lo legge
/// due volte (opzioni del filtro, poi catena di filtri) e ogni lettura vuole le
/// sue barre: vedi "Notes on filtergraph escaping" nella sua documentazione.
fn filter_value(path: &str) -> String {
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.to_string() };
    let escape = |s: &str, special: &str| {
        s.chars().fold(String::with_capacity(s.len() + 8), |mut out, c| {
            if special.contains(c) {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    escape(&escape(&path, "\\':"), "\\'[],;")
}

/// Spiega un'elaborazione non riuscita partendo dai messaggi del log.
pub fn explain_failure(log: &[String]) -> Option<String> {
    // Il processo NVIDIA dice già da sé cosa non va.
    if let Some(e) = log.iter().rev().find_map(|l| l.strip_prefix("ERRORE: ")) {
        return Some(e.to_string());
    }
    let has = |needles: &[&str]| log.iter().any(|l| needles.iter().any(|n| l.contains(n)));
    if has(&["No such filter: 'libplacebo'", "Option 'custom_shader_path' not found"]) {
        Some(tr("il tuo ffmpeg non ha il filtro libplacebo: installa una versione completa di ffmpeg", "your ffmpeg lacks the libplacebo filter: install a full ffmpeg build").into())
    } else if has(&["Device creation failed", "Failed creating Vulkan device", "Failed initializing vulkan device", "No supported Vulkan device", "vkCreateInstance"]) {
        Some(tr("Vulkan non è disponibile: aggiorna il driver della scheda video", "Vulkan is not available: update the GPU driver").into())
    } else if has(&["No space left on device"]) {
        Some(tr("spazio su disco esaurito", "no disk space left").into())
    } else if has(&["Permission denied"]) {
        Some(tr("non ho il permesso di scrivere nella cartella di uscita", "no permission to write to the output folder").into())
    } else {
        None
    }
}

/// Nome della matrice per il filtro `scale` (che non accetta tutti i sinonimi).
fn scale_matrix(name: &str) -> &'static str {
    match name {
        "bt2020nc" | "bt2020c" => "bt2020",
        "smpte170m" | "bt470bg" | "fcc" => "bt601",
        "smpte240m" => "smpte240m",
        _ => "bt709",
    }
}

/// Codec audio copiabili così come sono nel contenitore.
fn audio_fits(codec: &str, ext: &str) -> bool {
    match ext {
        "mp4" | "m4v" => matches!(
            codec,
            "aac" | "mp3" | "mp2" | "ac3" | "eac3" | "alac" | "opus" | "flac" | "dts"
        ),
        "mov" => matches!(codec, "aac" | "mp3" | "ac3" | "eac3" | "alac") || codec.starts_with("pcm_"),
        _ => true,
    }
}

// ================================================================= avvio ====

/// Problemi che impediscono l'avvio (oltre al componente mancante).
pub fn validate(opts: &UpscaleOptions, codec: &str, source: Option<&SourceVideo>) -> Vec<String> {
    let mut errs = Vec::new();
    if let Err(e) = split_args(&opts.extra_args) {
        errs.push(e);
    }
    if let Some(src) = source {
        let (w, h) = src.output_size(opts.scale);
        let limit = match encoder_family(codec) {
            EncoderFamily::Nvenc | EncoderFamily::Amf | EncoderFamily::Qsv if codec.starts_with("h264") => 4096,
            EncoderFamily::Nvenc | EncoderFamily::Amf | EncoderFamily::Qsv => 8192,
            _ => 16384,
        };
        if w > limit || h > limit {
            let advice = if limit == 4096 {
                tr("scegli H.265 o AV1, oppure un ingrandimento minore", "choose H.265 or AV1, or a smaller upscale")
            } else {
                tr("scegli un ingrandimento minore", "choose a smaller upscale")
            };
            errs.push(trf!("Il risultato ({}×{}) supera il massimo di {} pixel di {}: {}.", "The result ({}×{}) exceeds the maximum of {} pixels for {}: {}.", w, h, limit, codec, advice));
        }
    }
    errs
}

/// Controlla che ffmpeg abbia `libplacebo` con gli shader personalizzati.
pub fn ffmpeg_supports_artcnn(ffmpeg: &Path) -> bool {
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-h", "filter=libplacebo"]);
    crate::hide_console_window(&mut cmd);
    cmd.output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("custom_shader_path"))
        .unwrap_or(false)
}

/// Avvia l'elaborazione con ArtCNN o NVIDIA. Gli eventi sono quelli del runner.
/// `worker` è l'eseguibile che sa fare da processo NVIDIA (di norma il programma
/// stesso, `std::env::current_exe()`).
pub fn start(
    job: &EngineJob<'_>,
    worker: &Path,
) -> Result<(ProcessController, Receiver<Event>), String> {
    let component = job
        .options
        .engine
        .component()
        .ok_or(tr("Video2X si avvia con il suo comando", "Video2X starts with its own command"))?;
    if !component.is_installed() {
        return Err(tr("Il motore scelto non è installato: usa «Installa» in alto nella pagina.", "The chosen engine is not installed: use “Install” at the top of the page.").into());
    }
    if !job.input.is_file() {
        return Err(trf!("file di input non trovato: {}", "input file not found: {}", job.input.display()));
    }
    if crate::validate::paths_refer_to_same_file(&job.input, &job.output) {
        return Err(tr("Il file di uscita coincide con il sorgente: scegli un file di uscita diverso.", "The output file is the same as the source: choose a different output file.").into());
    }
    let problems = validate(&job.options, &job.codec, Some(&job.source));
    if !problems.is_empty() {
        return Err(problems.join(" "));
    }
    match job.options.engine {
        UpscaleEngine::Nvidia => {
            let vsr = job.nvidia_job(&component.dir());
            let json = serde_json::to_string(&vsr).map_err(|e| e.to_string())?;
            Runner::start_process(
                &worker.to_string_lossy(),
                &[nvvsr::WORKER_ARG.to_string(), json],
                job.source.duration_s,
                ProgressParser::Ffmpeg,
            )
            .map_err(|e| trf!("avvio del motore NVIDIA: {}", "failed to start the NVIDIA engine: {}", e))
        }
        _ => start_first_working(job.artcnn_commands(&component.dir()), job.source.duration_s),
    }
}

/// Prova i comandi in ordine: se uno fallisce prima di produrre fotogrammi
/// (percorso rapido non disponibile) passa al successivo.
fn start_first_working(
    commands: Vec<CommandSpec>,
    duration_s: Option<f64>,
) -> Result<(ProcessController, Receiver<Event>), String> {
    let controller = ProcessController::new_empty();
    let (tx, rx) = channel::<Event>();
    let ctrl = controller.clone();
    std::thread::spawn(move || {
        let count = commands.len();
        for (i, command) in commands.into_iter().enumerate() {
            let last = i + 1 == count;
            let started = Runner::start_ffmpeg_with_program(Path::new(&command.program), command.args, duration_s);
            let (inner, inner_rx) = match started {
                Ok(x) => x,
                Err(e) => {
                    let _ = tx.send(Event::Failed { reason: trf!("avvio di ffmpeg: {}", "failed to start ffmpeg: {}", e) });
                    return;
                }
            };
            ctrl.attach_from(&inner);
            let mut produced = false;
            let mut retry = false;
            for event in inner_rx {
                match &event {
                    Event::Progress { time_s, .. } if *time_s > 0.0 => produced = true,
                    Event::Finished { exit_code } if *exit_code != 0 && !produced && !last && !ctrl.is_cancelled() => {
                        retry = true;
                        continue;
                    }
                    _ => {}
                }
                if tx.send(event).is_err() {
                    inner.cancel();
                    return;
                }
            }
            if !retry {
                return;
            }
            let _ = tx.send(Event::Log {
                line: tr("Percorso tutto su scheda video non disponibile: riprovo con quello compatibile.", "All-GPU path not available: retrying with the compatible one.").into(),
                is_stderr: false,
            });
        }
    });
    Ok((controller, rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: usize, kind: StreamKind, codec: &str) -> MediaStream {
        MediaStream { index, kind, codec_name: Some(codec.into()), ..Default::default() }
    }

    fn probe_1080p() -> ProbeResult {
        let mut v = stream(0, StreamKind::Video, "h264");
        v.width = Some(1920);
        v.height = Some(1080);
        v.pix_fmt = Some("yuv420p".into());
        v.frame_rate = Some((24000, 1001));
        v.color_space = Some("bt709".into());
        ProbeResult {
            file: "/v/film.mkv".into(),
            duration_s: Some(10.0),
            format_name: None,
            bit_rate: None,
            size_bytes: None,
            streams: vec![
                v,
                stream(1, StreamKind::Audio, "truehd"),
                stream(2, StreamKind::Subtitle, "subrip"),
                stream(3, StreamKind::Subtitle, "hdmv_pgs_subtitle"),
                stream(4, StreamKind::Attachment, "ttf"),
            ],
        }
    }

    fn job<'a>(probe: &'a ProbeResult, output: &str, codec: &str) -> EngineJob<'a> {
        EngineJob {
            ffmpeg: "ffmpeg".into(),
            input: "/v/film.mkv".into(),
            output: output.into(),
            probe,
            source: SourceVideo::from_probe(probe).unwrap(),
            options: UpscaleOptions::default(),
            codec: codec.into(),
        }
    }

    #[test]
    fn test_artcnn_nvidia_path_then_fallback() {
        let p = probe_1080p();
        let c = job(&p, "/v/out.mkv", "hevc_nvenc").artcnn_commands(Path::new("/s"));
        assert_eq!(c.len(), 2);
        let fast = c[0].args.join(" ");
        assert!(fast.contains("-hwaccel cuda") && fast.contains("hwupload=derive_device=vulkan"));
        assert!(fast.contains("libplacebo=w=3840:h=2160:custom_shader_path=/s/ArtCNN_C4F16_DS.glsl:format=nv12"));
        let compatible = c[1].args.join(" ");
        assert!(!compatible.contains("cuda"));
        assert!(compatible.contains("-init_hw_device vulkan"));
    }

    #[test]
    fn test_artcnn_cpu_encoder_uses_only_compatible_path() {
        let p = probe_1080p();
        let c = job(&p, "/v/out.mkv", "libx264").artcnn_commands(Path::new("/s"));
        assert_eq!(c.len(), 1);
        let a = c[0].args.join(" ");
        assert!(a.contains("format=yuv420p") && a.contains("-crf 21") && a.contains("-preset faster"));
    }

    #[test]
    fn test_hevc_nvenc_quality_is_not_capped() {
        let p = probe_1080p();
        let a = job(&p, "/v/out.mkv", "hevc_nvenc").video_encoder_args().join(" ");
        assert!(a.contains("-cq 25 -b:v 0 -maxrate 160000k -bufsize 160000k -preset p3"), "{}", a);
        assert!(!job(&p, "/v/out.mkv", "h264_nvenc").video_encoder_args().join(" ").contains("maxrate"));
        let mut j = job(&p, "/v/out.mp4", "hevc_nvenc");
        j.options.quality_tier = None;
        j.options.quality = 30;
        let a = j.video_encoder_args().join(" ");
        assert!(a.contains("-cq 30") && a.contains("-tag:v hvc1"));
    }

    #[test]
    fn test_artcnn_doubles_twice_above_2x() {
        let p = probe_1080p();
        let mut j = job(&p, "/v/out.mkv", "libx265");
        j.options.scale = 3;
        let a = j.artcnn_commands(Path::new("/s"))[0].args.join(" ");
        assert!(a.contains("libplacebo=w=3840:h=2160:") && a.contains("libplacebo=w=5760:h=3240:"));
    }

    /// A 1× la rete raddoppia: si dimezza prima (lati pari) e il passaggio con
    /// shader riporta alle dimensioni originali.
    #[test]
    fn test_artcnn_refine_at_1x() {
        let p = probe_1080p();
        let mut j = job(&p, "/v/out.mkv", "hevc_nvenc");
        j.options.scale = 1;
        let c = j.artcnn_commands(Path::new("/s"));
        let fast = c[0].args.join(" ");
        assert!(fast.contains("libplacebo=w=960:h=540:format=yuv444p,libplacebo=w=1920:h=1080:custom_shader_path=/s/ArtCNN_C4F16_DS.glsl:format=nv12"), "{}", fast);
        let mut j = job(&p, "/v/out.mkv", "libx264");
        j.options.scale = 1;
        let a = j.artcnn_commands(Path::new("/s"))[0].args.join(" ");
        assert!(a.contains("libplacebo=w=960:h=540:format=yuv444p,libplacebo=w=1920:h=1080:custom_shader_path=/s/ArtCNN_C4F16_DS.glsl:format=yuv420p"), "{}", a);

        // 1366x768: metà di 1366 è dispari, si scende al pari (682).
        let mut p = probe_1080p();
        p.streams[0].width = Some(1366);
        p.streams[0].height = Some(768);
        let mut j = job(&p, "/v/out.mkv", "libx264");
        j.options.scale = 1;
        let a = j.artcnn_commands(Path::new("/s"))[0].args.join(" ");
        assert!(a.contains("libplacebo=w=682:h=384:format=yuv444p,libplacebo=w=1366:h=768:custom_shader_path="), "{}", a);
    }

    /// A 1× NVIDIA usa la rifinitura (Deblur/Denoise) e uscita = ingresso.
    #[test]
    fn test_nvidia_refine_at_1x() {
        let p = probe_1080p();
        let mut j = job(&p, "/v/out.mkv", "hevc_nvenc");
        j.options.engine = UpscaleEngine::Nvidia;
        j.options.scale = 1;
        let vsr = j.nvidia_job(Path::new("/l"));
        assert_eq!((vsr.in_width, vsr.in_height), (vsr.out_width, vsr.out_height));
        // Default: solo Nitidezza al 50%.
        assert_eq!(vsr.passes, vec![VsrPass { quality: NV_DEBLUR, strength: 0.5 }]);
        j.options.nv_refine = NvRefine::Clean;
        j.options.nv_clean = 80;
        assert_eq!(j.nvidia_job(Path::new("/l")).passes, vec![VsrPass { quality: NV_DENOISE, strength: 0.8 }]);
        // Insieme: prima Pulizia, poi Nitidezza (al contrario rinforza il rumore).
        j.options.nv_refine = NvRefine::Both;
        assert_eq!(
            j.nvidia_job(Path::new("/l")).passes,
            vec![
                VsrPass { quality: NV_DENOISE, strength: 0.8 },
                VsrPass { quality: NV_DEBLUR, strength: 0.5 },
            ]
        );
        // A scala 2 vale nv_quality, invariato.
        j.options.scale = 2;
        assert_eq!(
            j.nvidia_job(Path::new("/l")).passes,
            vec![VsrPass { quality: NvQuality::High.level(), strength: 1.0 }]
        );
    }

    #[test]
    fn test_tracks_follow_container_rules() {
        let p = probe_1080p();
        let (a, notes) = job(&p, "/v/out.mkv", "libx264").track_args(1);
        let a = a.join(" ");
        assert!(a.contains("-map 1:1 -c:a:0 copy") && a.contains("-map 1:3 -c:s:1 copy") && a.contains("-map 1:4"));
        assert!(notes.is_empty());

        let (a, notes) = job(&p, "/v/out.mp4", "libx264").track_args(0);
        let a = a.join(" ");
        assert!(a.contains("-c:a:0 aac") && a.contains("-c:s:0 mov_text"));
        assert!(!a.contains("-map 0:3") && !a.contains("-map 0:4"));
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn test_losses_are_declared() {
        let mut p = probe_1080p();
        p.streams.push(stream(5, StreamKind::CoverArt, "mjpeg"));
        p.streams[0].color_transfer = Some("smpte2084".into());
        let mut j = job(&p, "/v/out.mkv", "hevc_nvenc");
        assert!(j.notes().iter().any(|n| n.contains("copertina")));
        assert!(!j.notes().iter().any(|n| n.contains("HDR")));
        j.options.engine = UpscaleEngine::Nvidia;
        assert!(j.notes().iter().any(|n| n.contains("HDR")));
    }

    #[test]
    fn test_nvidia_job_sizes_and_tracks() {
        let p = probe_1080p();
        let j = job(&p, "/v/out.mkv", "hevc_nvenc").nvidia_job(Path::new("/l"));
        assert_eq!((j.in_width, j.in_height, j.out_width, j.out_height), (1920, 1080, 3840, 2160));
        assert!(!j.ten_bit);
        let (d, e) = (j.decoder.join(" "), j.encoder.join(" "));
        assert!(d.contains("fps=24000/1001:start_time=0") && d.ends_with("-pix_fmt nv12 pipe:1"));
        assert!(e.contains("-s 3840x2160 -framerate 24000/1001") && e.contains("-map 1:1"));
        assert!(e.ends_with("/v/out.mkv"));
    }

    #[test]
    fn test_rotated_phone_video_swaps_sides() {
        let mut p = probe_1080p();
        p.streams[0].rotation = 90;
        let s = SourceVideo::from_probe(&p).unwrap();
        assert_eq!(s.output_size(2), (2160, 3840));
        // con la rotazione il percorso tutto su GPU non è utilizzabile
        assert_eq!(job(&p, "/v/o.mkv", "hevc_nvenc").artcnn_commands(Path::new("/s")).len(), 1);
    }

    #[test]
    fn test_ten_bit_kept_except_h264() {
        let mut p = probe_1080p();
        p.streams[0].codec_name = Some("hevc".into());
        p.streams[0].pix_fmt = Some("yuv420p10le".into());
        let j = job(&p, "/v/o.mkv", "hevc_nvenc").nvidia_job(Path::new("/l"));
        assert!(j.ten_bit && j.encoder.join(" ").contains("format=p010le"));
        let j = job(&p, "/v/o.mkv", "libx264").nvidia_job(Path::new("/l"));
        assert!(!j.ten_bit && j.encoder.join(" ").contains("format=yuv420p"));
    }

    #[test]
    fn test_untagged_sd_video_declares_its_matrix() {
        let mut p = probe_1080p();
        p.streams[0].color_space = None;
        p.streams[0].width = Some(720);
        p.streams[0].height = Some(576);
        let j = job(&p, "/v/o.mkv", "libx264");
        assert_eq!(j.source.matrix(), Matrix::Bt601);
        assert!(j.nvidia_job(Path::new("/l")).encoder.join(" ").contains("colorspace=smpte170m"));
    }

    #[test]
    fn test_validate_limits_h264_hardware() {
        let p = probe_1080p();
        let s = SourceVideo::from_probe(&p).unwrap();
        let mut o = UpscaleOptions { scale: 3, ..Default::default() };
        assert_eq!(validate(&o, "h264_nvenc", Some(&s)).len(), 1);
        assert!(validate(&o, "hevc_nvenc", Some(&s)).is_empty());
        o.extra_args = "\"aperto".into();
        assert_eq!(validate(&o, "hevc_nvenc", Some(&s)).len(), 1);
    }

    #[test]
    fn test_auto_codec_and_normalize() {
        assert_eq!(resolve_codec("auto", |c| c == "hevc_qsv"), "hevc_qsv");
        assert_eq!(resolve_codec("auto", |_| false), "libx264");
        assert_eq!(resolve_codec("libx265", |_| true), "libx265");
        let mut o = UpscaleOptions { scale: 9, preset: "p7".into(), codec: "libx264".into(), ..Default::default() };
        normalize(&mut o);
        assert_eq!((o.scale, o.preset.as_str()), (4, ""));
        let mut o = UpscaleOptions { scale: 0, nv_sharpen: 150, nv_clean: 9, ..Default::default() };
        normalize(&mut o);
        assert_eq!((o.scale, o.nv_sharpen, o.nv_clean), (1, 100, 9));
        let old: UpscaleOptions = serde_json::from_str(r#"{"engine":"nvidia"}"#).unwrap();
        assert_eq!((old.engine, old.scale), (UpscaleEngine::Nvidia, 2));
        assert_eq!((old.nv_refine, old.nv_sharpen, old.nv_clean), (NvRefine::Sharpen, 50, 50));
        // Il vecchio campo salvato viene ignorato: valgono i default 50/50.
        let old: UpscaleOptions = serde_json::from_str(r#"{"nv_refine_strength":2}"#).unwrap();
        assert_eq!((old.nv_sharpen, old.nv_clean), (50, 50));
    }

    /// Se il percorso rapido fallisce subito si passa a quello compatibile; se
    /// fallisce anche l'ultimo, l'errore arriva a chi ascolta.
    #[test]
    fn test_falls_back_to_next_command() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.mkv").to_string_lossy().into_owned();
        let cmd = |a: &[&str]| CommandSpec { program: "ffmpeg".into(), args: strings(a) };
        let broken = cmd(&["-v", "error", "-y", "-i", "/percorso/inesistente.mkv", &out]);
        let good = cmd(&["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=0.2:s=64x64", &out]);

        let (_c, rx) = start_first_working(vec![broken.clone(), good], Some(0.2)).unwrap();
        let events: Vec<Event> = rx.into_iter().collect();
        assert!(events.iter().any(|e| matches!(e, Event::Log { line, .. } if line.contains("riprovo"))));
        assert_eq!(events.iter().filter(|e| matches!(e, Event::Finished { .. })).count(), 1);
        assert_eq!(events.last(), Some(&Event::Finished { exit_code: 0 }));

        let (_c, rx) = start_first_working(vec![broken.clone(), broken], None).unwrap();
        let last = rx.into_iter().last();
        assert!(matches!(last, Some(Event::Finished { exit_code }) if exit_code != 0));
    }

    #[test]
    fn test_explain_failure() {
        let l = |s: &str| vec!["riga qualsiasi".to_string(), s.to_string()];
        assert_eq!(explain_failure(&l("ERRORE: driver vecchio")).unwrap(), "driver vecchio");
        assert!(explain_failure(&l("[AVFilterGraph] No such filter: 'libplacebo'")).unwrap().contains("libplacebo"));
        assert!(explain_failure(&l("tutto bene")).is_none());
    }

    #[test]
    fn test_filter_value_escaping() {
        assert_eq!(filter_value("/home/a b/x.glsl"), "/home/a b/x.glsl");
        assert_eq!(filter_value("/l'x/[1],2;3"), r"/l\\\'x/\[1\]\,2\;3");
        assert_eq!(filter_value("C:/x"), r"C\\:/x");
    }

    #[test]
    fn test_command_display_quotes() {
        let c = CommandSpec { program: "ffmpeg".into(), args: strings(&["-i", "un film.mkv", "-y"]) };
        assert_eq!(c.display(), "ffmpeg -i \"un film.mkv\" -y");
    }
}
