use crate::engines::{UpscaleEngine, UpscaleOptions};
use crate::model::{Job, JobTemplate};
use crate::probe::ProbeResult;
use crate::runner::{Event, ProcessController};
use crate::upscaler::{Video2xOptions, Video2xParams};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use crate::i18n::tr;
use crate::trf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Pending,
    Running,
    Finished,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeJob {
    pub audio_file: PathBuf,
    pub output_file: PathBuf,
    pub model: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default = "default_device")]
    pub device: String,
    #[serde(default = "default_compute_type")]
    pub compute_type: String,
    #[serde(default)]
    pub vad_filter: bool,
}

fn default_device() -> String {
    "cpu".to_string()
}

fn default_compute_type() -> String {
    "default".to_string()
}

/// Lavoro di upscaling accodato: copia le opzioni al momento dell'aggiunta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpscaleJob {
    pub input: PathBuf,
    pub output: PathBuf,
    pub probe: ProbeResult,
    pub options: UpscaleOptions,
    /// Encoder già risolto con `engines::resolve_codec`.
    pub codec: String,
    pub video2x: Video2xOptions,
    pub video2x_binary: String,
}

impl UpscaleJob {
    /// Avvia l'upscaling con il motore salvato nelle opzioni.
    /// `output` è il file su cui scrivere (di norma il provvisorio `.part`).
    pub fn start(
        &self,
        ffmpeg: &Path,
        output: &Path,
        worker: &Path,
    ) -> Result<(ProcessController, Receiver<Event>), String> {
        match self.options.engine {
            UpscaleEngine::Video2x => {
                // Dimensioni grezze della traccia video, come SourceInfo nel pannello.
                let source_size = self
                    .probe
                    .video_streams()
                    .into_iter()
                    .find(|s| !s.is_attached_pic)
                    .and_then(|v| v.width.zip(v.height));
                let params = Video2xParams {
                    binary: self.video2x_binary.clone(),
                    input: self.input.clone(),
                    output: output.to_path_buf(),
                    source_size,
                    options: self.video2x.clone(),
                };
                crate::upscaler::start_video2x(&params)
            }
            _ => {
                let source = crate::engines::SourceVideo::from_probe(&self.probe)
                    .ok_or_else(|| tr("nessuna traccia video", "no video track").to_string())?;
                let job = crate::engines::EngineJob {
                    ffmpeg: ffmpeg.to_path_buf(),
                    input: self.input.clone(),
                    output: output.to_path_buf(),
                    probe: &self.probe,
                    source,
                    options: self.options.clone(),
                    codec: self.codec.clone(),
                };
                crate::engines::start(&job, worker)
            }
        }
    }
}

/// Gruppo di lavori che non possono girare insieme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusive {
    Upscale,
    Whisper,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "job")]
pub enum StepKind {
    Ffmpeg(Job),
    Transcribe(TranscribeJob),
    FfmpegArgs {
        args: Vec<String>,
        duration_s: Option<f64>,
    },
    BurnSubtitles {
        job: Box<Job>,
        srt: PathBuf,
        pipeline_id: String,
    },
    FfmpegTemplate {
        input: PathBuf,
        output: PathBuf,
        template: JobTemplate,
        /// Opzioni del batch: log, verifica, controllo qualità, stima.
        #[serde(default)]
        batch: BatchRunInfo,
    },
    Upscale(Box<UpscaleJob>),
}

impl StepKind {
    /// Il file che questo passaggio scriverà.
    pub fn output(&self) -> Option<&Path> {
        match self {
            StepKind::Ffmpeg(job) => Some(&job.output.path),
            StepKind::BurnSubtitles { job, .. } => Some(&job.output.path),
            StepKind::FfmpegTemplate { output, .. } => Some(output),
            StepKind::Transcribe(t) => Some(&t.output_file),
            StepKind::FfmpegArgs { args, .. } => args.last().filter(|a| !a.starts_with('-')).map(Path::new),
            StepKind::Upscale(job) => Some(&job.output),
        }
    }

