//! Stima precisa a campioni (codifica di 3 spezzoni da 8 s) e confronto prima/dopo con mappa
//! delle differenze. Tutto con ffmpeg: nessuna dipendenza esterna in più.

use crate::builder::CommandBuilder;
use crate::catalog::Catalog;
use crate::i18n::tr;
use crate::model::{CodecConfig, Job, StreamKind};
use crate::probe::{ProbeResult, TileGrid};
use crate::queue::UpscaleJob;
use crate::runner::{Event, ProcessController, Runner};
use crate::trf;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// Durata di ciascun campione per la stima precisa.
pub const SAMPLE_SECONDS: f64 = 8.0;

#[derive(Debug, Clone)]
pub struct SampleEstimate {
    /// Dimensione stimata del file completo.
    pub bytes: u64,
    /// Tempo di conversione stimato per il file completo.
    pub encode_time_s: f64,
    /// Velocità media rispetto al tempo reale (es. 2.5 = 2,5x).
    pub speed_x: f64,
    pub samples: usize,
}

fn run_ffmpeg(ffmpeg: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"]).args(args);
    crate::hide_console_window(&mut cmd);
    let o = cmd.output().map_err(|e| trf!("avvio ffmpeg: {}", "ffmpeg failed to start: {}", e))?;
    if o.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&o.stderr);
        Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(tr("errore ffmpeg", "ffmpeg error")).to_string())
    }
}

/// Codifica uno spezzone del lavoro (stessi parametri) in `out`.
fn encode_segment(
    ffmpeg: &Path,
    job: &Job,
    catalog: &Catalog,
    vaapi_device: Option<&str>,
    start: f64,
    len: f64,
    out: &Path,
) -> Result<(), String> {
    let mut seg = job.clone();
    seg.input.start_time = Some(job.input.start_time.unwrap_or(0.0) + start);
    seg.input.duration = Some(len);
    seg.output.path = out.to_path_buf();
    let args = CommandBuilder::build_with_options(&seg, catalog, vaapi_device, None);
    run_ffmpeg(ffmpeg, &args)
}

fn temp_name(dir: &Path, job: &Job, tag: &str) -> PathBuf {
    let ext = job.output.path.extension().and_then(|e| e.to_str()).unwrap_or("mkv");
    dir.join(format!("ffgui_{}_{}.{}", tag, std::process::id(), ext))
}

/// Stima precisa: codifica 3 campioni da 8 s (al 20%, 50% e 80% del file) e proietta
/// dimensione e tempo sull'intera durata. Per file brevi codifica tutto.
pub fn sample_estimate(
    ffmpeg: &Path,
    job: &Job,
    catalog: &Catalog,
    probe: &ProbeResult,
    vaapi_device: Option<&str>,
) -> Result<SampleEstimate, String> {
    let full = probe.duration_s.ok_or(tr("durata del sorgente sconosciuta", "unknown source duration").to_string())?;
    let start = job.input.start_time.unwrap_or(0.0);
    let total = job.input.duration.unwrap_or(full - start).min(full - start).max(0.0);
    if total <= 0.0 {
        return Err(tr("durata nulla", "zero duration").to_string());
    }
    let positions: Vec<(f64, f64)> = if total <= SAMPLE_SECONDS * 3.0 {
        vec![(0.0, total)]
    } else {
        [0.2, 0.5, 0.8].iter().map(|f| ((total - SAMPLE_SECONDS) * f, SAMPLE_SECONDS)).collect()
    };
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut bytes = 0u64;
    let mut seconds = 0.0;
    let t0 = Instant::now();
    for (i, (pos, len)) in positions.iter().enumerate() {
        let out = temp_name(dir.path(), job, &format!("sample{}", i));
        encode_segment(ffmpeg, job, catalog, vaapi_device, *pos, *len, &out)?;
        bytes += std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        seconds += len;
    }
    let elapsed = t0.elapsed().as_secs_f64().max(0.01);
    // Ogni campione porta con sé intestazioni del contenitore: si scontano ~4 KB a campione.
    let overhead = 4096 * positions.len() as u64;
    let per_s = bytes.saturating_sub(overhead) as f64 / seconds;
    Ok(SampleEstimate {
        bytes: (per_s * total) as u64 + 4096,
        encode_time_s: elapsed / seconds * total,
        speed_x: seconds / elapsed,
        samples: positions.len(),
    })
}

/// Immagine RGBA pronta da mostrare.
#[derive(Clone, Debug)]
pub struct RgbaFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Colormap Turbo di Google (approssimazione polinomiale pubblica), v da 0 a 255.
/// Stessa funzione per la mappa e per la scala: coincidono sempre.
// Coefficienti mantenuti a piena precisione come nella pubblicazione.
#[allow(clippy::excessive_precision)]
pub fn heat_color(v: u8) -> [u8; 3] {
    let x = (v as f32 / 255.0).clamp(0.0, 1.0);
    let channel = |c4: [f32; 4], c2: [f32; 2]| {
        let (x2, x3) = (x * x, x * x * x);
        (c4[0] + c4[1] * x + c4[2] * x2 + c4[3] * x3 + c2[0] * x2 * x2 + c2[1] * x3 * x2).clamp(0.0, 1.0)
    };
    let to_u8 = |c: f32| (c * 255.0).round() as u8;
    [
        to_u8(channel([0.13572138, 4.61539260, -42.66032258, 132.13108234], [-152.94239396, 59.28637943])),
        to_u8(channel([0.09140261, 2.19418839, 4.84296658, -14.18503333], [4.27729857, 2.82956604])),
        to_u8(channel([0.10667330, 12.64194608, -60.58204836, 110.36276771], [-89.90310912, 27.34824973])),
    ]
}

