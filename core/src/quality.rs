//! Modello qualità/bitrate condiviso da modalità Auto, stima della dimensione e piano batch.
//!
//! Idea di fondo della modalità Auto: **mantenere la stessa qualità del sorgente cambiando
//! codec**. Per farlo servono tre ingredienti:
//!
//! 1. l'efficienza relativa dei codec (quanti bit servono a parità di qualità,
//!    H.264 = 1.0 per il video, MP3 = 1.0 per l'audio);
//! 2. il bitrate reale del flusso sorgente (dal probe, o ricavato da dimensione e durata);
//! 3. un modello che leghi CRF/CQ e bitrate: +6 di CRF ≈ metà bitrate.
//!
//! Tutti i valori sono regole pratiche (guida HandBrake, documentazione x264/x265/SVT-AV1,
//! esperienza comune): sono punti di partenza da tarare, non misure esatte.

use crate::model::StreamKind;
use crate::probe::{MediaStream, ProbeResult};
use crate::i18n::tr;
use crate::trf;

// ---------------------------------------------------------------------------
// Famiglie ed efficienza dei codec
// ---------------------------------------------------------------------------

/// Famiglia di un codec, a partire dal nome ffprobe (`h264`) o dall'id encoder (`libx264`,
/// `h264_nvenc`). Serve a capire se sorgente e destinazione sono "lo stesso formato".
pub fn codec_family(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let n = n.as_str();
    if n.contains("264") || n == "avc" || n.contains("avc1") {
        "h264"
    } else if n.contains("265") || n.contains("hevc") {
        "hevc"
    } else if n.contains("av1") {
        "av1"
    } else if n == "avif" {
        "avif"
    } else if n == "jxl" || n.contains("jpegxl") || n == "libjxl" {
        "jxl"
    } else if n.contains("vp9") {
        "vp9"
    } else if n.contains("vp8") {
        "vp8"
    } else if n.contains("prores") {
        "prores"
    } else if n.contains("dnx") {
        "dnx"
    } else if n.contains("mpeg2") {
        "mpeg2"
    } else if n.contains("mpeg4") || n.contains("xvid") || n.contains("divx") || n.contains("msmpeg4") {
        "mpeg4"
    } else if n.contains("mjpeg") || n == "jpeg" || n == "jpg" {
        "jpeg"
    } else if n.contains("webp") {
        "webp"
    } else if n == "apng" {
        "apng"
    } else if n == "png" {
        "png"
    } else if n == "gif" {
        "gif"
    } else if n == "tiff" || n == "tif" {
        "tiff"
    } else if n == "bmp" {
        "bmp"
    } else if n == "mp2" || n == "mp2float" {
        "mp2"
    } else if n.contains("opus") {
        "opus"
    } else if n == "aac" || n.contains("aac") {
        "aac"
    } else if n.contains("mp3") {
        "mp3"
    } else if n.contains("vorbis") {
        "vorbis"
    } else if n.contains("flac") {
        "flac"
    } else if n.starts_with("pcm") || n == "wav" {
        "pcm"
    } else if n.contains("alac") {
        "alac"
    } else if n == "eac3" {
        "eac3"
    } else if n == "ac3" {
        "ac3"
    } else if n.contains("dts") {
        "dts"
    } else {
        "other"
    }
}

pub fn is_hw_encoder(id: &str) -> bool {
    id.ends_with("_nvenc") || id.ends_with("_qsv") || id.ends_with("_vaapi") || id.ends_with("_amf") || id.ends_with("_vulkan")
}

/// Encoder a "qscale" (MPEG-2, MPEG-4, Xvid): scala 1-31, nessun CRF.
pub fn is_qscale_encoder(id: &str) -> bool {
    matches!(id, "mpeg2video" | "mpeg4" | "libxvid" | "mpeg1video")
}

/// Efficienza video relativa ad H.264 software (= 1.0): bit necessari a parità di qualità
/// sono proporzionali a `1 / efficienza`. Accetta nomi ffprobe o id encoder.
pub fn video_efficiency(name: &str) -> f64 {
    let hw = is_hw_encoder(name);
    let n = name.to_ascii_lowercase();
    let base = match codec_family(&n) {
        "h264" => 1.0,
        "hevc" => 1.6,
        "av1" => 2.0,
        "vp9" => 1.5,
        "vp8" => 0.9,
        "mpeg4" => 0.7,
        "mpeg2" => 0.5,
        "prores" | "dnx" => 0.12,
        "jpeg" => 0.25,
        _ => {
            if n.contains("mpeg1") {
                0.4
            } else if n.contains("vc1") || n.contains("wmv") {
                0.8
            } else if n.contains("ffv1") || n.contains("rawvideo") || n.contains("huffyuv") || n.contains("utvideo") {
                0.05
            } else {
                0.8
            }
        }
    };
    // Gli encoder hardware comprimono meno dei software a parità di qualità.
    if hw {
        base * 0.85
    } else {
        base
    }
}

/// `true` per i formati audio senza perdita.
pub fn is_lossless_audio(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(codec_family(&n), "flac" | "pcm" | "alac")
        || n.contains("wavpack")
        || n == "ape"
        || n == "tta"
        || n.contains("truehd")
        || n == "mlp"
        || n.starts_with("dsd")
}

