//! File di lavoro nella cartella cache: audio estratto per Whisper, sottotitoli provvisori,
//! elenchi dei file da unire. Si cancellano appena non servono più; all'avvio si tolgono
//! quelli rimasti da lavori falliti o da chiusure improvvise.

use crate::storage::Storage;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Prefisso del nome e giorni per cui un file dimenticato può restare. Una trascrizione può
/// essere costata ore: se l'ultimo passaggio è fallito la si lascia un po' di più.
const KINDS: &[(&str, u64)] = &[("sub_audio_", 1), ("sub_burn_safe", 1), ("concat_", 1), ("sub_transcribed_", 7)];

fn days_to_keep(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    KINDS.iter().find(|(prefix, _)| name.starts_with(prefix)).map(|(_, days)| *days)
}

/// Percorso nuovo nella cache: `prefix` deve essere uno di quelli noti.
pub fn new_path(prefix: &str, ext: &str) -> PathBuf {
    debug_assert!(days_to_keep(Path::new(prefix)).is_some(), "prefisso sconosciuto: {}", prefix);
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    Storage::cache_dir().join(format!("{}{}_{}.{}", prefix, std::process::id(), id, ext))
}

/// Cancella un file di lavoro che non serve più. Qualsiasi altro file non viene toccato.
pub fn discard(path: &Path) {
    discard_in(&Storage::cache_dir(), path);
}

fn discard_in(cache: &Path, path: &Path) {
    if path.parent() == Some(cache) && days_to_keep(path).is_some() {
        let _ = std::fs::remove_file(path);
    }
}

/// Toglie i file di lavoro dimenticati. Ritorna quanti byte ha liberato.
pub fn clean_leftovers() -> u64 {
    clean_leftovers_in(&Storage::cache_dir(), SystemTime::now())
}

fn clean_leftovers_in(cache: &Path, now: SystemTime) -> u64 {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return 0;
    };
    let mut freed = 0;
    for path in entries.flatten().map(|e| e.path()) {
        let (Some(days), Ok(meta)) = (days_to_keep(&path), std::fs::symlink_metadata(&path)) else {
            continue;
        };
        let age = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).unwrap_or_default();
        if meta.is_file() && age > Duration::from_secs(days * 24 * 3600) && std::fs::remove_file(&path).is_ok() {
            freed += meta.len();
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_old_files_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["sub_audio_1.wav", "sub_transcribed_1.srt", "concat_1.txt", "calibrazione.json", "film.wav"] {
            std::fs::write(dir.path().join(name), b"1234").unwrap();
        }
        let left = || {
            let mut v: Vec<String> =
                std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };
        let days = |n: u64| SystemTime::now() + Duration::from_secs(n * 24 * 3600 + 60);
        assert_eq!(clean_leftovers_in(dir.path(), SystemTime::now()), 0, "un lavoro in corso non si tocca");
        assert_eq!(clean_leftovers_in(dir.path(), days(2)), 8);
        assert_eq!(left(), ["calibrazione.json", "film.wav", "sub_transcribed_1.srt"]);
        clean_leftovers_in(dir.path(), days(8));
        assert_eq!(left(), ["calibrazione.json", "film.wav"]);
    }

    #[test]
    fn discard_never_touches_user_files() {
        let (cache, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ours = cache.path().join("sub_audio_1.wav");
        let same_name = elsewhere.path().join("sub_audio_1.wav");
        let other = cache.path().join("sottotitoli.srt");
        for f in [&ours, &same_name, &other] {
            std::fs::write(f, b"x").unwrap();
            discard_in(cache.path(), f);
        }
        assert!(!ours.exists() && same_name.exists() && other.exists());
    }
}
