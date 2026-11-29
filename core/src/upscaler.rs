//! Motore di upscaling **Video2X** (opzionale).
//!
//! Video2X (<https://github.com/K4yt3x/video2x>) è un upscaler AI nativo per
//! Linux/Windows che non richiede Proton né l'ecosistema NVIDIA/Veyra. Questo
//! modulo esegue semplicemente il binario `video2x` come processo esterno e
//! ne inoltra l'output alla GUI.
//!
//! Video2X è **opzionale**: se il binario non è installato la funzione
//! [`start_video2x`] restituisce un errore descrittivo e il resto
//! dell'applicazione continua a funzionare normalmente con solo FFmpeg.

use std::path::{Path, PathBuf};

use crate::runner::{ProcessController, ProgressParser, Runner};

/// Parametri per un'elaborazione Video2X.
#[derive(Debug, Clone)]
pub struct Video2xParams {
    /// Percorso del binario `video2x` (o solo "video2x" se nel PATH).
    pub binary: String,
    /// Video di ingresso.
    pub input: PathBuf,
    /// Video di uscita.
    pub output: PathBuf,
    /// Processore/upscaler del file YAML di Video2X (es. "realesrgan",
    /// "realcugan", "libplacebo"). `None` = lasciare il default.
    pub processor: Option<String>,
    /// Fattore di scala (2 = raddoppia la risoluzione). `None` = default.
    pub scale: Option<u32>,
    /// Argomenti extra passati al binario così come sono.
    pub extra_args: Vec<String>,
}

impl Default for Video2xParams {
    fn default() -> Self {
        Self {
            binary: "video2x".to_string(),
            input: PathBuf::new(),
            output: PathBuf::new(),
            processor: None,
            scale: None,
            extra_args: Vec::new(),
        }
    }
}

/// Verifica se il binario Video2X è disponibile ed eseguibile.
pub fn video2x_available(binary: &str) -> bool {
    if binary.trim().is_empty() {
        return false;
    }
    let p = Path::new(binary);
    if p.is_absolute() || p.components().count() > 1 {
        // Percorso con directory (anche relativo, es. "./video2x" o
        // "bin/video2x"): risolto rispetto al CWD, non nel PATH.
        p.is_file()
    } else {
        // Solo nome: cerchiamo il primo componente nel PATH.
        if let Ok(path_var) = std::env::var("PATH") {
            std::env::split_paths(&path_var)
                .map(|dir| dir.join(p))
                .any(|cand| cand.is_file())
        } else {
            false
        }
    }
}

/// Costruisce la riga di comando video2x (visibile in GUI prima dell'avvio).
pub fn build_video2x_args(params: &Video2xParams) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    args.push("-i".into());
    args.push(params.input.to_string_lossy().into_owned());
    args.push("-o".into());
    args.push(params.output.to_string_lossy().into_owned());
    if let Some(proc_name) = &params.processor {
        if !proc_name.trim().is_empty() {
            args.push("-p".into());
            args.push(proc_name.clone());
        }
    }
    if let Some(scale) = params.scale {
        if scale > 1 {
            args.push("-s".into());
            args.push(scale.to_string());
        }
    }
    args.extend(params.extra_args.iter().cloned());
    args
}

/// Messaggio d'aiuto quando Video2X non è installato.
pub fn not_found_message(binary: &str) -> String {
    format!(
        "Video2X non trovato (cercato: \"{}\"). È un componente OPZIONALE: \
il programma funziona anche senza. Per usarlo, installa video2x \
(https://github.com/K4yt3x/video2x) e indica il percorso nelle impostazioni \
della sezione Upscaling.",
        binary
    )
}

/// Avvia video2x e restituisce controller + ricevitore eventi.
/// Gli eventi usano lo stesso protocollo del runner generico:
/// `Log`, `Progress` (percento), `Finished`, `Failed`.
pub fn start_video2x(
    params: &Video2xParams,
) -> Result<(ProcessController, std::sync::mpsc::Receiver<crate::runner::Event>), String> {
    if !video2x_available(&params.binary) {
        return Err(not_found_message(&params.binary));
    }
    if !params.input.is_file() {
        return Err(format!("file di input non trovato: {}", params.input.display()));
    }
    // Stessa regola del resto del progetto (validate.rs): l'output non può
    // coincidere con il sorgente — video2x troncherebbe l'input.
    if crate::validate::paths_refer_to_same_file(&params.input, &params.output) {
        return Err(
            "Il file di uscita coincide con il sorgente: l'upscaling sovrascriverebbe \
             il video originale in modo irreversibile. Scegli un file di uscita diverso."
                .into(),
        );
    }
    let args = build_video2x_args(params);
    Runner::start_process(&params.binary, &args, None, ProgressParser::Percent)
        .map_err(|e| format!("avvio video2x: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_video2x_args() {
        let params = Video2xParams {
            binary: "video2x".into(),
            input: PathBuf::from("/tmp/in.mp4"),
            output: PathBuf::from("/tmp/out.mp4"),
            processor: Some("realesrgan".into()),
            scale: Some(2),
            extra_args: vec!["--verbose".into()],
        };
        let args = build_video2x_args(&params);
        assert_eq!(
            args,
            vec![
                "-i", "/tmp/in.mp4", "-o", "/tmp/out.mp4", "-p", "realesrgan", "-s", "2", "--verbose"
            ]
        );
    }

    #[test]
    fn test_build_video2x_args_omissions() {
        // processor assente → niente -p; scale assente o <=1 → niente -s
        let params = Video2xParams {
            binary: "video2x".into(),
            input: PathBuf::from("/tmp/in.mp4"),
            output: PathBuf::from("/tmp/out.mp4"),
            processor: None,
            scale: None,
            extra_args: vec![],
        };
        assert_eq!(build_video2x_args(&params), vec!["-i", "/tmp/in.mp4", "-o", "/tmp/out.mp4"]);

        let params = Video2xParams { scale: Some(1), ..params };
        assert_eq!(build_video2x_args(&params), vec!["-i", "/tmp/in.mp4", "-o", "/tmp/out.mp4"]);
    }

    #[test]
    fn test_video2x_available() {
        assert!(!video2x_available(""));
        assert!(!video2x_available("/percorso/inesistente/video2x"));
        // percorso relativo con separatore: risolto rispetto al CWD, non nel PATH
        assert!(!video2x_available("./binario_che_non_esiste"));
    }
}
