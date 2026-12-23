//! Controlli dopo la conversione: integrità del file (durata, tracce, coda decodificabile) e
//! misura opzionale della qualità rispetto al sorgente (VMAF se disponibile, altrimenti SSIM).

use crate::model::{Job, StreamKind};
use crate::probe::ProbeResult;
use std::path::Path;
use std::process::Command;
use crate::i18n::tr;
use crate::trf;

/// Come comincia il motivo dell'errore quando la verifica fallisce, nelle due lingue.
const FAIL_PREFIXES: [&str; 2] = ["Verifica non superata: ", "Check failed: "];

/// Motivo dell'errore quando la verifica fallisce: il file resta come `.part`.
pub fn failure_reason(why: &str) -> String {
    format!("{}{}", crate::i18n::tr(FAIL_PREFIXES[0], FAIL_PREFIXES[1]), why)
}

/// L'errore viene dalla verifica del file prodotto (e non dalla conversione)?
pub fn is_verify_failure(reason: &str) -> bool {
    FAIL_PREFIXES.iter().any(|p| reason.starts_with(p))
}

/// Che controllo di qualità eseguire dopo la conversione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum QualityCheck {
    #[default]
    Off,
    /// SSIM: veloce, sempre disponibile.
    Ssim,
    /// VMAF (Netflix): più fedele alla percezione; richiede ffmpeg con libvmaf.
    Vmaf,
}

/// Durata attesa dell'uscita (considera il taglio).
fn expected_duration(job: &Job, src: &ProbeResult) -> Option<f64> {
    job.clip_seconds(Some(src)).filter(|_| src.duration_s.is_some()).or(src.duration_s)
}

/// Verifica che il file prodotto sia integro. `Ok` con una descrizione, `Err` con il motivo.
pub fn verify_output(ffmpeg: &Path, ffprobe: &Path, out: &Path, job: &Job, src: &ProbeResult) -> Result<String, String> {
    let meta = std::fs::metadata(out).map_err(|e| trf!("file di uscita mancante ({})", "missing output file ({})", e))?;
    if meta.len() == 0 {
        return Err(tr("file di uscita vuoto", "empty output file").to_string());
    }
    let probe = crate::probe::probe_file_with_program(ffprobe, out).map_err(|e| trf!("file non leggibile: {}", "unreadable file: {}", e))?;

    // Tracce: almeno quelle video/audio pianificate (le copertine non contano).
    let planned = |k: StreamKind| job.output.streams.iter().filter(|s| s.kind == k).count();
    let have_v = probe.streams.iter().filter(|s| s.kind == StreamKind::Video).count();
    let have_a = probe.streams.iter().filter(|s| s.kind == StreamKind::Audio).count();
    let want_v = planned(StreamKind::Video);
    let want_a = planned(StreamKind::Audio);
    if have_v < want_v || have_a < want_a {
        return Err(trf!(
            "tracce mancanti (video {}/{}, audio {}/{})",
            "missing tracks (video {}/{}, audio {}/{})",
            have_v, want_v, have_a, want_a
        ));
    }

    let image_out = job.output.streams.iter().any(|s| s.kind == StreamKind::Image);
    let mut desc = vec![trf!("{} tracce video, {} audio", "{} video tracks, {} audio", have_v, have_a)];
    if !image_out {
        if let (Some(exp), Some(got)) = (expected_duration(job, src), probe.duration_s) {
            if exp > 1.0 {
                let tol = (exp * 0.02).max(1.0);
                if (got - exp).abs() > tol {
                    return Err(trf!("durata {:.1} s invece di {:.1} s (file troncato?)", "duration {:.1} s instead of {:.1} s (truncated file?)", got, exp));
                }
                desc.push(trf!("durata {:.1} s corretta", "duration {:.1} s correct", got));
            }
        }
        // Decodifica degli ultimi secondi: un file troncato o corrotto in coda fallisce qui.
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-v", "error", "-nostdin", "-sseof", "-3", "-i"])
            .arg(out)
            .args(["-f", "null", "-"]);
        crate::hide_console_window(&mut cmd);
        if let Ok(o) = cmd.output() {
            let err = String::from_utf8_lossy(&o.stderr);
            let serious = err
                .lines()
                .filter(|l| !l.trim().is_empty())
                .filter(|l| !l.contains("Last message repeated"))
                .count();
            let low = err.to_lowercase();
            if low.contains("ended prematurely") || low.contains("truncat") {
                return Err(tr("il file finisce prima del previsto (troncato)", "the file ends before expected (truncated)").to_string());
            }
            if !o.status.success() {
                return Err(trf!("la coda del file non si decodifica: {}", "the end of the file does not decode: {}", err.lines().next().unwrap_or("")));
            }
            if serious > 10 {
                return Err(trf!("{} errori di decodifica in coda al file", "{} decode errors at the end of the file", serious));
            }
        }
        desc.push(tr("coda decodificabile", "end of file decodes correctly").to_string());
    }
    Ok(desc.join(", "))
}

