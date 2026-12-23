//! Motore di upscaling **Video2X** (opzionale).
//!
//! Video2X (<https://github.com/K4yt3x/video2x>) è un upscaler / interpolatore
//! AI nativo per Linux e Windows (Vulkan). Questo modulo:
//! - descrive le opzioni supportate da Video2X 6.x ([`Video2xOptions`]),
//!   serializzabili nelle impostazioni per ricordare l'ultima configurazione;
//! - le valida ([`validate_options`]) con le stesse regole del binario, così
//!   l'utente vede l'errore PRIMA di avviare l'elaborazione;
//! - costruisce la riga di comando ([`build_video2x_args`]) e avvia il processo.
//!
//! Video2X è **opzionale**: se il binario non è installato la funzione
//! [`start_video2x`] restituisce un errore descrittivo e il resto
//! dell'applicazione continua a funzionare normalmente con solo FFmpeg.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::runner::{ProcessController, ProgressParser, Runner};
use crate::i18n::tr;
use crate::trf;

// ============================================================ processori ====

/// Algoritmo usato da Video2X.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Processor {
    /// Real-ESRGAN: upscaling AI di qualità, ottimo per anime e video generici.
    #[default]
    RealEsrgan,
    /// Real-CUGAN: upscaling AI per anime, con riduzione rumore regolabile.
    RealCugan,
    /// libplacebo + shader Anime4K: veloce, risoluzione di uscita libera.
    Libplacebo,
    /// RIFE: interpolazione dei fotogrammi (più FPS), non cambia risoluzione.
    Rife,
}

impl Processor {
    pub const ALL: [Processor; 4] = [
        Processor::RealEsrgan,
        Processor::RealCugan,
        Processor::Libplacebo,
        Processor::Rife,
    ];

    /// Nome passato a `-p`.
    pub fn cli_name(self) -> &'static str {
        match self {
            Processor::RealEsrgan => "realesrgan",
            Processor::RealCugan => "realcugan",
            Processor::Libplacebo => "libplacebo",
            Processor::Rife => "rife",
        }
    }

    /// `true` se il processore aumenta la risoluzione (tutti tranne RIFE).
    pub fn is_upscaler(self) -> bool {
        !matches!(self, Processor::Rife)
    }
}

/// Modelli Real-ESRGAN: (id, fattori di scala supportati).
pub const REALESRGAN_MODELS: &[(&str, &[u32])] = &[
    ("realesr-animevideov3", &[2, 3, 4]),
    ("realesrgan-plus-anime", &[4]),
    ("realesrgan-plus", &[4]),
    ("realesr-generalv3", &[4]),
];

/// Modelli Real-CUGAN: (id, fattori di scala supportati).
pub const REALCUGAN_MODELS: &[(&str, &[u32])] = &[
    ("models-se", &[2, 3, 4]),
    ("models-pro", &[2, 3]),
    ("models-nose", &[2]),
];

/// Shader integrati di libplacebo.
pub const LIBPLACEBO_SHADERS: &[&str] = &[
    "anime4k-v4-a",
    "anime4k-v4-a+a",
    "anime4k-v4-b",
    "anime4k-v4-b+b",
    "anime4k-v4-c",
    "anime4k-v4-c+a",
    "anime4k-v4.1-gan",
];

/// Modelli RIFE (il primo è il default di Video2X).
pub const RIFE_MODELS: &[&str] = &[
    "rife-v4.26",
    "rife-v4.25",
    "rife-v4.25-lite",
    "rife-v4.6",
    "rife-v4",
    "rife-v3.1",
    "rife-v3.0",
    "rife-v2.4",
    "rife-v2.3",
    "rife-v2",
    "rife-anime",
    "rife-UHD",
    "rife-HD",
    "rife",
];

/// Fattori di scala supportati da un modello (None = libero, es. libplacebo).
pub fn supported_scales(opts: &Video2xOptions) -> Option<&'static [u32]> {
    let lookup = |table: &'static [(&'static str, &'static [u32])], id: &str| {
        table.iter().find(|(m, _)| *m == id).map(|(_, s)| *s)
    };
    match opts.processor {
        Processor::RealEsrgan => lookup(REALESRGAN_MODELS, &opts.realesrgan_model),
        Processor::RealCugan => lookup(REALCUGAN_MODELS, &opts.realcugan_model),
        Processor::Libplacebo | Processor::Rife => None,
    }
}

