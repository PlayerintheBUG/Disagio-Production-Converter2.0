//! Taratura automatica delle stime di dimensione: dopo ogni conversione riuscita si confronta
//! la dimensione reale con quella stimata e si aggiorna un fattore di correzione per encoder
//! (media mobile esponenziale), salvato tra una sessione e l'altra.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Calibration {
    /// encoder → (fattore reale/stimato, numero di campioni)
    pub factors: HashMap<String, (f64, u32)>,
}

static CACHE: Mutex<Option<Calibration>> = Mutex::new(None);

fn path() -> std::path::PathBuf {
    crate::storage::Storage::config_dir().join("calibration.json")
}

fn with<R>(f: impl FnOnce(&mut Calibration) -> R) -> R {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let loaded = std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        *guard = Some(loaded);
    }
    f(guard.as_mut().unwrap())
}

/// Fattore di correzione per l'encoder (1.0 se non ci sono ancora dati sufficienti).
pub fn factor(encoder: &str) -> f64 {
    with(|c| match c.factors.get(encoder) {
        Some((f, n)) if *n >= 2 => *f,
        _ => 1.0,
    })
}

/// Registra l'esito di una conversione. I casi anomali (file minuscoli, rapporti assurdi) si
/// scartano per non falsare la taratura.
pub fn record(encoder: &str, estimated_raw: u64, actual: u64) {
    if estimated_raw < 256 * 1024 || actual < 64 * 1024 {
        return;
    }
    let ratio = (actual as f64 / estimated_raw as f64).clamp(0.2, 5.0);
    let snapshot = with(|c| {
        let e = c.factors.entry(encoder.to_string()).or_insert((1.0, 0));
        // Media mobile: i primi campioni pesano di più, poi si stabilizza su ~10 lavori.
        let alpha = (1.0 / (e.1 as f64 + 1.0)).max(0.1);
        e.0 = (e.0 * (1.0 - alpha) + ratio * alpha).clamp(0.3, 3.0);
        e.1 = e.1.saturating_add(1);
        c.clone()
    });
    if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
        let _ = std::fs::create_dir_all(crate::storage::Storage::config_dir());
        let _ = std::fs::write(path(), json);
    }
}

/// Azzera la taratura.
pub fn reset() {
    with(|c| c.factors.clear());
    let _ = std::fs::remove_file(path());
}

/// Encoder video principale di un lavoro (quello che domina la dimensione), se ricodifica.
pub fn main_encoder(job: &crate::model::Job) -> Option<String> {
    use crate::model::{CodecConfig, StreamKind};
    let pick = |kind: StreamKind| {
        job.output.streams.iter().find_map(|s| match (&s.codec, s.kind == kind) {
            (CodecConfig::Encode { id, .. }, true) => Some(id.clone()),
            _ => None,
        })
    };
    pick(StreamKind::Video).or_else(|| pick(StreamKind::Audio))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_converges() {
        let enc = "test_encoder_calibration_xyz";
        with(|c| {
            c.factors.remove(enc);
        });
        assert_eq!(factor(enc), 1.0);
        for _ in 0..10 {
            with(|c| {
                let e = c.factors.entry(enc.to_string()).or_insert((1.0, 0));
                let alpha = (1.0 / (e.1 as f64 + 1.0)).max(0.1);
                e.0 = e.0 * (1.0 - alpha) + 1.5 * alpha;
                e.1 += 1;
            });
        }
        let f = factor(enc);
        assert!((f - 1.5).abs() < 0.05, "{}", f);
        with(|c| {
            c.factors.remove(enc);
        });
    }
}