/// Efficienza audio relativa a MP3 (= 1.0).
pub fn audio_efficiency(name: &str) -> f64 {
    match codec_family(name) {
        "opus" => 1.6,
        "aac" | "vorbis" => 1.3,
        "mp3" => 1.0,
        "eac3" => 0.95,
        "ac3" => 0.75,
        "dts" => 0.6,
        _ => {
            let n = name.to_ascii_lowercase();
            if n.contains("wma") {
                0.9
            } else if n == "mp2" {
                0.7
            } else {
                1.0
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Bitrate del sorgente
// ---------------------------------------------------------------------------

/// Stima del bitrate (bit/s) di un flusso audio, dal probe o da valori tipici.
pub fn audio_stream_bitrate(s: &MediaStream) -> f64 {
    if let Some(b) = s.bit_rate {
        return b as f64;
    }
    let name = s.codec_name.as_deref().unwrap_or("");
    let ch = s.channels.unwrap_or(2).max(1) as f64;
    let rate = s.sample_rate.unwrap_or(48_000) as f64;
    if is_lossless_audio(name) {
        let pcm = rate * ch * 16.0;
        if codec_family(name) == "pcm" {
            pcm
        } else {
            pcm * 0.6
        }
    } else {
        match codec_family(name) {
            "opus" => 64_000.0 * ch.min(2.0) + 48_000.0 * (ch - 2.0).max(0.0),
            "ac3" | "eac3" => 384_000.0 * (ch / 6.0).max(0.5),
            "dts" => 1_509_000.0 * (ch / 6.0).max(0.5),
            _ => 80_000.0 * ch.min(2.0) + 64_000.0 * (ch - 2.0).max(0.0),
        }
    }
}

/// Bitrate video del sorgente in bit/s: dal flusso, altrimenti
/// (bitrate contenitore o dimensione/durata) meno l'audio stimato.
pub fn source_video_bitrate(probe: &ProbeResult) -> Option<f64> {
    let v = probe.streams.iter().find(|s| s.kind == StreamKind::Video)?;
    if let Some(b) = v.bit_rate {
        return Some(b as f64);
    }
    let total = probe.bit_rate.map(|b| b as f64).or_else(|| {
        let size = probe.size_bytes? as f64;
        let dur = probe.duration_s.filter(|d| *d > 0.0)?;
        Some(size * 8.0 / dur)
    })?;
    let audio: f64 = probe
        .streams
        .iter()
        .filter(|s| s.kind == StreamKind::Audio)
        .map(audio_stream_bitrate)
        .sum();
    // Il video è almeno un quarto del totale anche se l'audio stimato è fuori scala.
    Some((total - audio).max(total * 0.25))
}

// ---------------------------------------------------------------------------
// Video: tabella qualità e modello CRF ↔ bitrate
// ---------------------------------------------------------------------------

/// Livello di qualità per i preset (Alta/Media/Bassa) e la modalità Auto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// "Stessa qualità del sorgente": punto di partenza della modalità Auto.
    Transparent,
    High,
    Medium,
    Low,
}

/// Tabella **unica** dei CRF/CQ di partenza per encoder (Media = valore consigliato).
pub fn base_quality(encoder: &str, tier: Tier) -> i32 {
    if is_qscale_encoder(encoder) {
        return match tier {
            Tier::Transparent => 3,
            Tier::High => 2,
            Tier::Medium => 4,
            Tier::Low => 6,
        };
    }
    if encoder == "vp9_vaapi" {
        // indice q 0-255
        return match tier {
            Tier::Transparent => 90,
            Tier::High => 80,
            Tier::Medium => 100,
            Tier::Low => 140,
        };
    }
    let medium = match (codec_family(encoder), is_hw_encoder(encoder)) {
        ("h264", false) => 21,
        ("hevc", false) => 24,
        ("av1", false) => 30,
        ("h264", true) => 23,
        ("hevc", true) => 25,
        ("av1", true) => 30,
        ("vp9", false) => 31,
        ("vp9", true) => 25,
        _ => 23,
    };
    match tier {
        Tier::Transparent => medium - 2,
        Tier::High => medium - 4,
        Tier::Medium => medium,
        Tier::Low => medium + 4,
    }
}

/// CRF/CQ massimo ammesso dall'encoder.
pub fn quality_max(encoder: &str) -> i32 {
    if is_qscale_encoder(encoder) {
        31
    } else if encoder == "vp9_vaapi" {
        255
    } else if encoder.contains("svtav1") || encoder == "libaom-av1" || encoder == "libvpx-vp9" {
        63
    } else {
        51
    }
}

/// Riferimento del modello: (CRF di riferimento, bit per pixel a 1080p a quel CRF).
/// Valori tipici per materiale live-action; l'animazione richiede meno bit.
fn rate_reference(encoder: &str) -> Option<(f64, f64)> {
    let hw = is_hw_encoder(encoder);
    match codec_family(encoder) {
        "h264" => Some((23.0, if hw { 0.11 } else { 0.09 })),
        "hevc" => Some((28.0, if hw { 0.065 } else { 0.05 })),
        "av1" => Some((35.0, if hw { 0.05 } else { 0.04 })),
        // vp9 hardware usa scale proprie (q index): nessun modello
        "vp9" if !hw => Some((31.0, 0.055)),
        _ => None,
    }
}

const PIXELS_1080P: f64 = 1920.0 * 1080.0;

/// A risoluzioni più alte servono meno bit per pixel a parità di qualità percepita.
fn resolution_bpp_factor(pixels: f64) -> f64 {
    (pixels.max(1.0) / PIXELS_1080P).powf(-0.15)
}

/// Bitrate video stimato (bit/s) per un encoder a un dato CRF/CQ.
pub fn estimate_video_bitrate(encoder: &str, crf: f64, width: u32, height: u32, fps: f64) -> Option<f64> {
    let (crf_ref, bpp_ref) = rate_reference(encoder)?;
    let pixels = (width.max(2) as f64) * (height.max(2) as f64);
    let bpp = bpp_ref * 2f64.powf((crf_ref - crf) / 6.0) * resolution_bpp_factor(pixels);
    Some(bpp * pixels * fps.max(1.0))
}

/// Quanto pesa davvero un file NVENC rispetto al modello di bitrate, a parità di
/// CQ. Misurato su sei video reali a qualità Media: con gli stessi video il
/// modello è giusto in media per x264, x265 e SVT-AV1 (0,84–1,16), mentre gli
/// encoder NVIDIA pesano di più. Serve solo a mostrare stime credibili: la scelta
/// della qualità continua a usare il modello.
pub fn estimate_correction(encoder: &str) -> f64 {
    match encoder {
        "hevc_nvenc" => 1.4,
        "h264_nvenc" => 1.7,
        "av1_nvenc" => 1.25,
        _ => 1.0,
    }
}

/// CRF/CQ che produce (secondo il modello) il bitrate richiesto.
pub fn crf_for_bitrate(encoder: &str, target_bps: f64, width: u32, height: u32, fps: f64) -> Option<f64> {
    let (crf_ref, bpp_ref) = rate_reference(encoder)?;
    let pixels = (width.max(2) as f64) * (height.max(2) as f64);
    let bpp_target = target_bps / (pixels * fps.max(1.0));
    if bpp_target <= 0.0 {
        return None;
    }
    let bpp_ref_adj = bpp_ref * resolution_bpp_factor(pixels);
    Some(crf_ref + 6.0 * (bpp_ref_adj / bpp_target).log2())
}

/// Bit per pixel minimi sotto i quali la qualità crolla (usati per i tetti di dimensione).
pub fn min_bpp(encoder: &str) -> f64 {
    match codec_family(encoder) {
        "av1" => 0.015,
        "hevc" => 0.02,
        _ => 0.03,
    }
}

/// Tetto di bitrate (kbit/s) da dichiarare a NVENC in qualità costante (`-cq`).
///
/// Se non se ne dichiara uno, la scheda sceglie il livello più basso adatto alla
/// risoluzione e si ferma al bitrate massimo di quel livello, qualunque qualità
/// si chieda. Misurato con una RTX 4070 SUPER e materiale molto dettagliato:
///
/// | | H.265 | H.264 |
/// |---|---|---|
/// | 720p30 | 10 Mbit/s | 13 |
/// | 1080p30 | 11 | 20 |
/// | 2160p30 | 22 | 146 |
///
/// Qui si dichiara il massimo del livello che i dispositivi di ogni classe
/// sanno leggere (quelli dei Blu-ray): H.265 fascia alta 4.1 fino al Full HD e
/// 5.1 fino al 4K, H.264 4.1 fino al Full HD a 30 fps. Non è un obiettivo: i
/// file crescono solo dove la qualità chiesta lo richiede.
///
/// `None` = niente da dichiarare: AV1 e H.264 oltre il Full HD a 30 fps hanno già
/// margine; QP fisso, bitrate fisso e senza perdita non hanno il problema.
pub fn nvenc_max_rate_kbps(encoder: &str, width: u32, height: u32, fps: f64) -> Option<u32> {
    let pixels = width as f64 * height as f64;
    let fps = if fps.is_finite() && fps > 0.0 { fps } else { 30.0 };
    if pixels < 1.0 {
        return None;
    }
    match encoder {
        "hevc_nvenc" => {
            // Limiti dei livelli HEVC: campioni di luminanza per immagine e al secondo.
            let rate = pixels * fps;
            Some(if pixels <= 2_228_224.0 && rate <= 133_693_440.0 {
                50_000 // livello 4.1
            } else if pixels <= 8_912_896.0 && rate <= 534_773_760.0 {
                160_000 // 5.1
            } else if pixels <= 8_912_896.0 && rate <= 1_069_547_520.0 {
                240_000 // 5.2
            } else if rate <= 2_139_095_040.0 {
                480_000 // 6.1
            } else {
                800_000 // 6.2
            })
        }
        "h264_nvenc" => {
            // Livello H.264 4.1: macroblocchi 16×16 per immagine e al secondo.
            let blocks = width.div_ceil(16) as f64 * height.div_ceil(16) as f64;
            (blocks <= 8_192.0 && blocks * fps <= 245_760.0).then_some(62_500)
        }
        _ => None,
    }
}

/// Risultato della decisione Auto per il video.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoAutoDecision {
    pub crf: i32,
    /// Bitrate atteso secondo il modello (bit/s), se calcolabile.
    pub expected_bps: Option<f64>,
    /// Bitrate "equivalente" del sorgente nel nuovo codec (bit/s), se noto.
    pub equivalent_bps: Option<f64>,
    pub notes: Vec<String>,
}

/// Dati del sorgente rilevanti per la qualità video.
#[derive(Debug, Clone, Default)]
pub struct VideoSource {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bitrate_bps: Option<f64>,
}

impl VideoSource {
    pub fn from_probe(probe: &ProbeResult) -> Option<Self> {
        let v = probe.streams.iter().find(|s| s.kind == StreamKind::Video)?;
        Some(Self {
            codec: v.codec_name.clone().unwrap_or_default(),
            width: v.width.unwrap_or(1920),
            height: v.height.unwrap_or(1080),
            fps: v.fps.filter(|f| *f > 0.0 && *f < 1000.0).unwrap_or(25.0),
            bitrate_bps: source_video_bitrate(probe),
        })
    }
}

/// Bitrate che serve al codec di destinazione per eguagliare la qualità del sorgente.
pub fn equivalent_bitrate(src: &VideoSource, encoder: &str, dst_w: u32, dst_h: u32) -> Option<f64> {
    let src_bps = src.bitrate_bps?;
    let ratio = video_efficiency(&src.codec) / video_efficiency(encoder);
    let src_px = (src.width.max(2) as f64) * (src.height.max(2) as f64);
    let dst_px = (dst_w.max(2) as f64) * (dst_h.max(2) as f64);
    // Riducendo la risoluzione servono meno bit (non in proporzione lineare).
    let scale = if dst_px < src_px { (dst_px / src_px).powf(0.75) } else { 1.0 };
    Some(src_bps * ratio * scale)
}

/// Modalità Auto: CRF/CQ che mantiene la qualità del sorgente con il nuovo encoder.
///
/// * parte dal livello "trasparente" della tabella unica;
/// * corregge per risoluzione di uscita e fps (4K tollera CRF più alti, SD ne vuole di più bassi);
/// * se il sorgente è già molto compresso alza il CRF: riprodurre fedelmente gli artefatti
///   non serve;
/// * non spende mai più bit di quanti ne servano al nuovo codec per eguagliare il sorgente.
pub fn auto_video_crf(src: &VideoSource, encoder: &str, dst_w: u32, dst_h: u32, use_source_analysis: bool) -> VideoAutoDecision {
    let base = base_quality(encoder, Tier::Transparent);
    let mut notes = Vec::new();

    let d_res = if dst_h >= 2160 {
        2
    } else if dst_h >= 1440 {
        1
    } else if dst_h >= 1080 {
        0
    } else if dst_h >= 720 {
        -1
    } else {
        -2
    };
    let d_fps = if src.fps > 50.0 { 1 } else { 0 };

    let equivalent_bps = if use_source_analysis {
        equivalent_bitrate(src, encoder, dst_w, dst_h)
    } else {
        None
    };

    // Qualità del sorgente in "bit per pixel H.264" alla risoluzione di uscita.
    let d_src = match (use_source_analysis, src.bitrate_bps) {
        (true, Some(bps)) => {
            let dst_px = (dst_w.max(2) as f64) * (dst_h.max(2) as f64);
            let eff_bpp = bps * video_efficiency(&src.codec) / (dst_px * src.fps.max(1.0));
            if eff_bpp < 0.03 {
                4
            } else if eff_bpp < 0.06 {
                2
            } else if eff_bpp < 0.12 {
                1
            } else if eff_bpp < 0.30 {
                0
            } else {
                -1
            }
        }
        _ => 0,
    };

    let delta = (d_res + d_fps + d_src).clamp(-4, 6);
    let mut crf = base + delta;
    notes.push(trf!("base {} · ris {:+} · fps {:+} · sorgente {:+}", "base {} · res {:+} · fps {:+} · source {:+}", base, d_res, d_fps, d_src));

    // Mai più bit dell'equivalente del sorgente (al massimo +8 rispetto alla tabella).
    if let Some(eq) = equivalent_bps {
        if let Some(crf_eq) = crf_for_bitrate(encoder, eq, dst_w, dst_h, src.fps) {
            let crf_eq = crf_eq.ceil() as i32;
            if crf_eq > crf {
                let capped = crf_eq.min(crf + 8);
                notes.push(trf!("limitato all'equivalente del sorgente (~{:.0} kbps)", "limited to the source equivalent (~{:.0} kbps)", eq / 1000.0));
                crf = capped;
            }
        }
    }

    if is_qscale_encoder(encoder) {
        // Scala q 1-31: i correttivi pesano la metà, mai sotto q 2.
        crf = (base + delta / 2).clamp(2, 8);
    } else if encoder == "vp9_vaapi" {
        crf = (base + delta * 5).clamp(60, 200);
    } else {
        crf = crf.clamp(base - 4, quality_max(encoder));
    }
    let expected_bps = estimate_video_bitrate(encoder, crf as f64, dst_w, dst_h, src.fps);

    VideoAutoDecision {
        crf,
        expected_bps,
        equivalent_bps,
        notes,
    }
}

// ---------------------------------------------------------------------------
// Audio
// ---------------------------------------------------------------------------

/// Bitrate disponibili nei TOML dei codec (le scelte fuori elenco non passano la validazione).
fn audio_ladder(dst: &str) -> &'static [u32] {
    match codec_family(dst) {
        "opus" => &[64, 96, 128, 160, 192, 256, 320],
        "aac" => &[96, 128, 192, 256, 320],
        "mp3" => &[96, 128, 160, 192, 256, 320],
        "vorbis" => &[64, 96, 128, 160, 192, 256, 320],
        "ac3" => &[128, 192, 224, 256, 320, 384, 448, 640],
        "eac3" => &[96, 128, 192, 224, 256, 320, 384, 448, 640, 768],
        "mp2" => &[128, 160, 192, 224, 256, 320, 384],
        _ => &[],
    }
}

/// Bitrate "trasparente" (kbps): oltre questo valore non si sente differenza.
fn audio_transparent_kbps(dst: &str, channels: u32) -> u32 {
    let ch = channels.max(1);
    match codec_family(dst) {
        "opus" => match ch {
            1 => 96,
            2 => 160,
            _ => (ch * 64).min(320),
        },
        "aac" => match ch {
            1 => 128,
            2 => 256,
            _ => 320,
        },
        "mp3" => {
            if ch == 1 {
                160
            } else {
                320
            }
        }
        "vorbis" => match ch {
            1 => 112,
            2 => 192,
            _ => (ch * 80).min(320),
        },
        "ac3" => match ch {
            1 => 128,
            2 => 224,
            _ => 640,
        },
        "eac3" => match ch {
            1 => 96,
            2 => 192,
            _ => 640,
        },
        "mp2" => {
            if ch == 1 {
                192
            } else {
                384
            }
        }
        _ => 0,
    }
}

/// Bitrate minimo sensato (kbps).
fn audio_floor_kbps(dst: &str, channels: u32) -> u32 {
    let stereo = channels.max(1) >= 2;
    match codec_family(dst) {
        "opus" => {
            if stereo {
                96
            } else {
                64
            }
        }
        "aac" => {
            if stereo {
                128
            } else {
                96
            }
        }
        "mp3" => {
            if stereo {
                160
            } else {
                96
            }
        }
        "vorbis" => {
            if stereo {
                128
            } else {
                64
            }
        }
        "ac3" => {
            if channels > 2 {
                384
            } else if stereo {
                192
            } else {
                128
            }
        }
        "eac3" => {
            if channels > 2 {
                256
            } else if stereo {
                128
            } else {
                96
            }
        }
        "mp2" => {
            if stereo {
                192
            } else {
                128
            }
        }
        _ => 0,
    }
}

/// Qualità VBR di LAME (`-q:a`) equivalente a un bitrate medio.
fn mp3_vbr_quality(kbps: u32) -> u32 {
    match kbps {
        k if k >= 240 => 0,
        k if k >= 210 => 1,
        k if k >= 180 => 2,
        k if k >= 168 => 3,
        k if k >= 150 => 4,
        k if k >= 128 => 5,
        _ => 6,
    }
}

/// Bitrate medio (kbps) di un livello VBR di LAME.
pub fn mp3_vbr_kbps(q: u32) -> u32 {
    match q {
        0 => 245,
        1 => 225,
        2 => 190,
        3 => 175,
        4 => 165,
        5 => 130,
        6 => 115,
        7 => 100,
        8 => 85,
        _ => 65,
    }
}

/// Scelte di frequenza di campionamento dei TOML.
fn sample_rate_choices(dst: &str) -> &'static [u32] {
    match codec_family(dst) {
        "opus" => &[48_000],
        "mp3" | "vorbis" => &[8_000, 16_000, 22_050, 32_000, 44_100, 48_000],
        "ac3" | "eac3" | "mp2" => &[32_000, 44_100, 48_000],
        "alac" => &[44_100, 48_000, 88_200, 96_000, 176_400, 192_000],
        "aac" | "flac" => &[8_000, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000],
        _ => &[],
    }
}

