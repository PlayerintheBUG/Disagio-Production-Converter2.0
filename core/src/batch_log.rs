//! File di log e di informazioni del batch: per ogni file convertito, cosa è stato fatto e con
//! quali parametri. Le scritture sono in append (un blocco per chiamata), quindi più lavori in
//! parallelo possono scrivere sugli stessi file.

use std::io::Write;
use std::path::{Path, PathBuf};
use crate::trf;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BatchLog {
    pub log_path: PathBuf,
    pub info_path: PathBuf,
}

/// Esito di un file del batch, da scrivere nel file di informazioni.
#[derive(Debug, Clone, Default)]
pub struct FileRecord {
    pub input: PathBuf,
    pub output: PathBuf,
    pub ok: bool,
    pub status: String,
    pub command: String,
    pub details: Vec<String>,
    pub warnings: Vec<String>,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub estimated_bytes: Option<u64>,
    pub duration_s: Option<f64>,
    pub elapsed_s: f64,
    pub verification: Option<String>,
    pub quality_score: Option<String>,
}

pub fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn human_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

fn hms(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Cartella comune a tutti i percorsi (per mettere i log nella radice della destinazione).
pub fn common_dir<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Option<PathBuf> {
    let mut common: Option<PathBuf> = None;
    for p in paths {
        let dir = p.parent()?.to_path_buf();
        common = Some(match common {
            None => dir,
            Some(c) => {
                let mut acc = PathBuf::new();
                for (a, b) in c.components().zip(dir.components()) {
                    if a != b {
                        break;
                    }
                    acc.push(a.as_os_str());
                }
                acc
            }
        });
    }
    common.filter(|c| !c.as_os_str().is_empty())
}

impl BatchLog {
    /// Crea i due file nella cartella indicata: `ffgui_batch_<data>.log` e `..._info.txt`.
    pub fn create(dir: &Path, total_files: usize) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
        let log = Self {
            log_path: dir.join(format!("ffgui_batch_{}.log", stamp)),
            info_path: dir.join(format!("ffgui_batch_{}_info.txt", stamp)),
        };
        let head = trf!(
            "ffgui {} — batch avviato il {} ({} file)\n",
            "ffgui {} — batch started on {} ({} files)\n",
            env!("CARGO_PKG_VERSION"),
            now_string(),
            total_files
        );
        std::fs::write(&log.log_path, &head)?;
        std::fs::write(
            &log.info_path,
            trf!("{}Per ogni file: cosa è stato fatto e con quali parametri.\n\n", "{}For each file: what was done and with which parameters.\n\n", head),
        )?;
        Ok(log)
    }

    fn append(path: &Path, text: &str) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(text.as_bytes());
        }
    }

    /// Riga di log con orario.
    pub fn log(&self, line: &str) {
        let t = chrono::Local::now().format("%H:%M:%S");
        let mut block = String::new();
        for l in line.lines() {
            block.push_str(&format!("[{}] {}\n", t, l));
        }
        Self::append(&self.log_path, &block);
    }

    /// Blocco di informazioni per un file.
    pub fn record(&self, r: &FileRecord) {
        let mut b = String::new();
        b.push_str(&format!("=== {} ===\n", r.input.display()));
        b.push_str(&trf!("Esito:      {}\n", "Result:     {}\n", r.status));
        b.push_str(&trf!("Uscita:     {}\n", "Output:     {}\n", r.output.display()));
        if let Some(d) = r.duration_s {
            b.push_str(&trf!("Durata:     {}\n", "Duration:   {}\n", hms(d)));
        }
        let ratio = if r.input_bytes > 0 && r.output_bytes > 0 {
            format!(" ({:+.0}%)", (r.output_bytes as f64 / r.input_bytes as f64 - 1.0) * 100.0)
        } else {
            String::new()
        };
        b.push_str(&trf!(
            "Dimensione: {} → {}{}\n",
            "Size:       {} → {}{}\n",
            human_bytes(r.input_bytes),
            if r.ok { human_bytes(r.output_bytes) } else { "-".to_string() },
            if r.ok { ratio } else { String::new() }
        ));
        if let Some(e) = r.estimated_bytes {
            b.push_str(&trf!("Stima era:  {}\n", "Estimated:  {}\n", human_bytes(e)));
        }
        b.push_str(&trf!("Tempo:      {}\n", "Time:       {}\n", hms(r.elapsed_s)));
        for d in &r.details {
            b.push_str(&trf!("Parametri:  {}\n", "Parameters: {}\n", d));
        }
        for w in &r.warnings {
            b.push_str(&trf!("Avviso:     {}\n", "Warning:    {}\n", w));
        }
        if let Some(v) = &r.verification {
            b.push_str(&trf!("Verifica:   {}\n", "Check:      {}\n", v));
        }
        if let Some(q) = &r.quality_score {
            b.push_str(&trf!("Qualità:    {}\n", "Quality:    {}\n", q));
        }
        if !r.command.is_empty() {
            b.push_str(&trf!("Comando:    {}\n", "Command:    {}\n", r.command));
        }
        b.push('\n');
        Self::append(&self.info_path, &b);
    }
}

/// Riga di statistiche di ffmpeg (frame=... time=...), da non scrivere nel log.
pub fn is_ffmpeg_stats_line(line: &str) -> bool {
    (line.contains("frame=") || line.contains("size=")) && line.contains("time=")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_log_and_info() {
        let dir = tempfile::tempdir().unwrap();
        let log = BatchLog::create(dir.path(), 1).unwrap();
        log.log("prima riga");
        log.record(&FileRecord {
            input: "/a/in.mkv".into(),
            output: "/b/out.mp4".into(),
            ok: true,
            status: "OK".into(),
            details: vec!["Video → AUTO CRF 23".into()],
            input_bytes: 10_000_000,
            output_bytes: 5_000_000,
            ..Default::default()
        });
        let info = std::fs::read_to_string(&log.info_path).unwrap();
        assert!(info.contains("in.mkv") && info.contains("AUTO CRF 23") && info.contains("-50%"));
        assert!(std::fs::read_to_string(&log.log_path).unwrap().contains("prima riga"));
    }

    #[test]
    fn common_dir_works() {
        let a = PathBuf::from("/x/out/a/1.mp4");
        let b = PathBuf::from("/x/out/b/2.mp4");
        assert_eq!(common_dir([a.as_path(), b.as_path()]), Some(PathBuf::from("/x/out")));
    }
}