/// Livelli di riduzione rumore ammessi da Real-CUGAN per modello/scala.
/// (-1 = nessuna elaborazione del rumore, 0 = conservativo, 1..3 = forte.)
pub fn realcugan_noise_levels(model: &str, scale: u32) -> &'static [i32] {
    match (model, scale) {
        ("models-se", 2) => &[-1, 0, 1, 2, 3],
        ("models-se", _) => &[-1, 0, 3],
        ("models-pro", _) => &[-1, 0, 3],
        ("models-nose", _) => &[0],
        _ => &[-1, 0],
    }
}

// =============================================================== encoder ====

/// Encoder video proposti nella GUI: (nome ffmpeg, descrizione breve).
pub const ENCODERS: &[(&str, &str)] = &[
    ("libx264", "H.264 · CPU · massima compatibilità"),
    ("libx265", "H.265/HEVC · CPU · file più piccoli"),
    ("libsvtav1", "AV1 · CPU · efficienza massima"),
    ("h264_nvenc", "H.264 · GPU NVIDIA"),
    ("hevc_nvenc", "H.265 · GPU NVIDIA"),
    ("av1_nvenc", "AV1 · GPU NVIDIA (RTX 40+)"),
    ("h264_amf", "H.264 · GPU AMD (Windows)"),
    ("hevc_amf", "H.265 · GPU AMD (Windows)"),
    ("h264_qsv", "H.264 · GPU Intel"),
    ("hevc_qsv", "H.265 · GPU Intel"),
];

/// Famiglia di encoder: determina il nome dell'opzione di qualità e i preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderFamily {
    X264,
    X265,
    SvtAv1,
    Nvenc,
    Amf,
    Qsv,
    Other,
}

pub fn encoder_family(codec: &str) -> EncoderFamily {
    match codec {
        "libx264" | "libx264rgb" => EncoderFamily::X264,
        "libx265" => EncoderFamily::X265,
        "libsvtav1" => EncoderFamily::SvtAv1,
        c if c.ends_with("_nvenc") => EncoderFamily::Nvenc,
        c if c.ends_with("_amf") => EncoderFamily::Amf,
        c if c.ends_with("_qsv") => EncoderFamily::Qsv,
        _ => EncoderFamily::Other,
    }
}

/// Preset di velocità ammessi dall'encoder (vuoto = nessun preset gestito).
pub fn encoder_presets(codec: &str) -> &'static [&'static str] {
    match encoder_family(codec) {
        EncoderFamily::X264 | EncoderFamily::X265 => &[
            "ultrafast",
            "superfast",
            "veryfast",
            "faster",
            "fast",
            "medium",
            "slow",
            "slower",
            "veryslow",
        ],
        EncoderFamily::SvtAv1 => &["2", "4", "6", "8", "10", "12"],
        EncoderFamily::Nvenc => &["p1", "p2", "p3", "p4", "p5", "p6", "p7"],
        EncoderFamily::Qsv => &[
            "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow",
        ],
        EncoderFamily::Amf | EncoderFamily::Other => &[],
    }
}

/// Preset predefinito sensato per l'encoder.
pub fn default_preset(codec: &str) -> &'static str {
    match encoder_family(codec) {
        EncoderFamily::X264 | EncoderFamily::X265 => "slow",
        EncoderFamily::SvtAv1 => "6",
        EncoderFamily::Nvenc => "p5",
        EncoderFamily::Qsv => "slow",
        EncoderFamily::Amf | EncoderFamily::Other => "",
    }
}