/// Frequenza da usare: quella del sorgente se possibile, altrimenti la più vicina superiore.
fn pick_sample_rate(dst: &str, src_rate: Option<u32>) -> Option<u32> {
    let choices = sample_rate_choices(dst);
    if choices.is_empty() {
        return None;
    }
    let src = src_rate.unwrap_or(48_000);
    choices
        .iter()
        .copied()
        .find(|&c| c >= src)
        .or_else(|| choices.last().copied())
}

/// Decisione Auto per un flusso audio.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioAutoDecision {
    /// Stesso formato: copia senza ricodifica (qualità identica).
    Copy { summary: String },
    /// Ricodifica con questi parametri (già validi per il TOML del codec).
    Encode {
        params: Vec<(String, serde_json::Value)>,
        /// Bitrate atteso in kbps (per stime e tetti), se calcolabile.
        expected_kbps: Option<u32>,
        summary: String,
    },
}

/// Dati di un flusso audio sorgente.
#[derive(Debug, Clone, Default)]
pub struct AudioSource {
    pub codec: String,
    /// Bit per campione del sorgente (16, 24…), se noti.
    pub bits_per_sample: Option<u32>,
    pub channels: u32,
    pub sample_rate: Option<u32>,
    pub bitrate_bps: Option<f64>,
}