/// Misura la qualità dell'uscita rispetto al sorgente. Ritorna una descrizione (es.
/// "VMAF 95.2 (eccellente)") o `None` se non applicabile.
pub fn measure_quality(ffmpeg: &Path, out: &Path, job: &Job, src: &ProbeResult, check: QualityCheck) -> Option<String> {
    if check == QualityCheck::Off {
        return None;
    }
    let v_out = job.output.streams.iter().find(|s| s.kind == StreamKind::Video)?;
    if matches!(v_out.codec, crate::model::CodecConfig::Copy) {
        return Some(tr("video copiato senza ricodifica: identico al sorgente", "video copied without re-encoding: identical to the source").to_string());
    }
    let sv = src.stream_by_index(v_out.source_index)?;
    let (w, h) = (sv.width?, sv.height?);
    let use_vmaf = check == QualityCheck::Vmaf && crate::catalog::has_ffmpeg_filter("libvmaf");
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    // L'uscita torna alla risoluzione del sorgente; si misura un fotogramma ogni 5 per velocità.
    let metric = if use_vmaf {
        format!("libvmaf=n_subsample=5:n_threads={}", threads)
    } else {
        "ssim".to_string()
    };
    let graph = format!(
        "[0:v]scale={w}:{h}:flags=bicubic,format=yuv420p,setpts=PTS-STARTPTS[d];[1:v]format=yuv420p,setpts=PTS-STARTPTS[r];[d][r]{metric}"
    );
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-nostats", "-i"]).arg(out);
    if let Some(ss) = job.input.start_time {
        cmd.args(["-ss", &format!("{:.3}", ss)]);
    }
    if let Some(t) = job.input.duration {
        cmd.args(["-t", &format!("{:.3}", t)]);
    }
    cmd.arg("-i").arg(&job.input.path);
    cmd.args(["-lavfi", &graph, "-f", "null", "-"]);
    crate::hide_console_window(&mut cmd);
    let o = cmd.output().ok()?;
    let err = String::from_utf8_lossy(&o.stderr);
    if use_vmaf {
        let score = err
            .lines()
            .rev()
            .find_map(|l| l.split("VMAF score:").nth(1))
            .and_then(|v| v.trim().parse::<f64>().ok())?;
        let verdict = match score {
            s if s >= 93.0 => tr("indistinguibile dal sorgente", "indistinguishable from the source"),
            s if s >= 85.0 => tr("ottima", "excellent"),
            s if s >= 70.0 => tr("buona, differenze visibili a un occhio attento", "good, differences visible to a careful eye"),
            _ => tr("differenze evidenti", "clear differences"),
        };
        Some(format!("VMAF {:.1}/100 ({})", score, verdict))
    } else {
        let all = err
            .lines()
            .rev()
            .find_map(|l| l.split(" All:").nth(1))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<f64>().ok())?;
        let verdict = match all {
            s if s >= 0.98 => tr("indistinguibile dal sorgente", "indistinguishable from the source"),
            s if s >= 0.95 => tr("ottima", "excellent"),
            s if s >= 0.90 => tr("buona", "good"),
            _ => tr("differenze evidenti", "clear differences"),
        };
        let note = if check == QualityCheck::Vmaf { tr(" (libvmaf non disponibile: usato SSIM)", " (libvmaf not available: SSIM used)") } else { "" };
        Some(format!("SSIM {:.4} ({}){}", all, verdict, note))
    }
}