/// Coppie `chiave=valore` da passare con `-e` per la qualità costante.
/// Il valore è "tipo CRF": più basso = qualità migliore / file più grande.
fn quality_encoder_options(codec: &str, quality: u32) -> Vec<String> {
    match encoder_family(codec) {
        EncoderFamily::X264 | EncoderFamily::X265 | EncoderFamily::SvtAv1 => {
            vec![format!("crf={}", quality)]
        }
        EncoderFamily::Nvenc => vec!["rc=vbr".into(), format!("cq={}", quality)],
        EncoderFamily::Qsv => vec![format!("global_quality={}", quality)],
        EncoderFamily::Amf => vec![
            "rc=cqp".into(),
            format!("qp_i={}", quality),
            format!("qp_p={}", quality),
        ],
        EncoderFamily::Other => vec![],
    }
}

/// Intervallo di qualità sensato per l'encoder (min, max).
pub fn quality_range(codec: &str) -> (u32, u32) {
    match encoder_family(codec) {
        EncoderFamily::SvtAv1 => (10, 50),
        _ => (10, 40),
    }
}

// ================================================================ opzioni ===

/// Modalità di dimensionamento per libplacebo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SizeMode {
    /// Fattore di scala (2×, 3×, 4×): richiede le dimensioni sorgente.
    #[default]
    Scale,
    /// Risoluzione esplicita larghezza × altezza.
    Resolution,
}

/// Tutte le opzioni configurabili di Video2X 6.x (tranne input/output).
/// Salvate in `AppSettings.video2x` per ricordare l'ultima configurazione.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video2xOptions {
    pub processor: Processor,
    /// Fattore di scala 2/3/4 (Real-ESRGAN, Real-CUGAN).
    pub scale: u32,

    // ---- modelli per processore ----
    pub realesrgan_model: String,
    pub realcugan_model: String,
    /// Riduzione del rumore Real-CUGAN (-1..3, dipende dal modello).
    pub realcugan_noise: i32,
    pub libplacebo_shader: String,
    pub libplacebo_size_mode: SizeMode,
    pub width: u32,
    pub height: u32,
    pub rife_model: String,
    /// Moltiplicatore FPS per RIFE (2 = raddoppia i fotogrammi).
    pub frame_rate_mul: u32,
    /// Soglia di cambio scena (0..100; 100 = disabilitata).
    pub scene_thresh: f32,

    // ---- hardware ----
    /// Indice del dispositivo Vulkan (GPU) da usare.
    pub device: u32,
    /// Decodifica hardware dell'input ("none", "cuda", "vaapi", "d3d11va", …).
    pub hwaccel: String,

    // ---- codifica ----
    pub codec: String,
    /// Qualità costante tipo CRF (più basso = migliore).
    pub quality: u32,
    pub preset: String,
    /// Formato pixel di uscita ("" = automatico).
    pub pix_fmt: String,
    pub copy_audio: bool,
    pub copy_subtitles: bool,

    /// Argomenti extra passati così come sono (utenti avanzati).
    pub extra_args: String,
}

impl Default for Video2xOptions {
    fn default() -> Self {
        Self {
            processor: Processor::RealEsrgan,
            scale: 2,
            realesrgan_model: "realesr-animevideov3".into(),
            realcugan_model: "models-se".into(),
            realcugan_noise: -1,
            libplacebo_shader: "anime4k-v4-a".into(),
            libplacebo_size_mode: SizeMode::Scale,
            width: 3840,
            height: 2160,
            rife_model: "rife-v4.26".into(),
            frame_rate_mul: 2,
            scene_thresh: 10.0,
            device: 0,
            hwaccel: "none".into(),
            codec: "libx264".into(),
            quality: 18,
            preset: "slow".into(),
            pix_fmt: String::new(),
            copy_audio: true,
            copy_subtitles: true,
            extra_args: String::new(),
        }
    }
}