impl AudioSource {
    pub fn from_stream(s: &MediaStream) -> Self {
        Self {
            codec: s.codec_name.clone().unwrap_or_default(),
            bits_per_sample: s.bits_per_sample,
            channels: s.channels.unwrap_or(2),
            sample_rate: s.sample_rate,
            bitrate_bps: Some(audio_stream_bitrate(s)),
        }
    }
}

/// Modalità Auto per l'audio: stessa qualità del sorgente, il minimo di bit necessari.
pub fn auto_audio(src: &AudioSource, dst: &str, allow_copy: bool) -> AudioAutoDecision {
    let src_family = codec_family(&src.codec);
    let dst_family = codec_family(dst);
    let ch = src.channels.max(1);

    if allow_copy && !src.codec.is_empty() && src_family == dst_family && src_family != "other" {
        return AudioAutoDecision::Copy {
            summary: trf!("stesso formato ({}): copia senza perdita", "same format ({}): lossless copy", src.codec),
        };
    }

    let mut params: Vec<(String, serde_json::Value)> = Vec::new();
    if let Some(rate) = pick_sample_rate(dst, src.sample_rate) {
        params.push(("sample_rate".to_string(), serde_json::json!(rate.to_string())));
    }

    let src_lossless = is_lossless_audio(&src.codec);

    if dst_family == "flac" || dst_family == "pcm" || dst_family == "alac" {
        if dst_family == "flac" {
            params.push(("compression_level".to_string(), serde_json::json!(8)));
        }
        if dst_family == "alac" {
            let deep = src.bits_per_sample.map(|b| b > 16).unwrap_or(false);
            params.push(("sample_fmt".to_string(), serde_json::json!(if deep { "s32p" } else { "s16p" })));
        }
        let note = if src_lossless || src.codec.is_empty() {
            tr("senza perdita", "lossless").to_string()
        } else {
            trf!("attenzione: il sorgente {} è già con perdita, il FLAC non recupera qualità", "warning: the {} source is already lossy, FLAC cannot recover quality", src.codec)
        };
        return AudioAutoDecision::Encode {
            params,
            expected_kbps: None,
            summary: trf!("{} {} canali, {}", "{} {} channels, {}", dst, ch, note),
        };
    }

    let ladder = audio_ladder(dst);
    if ladder.is_empty() {
        return AudioAutoDecision::Encode {
            params,
            expected_kbps: None,
            summary: trf!("{}: parametri del codec", "{}: codec parameters", dst),
        };
    }

    let transparent = audio_transparent_kbps(dst, ch);
    let floor = audio_floor_kbps(dst, ch).min(transparent);
    let (target, why) = if src_lossless || src.codec.is_empty() {
        (transparent, tr("sorgente senza perdita → trasparente", "lossless source → transparent").to_string())
    } else {
        match src.bitrate_bps {
            Some(bps) => {
                let src_kbps = bps / 1000.0;
                let eq = src_kbps * audio_efficiency(&src.codec) / audio_efficiency(dst) * 1.1;
                let t = (eq.round() as u32).clamp(floor, transparent);
                (t, trf!("equivalente di {} {:.0}k", "equivalent of {} {:.0}k", src.codec, src_kbps))
            }
            None => (transparent, tr("bitrate sorgente ignoto → trasparente", "unknown source bitrate → transparent").to_string()),
        }
    };
    // Arrotonda in su al primo valore disponibile.
    let kbps = ladder.iter().copied().find(|&b| b >= target).unwrap_or(*ladder.last().unwrap());

    if dst_family == "mp3" {
        let q = mp3_vbr_quality(kbps);
        params.push(("rate_control".to_string(), serde_json::json!("vbr")));
        params.push(("qscale".to_string(), serde_json::json!(q)));
        return AudioAutoDecision::Encode {
            params,
            expected_kbps: Some(mp3_vbr_kbps(q)),
            summary: trf!("MP3 VBR V{} (~{}k, {} canali; {})", "MP3 VBR V{} (~{}k, {} channels; {})", q, mp3_vbr_kbps(q), ch, why),
        };
    }

    params.push(("bitrate".to_string(), serde_json::json!(format!("{}k", kbps))));
    AudioAutoDecision::Encode {
        params,
        expected_kbps: Some(kbps),
        summary: trf!("{} {}k ({} canali; {})", "{} {}k ({} channels; {})", dst, kbps, ch, why),
    }
}

