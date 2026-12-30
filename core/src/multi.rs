//! Selezione multipla di video per l'upscaling in coda: cartelle e file,
//! con riconoscimento dei risultati già prodotti dal programma.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::batch::VIDEO_EXTS;
use crate::i18n::tr;
use crate::probe::{probe_file_with_program, ProbeResult};

/// Cosa si sta selezionando: video da ingrandire o sottotitoli da trascrivere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiKind {
    Upscale,
    Subtitles,
}

/// Dove prendere i file: una cartella (con sottocartelle) o un elenco di file.
#[derive(Debug, Clone)]
pub enum Selection {
    Files(Vec<PathBuf>),
    Folder(PathBuf),
}

/// Esito della selezione: i file leggibili, quelli saltati perché già
/// risultati del programma e quelli illeggibili.
#[derive(Debug, Default)]
pub struct MultiSelection {
    pub files: Vec<(PathBuf, ProbeResult)>,
    pub skipped: usize,
    pub unreadable: Vec<(PathBuf, String)>,
}

/// `true` se il nome è un file temporaneo del programma
/// (`<nome>.part.<ext>` oppure `<nome>.partial`).
fn is_temp_file(name: &str) -> bool {
    name.contains(".part.") || name.ends_with(".partial")
}

/// Nome senza estensione e senza eventuale contatore finale " (2)".
fn base_stem(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        Some((base, n)) if n.len() <= 3 && !base.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => base.to_string(),
        _ => stem,
    }
}

/// Riconosce i nomi dei risultati già prodotti dal programma.
/// `stem` è il nome senza estensione e senza contatore " (2)".
/// `siblings` elenca i nomi senza estensione dei video nella stessa cartella.
pub fn is_result_stem(stem: &str, kind: MultiKind, siblings: &[&str]) -> bool {
    match kind {
        MultiKind::Upscale => {
            // _x2 _x3 _x4 e la rifinitura a 1×: sempre risultati.
            for suffix in ["_x2", "_x3", "_x4", "_rifinito", "_refined"] {
                if let Some(base) = stem.strip_suffix(suffix) {
                    return !base.is_empty();
                }
            }
            // _<n>xfps: sempre risultati (RIFE).
            if let Some((base, mult)) = stem.rsplit_once('_') {
                if let Some(fps) = mult.strip_suffix("xfps") {
                    return !base.is_empty() && !fps.is_empty() && fps.chars().all(|c| c.is_ascii_digit());
                }
            }
            // _<n>p (es. film_1080p): solo se nella stessa cartella c'è il
            // video senza suffisso, perché è un nome comune anche per gli originali.
            if let Some((base, p)) = stem.rsplit_once('_') {
                if let Some(num) = p.strip_suffix('p') {
                    if !base.is_empty() && !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                        return siblings.contains(&base);
                    }
                }
            }
            false
        }
        MultiKind::Subtitles => {
            // _sub: solo se nella stessa cartella c'è il video senza suffisso.
            if let Some(base) = stem.strip_suffix("_sub") {
                return !base.is_empty() && siblings.contains(&base);
            }
            false
        }
    }
}