/// Profili pronti all'uso mostrati nella GUI: (id, Video2xOptions modificate).
pub fn apply_profile(opts: &mut Video2xOptions, profile: &str) {
    match profile {
        "anime_fast" => {
            opts.processor = Processor::RealEsrgan;
            opts.realesrgan_model = "realesr-animevideov3".into();
            opts.scale = 2;
        }
        "anime_quality" => {
            opts.processor = Processor::RealCugan;
            opts.realcugan_model = "models-se".into();
            opts.scale = 2;
            opts.realcugan_noise = 0;
        }
        "live_action" => {
            opts.processor = Processor::RealEsrgan;
            opts.realesrgan_model = "realesr-generalv3".into();
            opts.scale = 4;
        }
        "shader_4k" => {
            opts.processor = Processor::Libplacebo;
            opts.libplacebo_shader = "anime4k-v4-a+a".into();
            opts.libplacebo_size_mode = SizeMode::Resolution;
            opts.width = 3840;
            opts.height = 2160;
        }
        "smooth_fps" => {
            opts.processor = Processor::Rife;
            opts.rife_model = "rife-v4.26".into();
            opts.frame_rate_mul = 2;
            opts.scene_thresh = 10.0;
        }
        _ => {}
    }
}

/// Elenco dei profili: id (per `apply_profile`).
pub const PROFILES: &[&str] = &[
    "anime_fast",
    "anime_quality",
    "live_action",
    "shader_4k",
    "smooth_fps",
];

/// Riporta le opzioni in uno stato coerente dopo un cambio di modello o
/// processore (scala non supportata, rumore non ammesso, preset dell'encoder
/// sbagliato). Chiamata dalla GUI dopo ogni modifica.
pub fn normalize_options(opts: &mut Video2xOptions) {
    if let Some(scales) = supported_scales(opts) {
        if !scales.contains(&opts.scale) {
            opts.scale = scales[0];
        }
    }
    if opts.processor == Processor::RealCugan {
        let levels = realcugan_noise_levels(&opts.realcugan_model, opts.scale);
        if !levels.contains(&opts.realcugan_noise) {
            opts.realcugan_noise = levels[0];
        }
    }
    if opts.frame_rate_mul < 2 {
        opts.frame_rate_mul = 2;
    }
    opts.scene_thresh = opts.scene_thresh.clamp(0.0, 100.0);
    let presets = encoder_presets(&opts.codec);
    if presets.is_empty() {
        opts.preset.clear();
    } else if !presets.contains(&opts.preset.as_str()) {
        opts.preset = default_preset(&opts.codec).to_string();
    }
    let (qmin, qmax) = quality_range(&opts.codec);
    opts.quality = opts.quality.clamp(qmin, qmax);
}