// ---------------------------------------------------------------------------
// Immagini
// ---------------------------------------------------------------------------

/// `true` se l'immagine sorgente è in un formato senza perdita.
pub fn is_lossless_image(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        "png" | "apng" | "bmp" | "tiff" | "tif" | "tga" | "targa" | "gif" | "ppm" | "pgm" | "pam" | "qoi" | "dng" | "raw"
    )
}

/// Modalità Auto per le immagini: parametri che mantengono la qualità del sorgente.
pub fn auto_image(src_codec: &str, dst: &str) -> (Vec<(String, serde_json::Value)>, String) {
    let lossless = is_lossless_image(src_codec);
    match codec_family(dst) {
        "webp" => {
            if lossless {
                (
                    vec![("lossless".to_string(), serde_json::json!(true))],
                    trf!("WebP senza perdita (sorgente {} senza perdita)", "Lossless WebP (lossless {} source)", src_codec),
                )
            } else {
                (
                    vec![
                        ("lossless".to_string(), serde_json::json!(false)),
                        ("quality".to_string(), serde_json::json!(90)),
                    ],
                    trf!("WebP qualità 90 (sorgente {} con perdita)", "WebP quality 90 (lossy {} source)", src_codec),
                )
            }
        }
        "jpeg" => (
            vec![("qscale".to_string(), serde_json::json!(2))],
            tr("JPEG qualità massima pratica (q 2)", "JPEG maximum practical quality (q 2)").to_string(),
        ),
        "png" => (
            vec![("compression_level".to_string(), serde_json::json!(9))],
            tr("PNG senza perdita, compressione massima", "PNG lossless, maximum compression").to_string(),
        ),
        "avif" => {
            if lossless {
                (
                    vec![("crf".to_string(), serde_json::json!(18)), ("pix_fmt".to_string(), serde_json::json!("yuv444p"))],
                    trf!("AVIF CRF 18 4:4:4 (sorgente {} senza perdita: qualità molto alta)", "AVIF CRF 18 4:4:4 (lossless {} source: very high quality)", src_codec),
                )
            } else {
                (
                    vec![("crf".to_string(), serde_json::json!(24)), ("pix_fmt".to_string(), serde_json::json!("yuv444p"))],
                    trf!("AVIF CRF 24 (sorgente {} con perdita)", "AVIF CRF 24 (lossy {} source)", src_codec),
                )
            }
        }
        "jxl" => {
            if lossless {
                (vec![("distance".to_string(), serde_json::json!(0.0))], tr("JPEG XL senza perdita", "JPEG XL lossless").to_string())
            } else {
                (
                    vec![("distance".to_string(), serde_json::json!(1.0))],
                    tr("JPEG XL distanza 1.0 (visivamente identico)", "JPEG XL distance 1.0 (visually identical)").to_string(),
                )
            }
        }
        "tiff" => (
            vec![("compression_algo".to_string(), serde_json::json!("deflate"))],
            tr("TIFF senza perdita (deflate)", "TIFF lossless (deflate)").to_string(),
        ),
        "gif" | "apng" | "bmp" => (Vec::new(), trf!("{} senza parametri di qualità", "{} has no quality parameters", dst)),
        _ => (Vec::new(), trf!("{}: parametri del codec", "{}: codec parameters", dst)),
    }
}