/// Tacche della scala (posizione 0..1, etichetta): 255 nella mappa = 12,5% perché amplificata 8 volte.
pub const HEAT_TICKS: [(f32, &str); 5] = [
    (0.0, "0%"),
    (3.0 / 12.5, "3%"),
    (6.0 / 12.5, "6%"),
    (9.0 / 12.5, "9%"),
    (1.0, "12.5%+"),
];

/// Font bitmap 3x5 per la scala: solo cifre, '.', '%', '+'. Bit 2 = pixel più a sinistra.
fn glyph(c: u8) -> Option<[u8; 5]> {
    Some(match c {
        b'0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        b'1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        b'2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        b'3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        b'4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        b'5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        b'6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        b'7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        b'8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        b'9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        b'.' => [0, 0, 0, 0, 0b010],
        b'%' => [0b101, 0b001, 0b010, 0b100, 0b101],
        b'+' => [0, 0b010, 0b111, 0b010, 0],
        _ => return None,
    })
}

/// Larghezza in pixel di un testo con il font 3x5 ingrandito `s` volte (carattere = 3 px + 1 di spazio).
fn heat_text_width(text: &str, s: usize) -> usize {
    (text.len() * 4 - 1) * s
}

/// Posizioni (indice della tacca, x) dei testi sulla striscia, None se non stanno in riga
/// senza sovrapporsi né uscire dai bordi. Primo a sinistra, ultimo a destra, altri centrati.
fn heat_text_row(w: usize, s: usize, indexes: &[usize]) -> Option<Vec<(usize, usize)>> {
    let m = (2 * s).min(w / 4);
    let x0 = m;
    let x1 = (w - m).max(x0 + 1).min(w);
    let bar_w = x1 - x0;
    let mut entries: Vec<(usize, usize, usize)> = Vec::new();
    for &i in indexes {
        let (t, text) = HEAT_TICKS[i];
        let tw = heat_text_width(text, s);
        let x = if i == 0 {
            x0
        } else if i + 1 == HEAT_TICKS.len() {
            x1.saturating_sub(tw)
        } else {
            (x0 + (bar_w as f32 * t).round() as usize).saturating_sub(tw / 2)
        };
        entries.push((i, x, tw));
    }
    entries.sort_by_key(|e| e.1);
    let mut prev_end = None;
    for &(_, x, tw) in &entries {
        if x + tw > w || prev_end.is_some_and(|p| x < p + s) {
            return None;
        }
        prev_end = Some(x + tw);
    }
    Some(entries.into_iter().map(|(i, x, _)| (i, x)).collect())
}