    /// Gruppo di lavori che non possono girare insieme (None = nessun vincolo).
    pub fn exclusive(&self) -> Option<Exclusive> {
        match self {
            StepKind::Upscale(_) => Some(Exclusive::Upscale),
            StepKind::Transcribe(_) => Some(Exclusive::Whisper),
            _ => None,
        }
    }

    /// Cancella i file di lavoro che questo passaggio ha appena finito di usare (audio per
    /// Whisper, trascrizione già inserita nel video, elenco dei file uniti).
    pub fn discard_used_files(&self) {
        match self {
            StepKind::Transcribe(t) => crate::temp_files::discard(&t.audio_file),
            StepKind::BurnSubtitles { srt, pipeline_id, .. } => {
                let ext = srt.extension().and_then(|e| e.to_str()).unwrap_or("srt");
                crate::temp_files::discard(&crate::backends::ffmpeg::FfmpegBackend::safe_subtitle_path(ext, pipeline_id));
                crate::temp_files::discard(srt);
            }
            // L'ultimo argomento è il file appena scritto
            StepKind::FfmpegArgs { args, .. } => {
                args.iter().rev().skip(1).for_each(|a| crate::temp_files::discard(Path::new(a)));
            }
            StepKind::Ffmpeg(_) | StepKind::FfmpegTemplate { .. } | StepKind::Upscale(_) => {}
        }
    }
}

/// Impostazioni di esecuzione condivise dagli elementi di uno stesso batch.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BatchRunInfo {
    #[serde(default)]
    pub log: Option<crate::batch_log::BatchLog>,
    #[serde(default)]
    pub verify: bool,
    #[serde(default)]
    pub quality_check: crate::verify::QualityCheck,
    /// Nome del profilo usato (per il file di informazioni).
    #[serde(default)]
    pub profile_name: String,
    /// Sostituisci il file di uscita se c'è già (scelto nella pagina Batch).
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: usize,
    pub description: String,
    pub step: StepKind,
    pub status: StepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    pub progress: f64,
    pub logs: Vec<String>,
    pub exit_code: Option<i32>,
    pub error_message: Option<String>,
    #[serde(default)]
    pub depends_on: Option<usize>,
}

impl QueueItem {
    pub fn new(id: usize, description: impl Into<String>, step: StepKind) -> Self {
        Self {
            id,
            description: description.into(),
            step,
            status: StepStatus::Pending,
            duration_s: None,
            progress: 0.0,
            logs: Vec::new(),
            exit_code: None,
            error_message: None,
            depends_on: None,
        }
    }
}

#[derive(Debug)]
pub struct JobQueue {
    pub items: Vec<QueueItem>,
    next_id: usize,
}

impl Default for JobQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl JobQueue {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub fn push(&mut self, description: impl Into<String>, step: StepKind) -> usize {
        self.push_with_duration(description, step, None)
    }

    pub fn push_with_duration(
        &mut self,
        description: impl Into<String>,
        step: StepKind,
        duration_s: Option<f64>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let mut item = QueueItem::new(id, description, step);
        item.duration_s = duration_s;
        self.items.push(item);
        id
    }

