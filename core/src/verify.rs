//! Controlli dopo la conversione: integrità del file (durata, tracce, coda decodificabile) e
//! misura opzionale della qualità rispetto al sorgente (VMAF se disponibile, altrimenti SSIM).

use crate::model::{Job, StreamKind};
use crate::probe::ProbeResult;
use std::path::Path;
use std::process::Command;

/// Prefisso del motivo di errore quando la verifica fallisce: il file resta come `.part`.
pub const VERIFY_FAIL_PREFIX: &str = "Verifica non superata: ";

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
    let d = src.duration_s?;
    let start = job.input.start_time.unwrap_or(0.0);
    let avail = (d - start).max(0.0);
    Some(job.input.duration.map(|t| t.min(avail)).unwrap_or(avail))
}

/// Verifica che il file prodotto sia integro. `Ok` con una descrizione, `Err` con il motivo.
pub fn verify_output(ffmpeg: &Path, ffprobe: &Path, out: &Path, job: &Job, src: &ProbeResult) -> Result<String, String> {
    let meta = std::fs::metadata(out).map_err(|e| format!("file di uscita mancante ({})", e))?;
    if meta.len() == 0 {
        return Err("file di uscita vuoto".to_string());
    }
    let probe = crate::probe::probe_file_with_program(ffprobe, out).map_err(|e| format!("file non leggibile: {}", e))?;

    // Tracce: almeno quelle video/audio pianificate (le copertine non contano).
    let planned = |k: StreamKind| job.output.streams.iter().filter(|s| s.kind == k).count();
    let have_v = probe.streams.iter().filter(|s| s.kind == StreamKind::Video).count();
    let have_a = probe.streams.iter().filter(|s| s.kind == StreamKind::Audio).count();
    let want_v = planned(StreamKind::Video);
    let want_a = planned(StreamKind::Audio);
    if have_v < want_v || have_a < want_a {
        return Err(format!(
            "tracce mancanti (video {}/{}, audio {}/{})",
            have_v, want_v, have_a, want_a
        ));
    }

    let image_out = job.output.streams.iter().any(|s| s.kind == StreamKind::Image);
    let mut desc = vec![format!("{} tracce video, {} audio", have_v, have_a)];
    if !image_out {
        if let (Some(exp), Some(got)) = (expected_duration(job, src), probe.duration_s) {
            if exp > 1.0 {
                let tol = (exp * 0.02).max(1.0);
                if (got - exp).abs() > tol {
                    return Err(format!("durata {:.1} s invece di {:.1} s (file troncato?)", got, exp));
                }
                desc.push(format!("durata {:.1} s corretta", got));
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
                return Err("il file finisce prima del previsto (troncato)".to_string());
            }
            if !o.status.success() {
                return Err(format!("la coda del file non si decodifica: {}", err.lines().next().unwrap_or("")));
            }
            if serious > 10 {
                return Err(format!("{} errori di decodifica in coda al file", serious));
            }
        }
        desc.push("coda decodificabile".to_string());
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
        return Some("video copiato senza ricodifica: identico al sorgente".to_string());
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
            s if s >= 93.0 => "indistinguibile dal sorgente",
            s if s >= 85.0 => "ottima",
            s if s >= 70.0 => "buona, differenze visibili a un occhio attento",
            _ => "differenze evidenti",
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
            s if s >= 0.98 => "indistinguibile dal sorgente",
            s if s >= 0.95 => "ottima",
            s if s >= 0.90 => "buona",
            _ => "differenze evidenti",
        };
        let note = if check == QualityCheck::Vmaf { " (libvmaf non disponibile: usato SSIM)" } else { "" };
        Some(format!("SSIM {:.4} ({}){}", all, verdict, note))
    }
}
