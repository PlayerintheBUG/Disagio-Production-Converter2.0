//! Testi in due lingue. L'italiano è la lingua di partenza e la versione inglese sta accanto,
//! così chi cambia una frase vede anche l'altra:
//!
//! ```
//! use ffgui_core::{i18n::tr, trf};
//! let titolo = tr("Unisci file", "Join files");
//! let esito = trf!("Uniti {} file", "Joined {} files", 3);
//! assert_eq!((titolo, esito.as_str()), ("Unisci file", "Uniti 3 file"));
//! ```
//!
//! I testi che arrivano da tabelle (codec TOML, formati, preset interni) restano in italiano
//! nei dati e si traducono quando si mostrano, con [`lookup`] e il dizionario `i18n_en.toml`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Sceglie la lingua di tutto il programma (italiano se `false`).
pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Il testo nella lingua scelta.
pub fn tr(it: &'static str, en: &'static str) -> &'static str {
    if is_english() {
        en
    } else {
        it
    }
}

/// Come `format!`, con il modello italiano e quello inglese. Se in inglese i valori vanno in
/// un altro ordine si usano gli indici: `trf!("{} di {}", "{1}: {0}", a, b)`.
#[macro_export]
macro_rules! trf {
    ($it:literal, $en:literal $(, $($arg:tt)*)?) => {
        if $crate::i18n::is_english() {
            format!($en $(, $($arg)*)?)
        } else {
            format!($it $(, $($arg)*)?)
        }
    };
}

/// Traduce un testo che arriva da una tabella. Se non è nel dizionario (per esempio in un
/// codec aggiunto dall'utente) resta com'è.
pub fn lookup(text: &str) -> &str {
    if !is_english() {
        return text;
    }
    dictionary().get(text).map(String::as_str).unwrap_or(text)
}

fn dictionary() -> &'static HashMap<String, String> {
    static DICTIONARY: OnceLock<HashMap<String, String>> = OnceLock::new();
    DICTIONARY.get_or_init(|| toml::from_str(include_str!("i18n_en.toml")).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::BatchProfile;

    /// Contiene parole italiane? (Sigle, nomi e numeri sono uguali nelle due lingue.)
    fn is_italian(text: &str) -> bool {
        const WORDS: &[&str] = &[
            "di", "del", "della", "dei", "il", "la", "le", "un", "una", "per", "con", "senza", "se", "solo", "sempre", "ogni", "tutti", "es",
            "alta", "altezza", "media", "bassa", "basso", "massima", "massimo", "lento", "veloce", "leggero", "piccolo", "grande", "voce",
            "formato", "profilo", "livello", "compressione", "controllo", "ottimizzazione", "immagine", "consigliato", "universale",
            "originale", "personalizzato", "stampa", "animato", "animazioni", "compatibile", "bilanciata", "distanza", "ripetizioni",
        ];
        text.contains(['à', 'è', 'é', 'ì', 'ò', 'ù'])
            || text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| WORDS.contains(&w))
    }

    /// Testi tra virgolette in un sorgente, con ciò che li precede (saltati commenti e test).
    fn string_literals(source: &str) -> Vec<(String, String)> {
        let code: String = source
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| format!("{}\n", l))
            .collect();
        let chars: Vec<char> = code.chars().collect();
        let (mut found, mut i) = (Vec::new(), 0);
        while i < chars.len() {
            match chars[i] {
                // carattere tra apici ('"', '\'')
                '\'' if chars.get(i + 2) == Some(&'\'') => i += 3,
                '\'' if chars.get(i + 1) == Some(&'\\') && chars.get(i + 3) == Some(&'\'') => i += 4,
                // commento a fine riga
                '/' if chars.get(i + 1) == Some(&'/') => {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '"' => {
                    let start = i + 1;
                    i = start;
                    while i < chars.len() && chars[i] != '"' {
                        i += if chars[i] == '\\' { 2 } else { 1 };
                    }
                    let before: String = chars[start.saturating_sub(200)..start - 1].iter().collect();
                    found.push((chars[start..i.min(chars.len())].iter().collect(), before.trim_end().to_string()));
                    i += 1;
                }
                _ => i += 1,
            }
        }
        found
    }

    /// Una frase italiana con un accento, scritta nel codice senza la versione inglese,
    /// resterebbe in italiano anche per chi usa il programma in inglese.
    #[test]
    fn accented_texts_have_an_english_version() {
        let all: HashMap<String, String> = toml::from_str(include_str!("i18n_en.toml")).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut missing = Vec::new();
        for file in walkdir::WalkDir::new(root.join("core/src")).into_iter().chain(walkdir::WalkDir::new(root.join("gui/src"))) {
            let file = file.unwrap();
            let path = file.path();
            let name = path.file_name().unwrap().to_string_lossy();
            // ffcli è uno strumento di sviluppo; gui/ui/i18n.rs è il dizionario a chiavi
            if !name.ends_with(".rs") || name == "ffcli.rs" || path.ends_with("ui/i18n.rs") || path.ends_with("src/i18n.rs") {
                continue;
            }
            for (text, before) in string_literals(&std::fs::read_to_string(path).unwrap()) {
                let accented = text.contains(['à', 'è', 'é', 'ì', 'ò', 'ù', '«']);
                let translated = before.ends_with("tr(") || before.ends_with("trf!(") || all.contains_key(&text);
                if accented && !translated {
                    missing.push(format!("{}: {}", path.display(), text));
                }
            }
        }
        assert!(missing.is_empty(), "senza versione inglese (usa tr o trf!):\n{}", missing.join("\n"));
    }

    #[test]
    fn dictionary_is_valid_and_complete() {
        let all: HashMap<String, String> = toml::from_str(include_str!("i18n_en.toml")).expect("dizionario non valido");
        let mut texts: Vec<String> = Vec::new();
        for (_, toml) in crate::builtin_codecs::BUILTIN_CODECS {
            let c = crate::catalog::CodecDef::from_toml_str(toml).unwrap();
            texts.push(c.label.clone());
            texts.extend(c.presets.iter().map(|p| p.label.clone()));
            for p in &c.params {
                texts.push(p.label.clone());
                texts.extend(p.hint.clone());
            }
            texts.extend(c.rules.iter().filter_map(|r| r.then.warn.clone()));
        }
        texts.extend(BatchProfile::AUDIO_FORMATS.iter().chain(BatchProfile::IMAGE_FORMATS).map(|f| f.2.to_string()));
        texts.extend(["Originale", "Personalizzato", "1080p (altezza 1080)"].map(String::from));
        let missing: std::collections::BTreeSet<_> =
            texts.into_iter().filter(|t| is_italian(t) && !all.contains_key(t)).collect();
        assert!(missing.is_empty(), "da tradurre in i18n_en.toml:\n{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
        let untranslated: Vec<_> = all.values().filter(|v| is_italian(v)).collect();
        assert!(untranslated.is_empty(), "restano in italiano: {:?}", untranslated);
    }
}