    pub fn push_dependent(
        &mut self,
        description: impl Into<String>,
        step: StepKind,
        duration_s: Option<f64>,
        depends_on: usize,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let mut item = QueueItem::new(id, description, step);
        item.duration_s = duration_s;
        item.depends_on = Some(depends_on);
        self.items.push(item);
        id
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// File che i lavori in attesa o in corso devono ancora scrivere: due lavori con lo
    /// stesso nome si cancellerebbero a vicenda.
    pub fn pending_outputs(&self) -> impl Iterator<Item = &Path> {
        self.items
            .iter()
            .filter(|i| matches!(i.status, StepStatus::Pending | StepStatus::Running))
            .filter_map(|i| i.step.output())
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn has_pending(&self) -> bool {
        self.items.iter().any(|item| item.status == StepStatus::Pending)
    }

    pub fn has_runnable(&self) -> bool {
        self.next_runnable_id().is_some()
    }

    pub fn is_dependency_satisfied(&self, item: &QueueItem) -> bool {
        if let Some(dep_id) = item.depends_on {
            if let Some(dep) = self.items.iter().find(|i| i.id == dep_id) {
                dep.status == StepStatus::Finished
            } else {
                false // Prerequisite item is missing
            }
        } else {
            true
        }
    }

    pub fn is_dependency_broken(&self, item: &QueueItem) -> bool {
        if let Some(dep_id) = item.depends_on {
            if let Some(dep) = self.items.iter().find(|i| i.id == dep_id) {
                matches!(dep.status, StepStatus::Failed | StepStatus::Cancelled)
            } else {
                true // Prerequisite item was removed
            }
        } else {
            false
        }
    }

    /// Propagates failure or cancellation to dependent items, preventing queue deadlocks
    pub fn cascade_cancel_dependencies(&mut self) -> Vec<usize> {
        let mut cancelled_ids = Vec::new();
        loop {
            let mut changed = false;
            for i in 0..self.items.len() {
                if self.items[i].status == StepStatus::Pending {
                    let dep_id = self.items[i].depends_on;
                    let broken = if let Some(d_id) = dep_id {
                        if let Some(dep) = self.items.iter().find(|it| it.id == d_id) {
                            matches!(dep.status, StepStatus::Failed | StepStatus::Cancelled)
                        } else {
                            true
                        }
                    } else {
                        false
                    };

                    if broken {
                        self.items[i].status = StepStatus::Cancelled;
                        self.items[i].error_message = Some(trf!(
                            "Annullato perché il lavoro da cui dipendeva (#{}) è fallito, annullato o mancante",
                            "Cancelled because the job it depended on (#{}) failed, was cancelled or is missing",
                            dep_id.unwrap_or(0)
                        ));
                        cancelled_ids.push(self.items[i].id);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        cancelled_ids
    }

    pub fn next_runnable_id(&self) -> Option<usize> {
        self.next_runnable_where(|_| true)
    }

    /// Come `next_runnable_id`, ma considera solo i passaggi accettati da `allowed`.
    /// Serve per scavalcare un lavoro bloccato (es. un Upscale in attesa) senza
    /// fermare i lavori dietro di lui.
    pub fn next_runnable_where(&self, allowed: impl Fn(&StepKind) -> bool) -> Option<usize> {
        self.items
            .iter()
            .find(|item| item.status == StepStatus::Pending && self.is_dependency_satisfied(item) && allowed(&item.step))
            .map(|item| item.id)
    }

    pub fn current_pending_mut(&mut self) -> Option<&mut QueueItem> {
        self.items.iter_mut().find(|item| item.status == StepStatus::Pending)
    }

    pub fn running_item_mut(&mut self) -> Option<&mut QueueItem> {
        self.items.iter_mut().find(|item| item.status == StepStatus::Running)
    }

    pub fn find_mut(&mut self, id: usize) -> Option<&mut QueueItem> {
        self.items.iter_mut().find(|item| item.id == id)
    }

    pub fn retry(&mut self, id: usize) {
        if let Some(item) = self.find_mut(id) {
            item.status = StepStatus::Pending;
            item.progress = 0.0;
            item.error_message = None;
            item.exit_code = None;
        }
    }

    pub fn move_up(&mut self, id: usize) {
        if let Some(pos) = self.items.iter().position(|i| i.id == id) {
            if pos > 0 {
                self.items.swap(pos, pos - 1);
            }
        }
    }

    pub fn move_down(&mut self, id: usize) {
        if let Some(pos) = self.items.iter().position(|i| i.id == id) {
            if pos + 1 < self.items.len() {
                self.items.swap(pos, pos + 1);
            }
        }
    }

    pub fn remove(&mut self, id: usize) {
        self.items.retain(|item| item.id != id);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_queue_default_starts_at_one() {
        let mut queue = JobQueue::default();
        let id1 = queue.push("Test 1".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None });
        assert_eq!(id1, 1);
        let id2 = queue.push("Test 2".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None });
        assert_eq!(id2, 2);
    }

    #[test]
    fn test_pending_outputs_forget_finished_jobs() {
        let mut queue = JobQueue::default();
        let a = queue.push("a", StepKind::Ffmpeg(Job::new("in.mkv", "a.mkv")));
        let args = vec!["-i".to_string(), "in.mkv".into(), "b.mkv".into()];
        queue.push("b", StepKind::FfmpegArgs { args, duration_s: None });
        assert!(queue.pending_outputs().eq([Path::new("a.mkv"), Path::new("b.mkv")]));
        queue.find_mut(a).unwrap().status = StepStatus::Finished;
        assert!(queue.pending_outputs().eq([Path::new("b.mkv")]));
    }

    #[test]
    fn test_queue_cascade_cancel_dependencies() {
        let mut queue = JobQueue::default();
        let id1 = queue.push("Step 1".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None });
        let id2 = queue.push_dependent("Step 2".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None }, None, id1);
        let id3 = queue.push_dependent("Step 3".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None }, None, id2);

        assert_eq!(queue.next_runnable_id(), Some(id1));

        // Mark id1 as failed
        queue.find_mut(id1).unwrap().status = StepStatus::Failed;
        let cancelled = queue.cascade_cancel_dependencies();
        assert_eq!(cancelled, vec![id2, id3]);

        assert_eq!(queue.find_mut(id2).unwrap().status, StepStatus::Cancelled);
        assert_eq!(queue.find_mut(id3).unwrap().status, StepStatus::Cancelled);
        assert!(!queue.has_runnable());
    }

    fn upscale_job(input: &str, output: &str) -> UpscaleJob {
        UpscaleJob {
            input: input.into(),
            output: output.into(),
            probe: ProbeResult {
                file: input.into(),
                duration_s: None,
                format_name: None,
                bit_rate: None,
                size_bytes: None,
                streams: vec![],
            },
            options: UpscaleOptions::default(),
            codec: "libx264".into(),
            video2x: Video2xOptions::default(),
            video2x_binary: "video2x".into(),
        }
    }

    #[test]
    fn test_next_runnable_where_skips_blocked_upscale() {
        let mut queue = JobQueue::default();
        let up = queue.push("up", StepKind::Upscale(Box::new(upscale_job("in.mkv", "out_x2.mkv"))));
        let ff = queue.push("ff", StepKind::FfmpegArgs { args: vec![], duration_s: None });
        // Without filter: the Upscale comes first.
        assert_eq!(queue.next_runnable_id(), Some(up));
        // With filter excluding Upscale: the next job is the Ffmpeg one.
        assert_eq!(
            queue.next_runnable_where(|s| !matches!(s, StepKind::Upscale(_))),
            Some(ff)
        );
        // Mark the Upscale as finished: both filters agree on the Ffmpeg job.
        queue.find_mut(up).unwrap().status = StepStatus::Finished;
        assert_eq!(queue.next_runnable_id(), Some(ff));
        assert_eq!(
            queue.next_runnable_where(|s| !matches!(s, StepKind::Upscale(_))),
            Some(ff)
        );
    }

    #[test]
    fn test_upscale_output_in_pending_outputs() {
        let mut queue = JobQueue::default();
        queue.push("up", StepKind::Upscale(Box::new(upscale_job("in.mkv", "out_x2.mkv"))));
        assert!(queue.pending_outputs().eq([Path::new("out_x2.mkv")]));
    }

    #[test]
    fn test_queue_missing_dependency_is_not_satisfied() {
        let mut queue = JobQueue::default();
        let id1 = queue.push("Step 1".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None });
        let id2 = queue.push_dependent("Step 2".to_string(), StepKind::FfmpegArgs { args: vec![], duration_s: None }, None, id1);

        queue.remove(id1);
        assert_eq!(queue.next_runnable_id(), None);
        let item2 = queue.items.iter().find(|i| i.id == id2).unwrap();
        assert!(queue.is_dependency_broken(item2));
    }
}