/// Famiglia di formato immagine dall'estensione del file.
pub fn image_family_from_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => "jpeg",
        "png" => "png",
        "webp" => "webp",
        "bmp" => "bmp",
        "tif" | "tiff" => "tiff",
        "gif" => "gif",
        "tga" => "tga",
        "apng" => "apng",
        "avif" => "avif",
        "jxl" => "jxl",
        "heic" | "heif" => "heic",
        _ => "other",
    }
}

// ---------------------------------------------------------------------------
// Stime rapide per il piano batch (senza probe)
// ---------------------------------------------------------------------------

/// Codec video più probabile dietro un'estensione (solo per stime veloci).
pub fn guess_video_codec_from_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "webm" => "vp9",
        "avi" | "divx" | "xvid" => "mpeg4",
        "mpg" | "mpeg" | "vob" | "m2v" | "ts" | "m2ts" | "mts" => "mpeg2video",
        "wmv" | "asf" => "vc1",
        "mxf" => "prores",
        "rm" | "rmvb" => "rv40",
        "mpeg2" => "mpeg2video",
        "flv" | "3gp" | "mp4" | "m4v" | "mkv" | "mov" => "h264",
        _ => "h264",
    }
}

/// Codec audio e bitrate tipico (kbps) dietro un'estensione.
pub fn guess_audio_from_ext(ext: &str) -> (&'static str, f64) {
    match ext.to_ascii_lowercase().as_str() {
        "wav" | "aif" | "aiff" => ("pcm_s16le", 1411.0),
        "flac" => ("flac", 900.0),
        "ape" => ("ape", 850.0),
        "wv" => ("wavpack", 850.0),
        "alac" => ("alac", 900.0),
        "dsf" | "dff" => ("dsd_lsbf", 5644.0),
        "mp3" => ("mp3", 192.0),
        "m4a" | "aac" => ("aac", 192.0),
        "ogg" => ("vorbis", 160.0),
        "opus" => ("opus", 128.0),
        "wma" => ("wmav2", 128.0),
        "ac3" => ("ac3", 384.0),
        "eac3" => ("eac3", 384.0),
        "dts" => ("dts", 1509.0),
        "mka" => ("aac", 192.0),
        "caf" => ("alac", 900.0),
        "tta" => ("tta", 850.0),
        "mp2" => ("mp2", 224.0),
        _ => ("mp3", 192.0),
    }
}