/// Controlla le opzioni con le stesse regole del binario Video2X.
/// Restituisce la lista dei problemi (vuota = tutto ok).
pub fn validate_options(opts: &Video2xOptions) -> Vec<String> {
    let mut errs = Vec::new();
    if let Some(scales) = supported_scales(opts) {
        if !scales.contains(&opts.scale) {
            errs.push(trf!(
                "Il modello scelto supporta solo i fattori {}.",
                "The chosen model only supports scale factors {}.",
                scales
                    .iter()
                    .map(|s| format!("{}×", s))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    match opts.processor {
        Processor::RealCugan => {
            let levels = realcugan_noise_levels(&opts.realcugan_model, opts.scale);
            if !levels.contains(&opts.realcugan_noise) {
                errs.push(trf!(
                    "Riduzione rumore {} non ammessa con {} a {}×.",
                    "Noise reduction {} not allowed with {} at {}×.",
                    opts.realcugan_noise, opts.realcugan_model, opts.scale
                ));
            }
        }
        Processor::Libplacebo => {
            if opts.libplacebo_size_mode == SizeMode::Resolution
                && (opts.width == 0 || opts.height == 0)
            {
                errs.push(tr("Imposta larghezza e altezza di uscita.", "Set the output width and height.").into());
            }
            if opts.libplacebo_shader.trim().is_empty() {
                errs.push(tr("Scegli uno shader libplacebo.", "Choose a libplacebo shader.").into());
            }
        }
        Processor::Rife => {
            if opts.frame_rate_mul < 2 {
                errs.push(tr("Il moltiplicatore FPS deve essere almeno 2.", "The FPS multiplier must be at least 2.").into());
            }
        }
        Processor::RealEsrgan => {}
    }
    if opts.codec.trim().is_empty() {
        errs.push(tr("Scegli un encoder video.", "Choose a video encoder.").into());
    }
    if let Err(e) = split_args(&opts.extra_args) {
        errs.push(e);
    }
    errs
}

// ========================================================== riga comando ===

/// Parametri completi per un'elaborazione Video2X.
#[derive(Debug, Clone)]
pub struct Video2xParams {
    /// Percorso del binario `video2x` (o solo "video2x" se nel PATH).
    pub binary: String,
    pub input: PathBuf,
    pub output: PathBuf,
    /// Dimensioni del sorgente (da ffprobe): servono a libplacebo in modalità
    /// "fattore di scala", perché Video2X accetta solo -w/-h per libplacebo.
    pub source_size: Option<(u32, u32)>,
    pub options: Video2xOptions,
}

impl Default for Video2xParams {
    fn default() -> Self {
        Self {
            binary: "video2x".to_string(),
            input: PathBuf::new(),
            output: PathBuf::new(),
            source_size: None,
            options: Video2xOptions::default(),
        }
    }
}

/// Divide gli argomenti extra rispettando le virgolette ("a b" e 'a b').
pub fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                has_token = true;
            }
            None if c.is_whitespace() => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            None => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if quote.is_some() {
        return Err(tr("Argomenti extra: virgolette non chiuse.", "Extra arguments: unclosed quotes.").into());
    }
    if has_token {
        out.push(cur);
    }
    Ok(out)
}

/// Costruisce la riga di comando video2x (visibile in GUI prima dell'avvio).
pub fn build_video2x_args(params: &Video2xParams) -> Vec<String> {
    let o = &params.options;
    let mut args: Vec<String> = Vec::new();
    let mut push = |a: &str, b: String| {
        args.push(a.to_string());
        args.push(b);
    };
    push("-i", params.input.to_string_lossy().into_owned());
    push("-o", params.output.to_string_lossy().into_owned());
    push("-p", o.processor.cli_name().to_string());

    match o.processor {
        Processor::RealEsrgan => {
            push("-s", o.scale.to_string());
            push("--realesrgan-model", o.realesrgan_model.clone());
        }
        Processor::RealCugan => {
            push("-s", o.scale.to_string());
            push("--realcugan-model", o.realcugan_model.clone());
            push("-n", o.realcugan_noise.to_string());
        }
        Processor::Libplacebo => {
            let (w, h) = match (o.libplacebo_size_mode, params.source_size) {
                (SizeMode::Scale, Some((sw, sh))) => (sw * o.scale.max(1), sh * o.scale.max(1)),
                _ => (o.width, o.height),
            };
            push("-w", w.to_string());
            push("-h", h.to_string());
            push("--libplacebo-shader", o.libplacebo_shader.clone());
        }
        Processor::Rife => {
            push("-m", o.frame_rate_mul.to_string());
            push("--rife-model", o.rife_model.clone());
            push("-t", format!("{}", o.scene_thresh));
        }
    }

    if o.device != 0 {
        push("-d", o.device.to_string());
    }
    if !o.hwaccel.trim().is_empty() && o.hwaccel != "none" {
        push("-a", o.hwaccel.clone());
    }

    push("-c", o.codec.clone());
    for kv in quality_encoder_options(&o.codec, o.quality) {
        push("-e", kv);
    }
    if !o.preset.is_empty() && !encoder_presets(&o.codec).is_empty() {
        push("-e", format!("preset={}", o.preset));
    }
    if !o.pix_fmt.trim().is_empty() {
        push("--pix-fmt", o.pix_fmt.trim().to_string());
    }
    if !o.copy_audio {
        args.push("--no-copy-audio-streams".into());
    }
    if !o.copy_subtitles {
        args.push("--no-copy-subtitle-streams".into());
    }
    args.extend(split_args(&o.extra_args).unwrap_or_default());
    args
}

// =============================================================== processo ===

/// Verifica se il binario Video2X è disponibile ed eseguibile.
/// Su Windows prova anche l'estensione `.exe` quando cerca nel PATH.
pub fn video2x_available(binary: &str) -> bool {
    if binary.trim().is_empty() {
        return false;
    }
    let p = Path::new(binary);
    if p.is_absolute() || p.components().count() > 1 {
        // Percorso con directory (anche relativo, es. "./video2x" o
        // "bin/video2x"): risolto rispetto al CWD, non nel PATH.
        p.is_file()
    } else {
        let candidates: Vec<PathBuf> = if cfg!(windows) && p.extension().is_none() {
            vec![p.to_path_buf(), p.with_extension("exe")]
        } else {
            vec![p.to_path_buf()]
        };
        if let Ok(path_var) = std::env::var("PATH") {
            std::env::split_paths(&path_var)
                .any(|dir| candidates.iter().any(|c| dir.join(c).is_file()))
        } else {
            false
        }
    }
}

/// Elenca le GPU Vulkan viste da Video2X (`video2x --list-devices`).
/// Ogni riga non vuota dell'output è un dispositivo (formato di Video2X).
pub fn list_devices(binary: &str) -> Result<Vec<String>, String> {
    if !video2x_available(binary) {
        return Err(not_found_message(binary));
    }
    let mut cmd = std::process::Command::new(binary);
    cmd.arg("--list-devices");
    crate::hide_console_window(&mut cmd);
    let out = cmd.output().map_err(|e| trf!("avvio video2x: {}", "failed to start video2x: {}", e))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        Err(tr("video2x non ha elencato nessun dispositivo Vulkan", "video2x did not list any Vulkan device").into())
    } else {
        Ok(lines)
    }
}

/// Messaggio d'aiuto quando Video2X non è installato.
pub fn not_found_message(binary: &str) -> String {
    trf!(
        "Video2X non trovato (cercato: \"{}\"). È un componente OPZIONALE: \
il programma funziona anche senza. Per usarlo, installa video2x \
(https://github.com/K4yt3x/video2x) e indica il percorso nel pannello Upscaling.",
        "Video2X not found (searched: \"{}\"). It is an OPTIONAL component: \
         the program also works without it. To use it, install video2x \
         (https://github.com/K4yt3x/video2x) and set the path in the Upscaling panel.",
        binary
    )
}

/// Avvia video2x e restituisce controller + ricevitore eventi.
/// Gli eventi usano lo stesso protocollo del runner generico:
/// `Log`, `Progress` (percento), `Finished`, `Failed`.
pub fn start_video2x(
    params: &Video2xParams,
) -> Result<
    (
        ProcessController,
        std::sync::mpsc::Receiver<crate::runner::Event>,
    ),
    String,
> {
    if !video2x_available(&params.binary) {
        return Err(not_found_message(&params.binary));
    }
    if !params.input.is_file() {
        return Err(trf!(
            "file di input non trovato: {}",
            "input file not found: {}",
            params.input.display()
        ));
    }
    // Stessa regola del resto del progetto (validate.rs): l'output non può
    // coincidere con il sorgente — video2x troncherebbe l'input.
    if crate::validate::paths_refer_to_same_file(&params.input, &params.output) {
        return Err(tr(
            "Il file di uscita coincide con il sorgente: l'upscaling sovrascriverebbe \
             il video originale in modo irreversibile. Scegli un file di uscita diverso.",
            "The output file is the same as the source: upscaling would irreversibly overwrite \
             the original video. Choose a different output file.",
        )
        .into());
    }
    if params.options.processor == Processor::Libplacebo
        && params.options.libplacebo_size_mode == SizeMode::Scale
        && params.source_size.is_none()
    {
        return Err(tr(
            "libplacebo con fattore di scala richiede la risoluzione del sorgente \
             (ffprobe non l'ha rilevata): imposta una risoluzione esplicita.",
            "libplacebo with a scale factor requires the source resolution \
             (ffprobe did not detect it): set an explicit resolution.",
        )
        .into());
    }
    let problems = validate_options(&params.options);
    if !problems.is_empty() {
        return Err(problems.join(" "));
    }
    let args = build_video2x_args(params);
    Runner::start_process(&params.binary, &args, None, ProgressParser::Percent)
        .map_err(|e| trf!("avvio video2x: {}", "failed to start video2x: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(options: Video2xOptions) -> Video2xParams {
        Video2xParams {
            binary: "video2x".into(),
            input: PathBuf::from("/tmp/in.mp4"),
            output: PathBuf::from("/tmp/out.mp4"),
            source_size: Some((1920, 1080)),
            options,
        }
    }

    #[test]
    fn test_build_args_realesrgan_default() {
        let args = build_video2x_args(&params(Video2xOptions::default()));
        assert_eq!(
            args,
            vec![
                "-i",
                "/tmp/in.mp4",
                "-o",
                "/tmp/out.mp4",
                "-p",
                "realesrgan",
                "-s",
                "2",
                "--realesrgan-model",
                "realesr-animevideov3",
                "-c",
                "libx264",
                "-e",
                "crf=18",
                "-e",
                "preset=slow",
            ]
        );
    }

    #[test]
    fn test_build_args_realcugan_noise_and_device() {
        let mut o = Video2xOptions {
            processor: Processor::RealCugan,
            realcugan_noise: 2,
            device: 1,
            ..Default::default()
        };
        normalize_options(&mut o);
        let joined = build_video2x_args(&params(o)).join(" ");
        assert!(joined.contains("-p realcugan -s 2 --realcugan-model models-se -n 2"));
        assert!(joined.contains("-d 1"));
    }

    #[test]
    fn test_build_args_libplacebo_scale_uses_source_size() {
        let o = Video2xOptions {
            processor: Processor::Libplacebo,
            scale: 2,
            ..Default::default()
        };
        let joined = build_video2x_args(&params(o)).join(" ");
        assert!(joined.contains("-w 3840 -h 2160 --libplacebo-shader anime4k-v4-a"));
    }

    #[test]
    fn test_build_args_rife_and_nvenc() {
        let mut o = Video2xOptions {
            processor: Processor::Rife,
            frame_rate_mul: 3,
            codec: "hevc_nvenc".into(),
            copy_subtitles: false,
            ..Default::default()
        };
        normalize_options(&mut o);
        let joined = build_video2x_args(&params(o)).join(" ");
        assert!(joined.contains("-p rife -m 3 --rife-model rife-v4.26 -t 10"));
        assert!(joined.contains("-c hevc_nvenc -e rc=vbr -e cq=18 -e preset=p5"));
        assert!(joined.contains("--no-copy-subtitle-streams"));
        assert!(!joined.contains("--no-copy-audio-streams"));
    }

    #[test]
    fn test_normalize_fixes_unsupported_scale_and_noise() {
        let mut o = Video2xOptions {
            processor: Processor::RealCugan,
            realcugan_model: "models-nose".into(),
            scale: 4,
            realcugan_noise: 3,
            ..Default::default()
        };
        assert!(!validate_options(&o).is_empty());
        normalize_options(&mut o);
        assert_eq!(o.scale, 2);
        assert_eq!(o.realcugan_noise, 0);
        assert!(validate_options(&o).is_empty());
    }

    #[test]
    fn test_profiles_are_valid() {
        for p in PROFILES {
            let mut o = Video2xOptions::default();
            apply_profile(&mut o, p);
            normalize_options(&mut o);
            assert!(validate_options(&o).is_empty(), "profilo {} non valido", p);
        }
    }

    #[test]
    fn test_split_args_quotes() {
        assert_eq!(
            split_args(r#"--log-level debug -e "tune=film""#).unwrap(),
            vec!["--log-level", "debug", "-e", "tune=film"]
        );
        assert_eq!(split_args("  ").unwrap(), Vec::<String>::new());
        assert!(split_args("\"aperto").is_err());
    }

    #[test]
    fn test_old_settings_deserialize_with_defaults() {
        let o: Video2xOptions = serde_json::from_str(r#"{"scale": 3}"#).unwrap();
        assert_eq!(o.scale, 3);
        assert_eq!(o.codec, "libx264");
    }

    #[test]
    fn test_video2x_available() {
        assert!(!video2x_available(""));
        assert!(!video2x_available("/percorso/inesistente/video2x"));
        // percorso relativo con separatore: risolto rispetto al CWD, non nel PATH
        assert!(!video2x_available("./binario_che_non_esiste"));
    }
}