/// Seleziona i video da elaborare: scansione della cartella o elenco di file,
/// poi ffprobe su ognuno. Nei file scelti a mano non si salta niente; nella
/// cartella si saltano i file temporanei e i risultati già prodotti.
pub fn select(ffprobe: &Path, what: &Selection, kind: MultiKind) -> MultiSelection {
    let mut out = MultiSelection::default();
    let folder_mode = matches!(what, Selection::Folder(_));
    let candidates: Vec<PathBuf> = match what {
        Selection::Files(files) => files.clone(),
        Selection::Folder(root) => {
            let walker = WalkDir::new(root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        return true; // la radice scelta va sempre letta
                    }
                    let name = e.file_name().to_string_lossy();
                    !(name.starts_with('.') && name.len() > 1)
                });
            let mut paths = Vec::new();
            for entry in walker.flatten() {
                if !entry.file_type().is_file() {
                    continue;
                }
                let p = entry.path().to_path_buf();
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if VIDEO_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
                    paths.push(p);
                }
            }
            paths.sort();
            paths
        }
    };

    // Per riconoscere i risultati serve l'elenco dei video di ogni cartella.
    let mut by_dir: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for p in &candidates {
        if let (Some(dir), Some(stem)) = (p.parent(), p.file_stem()) {
            by_dir.entry(dir.to_path_buf()).or_default().push(stem.to_string_lossy().into_owned());
        }
    }

    for path in candidates {
        if folder_mode {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if is_temp_file(&name) {
                out.skipped += 1;
                continue;
            }
            let stem = base_stem(&path);
            let siblings: Vec<&str> = by_dir
                .get(path.parent().unwrap_or(Path::new(".")))
                .map(|v| v.iter().map(|s| s.as_str()).collect())
                .unwrap_or_default();
            if is_result_stem(&stem, kind, &siblings) {
                out.skipped += 1;
                continue;
            }
        }
        match probe_file_with_program(ffprobe, &path) {
            Ok(probe) => {
                let has_video = probe.video_streams().iter().any(|s| !s.is_attached_pic);
                if has_video {
                    out.files.push((path, probe));
                } else {
                    out.unreadable.push((path, tr("nessuna traccia video", "no video track").to_string()));
                }
            }
            Err(e) => out.unreadable.push((path, e.message())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_result_stem_upscale() {
        let no_siblings: &[&str] = &[];
        // _x2 _x3 _x4: sempre risultati.
        assert!(is_result_stem("film_x2", MultiKind::Upscale, no_siblings));
        assert!(is_result_stem("film_x3", MultiKind::Upscale, no_siblings));
        assert!(is_result_stem("film_x4", MultiKind::Upscale, no_siblings));
        assert!(is_result_stem("film_rifinito", MultiKind::Upscale, no_siblings));
        assert!(is_result_stem("film_refined", MultiKind::Upscale, no_siblings));
        // _<n>xfps: sempre risultati.
        assert!(is_result_stem("film_2xfps", MultiKind::Upscale, no_siblings));
        assert!(is_result_stem("film_3xfps", MultiKind::Upscale, no_siblings));
        // nomi normali: non risultati.
        assert!(!is_result_stem("film", MultiKind::Upscale, no_siblings));
        assert!(!is_result_stem("film_x5", MultiKind::Upscale, no_siblings));
        assert!(!is_result_stem("film_hd", MultiKind::Upscale, no_siblings));
    }

    #[test]
    fn test_is_result_stem_1080p_needs_original() {
        // film_1080p SENZA il video "film" nella stessa cartella: non è un risultato.
        assert!(!is_result_stem("film_1080p", MultiKind::Upscale, &[]));
        // Con il video "film" presente: è un risultato.
        assert!(is_result_stem("film_1080p", MultiKind::Upscale, &["film"]));
        // Un altro nome con "p" ma senza numero: non è un risultato.
        assert!(!is_result_stem("film_hd", MultiKind::Upscale, &["film"]));
    }

    #[test]
    fn test_is_result_stem_subtitles() {
        // _sub senza il video originale: non è un risultato.
        assert!(!is_result_stem("film_sub", MultiKind::Subtitles, &[]));
        // Con il video "film" presente: è un risultato.
        assert!(is_result_stem("film_sub", MultiKind::Subtitles, &["film"]));
        // Per l'upscaling _sub non conta.
        assert!(!is_result_stem("film_sub", MultiKind::Upscale, &["film"]));
    }

    #[test]
    fn test_base_stem_strips_counter() {
        assert_eq!(base_stem(Path::new("film_x2.mkv")), "film_x2");
        assert_eq!(base_stem(Path::new("film_x2 (2).mkv")), "film_x2");
        assert_eq!(base_stem(Path::new("film_x2 (10).mkv")), "film_x2");
        // Un anno tra parentesi non è un contatore.
        assert_eq!(base_stem(Path::new("Film (1982).mkv")), "Film (1982)");
    }

    #[test]
    fn test_select_folder_scans_and_skips() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Video "finti": ffprobe non li legge, finiscono tra gli unreadable.
        std::fs::write(root.join("film.mkv"), b"not a video").unwrap();
        std::fs::write(root.join("film_x2.mkv"), b"not a video").unwrap(); // risultato: saltato
        std::fs::write(root.join("film_1080p.mkv"), b"not a video").unwrap(); // risultato: saltato (c'è film)
        std::fs::write(root.join("clip_720p.mkv"), b"not a video").unwrap(); // senza clip: NON saltato
        std::fs::write(root.join(".hidden.mkv"), b"hidden").unwrap(); // nascosto: saltato
        std::fs::write(root.join("film.part.mkv"), b"temp").unwrap(); // temporaneo: saltato
        std::fs::write(root.join("note.txt"), b"text").unwrap(); // estensione non video
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("altro.avi"), b"not a video").unwrap();
        let hidden_dir = root.join(".segreta");
        std::fs::create_dir(&hidden_dir).unwrap();
        std::fs::write(hidden_dir.join("nascosto.mkv"), b"hidden").unwrap();

        let result = select(Path::new("ffprobe"), &Selection::Folder(root.to_path_buf()), MultiKind::Upscale);
        // film_x2, film_1080p, .hidden, film.part: saltati come risultati/temporanei/nascondi.
        // .segreta/nascosto.mkv: nella cartella nascosta, non scanned.
        assert_eq!(result.skipped, 3, "skipped: {}", result.skipped);
        // I file finti finiscono tra gli unreadable (ffprobe non li legge).
        let names: Vec<String> = result.unreadable.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(names.contains(&"film.mkv".to_string()), "{:?}", names);
        assert!(names.contains(&"clip_720p.mkv".to_string()), "{:?}", names);
        assert!(names.contains(&"altro.avi".to_string()), "{:?}", names);
        assert!(!names.contains(&"film_x2.mkv".to_string()), "{:?}", names);
        assert!(!names.contains(&"film_1080p.mkv".to_string()), "{:?}", names);
        assert!(!names.contains(&"film.part.mkv".to_string()), "{:?}", names);
        assert!(!names.contains(&".hidden.mkv".to_string()), "{:?}", names);
        assert!(!names.contains(&"nascosto.mkv".to_string()), "{:?}", names);
        assert!(result.files.is_empty(), "nessun video reale: {:?}", result.files.len());
    }

    #[test]
    fn test_select_files_takes_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("film.mkv"), b"not a video").unwrap();
        std::fs::write(root.join("film_x2.mkv"), b"not a video").unwrap();
        let files = vec![root.join("film.mkv"), root.join("film_x2.mkv")];
        let result = select(Path::new("ffprobe"), &Selection::Files(files), MultiKind::Upscale);
        // Senza saltare nulla: entrambi finiscono tra gli unreadable (file finti).
        assert_eq!(result.skipped, 0);
        assert_eq!(result.unreadable.len(), 2);
        assert!(result.files.is_empty());
    }
}
