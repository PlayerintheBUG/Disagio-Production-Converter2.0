//! Stima precisa a campioni (codifica di 3 spezzoni da 8 s) e confronto prima/dopo con mappa
//! delle differenze. Tutto con ffmpeg: nessuna dipendenza esterna in più.

use crate::builder::CommandBuilder;
use crate::catalog::Catalog;
use crate::model::{Job, StreamKind};
use crate::probe::ProbeResult;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use crate::i18n::tr;
use crate::trf;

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
#[derive(Clone)]
pub struct RgbaFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

pub struct Comparison {
    pub before: RgbaFrame,
    pub after: RgbaFrame,
    /// Mappa delle differenze: blu = identico, rosso = molto diverso.
    pub heatmap: RgbaFrame,
    /// PSNR del fotogramma in dB (più alto = più simile; >40 quasi identico).
    pub psnr_db: Option<f64>,
    pub at_s: f64,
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

/// Confronto prima/dopo su un fotogramma al secondo `at_s` (relativo all'inizio del lavoro):
/// codifica 2 s con i parametri scelti, estrae lo stesso fotogramma da sorgente e risultato e
/// calcola la mappa delle differenze (amplificate 8 volte e colorate).
pub fn compare_frame(
    ffmpeg: &Path,
    ffprobe: &Path,
    job: &Job,
    catalog: &Catalog,
    vaapi_device: Option<&str>,
    at_s: f64,
    max_width: usize,
) -> Result<Comparison, String> {
    if !job.output.streams.iter().any(|s| matches!(s.kind, StreamKind::Video | StreamKind::Image)) {
        return Err(tr("nessuna traccia video da confrontare", "no video track to compare").to_string());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let image_job = job.output.streams.iter().any(|s| s.kind == StreamKind::Image);
    let seg = temp_name(dir.path(), job, "compare");
    // Il fotogramma confrontato è a 1 s dall'inizio dello spezzone (le immagini: il primo).
    let (seg_start, offset) = if image_job { (at_s, 0.0) } else { ((at_s - 1.0).max(0.0), at_s.min(1.0)) };
    encode_segment(ffmpeg, job, catalog, vaapi_device, seg_start, if image_job { 1.0 } else { 2.0 }, &seg)?;

    let probe = crate::probe::probe_file_with_program(ffprobe, &seg).map_err(|e| e.to_string())?;
    let v = probe
        .streams
        .iter()
        .find(|s| s.kind == StreamKind::Video)
        .ok_or(tr("il risultato non ha video", "the result has no video").to_string())?;
    let (ow, oh) = (v.width.unwrap_or(640) as usize, v.height.unwrap_or(360) as usize);
    let w = ow.min(max_width).max(16) & !1;
    let h = ((w as f64 * oh as f64 / ow as f64).round() as usize).max(16) & !1;

    let src_time = job.input.start_time.unwrap_or(0.0) + seg_start + offset;
    let seg_s = format!("{:.3}", offset);
    let src_s = format!("{:.3}", src_time);
    let in_after: Vec<String> = vec!["-ss".into(), seg_s.clone(), "-i".into(), seg.to_string_lossy().into()];
    let in_before: Vec<String> = vec!["-ss".into(), src_s.clone(), "-i".into(), job.input.path.to_string_lossy().into()];
    let mut both = in_after.clone();
    both.extend(in_before.iter().cloned());

    let scale = format!("scale={}:{}:flags=bicubic", w, h);
    // Una foto a riquadri va ricomposta anche per il confronto.
    let tiles = job.output.streams.iter().find_map(|s| s.tiles.as_ref());
    let source = |input: usize| match tiles {
        Some(grid) => format!("{},", grid.filter(input)),
        None => format!("[{}:v]", input),
    };
    let after = grab_rgba(ffmpeg, &in_after, &format!("[0:v]{},format=rgba", scale), w, h)?;
    let before = grab_rgba(ffmpeg, &in_before, &format!("{}{},format=rgba", source(0), scale), w, h)?;
    let colorize = if crate::catalog::has_ffmpeg_filter("pseudocolor") { ",pseudocolor=p=turbo" } else { "" };
    let heat_graph = format!(
        "[0:v]{s},format=gbrp[a];{src}{s},format=gbrp[b];[a][b]blend=all_mode=difference,format=gray,lut=c0='clip(val*8,0,255)'{c},format=rgba",
        s = scale,
        src = source(1),
        c = colorize
    );
    let heatmap = grab_rgba(ffmpeg, &both, &heat_graph, w, h)?;

    // PSNR dello stesso fotogramma
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-nostats"])
        .args(&both)
        .args(["-filter_complex", &format!("[0:v]{s}[a];{src}{s}[b];[a][b]psnr", s = scale, src = source(1))])
        .args(["-frames:v", "1", "-f", "null", "-"]);
    crate::hide_console_window(&mut cmd);
    let psnr_db = cmd.output().ok().and_then(|o| {
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        err.lines()
            .rev()
            .find_map(|l| l.split("average:").nth(1))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| if v == "inf" { Some(99.0) } else { v.parse::<f64>().ok() })
    });
    Ok(Comparison { before, after, heatmap, psnr_db, at_s })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CodecConfig, OutStream};
    use std::collections::HashMap;

    fn ffmpeg_ok(args: &[&str]) -> bool {
        Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().map(|s| s.success()).unwrap_or(false)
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

        let cmp = compare_frame(Path::new("ffmpeg"), Path::new("ffprobe"), &job, &catalog, None, 10.0, 320).unwrap();
        assert_eq!(cmp.before.pixels.len(), cmp.before.width * cmp.before.height * 4);
        assert_eq!(cmp.heatmap.pixels.len(), cmp.after.pixels.len());
        let psnr = cmp.psnr_db.unwrap();
        assert!(psnr > 25.0, "psnr {}", psnr);
        let _ = CodecConfig::Copy;
    }
}