/// Rapporto tipico dimensione_uscita / dimensione_sorgente per le immagini.
pub fn image_size_ratio(src_ext: &str, dst_family: &str) -> f64 {
    let src = image_family_from_ext(src_ext);
    if src == dst_family {
        return 1.0;
    }
    match (src, dst_family) {
        ("png", "webp") => 0.7,
        ("png", "jpeg") => 0.25,
        ("jpeg", "webp") => 0.75,
        ("jpeg", "png") => 3.0,
        ("webp", "jpeg") => 1.3,
        ("webp", "png") => 2.5,
        ("bmp" | "tiff" | "tga", "webp") => 0.35,
        ("bmp" | "tiff" | "tga", "jpeg") => 0.1,
        ("bmp" | "tiff" | "tga", "png") => 0.5,
        ("gif", "webp") => 0.8,
        (_, "avif") => 0.45,
        (_, "jxl") => 0.6,
        ("jpeg" | "webp" | "heic" | "avif" | "jxl", "tiff" | "bmp") => 8.0,
        (_, "tiff") => 1.0,
        (_, "bmp") => 2.0,
        _ => 0.8,
    }
}

/// Codec "intra" da montaggio (ProRes, DNxHR/DNxHD): bitrate fissato dal profilo, niente CRF.
pub fn is_intra_codec(id: &str) -> bool {
    matches!(id, "prores_ks" | "prores_aw" | "dnxhr" | "dnxhd")
}

/// Profili dei codec intra con il bitrate nominale in Mbps a 1920x1080 29,97 fps
/// (Apple ProRes White Paper; Avid DNxHR codec bandwidth), dal più leggero al più pesante.
pub fn intra_profiles(codec: &str) -> &'static [(&'static str, f64)] {
    if codec.starts_with("prores") {
        &[("proxy", 45.0), ("lt", 102.0), ("standard", 147.0), ("hq", 220.0), ("4444", 330.0), ("4444xq", 500.0)]
    } else if codec == "dnxhr" {
        &[("dnxhr_lb", 45.0), ("dnxhr_sq", 145.0), ("dnxhr_hq", 220.0), ("dnxhr_hqx", 220.0), ("dnxhr_444", 440.0)]
    } else {
        &[]
    }
}

/// Bitrate atteso (bit/s) di un profilo intra alla risoluzione/fps indicati.
pub fn intra_bitrate(codec: &str, profile: &str, width: u32, height: u32, fps: f64) -> Option<f64> {
    let mbps = intra_profiles(codec).iter().find(|(p, _)| *p == profile)?.1;
    let scale = (width as f64 * height as f64 * fps.max(1.0)) / (1920.0 * 1080.0 * 29.97);
    Some(mbps * 1_000_000.0 * scale)
}