/// Copia dell'immagine con sotto la striscia della scala dei colori (barra sfumata + testi).
/// L'immagine originale non viene coperta; con immagini strette i testi possono mancare del tutto.
pub fn with_heat_scale(f: &RgbaFrame) -> RgbaFrame {
    let (w, h) = (f.width, f.height);
    // Font ingrandito in proporzione alla larghezza: la scala più grande che sta in riga.
    let max_s = (w / 240).clamp(1, 6);
    let mut chosen = None;
    'scale: for s in (1..=max_s).rev() {
        // Prima tutti i testi, poi solo il primo e l'ultimo.
        for indexes in [&[0, 1, 2, 3, 4][..], &[0, 4][..]] {
            if let Some(texts) = heat_text_row(w, s, indexes) {
                chosen = Some((s, texts));
                break 'scale;
            }
        }
    }
    let (s, texts) = chosen.unwrap_or((1, Vec::new()));
    let pad = 2 * s;
    let bar_h = 4 * s;
    let (gap, text_h) = if texts.is_empty() { (0, 0) } else { (2 * s, 5 * s) };
    let strip_h = pad + bar_h + gap + text_h + pad;
    // Striscia a fondo scuro; l'originale resta intatto sopra.
    let mut strip = vec![0u8; w * strip_h * 4];
    for px in strip.chunks_exact_mut(4) {
        px.copy_from_slice(&[24, 24, 28, 255]);
    }
    let mut set = |x: usize, y: usize, c: [u8; 3]| {
        if x < w && y < strip_h {
            let i = (y * w + x) * 4;
            strip[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    };
    // Barra sfumata con heat_color, con margini laterali.
    let m = (2 * s).min(w / 4);
    let x0 = m;
    let x1 = (w - m).max(x0 + 1).min(w);
    for x in x0..x1 {
        let t = if x1 - x0 > 1 { (x - x0) as f32 / (x1 - x0 - 1) as f32 } else { 0.0 };
        let c = heat_color((t * 255.0).round() as u8);
        for y in pad..pad + bar_h {
            set(x, y, c);
        }
    }
    // Testi con il font bitmap 3x5.
    let text_y = pad + bar_h + gap;
    for (i, x) in texts {
        for (ci, ch) in HEAT_TICKS[i].1.bytes().enumerate() {
            let Some(rows) = glyph(ch) else { continue };
            for (ry, bits) in rows.iter().enumerate() {
                for cx in 0..3 {
                    if bits & (0b100 >> cx) != 0 {
                        for dy in 0..s {
                            for dx in 0..s {
                                set(x + (ci * 4 + cx) * s + dx, text_y + ry * s + dy, [220, 220, 220]);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut pixels = Vec::with_capacity(w * (h + strip_h) * 4);
    pixels.extend_from_slice(&f.pixels);
    pixels.extend_from_slice(&strip);
    RgbaFrame { width: w, height: h + strip_h, pixels }
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub before: RgbaFrame,
    pub after: RgbaFrame,
    /// Mappa delle differenze: scuro = identico, rosso = molto diverso.
    pub heatmap: RgbaFrame,
    /// PSNR del fotogramma in dB (più alto = più simile; >40 quasi identico).
    pub psnr_db: Option<f64>,
    pub at_s: f64,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum CompareSource {
    Convert { job: Job, catalog: Catalog, vaapi: Option<String> },
    Upscale { job: UpscaleJob, worker: PathBuf },
}

/// Cinque punti distribuiti nella durata; sotto 10 s ne bastano meno, con almeno 2 s a punto.
pub fn pick_points(total_s: f64, seed: Option<u64>) -> Vec<f64> {
    if !total_s.is_finite() || total_s <= 0.0 {
        return Vec::new();
    }
    if total_s <= 0.1 {
        return vec![0.0];
    }
    let count = if total_s < 10.0 {
        ((total_s / 2.0).floor() as usize).clamp(1, 5)
    } else {
        5
    };
    let max = total_s - 0.1;
    let mut state = seed.unwrap_or(0).max(1);
    let mut random = || {
        // xorshift64*: piccolo, puro e deterministico.
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let value = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (value >> 11) as f64 / ((1u64 << 53) as f64)
    };
    (0..count)
        .map(|i| {
            let a = total_s * i as f64 / count as f64;
            let b = total_s * (i + 1) as f64 / count as f64;
            let p = if seed.is_none() { (a + b) * 0.5 } else { a + (b - a) * random() };
            p.clamp(0.0, max)
        })
        .collect()
}

fn grab_rgba(ffmpeg: &Path, pre_input: &[String], filter: &str, w: usize, h: usize) -> Result<RgbaFrame, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        .args(pre_input)
        .args(["-filter_complex", filter, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
    crate::hide_console_window(&mut cmd);
    let o = cmd.output().map_err(|e| e.to_string())?;
    let need = w * h * 4;
    if !o.status.success() || o.stdout.len() < need {
        let err = String::from_utf8_lossy(&o.stderr);
        return Err(trf!("estrazione fotogramma: {}", "frame extraction: {}", err.lines().last().unwrap_or(tr("dati insufficienti", "insufficient data"))));
    }
    Ok(RgbaFrame { width: w, height: h, pixels: o.stdout[..need].to_vec() })
}

fn gray_mean(ffmpeg: &Path, input: &Path, at: f64) -> Result<f64, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    // -ss solo con tempo > 0: su una foto anche 0 blocca l'estrazione.
    if at > 0.0 {
        cmd.arg("-ss").arg(format!("{at:.3}"));
    }
    cmd.arg("-i").arg(input)
        .args(["-map", "0:v:0", "-vf", "scale=32:18,format=gray", "-frames:v", "1", "-f", "rawvideo", "-"]);
    crate::hide_console_window(&mut cmd);
    let o = cmd.output().map_err(|e| e.to_string())?;
    if !o.status.success() || o.stdout.len() < 32 * 18 {
        return Err(tr("fotogramma non leggibile", "frame cannot be read").to_string());
    }
    Ok(o.stdout[..32 * 18].iter().map(|v| *v as u64).sum::<u64>() as f64 / (32 * 18) as f64)
}

/// Se il punto è buio prova tre altre posizioni nella stessa parte. Annullato: restituisce il punto.
fn skip_dark(ffmpeg: &Path, input: &Path, point: f64, part_range: (f64, f64), ctrl: &ProcessController) -> f64 {
    if ctrl.is_cancelled() {
        return point;
    }
    let Ok(first) = gray_mean(ffmpeg, input, point) else {
        return point;
    };
    if first >= 20.0 {
        return point;
    }
    let (a, b) = part_range;
    let span = (b - a).max(0.0);
    let mut brightest = (first, point);
    for f in [0.2, 0.7, 0.95] {
        if ctrl.is_cancelled() {
            return point;
        }
        let candidate = (a + span * f).clamp(a, (b - 0.1).max(a));
        let Ok(luma) = gray_mean(ffmpeg, input, candidate) else {
            return point;
        };
        if luma > brightest.0 {
            brightest = (luma, candidate);
        }
    }
    brightest.1
}

fn wait_process(ctrl: &ProcessController, rx: std::sync::mpsc::Receiver<Event>) -> Result<bool, String> {
    loop {
        match rx.recv() {
            Ok(Event::Finished { exit_code: 0 }) if !ctrl.is_cancelled() => return Ok(true),
            Ok(Event::Finished { .. }) if ctrl.is_cancelled() => return Ok(false),
            Ok(Event::Finished { exit_code }) => {
                return Err(trf!("ffmpeg terminato con codice {}", "ffmpeg exited with code {}", exit_code));
            }
            Ok(Event::Failed { .. }) if ctrl.is_cancelled() => return Ok(false),
            Ok(Event::Failed { reason }) => return Err(reason),
            Ok(Event::Log { .. } | Event::Progress { .. }) => {}
            Err(_) if ctrl.is_cancelled() => return Ok(false),
            Err(_) => {
                return Err(tr("il processo si è interrotto senza un esito", "process ended without a result").to_string());
            }
        }
    }
}

fn run_ffmpeg_managed(ffmpeg: &Path, args: Vec<String>, duration: Option<f64>, ctrl: &ProcessController) -> Result<bool, String> {
    if ctrl.is_cancelled() {
        return Ok(false);
    }
    let (child, rx) = Runner::start_ffmpeg_with_program(ffmpeg, args, duration).map_err(|e| e.to_string())?;
    ctrl.attach_from(&child);
    wait_process(ctrl, rx)
}

#[allow(clippy::too_many_arguments)]
fn encode_segment_managed(
    ffmpeg: &Path,
    job: &Job,
    catalog: &Catalog,
    vaapi: Option<&str>,
    start: f64,
    len: f64,
    out: &Path,
    ctrl: &ProcessController,
) -> Result<bool, String> {
    let mut seg = job.clone();
    // -ss solo se il tempo è > 0: con 0 su una foto ffmpeg non estrae nulla.
    let start_time = job.input.start_time.unwrap_or(0.0) + start;
    seg.input.start_time = (start_time > 0.0).then_some(start_time);
    seg.input.duration = Some(len);
    seg.output.path = out.to_path_buf();
    let args = CommandBuilder::build_with_options(&seg, catalog, vaapi, None);
    run_ffmpeg_managed(ffmpeg, args, Some(len), ctrl)
}

/// Dimensioni della traccia `stream` (indice assoluto, `None` = prima video) come le vede ffmpeg:
/// con rotazione di 90/270 il fotogramma è ruotato da solo, quindi larghezza e altezza sono scambiate.
fn probe_video_size(ffprobe: &Path, path: &Path, stream: Option<usize>) -> Result<(usize, usize), String> {
    let probe = crate::probe::probe_file_with_program(ffprobe, path).map_err(|e| e.to_string())?;
    let v = match stream {
        Some(index) => probe.streams.iter().find(|s| s.index == index),
        None => probe.streams.iter().find(|s| s.kind == StreamKind::Video),
    }
    .ok_or_else(|| tr("il risultato non ha video", "the result has no video").to_string())?;
    let (mut w, mut h) = (v.width.unwrap_or(640) as usize, v.height.unwrap_or(360) as usize);
    if v.rotation % 180 == 90 {
        std::mem::swap(&mut w, &mut h);
    }
    Ok((w, h))
}

fn scaled_size(ow: usize, oh: usize, max_longest: usize, max_width: Option<usize>) -> (usize, usize) {
    let mut scale = (max_longest as f64 / ow.max(1).max(oh.max(1)) as f64).min(1.0);
    if let Some(width) = max_width {
        scale = scale.min(width as f64 / ow.max(1) as f64);
    }
    (((ow as f64 * scale).round() as usize).max(1), ((oh as f64 * scale).round() as usize).max(1))
}

/// Estrae le due immagini e la mappa da due file e due istanti. `before_stream`/`after_stream` sono
/// indici assoluti di traccia nel rispettivo file (`None` = prima traccia video); `Ok(None)` se
/// l'operazione è annullata.
#[allow(clippy::too_many_arguments)]
fn render_pair(
    ffmpeg: &Path,
    ffprobe: &Path,
    before_path: &Path,
    before_at: f64,
    before_stream: Option<usize>,
    after_path: &Path,
    after_at: f64,
    after_stream: Option<usize>,
    tiles: Option<&TileGrid>,
    with_psnr: bool,
    at_s: f64,
    ctrl: &ProcessController,
) -> Result<Option<Comparison>, String> {
    if ctrl.is_cancelled() {
        return Ok(None);
    }
    let (ow, oh) = probe_video_size(ffprobe, after_path, after_stream)?;
    let (w, h) = scaled_size(ow, oh, 3840, None);
    let (hw, hh) = scaled_size(ow, oh, usize::MAX, Some(960));
    // -ss solo con tempo > 0: su una foto anche 0 blocca l'estrazione.
    let input_args = |at: f64, path: &Path| {
        let mut v = Vec::new();
        if at > 0.0 {
            v.push("-ss".into());
            v.push(format!("{at:.3}"));
        }
        v.push("-i".into());
        v.push(path.to_string_lossy().into_owned());
        v
    };
    let in_after = input_args(after_at, after_path);
    let in_before = input_args(before_at, before_path);
    let mut both = in_after.clone();
    both.extend(in_before.iter().cloned());
    let scale = format!("scale={w}:{h}:flags=bicubic");
    let heat_scale = format!("scale={hw}:{hh}:flags=bicubic");
    // `[N:indice]` per la traccia giusta, `[N:v]` per la prima; i riquadri hanno il proprio grafo.
    let sel = |input: usize, stream: Option<usize>| match stream {
        Some(index) => format!("[{input}:{index}]"),
        None => format!("[{input}:v]"),
    };
    let source = |input: usize| match tiles {
        Some(grid) => format!("{},", grid.filter(input)),
        None => sel(input, before_stream),
    };
    let after_sel = sel(0, after_stream);
    if ctrl.is_cancelled() {
        return Ok(None);
    }
    let after = grab_rgba(ffmpeg, &in_after, &format!("{after_sel}{scale},format=rgba"), w, h)?;
    if ctrl.is_cancelled() {
        return Ok(None);
    }
    let before = grab_rgba(ffmpeg, &in_before, &format!("{}{scale},format=rgba", source(0)), w, h)?;
    // La mappa esce in grigio da ffmpeg; la coloritura Turbo la fa heat_color in Rust,
    // così scala dei colori ed immagine usano la stessa funzione.
    let heat_graph = format!(
        "{after_sel}{hs},format=gbrp[a];{src}{hs},format=gbrp[b];[a][b]blend=all_mode=difference,format=gray,lut=c0='clip(val*8,0,255)',format=rgba",
        hs = heat_scale,
        src = source(1),
    );
    if ctrl.is_cancelled() {
        return Ok(None);
    }
    let mut heatmap = grab_rgba(ffmpeg, &both, &heat_graph, hw, hh)?;
    for px in heatmap.pixels.chunks_exact_mut(4) {
        let [r, g, b] = heat_color(px[0]);
        px[0] = r;
        px[1] = g;
        px[2] = b;
        px[3] = 255;
    }

    let psnr_db = if with_psnr {
        if ctrl.is_cancelled() {
            return Ok(None);
        }
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-nostdin", "-nostats"])
            .args(&both)
            .args(["-filter_complex", &format!("{after_sel}{scale}[a];{}{scale}[b];[a][b]psnr", source(1))])
            .args(["-frames:v", "1", "-f", "null", "-"]);
        crate::hide_console_window(&mut cmd);
        cmd.output().ok().and_then(|o| {
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            err.lines().rev().find_map(|l| l.split("average:").nth(1))
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| if v == "inf" { Some(99.0) } else { v.parse::<f64>().ok() })
        })
    } else {
        None
    };
    Ok(Some(Comparison { before, after, heatmap, psnr_db, at_s }))
}

fn part_for(total: f64, point: f64) -> (f64, f64) {
    let n = pick_points(total, None).len().max(1);
    let i = ((point / total.max(0.001) * n as f64).floor() as usize).min(n - 1);
    (total * i as f64 / n as f64, total * (i + 1) as f64 / n as f64)
}

/// Confronto sequenziale su più punti. Un errore non blocca i punti successivi; `auto`
/// sposta i punti troppo bui.
pub fn compare_points(
    ffmpeg: &Path,
    ffprobe: &Path,
    source: &CompareSource,
    points: &[f64],
    auto: bool,
    ctrl: &ProcessController,
    mut on: impl FnMut(usize, Result<Comparison, String>),
) {
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            for (i, _) in points.iter().enumerate() {
                on(i, Err(e.to_string()));
            }
            return;
        }
    };
    match source {
        CompareSource::Convert { job, catalog, vaapi } => {
            let base = job.input.start_time.unwrap_or(0.0);
            let input_probe = crate::probe::probe_file_with_program(ffprobe, &job.input.path).ok();
            let total = job.input.duration.or_else(|| {
                Some((input_probe.as_ref()?.duration_s? - base).max(0.0))
            }).unwrap_or(0.0);
            // Traccia video/immagine di output e la sua sorgente: `source_index` è l'indice
            // assoluto dello stream nel file principale (`input_index` 0).
            let out_video = job.output.streams.iter().find(|s| matches!(s.kind, StreamKind::Video | StreamKind::Image));
            let src_stream = out_video.and_then(|out| {
                if out.input_index != 0 {
                    return None;
                }
                input_probe.as_ref()?.streams.iter().find(|s| s.index == out.source_index && s.kind == StreamKind::Video)
            });
            // Copia diretta: Copy senza tiles né filtri, anche su una traccia non prima del file.
            let direct_copy = out_video.is_some_and(|out| {
                src_stream.is_some()
                    && matches!(out.codec, CodecConfig::Copy)
                    && out.tiles.is_none()
                    && out.filters.is_empty()
            });
            let before_stream = src_stream.map(|s| s.index);
            let image_job = job.output.streams.iter().any(|s| s.kind == StreamKind::Image);
            let tiles = job.output.streams.iter().find_map(|s| s.tiles.as_ref()).cloned();
            for (i, point) in points.iter().enumerate() {
                if ctrl.is_cancelled() {
                    break;
                }
                let result = (|| {
                    // Foto (durata ~0): un solo fotogramma, at = 0 e niente skip_dark.
                    let at = if total > 0.0 && total <= 0.1 {
                        0.0
                    } else if auto && total > 0.0 {
                        let range = part_for(total, *point);
                        let absolute = skip_dark(
                            ffmpeg, &job.input.path, base + *point, (base + range.0, base + range.1), ctrl,
                        );
                        absolute - base
                    } else {
                        *point
                    };
                    if direct_copy {
                        // Before e after sono la stessa traccia dello stesso file.
                        let absolute = base + at;
                        return render_pair(
                            ffmpeg, ffprobe, &job.input.path, absolute, before_stream,
                            &job.input.path, absolute, before_stream, None, true, at, ctrl,
                        );
                    }
                    let (seg_start, offset, len) = if image_job {
                        (at, 0.0, 1.0)
                    } else {
                        let start = (at - 1.0).max(0.0);
                        (start, at - start, 2.0_f64.min((total - start).max(0.1)))
                    };
                    let out = temp_name(dir.path(), job, &format!("compare{i}"));
                    if !encode_segment_managed(ffmpeg, job, catalog, vaapi.as_deref(), seg_start, len, &out, ctrl)? {
                        return Ok(None);
                    }
                    let src_time = job.input.start_time.unwrap_or(0.0) + seg_start + offset;
                    render_pair(
                        ffmpeg, ffprobe, &job.input.path, src_time, before_stream,
                        &out, offset, None, tiles.as_ref(), true, at, ctrl,
                    )
                })();
                match result {
                    Ok(Some(comparison)) => on(i, Ok(comparison)),
                    Ok(None) => break,
                    Err(e) => on(i, Err(e)),
                }
            }
        }
        CompareSource::Upscale { job, worker } => {
            let total = job.probe.duration_s.unwrap_or(0.0);
            let Ok(source_video) = crate::engines::SourceVideo::from_probe(&job.probe)
                .ok_or_else(|| tr("nessuna traccia video", "no video track").to_string())
            else {
                for (i, _) in points.iter().enumerate() {
                    on(i, Err(tr("nessuna traccia video", "no video track").to_string()));
                }
                return;
            };
            for (i, point) in points.iter().enumerate() {
                if ctrl.is_cancelled() {
                    break;
                }
                let result = (|| {
                    let at = if auto && total > 0.0 {
                        skip_dark(ffmpeg, &job.input, *point, part_for(total, *point), ctrl)
                    } else {
                        *point
                    };
                    let start = (at - 1.0).max(0.0);
                    let len = 2.0_f64.min((total - start).max(0.1));
                    let offset = (at - start).min(len);
                    let piece = dir.path().join(format!("piece{i}.mkv"));
                    let output = dir.path().join(format!("upscale{i}.mkv"));
                    let mut args = vec![
                        "-hide_banner".into(), "-nostdin".into(), "-loglevel".into(), "error".into(), "-y".into(),
                        "-ss".into(), format!("{start:.3}"), "-i".into(), job.input.to_string_lossy().into_owned(),
                        "-t".into(), format!("{len:.3}"), "-map".into(), format!("0:{}", source_video.index),
                        "-an".into(), "-sn".into(), "-dn".into(), "-c:v".into(), "ffv1".into(),
                    ];
                    // Colori dichiarati come fa il motore: altrimenti prima e dopo avrebbero tinte diverse.
                    let range = if source_video.full_range { "pc" } else { "tv" };
                    args.extend(["-vf".into(), source_video.color_params(range)]);
                    if !source_video.pix_fmt.is_empty() {
                        args.extend(["-pix_fmt".into(), source_video.pix_fmt.clone()]);
                    }
                    args.push(piece.to_string_lossy().into_owned());
                    if !run_ffmpeg_managed(ffmpeg, args, Some(len), ctrl)? {
                        return Ok(None);
                    }
                    let mut piece_probe = crate::probe::probe_file_with_program(ffprobe, &piece).map_err(|e| e.to_string())?;
                    for stream in piece_probe.streams.iter_mut().filter(|s| s.kind == StreamKind::Video) {
                        stream.interlaced = source_video.interlaced;
                    }
                    let mut piece_job = job.clone();
                    piece_job.input = piece.clone();
                    piece_job.output = output.clone();
                    piece_job.probe = piece_probe;
                    piece_job.options.copy_audio = false;
                    piece_job.options.copy_subtitles = false;
                    let (child, rx) = piece_job.start(ffmpeg, &output, worker)?;
                    ctrl.attach_from(&child);
                    if !wait_process(ctrl, rx)? {
                        return Ok(None);
                    }
                    render_pair(
                        ffmpeg, ffprobe, &piece, offset, None, &output, offset, None, None, false, at, ctrl,
                    )
                })();
                match result {
                    Ok(Some(comparison)) => on(i, Ok(comparison)),
                    Ok(None) => break,
                    Err(e) => on(i, Err(e)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OutStream;
    use std::collections::HashMap;

    fn ffmpeg_ok(args: &[&str]) -> bool {
        Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().map(|s| s.success()).unwrap_or(false)
    }

    #[test]
    fn pick_points_respects_duration_order_and_seed() {
        let points = pick_points(100.0, None);
        assert_eq!(points, vec![10.0, 30.0, 50.0, 70.0, 90.0]);
        assert_eq!(pick_points(6.0, None), vec![1.0, 3.0, 5.0]);
        assert_eq!(pick_points(3.0, None), vec![1.5]);
        assert!(pick_points(100.0, Some(42)).len() <= 5);
        assert_eq!(pick_points(100.0, Some(42)), pick_points(100.0, Some(42)));
        for total in [0.2, 3.0, 9.9, 10.0, 100.0] {
            let p = pick_points(total, Some(7));
            assert!(p.windows(2).all(|w| w[0] < w[1]));
            assert!(p.iter().all(|v| *v >= 0.0 && *v <= total - 0.1));
        }
    }

    #[test]
    fn sample_estimate_and_compare() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src.mp4");
        assert!(ffmpeg_ok(&[
            "-f", "lavfi", "-i", "testsrc2=duration=40:size=320x240:rate=25",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", src.to_str().unwrap(),
        ]));
        let catalog = Catalog::load_default(false);
        let probe = crate::probe::probe_file(&src).unwrap();
        let mut job = Job::new(&src, temp.path().join("out.mkv"));
        let mut params = HashMap::new();
        params.insert("crf".to_string(), serde_json::json!(30));
        params.insert("preset".to_string(), serde_json::json!("ultrafast"));
        job.output.streams.push(OutStream::new_encode(StreamKind::Video, 0, "libx264", params));

        let est = sample_estimate(Path::new("ffmpeg"), &job, &catalog, &probe, None).unwrap();
        assert_eq!(est.samples, 3);
        // Confronto con la codifica completa reale
        let args = CommandBuilder::build(&job, &catalog);
        run_ffmpeg(Path::new("ffmpeg"), &args).unwrap();
        let real = std::fs::metadata(&job.output.path).unwrap().len() as f64;
        let err = (est.bytes as f64 - real).abs() / real;
        assert!(err < 0.35, "stima {} vs reale {} (errore {:.0}%)", est.bytes, real, err * 100.0);

        let source = CompareSource::Convert { job: job.clone(), catalog: catalog.clone(), vaapi: None };
        let ctrl = ProcessController::new_empty();
        let mut comparisons = Vec::new();
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[2.0, 10.0], false, &ctrl, |_, result| {
            comparisons.push(result.unwrap());
        });
        assert_eq!(comparisons.len(), 2);
        for cmp in comparisons {
            assert_eq!(cmp.before.pixels.len(), cmp.before.width * cmp.before.height * 4);
            assert_eq!(cmp.after.pixels.len(), cmp.after.width * cmp.after.height * 4);
            assert!(cmp.psnr_db.is_some());
            assert!(cmp.psnr_db.unwrap() > 25.0);
            assert!(cmp.heatmap.pixels.chunks(4).any(|p| p[0].abs_diff(p[2]) > 30), "heatmap in bianco e nero");
        }
        let mut copied = Job::new(&src, temp.path().join("copied.mkv"));
        copied.output.streams.push(OutStream::new_copy(StreamKind::Video, 0));
        let source = CompareSource::Convert { job: copied, catalog, vaapi: None };
        let mut copied_cmp = None;
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[1.2], false, &ctrl, |_, result| {
            copied_cmp = Some(result.unwrap());
        });
        assert_eq!(copied_cmp.and_then(|c| c.psnr_db), Some(99.0));
    }

    #[test]
    fn heat_color_turbo_extremes_and_middle() {
        let [r, g, b] = heat_color(0);
        assert!(r.max(g).max(b) < 100, "estremo basso scuro: {r} {g} {b}");
        assert!(b >= g, "bluastro: {r} {g} {b}");
        let [r, g, b] = heat_color(128);
        assert!(g > r && g > b, "a metà domina il verde: {r} {g} {b}");
        let [r, g, b] = heat_color(255);
        assert!(r > g && r > b, "a 255 domina il rosso: {r} {g} {b}");
    }

    #[test]
    fn with_heat_scale_preserves_pixels_and_never_panics() {
        for w in [1usize, 16, 64, 960] {
            let h = 8;
            let pixels: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
            let f = RgbaFrame { width: w, height: h, pixels: pixels.clone() };
            let scaled = with_heat_scale(&f);
            assert_eq!(scaled.width, w);
            assert!(scaled.height > h, "altezza aggiunta (w={w})");
            assert_eq!(&scaled.pixels[..pixels.len()], &pixels[..], "pixel originali intatti (w={w})");
            assert_eq!(scaled.pixels.len(), w * scaled.height * 4);
        }
    }

    #[test]
    fn compare_cancelled_before_start_has_no_results() {
        let job = Job::new("missing.mkv", "out.mkv");
        let source = CompareSource::Convert { job, catalog: Catalog::load_default(false), vaapi: None };
        let ctrl = ProcessController::new_empty();
        ctrl.cancel();
        let mut count = 0;
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[1.0, 2.0], false, &ctrl, |_, _| count += 1);
        assert_eq!(count, 0);
    }

    #[test]
    fn render_pair_cancelled_returns_none() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src.mp4");
        assert!(ffmpeg_ok(&[
            "-f", "lavfi", "-i", "testsrc2=duration=2:size=320x240:rate=25",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", src.to_str().unwrap(),
        ]));
        let ctrl = ProcessController::new_empty();
        ctrl.cancel();
        let result = render_pair(
            Path::new("ffmpeg"), Path::new("ffprobe"), &src, 0.5, None, &src, 0.5, None, None, true, 0.5, &ctrl,
        );
        assert!(matches!(result, Ok(None)), "annullato deve dare None, non un errore");
    }

    #[test]
    fn compare_photo_jpg_to_webp() {
        let temp = tempfile::tempdir().unwrap();
        let jpg = temp.path().join("foto.jpg");
        assert!(ffmpeg_ok(&["-f", "lavfi", "-i", "color=red:size=64x64", "-frames:v", "1", jpg.to_str().unwrap()]));
        let catalog = Catalog::load_default(false);
        let mut job = Job::new(&jpg, temp.path().join("out.webp"));
        job.output.streams.push(OutStream::new_encode(StreamKind::Image, 0, "libwebp", HashMap::new()));
        let source = CompareSource::Convert { job, catalog, vaapi: None };
        let ctrl = ProcessController::new_empty();
        let mut results = Vec::new();
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[0.0], false, &ctrl, |_, r| results.push(r));
        assert_eq!(results.len(), 1, "la foto deve produrre un punto");
        let cmp = results.into_iter().next().unwrap().unwrap();
        assert_eq!((cmp.before.width, cmp.before.height), (cmp.after.width, cmp.after.height));
        assert!(cmp.psnr_db.is_some());
    }

    #[test]
    fn compare_direct_copy_rotated_90() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("base.mp4");
        assert!(ffmpeg_ok(&[
            "-f", "lavfi", "-i", "testsrc2=duration=2:size=320x240:rate=25",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", base.to_str().unwrap(),
        ]));
        // Rotazione a 90 gradi come metadato, senza ricodificare.
        let rot = temp.path().join("rot.mp4");
        assert!(ffmpeg_ok(&["-display_rotation", "90", "-i", base.to_str().unwrap(), "-c", "copy", rot.to_str().unwrap()]));
        let catalog = Catalog::load_default(false);
        let mut job = Job::new(&rot, temp.path().join("out.mkv"));
        job.output.streams.push(OutStream::new_copy(StreamKind::Video, 0));
        let source = CompareSource::Convert { job, catalog, vaapi: None };
        let ctrl = ProcessController::new_empty();
        let mut cmp = None;
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[1.2], false, &ctrl, |_, r| {
            cmp = Some(r.unwrap());
        });
        let cmp = cmp.expect("nessun confronto");
        // ffmpeg ruota da solo il fotogramma: le immagini sono 240x320, altezza > larghezza.
        assert!(cmp.before.height > cmp.before.width, "{}x{}", cmp.before.width, cmp.before.height);
        assert_eq!((cmp.after.width, cmp.after.height), (cmp.before.width, cmp.before.height));
        assert_eq!(cmp.psnr_db, Some(99.0), "copia diretta: fotogrammi identici");
    }

    #[test]
    fn compare_copy_second_video_track() {
        let temp = tempfile::tempdir().unwrap();
        let dual = temp.path().join("dual.mp4");
        assert!(ffmpeg_ok(&[
            "-f", "lavfi", "-i", "testsrc2=duration=2:size=320x240:rate=25",
            "-f", "lavfi", "-i", "color=red:size=320x240:rate=25:duration=2",
            "-map", "0:v", "-map", "1:v", "-c:v", "libx264", "-pix_fmt", "yuv420p", dual.to_str().unwrap(),
        ]));
        let catalog = Catalog::load_default(false);
        let mut job = Job::new(&dual, temp.path().join("out.mkv"));
        // Copia della seconda traccia video (rosso), non della prima.
        job.output.streams.push(OutStream::new_copy(StreamKind::Video, 1));
        let source = CompareSource::Convert { job, catalog, vaapi: None };
        let ctrl = ProcessController::new_empty();
        let mut cmp = None;
        compare_points(Path::new("ffmpeg"), Path::new("ffprobe"), &source, &[1.0], false, &ctrl, |_, r| {
            cmp = Some(r.unwrap());
        });
        let cmp = cmp.expect("nessun confronto");
        // "before" è la traccia copiata: rossa, non testsrc2.
        let px = &cmp.before.pixels;
        let n = (px.len() / 4) as u64;
        let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
        for p in px.chunks_exact(4) {
            r += p[0] as u64;
            g += p[1] as u64;
            b += p[2] as u64;
        }
        assert!(r / n > 200 && g / n < 60 && b / n < 60, "before non rosso: {r} {g} {b}");
        assert_eq!(cmp.psnr_db, Some(99.0), "copia diretta di una traccia non prima");
    }
}
