//! Nomi dei file di uscita: il programma non scrive mai sopra un file che c'è già,
//! se non gli è stato chiesto.

use std::path::{Path, PathBuf};

/// Quanti numeri di una serie si controllano: il programma ne scrive al massimo 50.
const SERIES_LENGTH: u32 = 100;

/// C'è già un file con questo nome? Una serie numerata (`foto_%03d.jpg`) è occupata se ne
/// esiste anche un solo numero: il primo potrebbe essere stato cancellato, gli altri no.
pub fn exists(path: &Path) -> bool {
    match path.to_string_lossy().split_once("%03d") {
        Some((before, after)) => (1..=SERIES_LENGTH).any(|n| Path::new(&format!("{}{:03}{}", before, n, after)).exists()),
        None => path.exists(),
    }
}

/// `path` se è libero, altrimenti lo stesso nome con « (2)», « (3)»…
/// `taken` dice se un nome è occupato: su disco, oppure da un altro lavoro in coda.
pub fn free_path(path: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    if !taken(path) {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (base, count) = split_counter(&stem);
    let name = |n: u32| match path.extension() {
        Some(ext) => format!("{} ({}).{}", base, n, ext.to_string_lossy()),
        None => format!("{} ({})", base, n),
    };
    (count + 1..=u32::MAX)
        .map(|n| path.with_file_name(name(n)))
        .find(|p| !taken(p))
        .unwrap_or_else(|| path.to_path_buf())
}

/// `film (2)` → (`film`, 2). Un anno tra parentesi (`Film (1982)`) fa parte del titolo.
fn split_counter(stem: &str) -> (&str, u32) {
    let counter = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" ("));
    match counter {
        Some((base, n)) if n.len() <= 3 && !base.is_empty() => match n.parse::<u32>() {
            Ok(n) if n >= 2 => (base, n),
            _ => (stem, 1),
        },
        _ => (stem, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_path_never_returns_a_taken_name() {
        let free = |name: &str, taken: &[&str]| {
            free_path(&Path::new("/v").join(name), |p| taken.iter().any(|t| p == Path::new("/v").join(t)))
                .strip_prefix("/v")
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(free("film.mkv", &[]), "film.mkv");
        assert_eq!(free("film.mkv", &["film.mkv"]), "film (2).mkv");
        assert_eq!(free("film.mkv", &["film.mkv", "film (2).mkv"]), "film (3).mkv");
        // non si accumulano i contatori
        assert_eq!(free("film (2).mkv", &["film (2).mkv"]), "film (3).mkv");
        // un anno non è un contatore
        assert_eq!(free("Film (1982).mkv", &["Film (1982).mkv"]), "Film (1982) (2).mkv");
        assert_eq!(free("senza_estensione", &["senza_estensione"]), "senza_estensione (2)");
        assert_eq!(free("foto.tar.gz", &["foto.tar.gz"]), "foto.tar (2).gz");
    }

    #[test]
    fn free_path_does_not_give_up() {
        // Con moltissimi nomi occupati non deve mai tornare a quello di partenza
        let first_free = 25_000;
        let taken = |p: &Path| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let n = name.strip_prefix("a (").and_then(|s| s.strip_suffix(").mkv")).and_then(|s| s.parse::<u32>().ok());
            n.is_none_or(|n| n < first_free)
        };
        assert_eq!(free_path(Path::new("a.mkv"), taken), Path::new("a (25000).mkv"));
    }

    #[test]
    fn numbered_series_check_every_file() {
        let dir = tempfile::tempdir().unwrap();
        let series = dir.path().join("film_%03d.jpg");
        assert!(!exists(&series));
        // la prima miniatura è stata cancellata, ma le altre ci sono ancora
        std::fs::write(dir.path().join("film_002.jpg"), b"x").unwrap();
        assert!(exists(&series));
        assert_eq!(free_path(&series, exists), dir.path().join("film_%03d (2).jpg"));
    }
}