/// Profilo intra "stessa qualità del sorgente":
/// - sorgente con trasparenza → 4444 / 444
/// - sorgente 10 bit, HDR o già da montaggio (ProRes/DNx/FFV1/RAW) → HQ / HQX
/// - sorgente di distribuzione (H.264, HEVC, AV1...) → Standard / SQ: già oltre la sua qualità
///
/// `tier` forza il livello (Alta/Media/Bassa) invece dell'automatico.
pub fn auto_intra_profile(codec: &str, src_codec: &str, deep: bool, alpha: bool, tier: Option<Tier>) -> &'static str {
    let prores = codec.starts_with("prores");
    if alpha {
        return if prores { "4444" } else { "dnxhr_444" };
    }
    if let Some(t) = tier {
        return match (t, prores) {
            (Tier::Transparent | Tier::High, true) => "hq",
            (Tier::Medium, true) => "standard",
            (Tier::Low, true) => "lt",
            (Tier::Transparent | Tier::High, false) => {
                if deep {
                    "dnxhr_hqx"
                } else {
                    "dnxhr_hq"
                }
            }
            (Tier::Medium, false) => "dnxhr_sq",
            (Tier::Low, false) => "dnxhr_lb",
        };
    }
    let fam = codec_family(src_codec);
    let mezzanine = matches!(fam, "prores" | "dnx") || matches!(src_codec, "ffv1" | "rawvideo" | "huffyuv" | "utvideo" | "cfhd");
    match (prores, deep || mezzanine) {
        (true, true) => "hq",
        (true, false) => "standard",
        (false, true) => {
            if deep {
                "dnxhr_hqx"
            } else {
                "dnxhr_hq"
            }
        }
        (false, false) => "dnxhr_sq",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nvenc_max_rate_follows_device_classes() {
        let hevc = |w, h, fps| nvenc_max_rate_kbps("hevc_nvenc", w, h, fps);
        // fino al Full HD (anche verticale): livello 4.1 fascia alta
        for (w, h, fps) in [(854, 480, 25.0), (1280, 720, 60.0), (1920, 1080, 23.976), (1920, 1080, 60.0), (1080, 1920, 30.0)] {
            assert_eq!(hevc(w, h, fps), Some(50_000), "{}x{}@{}", w, h, fps);
        }
        // oltre: 5.1 fino al 4K60 (Full HD a 120 fps compreso), poi 5.2, 6.1, 6.2
        for (w, h, fps) in [(1920, 1080, 120.0), (2560, 1440, 30.0), (3840, 2160, 24.0), (3840, 2160, 60.0), (4096, 2160, 60.0)] {
            assert_eq!(hevc(w, h, fps), Some(160_000), "{}x{}@{}", w, h, fps);
        }
        assert_eq!(hevc(3840, 2160, 120.0), Some(240_000));
        assert_eq!(hevc(7680, 4320, 60.0), Some(480_000));
        assert_eq!(hevc(7680, 4320, 120.0), Some(800_000));

        let h264 = |w, h, fps| nvenc_max_rate_kbps("h264_nvenc", w, h, fps);
        assert_eq!(h264(1920, 1080, 30.0), Some(62_500));
        assert_eq!(h264(1280, 720, 60.0), Some(62_500));
        assert_eq!(h264(1920, 1080, 60.0), None, "il livello naturale ha già margine");
        assert_eq!(h264(3840, 2160, 30.0), None);

        for other in ["av1_nvenc", "libx265", "hevc_vaapi", "hevc_qsv", "hevc_amf"] {
            assert_eq!(nvenc_max_rate_kbps(other, 1920, 1080, 30.0), None, "{}", other);
        }
        // dati mancanti o assurdi: nessun valore a caso
        assert_eq!(hevc(0, 0, 30.0), None);
        assert_eq!(hevc(1920, 1080, 0.0), Some(50_000));
        assert_eq!(hevc(1920, 1080, f64::NAN), Some(50_000));
    }

    fn src_1080p_h264(kbps: f64) -> VideoSource {
        VideoSource {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            fps: 24.0,
            bitrate_bps: Some(kbps * 1000.0),
        }
    }

    #[test]
    fn model_is_invertible_and_halves_every_6_crf() {
        let b23 = estimate_video_bitrate("libx264", 23.0, 1920, 1080, 24.0).unwrap();
        let b29 = estimate_video_bitrate("libx264", 29.0, 1920, 1080, 24.0).unwrap();
        assert!((b23 / b29 - 2.0).abs() < 1e-9);
        let crf = crf_for_bitrate("libx264", b23, 1920, 1080, 24.0).unwrap();
        assert!((crf - 23.0).abs() < 1e-9);
        // 1080p24 x264 CRF 23 ≈ 4–5 Mbps
        assert!(b23 > 3_500_000.0 && b23 < 5_500_000.0, "{}", b23);
    }

    #[test]
    fn auto_never_spends_more_than_source_equivalent() {
        // Sorgente H.264 a 3 Mbps → HEVC: non deve superare ~1.9 Mbps.
        let d = auto_video_crf(&src_1080p_h264(3000.0), "libx265", 1920, 1080, true);
        let eq = d.equivalent_bps.unwrap();
        assert!((eq - 1_875_000.0).abs() < 1.0);
        assert!(d.expected_bps.unwrap() <= eq * 1.05, "{:?}", d);
    }

    #[test]
    fn auto_keeps_transparent_quality_for_rich_sources() {
        // Sorgente ricco (20 Mbps) → x265 resta vicino al livello trasparente.
        let d = auto_video_crf(&src_1080p_h264(20_000.0), "libx265", 1920, 1080, true);
        assert!(d.crf >= base_quality("libx265", Tier::Transparent) - 1 && d.crf <= 23, "{:?}", d);
    }

    #[test]
    fn auto_4k_uses_higher_crf_than_sd() {
        let mut s = src_1080p_h264(50_000.0);
        s.width = 3840;
        s.height = 2160;
        let uhd = auto_video_crf(&s, "libx264", 3840, 2160, false);
        let sd = auto_video_crf(&s, "libx264", 854, 480, false);
        assert!(uhd.crf > sd.crf);
        assert!(sd.crf >= base_quality("libx264", Tier::Transparent) - 4);
    }

    #[test]
    fn audio_same_format_is_copied() {
        let src = AudioSource { codec: "aac".into(), channels: 2, sample_rate: Some(48_000), bitrate_bps: Some(128_000.0), ..Default::default() };
        assert!(matches!(auto_audio(&src, "aac", true), AudioAutoDecision::Copy { .. }));
    }

    #[test]
    fn audio_lossless_to_opus_is_transparent_and_keeps_valid_choices() {
        let src = AudioSource { codec: "flac".into(), channels: 2, sample_rate: Some(44_100), bitrate_bps: Some(900_000.0), ..Default::default() };
        match auto_audio(&src, "libopus", true) {
            AudioAutoDecision::Encode { params, expected_kbps, .. } => {
                assert_eq!(expected_kbps, Some(160));
                assert!(params.contains(&("sample_rate".to_string(), serde_json::json!("48000"))));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn audio_mp3_to_opus_uses_equivalent_bitrate() {
        let src = AudioSource { codec: "mp3".into(), channels: 2, sample_rate: Some(44_100), bitrate_bps: Some(128_000.0), ..Default::default() };
        match auto_audio(&src, "libopus", true) {
            // 128 × 1.0/1.6 × 1.1 = 88 → floor stereo 96
            AudioAutoDecision::Encode { expected_kbps, .. } => assert_eq!(expected_kbps, Some(96)),
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn audio_keeps_48k_for_aac_and_flac() {
        let src = AudioSource { codec: "pcm_s24le".into(), channels: 2, sample_rate: Some(48_000), bitrate_bps: None, ..Default::default() };
        for dst in ["aac", "flac"] {
            match auto_audio(&src, dst, true) {
                AudioAutoDecision::Encode { params, .. } => {
                    assert!(params.contains(&("sample_rate".to_string(), serde_json::json!("48000"))), "{}", dst)
                }
                other => panic!("{:?}", other),
            }
        }
    }

    #[test]
    fn image_auto_lossless_sources_stay_lossless() {
        let (p, _) = auto_image("png", "libwebp");
        assert_eq!(p, vec![("lossless".to_string(), serde_json::json!(true))]);
        let (p, _) = auto_image("mjpeg", "libwebp");
        assert!(p.contains(&("quality".to_string(), serde_json::json!(90))));
    }
}
