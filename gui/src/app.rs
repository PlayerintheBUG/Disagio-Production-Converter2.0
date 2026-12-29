use ffgui_core::backends::ffmpeg::FfmpegBackend;
use ffgui_core::backends::gpu::GpuDetectionResult;
use ffgui_core::backends::whisper::WhisperBackend;
use ffgui_core::batch::{
    BatchPlan, BatchProfile, BatchSettings, DestSettings, MediaKind,
    OnErrorPolicy, RunOptions, SourceSettings,
};
use ffgui_core::builder::CommandBuilder;
use ffgui_core::catalog::Catalog;
use ffgui_core::ffmpeg_status::FfmpegStatus;
use ffgui_core::i18n::tr;
use ffgui_core::model::{CodecConfig, Job, OutStream, StreamKind};
use ffgui_core::naming;
use ffgui_core::probe::{MediaStream, ProbeResult};
use ffgui_core::queue::{Exclusive, JobQueue, StepKind, StepStatus, TranscribeJob};
use ffgui_core::runner::{Event, ProcessController, Runner};
use ffgui_core::storage::{AppSettings, Storage, UserPreset};
use ffgui_core::trf;
use ffgui_core::validate::validate_job;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainTab {
    #[default]
    SingleFile,
    Batch,
    Tools,
    Upscaling,
}

/// Scheda del pannello in basso.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DockTab {
    #[default]
    Log,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    Video,
    Audio,
    Image,
    Subtitles,
}

/// Che cosa contiene un file: decide gli obiettivi proposti e la modalità iniziale.
pub fn kind_of_source(probe: &ProbeResult) -> AppMode {
    let ext = probe.file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let has = |k: StreamKind| probe.streams.iter().any(|s| s.kind == k);
    if ffgui_core::batch::is_image_ext(ext) || ffgui_core::batch::is_raw_ext(ext) || has(StreamKind::Image) && !has(StreamKind::Audio) {
        AppMode::Image
    } else if has(StreamKind::Video) {
        AppMode::Video
    } else {
        AppMode::Audio
    }
}

#[derive(Debug, Clone)]
pub struct StreamControlState {
    pub enabled: bool,
    pub source_index: usize,
    pub kind: StreamKind,
    pub codec_id: String, // "copy" or codec id like "libx264"
    pub selected_preset: Option<String>,
    pub params: HashMap<String, serde_json::Value>,
    pub scale_preset: String,
    pub custom_width: u32,
    pub custom_height: u32,
}

impl StreamControlState {
    pub fn new_default(stream: &MediaStream, catalog: &Catalog) -> Self {
        let (codec_id, params, selected_preset) = match stream.kind {
            StreamKind::Video => {
                let default_codec = catalog
                    .default_for_kind(StreamKind::Video)
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| "libx264".to_string());
                let mut p = HashMap::new();
                let mut sel_pre = None;
                if let Some(c) = catalog.get_codec(&default_codec) {
                    for param in &c.params {
                        if let Some(ref def) = param.default {
                            p.insert(param.id.clone(), def.clone());
                        }
                    }
                    if let Some(first_preset) = c.presets.first() {
                        sel_pre = Some(first_preset.id.clone());
                        for (k, v) in &first_preset.values {
                            p.insert(k.clone(), v.clone());
                        }
                    }
                }
                (default_codec, p, sel_pre)
            }
            StreamKind::Audio => {
                // Audio defaults to copy to avoid unwanted re-encoding
                ("copy".to_string(), HashMap::new(), None)
            }
            _ => ("copy".to_string(), HashMap::new(), None),
        };

        Self {
            enabled: true,
            source_index: stream.index,
            kind: stream.kind,
            codec_id,
            selected_preset,
            params,
            scale_preset: "Originale".to_string(),
            custom_width: stream.width.unwrap_or(1920),
            custom_height: stream.height.unwrap_or(1080),
        }
    }

    pub fn apply_preset(&mut self, preset_id: &str, catalog: &Catalog) {
        if let Some(codec) = catalog.get_codec(&self.codec_id) {
            if let Some(preset) = codec.get_preset(preset_id) {
                self.selected_preset = Some(preset_id.to_string());
                for (k, v) in &preset.values {
                    self.params.insert(k.clone(), v.clone());
                }
            }
        }
    }

    pub fn change_codec(&mut self, new_codec_id: &str, catalog: &Catalog) {
        self.codec_id = new_codec_id.to_string();
        self.selected_preset = None;
        self.params.clear();

        if let Some(codec) = catalog.get_codec(new_codec_id) {
            for param in &codec.params {
                if let Some(ref def) = param.default {
                    self.params.insert(param.id.clone(), def.clone());
                }
            }
            // Auto-apply first preset if available
            if let Some(first_preset) = codec.presets.first() {
                self.apply_preset(&first_preset.id, catalog);
            }
        }
    }
}

pub struct SubtitleOptions {
    pub mode: SubtitleMode,
    pub model: String,
    pub language: String,
    pub device: String,
    pub compute_type: String,
    pub vad_filter: bool,
    pub custom_sub_file: Option<PathBuf>,
    pub selected_audio_track: usize,
}

/// Sorgente di un lavoro sottotitoli accodato: un video e le sue tracce.
/// Usata da [`FfGuiApp::enqueue_subtitles`] per il file singolo e per il multi.
pub struct SubtitleSource {
    pub input: PathBuf,
    /// Uscita video (mux/burn); ignorata in TranscribeOnly.
    pub output: PathBuf,
    /// .srt esterno: salta la trascrizione Whisper.
    pub custom_srt: Option<PathBuf>,
    /// Dove Whisper salva l'SRT, solo per TranscribeOnly.
    pub srt_output: Option<PathBuf>,
    pub overwrite: bool,
    pub duration_s: Option<f64>,
    pub start_time: Option<f64>,
    pub duration: Option<f64>,
    /// MediaStream.index della prima traccia video non copertina.
    pub video_index: usize,
    /// MediaStream.index della traccia audio scelta (copia nel burn).
    pub audio_index: usize,
    /// Indice 0-based tra le tracce audio (per `-map 0:a:N` in estrazione).
    pub audio_track: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleMode {
    ExtractAndTranscribeTrack,
    BurnIntoVideo,
    TranscribeOnly,
}

impl Default for SubtitleOptions {
    fn default() -> Self {
        Self {
            mode: SubtitleMode::ExtractAndTranscribeTrack,
            model: "base".to_string(),
            language: "auto".to_string(),
            device: "cpu".to_string(),
            compute_type: "default".to_string(),
            vad_filter: true,
            custom_sub_file: None,
            selected_audio_track: 0,
        }
    }
}

pub struct RunningTask {
    pub item_id: Option<usize>,
    pub desc: String,
    pub controller: ProcessController,
    pub rx: Receiver<Event>,
    pub part_file: Option<(PathBuf, PathBuf)>,
    /// Sostituisci il file finale se c'è già (chiesto dall'utente).
    pub overwrite: bool,
    pub uses_gpu: bool,
    /// Gruppo di lavori mutuamente esclusivi (es. upscaling).
    pub exclusive: Option<Exclusive>,
    pub progress: f64,
    pub speed: Option<f64>,
    pub fps: Option<f64>,
}

pub type BatchScanResult = (Vec<(String, usize)>, BatchPlan);

pub struct FfGuiApp {
    pub catalog: Catalog,
    pub settings: AppSettings,
    pub mode: AppMode,
    /// Modalità da riprendere al prossimo video, se foto e audio l'hanno cambiata da soli.
    mode_for_videos: Option<AppMode>,
    pub input_path: Option<PathBuf>,
    pub output_path: Option<PathBuf>,
    /// File esistente che l'utente ha accettato di sostituire (vedi [`FfGuiApp::final_output`]).
    pub overwrite_ok: Option<PathBuf>,
    pub probe_result: Option<ProbeResult>,
    pub probe_error: Option<String>,
    pub stream_controls: Vec<StreamControlState>,

    // Trim options
    pub start_time: Option<f64>,
    pub duration: Option<f64>,

    // Subtitle options & status
    pub subtitle_options: SubtitleOptions,
    pub whisper_env_ready: Arc<AtomicBool>,
    pub is_whisper_setup_running: bool,
    /// Selezione multipla di video per i sottotitoli. None = lavoro singolo.
    pub subs_multi: Option<ffgui_core::multi::MultiSelection>,
    /// Ricevitore della scansione multipla dei sottotitoli (thread).
    pub subs_multi_rx: Option<Receiver<ffgui_core::multi::MultiSelection>>,

    // Async probe
    pub is_probing: bool,
    pub rx_probe: Option<Receiver<Result<ProbeResult, String>>>,

    // Atomic output .part handling
    pub current_part_file: Option<(PathBuf, PathBuf)>,

    /// ffmpeg e ffprobe: `None` finché il controllo non è finito.
    pub ffmpeg_status: Option<FfmpegStatus>,
    rx_ffmpeg_status: Option<Receiver<FfmpegStatus>>,

    // GPU detection
    pub gpu_detection: Option<GpuDetectionResult>,
    pub is_detecting_gpu: bool,
    pub rx_gpu_detection: Option<Receiver<GpuDetectionResult>>,

    // Navigation tab
    pub active_tab: MainTab,

    // Modals / Windows
    pub show_settings_window: bool,
    pub show_log_panel: bool,

    // Upscaling (Video2X, opzionale)
    pub upscale: crate::ui::upscale_panel::UpscaleState,

    // Batch v2 (Section 12)
    pub batch_settings: BatchSettings,
    pub batch_plan_v2: Option<BatchPlan>,
    pub batch_discovered_exts: Vec<(String, usize)>,
    pub is_batch_scanning: bool,
    pub rx_batch_scan: Option<Receiver<BatchScanResult>>,

    // Queue & Execution
    pub queue: JobQueue,
    pub is_queue_running: bool,
    pub active_queue_item_id: Option<usize>,
    pub is_running: bool,
    pub runner_controller: Option<ProcessController>,
    pub rx_events: Option<Receiver<Event>>,
    pub running_tasks: Vec<RunningTask>,
    pub selected_log_job: Option<usize>,
    pub logs: Vec<(String, bool)>, // (line, is_stderr)
    pub current_progress: Option<f64>,
    pub current_time_s: Option<f64>,
    pub current_speed: Option<f64>,
    pub current_fps: Option<f64>,
    pub exit_status: Option<Result<i32, String>>,
    pub auto_scroll_log: bool,
    pub log_filter: String,

    // Vista del comando (compatto / esatto) e lampeggio dei pezzi appena cambiati
    pub cmd_view_mode: crate::ui::preview_panel::CmdViewMode,
    pub cmd_prev_tokens: Vec<String>,
    pub cmd_changed_flags: Vec<bool>,
    pub cmd_changed_at: Option<std::time::Instant>,
    /// Stima a campioni e confronto prima/dopo
    pub preview_tools: crate::ui::compare_view::PreviewTools,
    /// Scheda Strumenti rapidi
    pub tools: crate::ui::tools_panel::ToolsState,
    /// Preset del batch salvati (cache dell'elenco) e nome in modifica
    pub batch_presets: Option<Vec<String>>,
    pub batch_preset_name: String,
    /// Interfaccia: obiettivo scelto, tracce visibili, salvataggio preset,
    /// barra laterale ridotta, pannello in basso.
    pub goal: Option<crate::ui::convert_page::Goal>,
    pub show_tracks: bool,
    pub saving_preset: bool,
    pub nav_collapsed: bool,
    pub dock_tab: DockTab,
    pub dock_height: f32,
    pub last_tab: MainTab,
    pub tab_switch_time: f64,

    /// Chiusura della finestra con un lavoro in corso: si chiede conferma.
    pub asking_to_close: bool,
    pub close_confirmed: bool,

    pub toast_message: Option<(String, std::time::Instant)>,

    // User Presets
    pub user_presets: Vec<UserPreset>,
    pub new_preset_name: String,
}

impl FfGuiApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let _ = Storage::ensure_dirs();
        let settings = Storage::load_settings();

        // Tipografia e spaziature comuni a tutti i temi
        crate::ui::theme::apply_style(&cc.egui_ctx);

        // Tema grafico salvato dall'utente
        crate::ui::theme::apply_theme(&cc.egui_ctx, &settings.theme);

        // Load catalog from embedded codecs and user config
        let catalog = Catalog::load_default(false);
        let user_presets = Storage::list_presets();

        let whisper_env_ready = Arc::new(AtomicBool::new(false));
        let ready_clone = whisper_env_ready.clone();
        thread::spawn(move || {
            let ready = WhisperBackend::is_env_ready();
            ready_clone.store(ready, Ordering::SeqCst);
        });

        let mut profiles = BTreeMap::new();
        profiles.insert(MediaKind::Video, BatchProfile::archive_video(None));
        profiles.insert(MediaKind::Audio, BatchProfile::default_audio());
        profiles.insert(MediaKind::Image, BatchProfile::default_image());

        let mut active_exts = HashSet::new();
        for ext in ffgui_core::batch::VIDEO_EXTS
            .iter()
            .chain(ffgui_core::batch::AUDIO_EXTS)
            .chain(ffgui_core::batch::IMAGE_EXTS)
        {
            active_exts.insert(ext.to_string());
        }

        let batch_settings = BatchSettings {
            scope: ffgui_core::batch::BatchScope::All,
            source: SourceSettings {
                folder: PathBuf::new(),
                recursive: true,
                active_exts,
            },
            dest: DestSettings::default(),
            profiles,
            overrides: HashMap::new(),
            run: RunOptions {
                parallel_jobs: settings.parallel_jobs,
                max_gpu_sessions: settings.max_gpu_sessions,
                on_error: OnErrorPolicy::Continue,
                generate_report: true,
                ..Default::default()
            },
        };

        let settings_model = settings.preferred_whisper_model.clone();
        let mut app = Self {
            active_tab: MainTab::SingleFile,
            catalog,
            settings,
            mode: AppMode::Video,
            mode_for_videos: None,
            input_path: None,
            output_path: None,
            overwrite_ok: None,
            probe_result: None,
            probe_error: None,
            stream_controls: Vec::new(),
            start_time: None,
            duration: None,
            subtitle_options: SubtitleOptions { model: settings_model, ..Default::default() },
            whisper_env_ready,
            is_whisper_setup_running: false,
            subs_multi: None,
            subs_multi_rx: None,
            is_probing: false,
            rx_probe: None,
            current_part_file: None,
            ffmpeg_status: None,
            rx_ffmpeg_status: None,
            gpu_detection: None,
            is_detecting_gpu: false,
            rx_gpu_detection: None,
            show_settings_window: false,
            show_log_panel: true,
            upscale: crate::ui::upscale_panel::UpscaleState::new(),
            batch_settings,
            batch_plan_v2: None,
            batch_discovered_exts: Vec::new(),
            is_batch_scanning: false,
            rx_batch_scan: None,
            queue: JobQueue::new(),
            is_queue_running: false,
            active_queue_item_id: None,
            is_running: false,
            runner_controller: None,
            rx_events: None,
            running_tasks: Vec::new(),
            selected_log_job: None,
            logs: Vec::new(),
            current_progress: None,
            current_time_s: None,
            current_speed: None,
            current_fps: None,
            exit_status: None,
            auto_scroll_log: true,
            log_filter: String::new(),
            cmd_view_mode: crate::ui::preview_panel::CmdViewMode::Compact,
            cmd_prev_tokens: Vec::new(),
            cmd_changed_flags: Vec::new(),
            cmd_changed_at: None,
            preview_tools: Default::default(),
            tools: Default::default(),
            batch_presets: None,
            batch_preset_name: String::new(),
            goal: None,
            show_tracks: false,
            saving_preset: false,
            nav_collapsed: false,
            dock_tab: DockTab::Log,
            dock_height: 190.0,
            last_tab: MainTab::SingleFile,
            tab_switch_time: 0.0,
            asking_to_close: false,
            close_confirmed: false,
            toast_message: None,
            user_presets,
            new_preset_name: String::new(),
        };
        app.check_ffmpeg();
        thread::spawn(ffgui_core::temp_files::clean_leftovers);
        app
    }

    /// Controlla (in background) ffmpeg, i codificatori che ha e le schede video che sa usare.
    /// Va rifatto quando si cambia ffmpeg nelle impostazioni.
    pub fn check_ffmpeg(&mut self) {
        let (ffmpeg, ffprobe) = (self.ffmpeg_bin(), self.ffprobe_bin());
        ffgui_core::catalog::set_ffmpeg_program(&ffmpeg);
        let (tx, rx) = std::sync::mpsc::channel();
        let (tx_gpu, rx_gpu) = std::sync::mpsc::channel();
        self.rx_ffmpeg_status = Some(rx);
        self.rx_gpu_detection = Some(rx_gpu);
        self.is_detecting_gpu = true;
        thread::spawn(move || {
            let _ = tx.send(ffgui_core::ffmpeg_status::check(&ffmpeg, &ffprobe));
            let _ = tx_gpu.send(ffgui_core::backends::gpu::GpuBackend::detect_all(&ffmpeg.to_string_lossy()));
        });
    }

    pub fn is_checking_ffmpeg(&self) -> bool {
        self.rx_ffmpeg_status.is_some()
    }

    pub fn poll_ffmpeg_status(&mut self) {
        let Some(status) = self.rx_ffmpeg_status.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.rx_ffmpeg_status = None;
        if !status.encoders.is_empty() {
            self.catalog.set_available_encoders(&status.encoders);
        }
        // Un file aperto mentre ffmpeg mancava si rilegge appena torna disponibile.
        let was_missing = self.ffmpeg_status.as_ref().is_some_and(|s| !s.is_ready());
        let ready = status.is_ready();
        self.ffmpeg_status = Some(status);
        if was_missing && ready && self.probe_error.is_some() {
            if let Some(path) = self.input_path.clone() {
                self.open_file(path);
            }
        }
    }

    /// Usa il ffmpeg indicato dall'utente, con l'ffprobe che di solito gli sta accanto.
    pub fn use_ffmpeg_at(&mut self, ffmpeg: PathBuf) {
        let sibling = ffmpeg.with_file_name(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" });
        if sibling.is_file() {
            self.settings.ffprobe_path = Some(sibling);
        }
        self.settings.ffmpeg_path = Some(ffmpeg);
        let _ = Storage::save_settings(&self.settings);
        self.check_ffmpeg();
    }

    /// Una cartella (trascinata, o passata all'avvio) va nel Batch.
    pub fn open_folder(&mut self, folder: PathBuf) {
        self.batch_settings.source.folder = folder;
        self.active_tab = MainTab::Batch;
        self.trigger_batch_scan();
    }

    /// Apre ciò che il gestore file ha passato all'avvio («Apri con»).
    pub fn open_startup_files(&mut self, files: Vec<PathBuf>) {
        let count = files.len();
        let Some(first) = files.into_iter().next() else {
            return;
        };
        if first.is_dir() {
            self.open_folder(first);
        } else if first.is_file() {
            self.open_file(first);
            if count > 1 {
                self.set_toast(trf!("Aperto il primo di {} file: per convertirne molti insieme usa il Batch", "Opened the first of {} files: use Batch to convert many together", count));
            }
        } else {
            self.set_toast(trf!("File non trovato: {}", "File not found: {}", first.display()));
        }
    }

    pub fn ffmpeg_bin(&self) -> PathBuf {
        self.settings
            .ffmpeg_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("ffmpeg"))
    }

    pub fn ffprobe_bin(&self) -> PathBuf {
        self.settings
            .ffprobe_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("ffprobe"))
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_message = Some((msg.into(), std::time::Instant::now()));
    }

    /// Lingua attiva della GUI (dalle impostazioni).
    pub fn lang(&self) -> crate::ui::i18n::Lang {
        crate::ui::i18n::Lang::from_setting(&self.settings.ui_language)
    }

    /// Traduzione della chiave nella lingua attiva.
    pub fn t(&self, key: &str) -> &'static str {
        crate::ui::i18n::t(self.lang(), key)
    }

    pub fn set_mode(&mut self, new_mode: AppMode) {
        if self.mode == new_mode {
            return;
        }
        self.mode_for_videos = None;
        self.switch_mode(new_mode);
    }

    /// Sceglie la modalità adatta al file appena aperto: una foto non deve proporre un MKV.
    /// Al video successivo si torna alla modalità che c'era prima.
    fn adapt_mode_to(&mut self, source: AppMode) {
        let previous = self.mode;
        let wanted = match source {
            AppMode::Image => AppMode::Image,
            AppMode::Audio if previous != AppMode::Subtitles => AppMode::Audio,
            AppMode::Audio => previous,
            _ => self.mode_for_videos.take().unwrap_or(previous),
        };
        if source != AppMode::Video && wanted != previous && self.mode_for_videos.is_none() {
            self.mode_for_videos = Some(previous);
        }
        self.switch_mode(wanted);
    }

    /// Imposta modalità, estensione, tracce attive e codec di partenza.
    fn switch_mode(&mut self, new_mode: AppMode) {
        self.mode = new_mode;

        // 1. Update output extension according to mode
        let ext = match new_mode {
            AppMode::Video | AppMode::Subtitles => "mkv",
            AppMode::Audio => "mp3",
            AppMode::Image => "webp",
        };
        if let Some(ref mut out) = self.output_path {
            out.set_extension(ext);
        }

        // 2. Adjust enabled streams based on mode (Bug 3.8)
        let mut first_video_seen = false;
        for ctrl in &mut self.stream_controls {
            ctrl.enabled = match new_mode {
                AppMode::Video | AppMode::Subtitles => {
                    matches!(ctrl.kind, StreamKind::Video | StreamKind::Audio | StreamKind::Subtitle | StreamKind::CoverArt)
                }
                AppMode::Audio => {
                    let caps = ffgui_core::containers::container_caps(ext);
                    ctrl.kind == StreamKind::Audio || (ctrl.kind == StreamKind::CoverArt && caps.cover_art)
                }
                AppMode::Image => {
                    if ctrl.kind == StreamKind::Video || ctrl.kind == StreamKind::Image {
                        if !first_video_seen {
                            first_video_seen = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
            };
        }

        // 3. Adjust default codecs
        match new_mode {
            AppMode::Video => {
                for ctrl in &mut self.stream_controls {
                    if ctrl.kind == StreamKind::Video {
                        // If it was switched to libwebp, restore default video codec
                        if ctrl.codec_id == "libwebp" {
                            let def_id = self.catalog.default_for_kind(StreamKind::Video)
                                .map(|c| c.id.clone())
                                .unwrap_or_else(|| "libx264".to_string());
                            ctrl.change_codec(&def_id, &self.catalog);
                        }
                    }
                }
            }
            AppMode::Audio => {
                for ctrl in &mut self.stream_controls {
                    if ctrl.kind == StreamKind::Audio && ctrl.codec_id == "copy" {
                        // Un codec che stia nel file proposto (l'Opus predefinito non entra in un MP3)
                        let codec = self
                            .catalog
                            .by_kind(StreamKind::Audio)
                            .into_iter()
                            .find(|c| c.containers.first().is_some_and(|f| f == ext))
                            .map(|c| c.id.clone());
                        if let Some(id) = codec {
                            ctrl.change_codec(&id, &self.catalog);
                        }
                    }
                }
            }
            AppMode::Image => {
                for ctrl in &mut self.stream_controls {
                    if (ctrl.kind == StreamKind::Video || ctrl.kind == StreamKind::Image) && ctrl.enabled {
                        if let Some(def_codec) = self.catalog.default_for_kind(StreamKind::Image) {
                            ctrl.change_codec(&def_codec.id, &self.catalog);
                        }
                    }
                }
            }
            AppMode::Subtitles => {}
        }
    }

    pub fn open_file(&mut self, path: PathBuf) {
        self.goal = None;
        self.input_path = Some(path.clone());
        self.probe_error = None;
        self.probe_result = None;
        self.stream_controls.clear();
        self.is_probing = true;

        let (tx, rx) = std::sync::mpsc::channel();
        self.rx_probe = Some(rx);

        let ffprobe_prog = self.ffprobe_bin();
        thread::spawn(move || {
            let res = ffgui_core::probe::probe_file_with_program(&ffprobe_prog, &path).map_err(|e| e.message());
            let _ = tx.send(res);
        });
    }

    pub fn poll_probe(&mut self) {
        if let Some(ref rx) = self.rx_probe {
            if let Ok(res) = rx.try_recv() {
                self.is_probing = false;
                self.rx_probe = None;
                match res {
                    Ok(probe) => {
                        self.probe_error = None;
                        if let Some(ref path) = self.input_path {
                            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
                            let parent = self
                                .settings
                                .default_output_dir
                                .clone()
                                .unwrap_or_else(|| path.parent().unwrap_or_else(|| Path::new(".")).to_path_buf());

                            // L'estensione arriva subito dopo, con la modalità
                            self.output_path = Some(parent.join(format!("{}_converted.mkv", stem)));
                        }

                        // Initialize stream controls
                        self.stream_controls = probe
                            .streams
                            .iter()
                            .map(|s| StreamControlState::new_default(s, &self.catalog))
                            .collect();
                        self.adapt_mode_to(kind_of_source(&probe));

                        self.probe_result = Some(probe);
                    }
                    Err(e) => {
                        self.probe_error = Some(e);
                    }
                }
            }
        }
    }

    pub fn poll_gpu_detection(&mut self) {
        if let Some(ref rx) = self.rx_gpu_detection {
            if let Ok(res) = rx.try_recv() {
                self.is_detecting_gpu = false;
                self.rx_gpu_detection = None;
                self.gpu_detection = Some(res);
                self.update_codec_lists();
            }
        }
    }

    /// Toglie dagli elenchi i codec per schede video che questo computer non ha.
    pub fn update_codec_lists(&mut self) {
        let hidden: Vec<String> = match &self.gpu_detection {
            Some(d) if !self.settings.show_all_gpu_codecs => d.unusable().map(String::from).collect(),
            _ => Vec::new(),
        };
        self.catalog.hide(hidden);
    }

    /// Vale la pena mostrare le opzioni di questo tipo di scheda (`nvenc`, `qsv`, `amf`…)?
    /// Sì finché il rilevamento non è finito, se funziona, o se si è chiesto di vedere tutto.
    pub fn offers_gpu(&self, hw: &str) -> bool {
        self.settings.show_all_gpu_codecs || self.gpu_detection.as_ref().is_none_or(|d| d.has_type(hw))
    }

    /// File che i lavori in coda o in corso devono ancora scrivere.
    pub fn pending_outputs(&self) -> impl Iterator<Item = &Path> {
        let running = self.running_tasks.iter().filter_map(|t| t.part_file.as_ref().map(|(_, f)| f.as_path()));
        // L'upscaling singolo dalla sua pagina ha un output in uso.
        let single = self.upscale.running.then_some(self.upscale.output_used.as_deref()).flatten();
        self.queue.pending_outputs().chain(running).chain(single)
    }

    /// `path`, o il primo nome libero se quel file c'è già o sta per essere scritto.
    pub fn free_output(&self, path: &Path) -> PathBuf {
        naming::free_path(path, |p| naming::exists(p) || self.pending_outputs().any(|q| q == p))
    }

    /// Dove finirà davvero il risultato della pagina Converti: mai sopra un file che c'è già,
    /// se l'utente non l'ha chiesto.
    pub fn final_output(&self) -> Option<PathBuf> {
        let wanted = self.output_path.as_ref()?;
        let replace = self.overwrite_ok.as_ref() == Some(wanted) && !self.pending_outputs().any(|p| p == wanted);
        Some(if replace { wanted.clone() } else { self.free_output(wanted) })
    }

    pub fn build_current_job(&self) -> Option<Job> {
        self.build_job_with_quality().map(|(job, _)| job)
    }

    /// Come `build_current_job`, ma ritorna anche le righe di riepilogo della
    /// qualità applicata (modalità Preset/Fissa/Auto) per il log.
    pub fn build_job_with_quality(&self) -> Option<(Job, Vec<String>)> {
        let input_path = self.input_path.as_ref()?;
        let output_path = &self.final_output()?;

        let mut job = Job::new(input_path, output_path);
        job.output.overwrite = self.overwrite_ok.as_ref() == Some(output_path);
        job.input.start_time = self.start_time;
        job.input.duration = self.duration;

        let mut lost_subtitles = Vec::new();
        for ctrl in &self.stream_controls {
            if !ctrl.enabled {
                continue;
            }

            // In Audio mode, skip video streams
            if self.mode == AppMode::Audio && (ctrl.kind == StreamKind::Video || ctrl.kind == StreamKind::Image) {
                continue;
            }

            // In Image mode, mark video as Image stream so builder emits -frames:v 1
            let stream_kind = if self.mode == AppMode::Image && ctrl.kind == StreamKind::Video {
                StreamKind::Image
            } else {
                ctrl.kind
            };

            let mut out_stream = match ctrl.codec_id.as_str() {
                "copy" => OutStream::new_copy(stream_kind, ctrl.source_index),
                codec_id => OutStream::new_encode(
                    stream_kind,
                    ctrl.source_index,
                    codec_id,
                    ctrl.params.clone(),
                ),
            };

            // Proportional scaling (height fixed, proportional width) to never deform aspect ratio
            if ctrl.scale_preset == "1080p (altezza 1080)" || ctrl.scale_preset == "1080p (1920x1080)" {
                out_stream.filters.push("scale=-2:1080".into());
            } else if ctrl.scale_preset == "720p (altezza 720)" || ctrl.scale_preset == "720p (1280x720)" {
                out_stream.filters.push("scale=-2:720".into());
            } else if ctrl.scale_preset == "480p (altezza 480)" || ctrl.scale_preset == "480p (854x480)" {
                out_stream.filters.push("scale=-2:480".into());
            } else if ctrl.scale_preset == "Personalizzato" {
                out_stream.filters.push(format!("scale={}:{}", ctrl.custom_width, ctrl.custom_height));
            }

            // Sottotitoli in copia: converti o salta se il contenitore non li accetta così
            if out_stream.kind == StreamKind::Subtitle && matches!(out_stream.codec, CodecConfig::Copy) {
                let out_ext = output_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                let src_codec = self
                    .probe_result
                    .as_ref()
                    .and_then(|p| p.streams.iter().find(|s| s.index == ctrl.source_index))
                    .and_then(|s| s.codec_name.clone())
                    .unwrap_or_default();
                match ffgui_core::model::subtitle_plan(&src_codec, &out_ext) {
                    ffgui_core::model::SubtitlePlan::Copy => {}
                    ffgui_core::model::SubtitlePlan::Encode(id) => {
                        out_stream.codec = CodecConfig::Encode { id: id.to_string(), params: HashMap::new() };
                        job.warnings.push(trf!("Sottotitoli #{} convertiti da {} a {}", "Subtitles #{} converted from {} to {}", ctrl.source_index, src_codec, id));
                    }
                    ffgui_core::model::SubtitlePlan::Skip(reason) => {
                        lost_subtitles.push(reason);
                        continue;
                    }
                }
            }

            // Volume e downmix (solo tracce ricodificate)
            if out_stream.kind == StreamKind::Audio && !matches!(out_stream.codec, CodecConfig::Copy) {
                if let Some(src) = self
                    .probe_result
                    .as_ref()
                    .and_then(|p| p.streams.iter().find(|s| s.index == ctrl.source_index))
                {
                    out_stream.filters.extend(ffgui_core::model::audio_filters(src, &self.settings.processing));
                }
            }

            // Trasparenza (colore di sfondo) e immagini animate
            if matches!(out_stream.kind, StreamKind::Video | StreamKind::Image) {
                if let Some(src) = self
                    .probe_result
                    .as_ref()
                    .and_then(|p| p.streams.iter().find(|s| s.index == ctrl.source_index))
                {
                    let out_ext = output_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    ffgui_core::model::apply_image_options(&mut out_stream, src, &out_ext, &self.settings.processing);
                    if let Some(w) = ffgui_core::model::apply_hdr(&mut out_stream, src, &self.settings.processing) {
                        job.warnings.push(w);
                    }
                }
            }

            job.output.streams.push(out_stream);
        }

        // Un avviso solo, anche se le tracce sono molte (nei Blu-ray decine)
        match lost_subtitles.as_slice() {
            [] => {}
            [reason] => job.alerts.push(trf!("Una traccia di sottotitoli andrà persa: {}", "One subtitle track will be lost: {}", reason)),
            [reason, ..] => job.alerts.push(trf!("{} tracce di sottotitoli andranno perse: {}", "{} subtitle tracks will be lost: {}", lost_subtitles.len(), reason)),
        }

        if let Some(probe) = self.probe_result.as_ref() {
            let out_ext = output_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            ffgui_core::model::apply_metadata_options(&mut job, &probe.streams, &out_ext, &self.settings.processing);
        }

        let mut quality_summaries = Vec::new();
        if let Some(probe) = self.probe_result.as_ref() {
            let src_size = std::fs::metadata(input_path).ok().map(|m| m.len());
            quality_summaries = ffgui_core::batch::apply_quality_to_job(
                &mut job,
                &self.settings.video_quality,
                &self.settings.audio_quality,
                Some(probe),
                src_size,
            );
        }

        quality_summaries.extend(job.all_notes().map(|w| format!("⚠ {}", w)));
        Some((job, quality_summaries))
    }

    pub fn is_stream_hw_encoded(&self, stream: &OutStream) -> bool {
        match &stream.codec {
            CodecConfig::Encode { id, .. } => {
                self.catalog.get_codec(id).map(|c| c.hw.is_some()).unwrap_or(false)
            }
            _ => false,
        }
    }

    pub fn build_job_args(&self, job: &Job) -> Vec<String> {
        let hwaccel = if self.settings.hwaccel_decode == "disabled" || self.settings.hwaccel_decode == "none" {
            None
        } else if self.settings.hwaccel_decode == "auto" {
            let uses_gpu = job.output.streams.iter().any(|s| self.is_stream_hw_encoded(s));
            let det_has_gpu = self.gpu_detection.as_ref().map(|d| d.has_any_hw_encoder()).unwrap_or(false);
            if uses_gpu || det_has_gpu {
                Some("auto")
            } else {
                None
            }
        } else {
            Some(self.settings.hwaccel_decode.as_str())
        };

        let mut args = CommandBuilder::build_with_options(
            job,
            &self.catalog,
            self.settings.vaapi_device.as_deref(),
            hwaccel,
        );

        if !args.iter().any(|a| a == "-loglevel") {
            let lvl = if self.settings.log_level.is_empty() {
                "info".to_string()
            } else {
                self.settings.log_level.clone()
            };
            args.insert(0, lvl);
            args.insert(0, "-loglevel".to_string());
        }

        args
    }

    /// Calcola il nome del file provvisorio `.part` per un output definitivo:
    /// stessa cartella, `<stem>.part.<ext>`.
    pub fn part_name_for(final_path: &Path) -> (PathBuf, PathBuf) {
        let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
        let stem = final_path.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
        let ext = final_path.extension().and_then(|s| s.to_str()).unwrap_or("mkv");
        let part = parent.join(format!("{}.part.{}", stem, ext));
        (part, final_path.to_path_buf())
    }

    /// Prepares atomic .part output path, creating parent directory on disk (A1).
    pub fn prepare_output_part(job: &mut Job) -> std::io::Result<(PathBuf, PathBuf)> {
        let final_path = job.output.path.clone();
        let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let (part, final_path) = Self::part_name_for(&final_path);
        job.output.path = part.clone();
        Ok((part, final_path))
    }

    pub fn begin_output(&mut self, job: &mut Job) -> std::io::Result<(PathBuf, PathBuf)> {
        let (part, final_path) = Self::prepare_output_part(job)?;
        self.current_part_file = Some((part.clone(), final_path.clone()));
        Ok((part, final_path))
    }

    pub fn start_current_job(&mut self) {
        if self.is_running {
            return;
        }

        let Some((mut job, quality_lines)) = self.build_job_with_quality() else {
            return;
        };

        let issues = validate_job(&job, &self.catalog);
        if let Some(err) = issues.iter().find(|i| i.is_error()) {
            self.set_toast(trf!("Impossibile avviare: {}", "Cannot start: {}", err.message));
            self.logs.push((trf!("ERRORE VALIDAZIONE: {}", "VALIDATION ERROR: {}", err.message), true));
            return;
        }

        let (part_path, final_dest) = match self.begin_output(&mut job) {
            Ok(res) => res,
            Err(e) => {
                self.set_toast(trf!("Impossibile creare cartella di output: {}", "Cannot create output folder: {}", e));
                self.logs.push((trf!("ERRORE I/O: {}", "I/O ERROR: {}", e), true));
                return;
            }
        };

        let args = self.build_job_args(&job);
        let total_dur = if let Some(d) = self.duration {
            Some(d)
        } else if let Some(probe_dur) = self.probe_result.as_ref().and_then(|p| p.duration_s) {
            if let Some(ss) = self.start_time {
                Some((probe_dur - ss).max(0.1))
            } else {
                Some(probe_dur)
            }
        } else {
            None
        };

        let uses_gpu = job.output.streams.iter().any(|s| self.is_stream_hw_encoded(s));

        let cmd_str = format!("$ {} {}", self.ffmpeg_bin().display(), args.join(" "));
        match Runner::start_ffmpeg_with_program(&self.ffmpeg_bin(), args, total_dur) {
            Ok((controller, rx)) => {
                self.is_running = true;
                self.active_queue_item_id = None;
                self.logs.clear();
                self.logs.push((cmd_str, false));
                for line in &quality_lines {
                    self.logs.push((line.clone(), false));
                }
                self.current_progress = Some(0.0);
                self.current_speed = None;
                self.current_fps = None;
                self.exit_status = None;

                let task = RunningTask {
                    item_id: None,
                    desc: format!("{:?}", final_dest.file_name().unwrap_or_default()),
                    controller: controller.clone(),
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite: job.output.overwrite,
                    uses_gpu,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                };
                self.running_tasks.push(task);
                self.runner_controller = Some(controller);
                self.overwrite_ok = None; // il consenso vale per una conversione sola
            }
            Err(e) => {
                self.logs.push((trf!("Errore avvio processo: {}", "Error starting the process: {}", e), true));
                self.exit_status = Some(Err(e.to_string()));
            }
        }
    }

    pub fn start_sample_test_job(&mut self, sample_dur: f64) {
        if self.is_running {
            return;
        }

        let Some(mut job) = self.build_current_job() else {
            self.set_toast(tr("Seleziona prima un file di input", "Select an input file first"));
            return;
        };

        let issues = validate_job(&job, &self.catalog);
        if let Some(err) = issues.iter().find(|i| i.is_error()) {
            self.set_toast(trf!("Impossibile avviare prova: {}", "Cannot start test: {}", err.message));
            self.logs.push((trf!("ERRORE VALIDAZIONE: {}", "VALIDATION ERROR: {}", err.message), true));
            return;
        }

        let parent = job.output.path.parent().unwrap_or_else(|| Path::new("."));
        let stem = job.output.path.file_stem().and_then(|s| s.to_str()).unwrap_or("sample");
        let ext = job.output.path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
        let sample_path = parent.join(format!("{}_test_{}s.{}", stem, sample_dur as i64, ext));
        job.output.path = sample_path;

        let (part_path, final_dest) = match self.begin_output(&mut job) {
            Ok(res) => res,
            Err(e) => {
                self.set_toast(trf!("Impossibile creare cartella di output: {}", "Cannot create output folder: {}", e));
                self.logs.push((trf!("ERRORE I/O: {}", "I/O ERROR: {}", e), true));
                return;
            }
        };
        job.input.duration = Some(sample_dur);

        let uses_gpu = job.output.streams.iter().any(|s| self.is_stream_hw_encoded(s));

        let args = self.build_job_args(&job);
        let cmd_str = format!("$ {} {}", self.ffmpeg_bin().display(), args.join(" "));
        match Runner::start_ffmpeg_with_program(&self.ffmpeg_bin(), args, Some(sample_dur)) {
            Ok((controller, rx)) => {
                self.is_running = true;
                self.active_queue_item_id = None;
                self.logs.clear();
                self.logs.push((cmd_str, false));
                self.current_progress = Some(0.0);
                self.current_speed = None;
                self.current_fps = None;
                self.exit_status = None;

                let task = RunningTask {
                    item_id: None,
                    desc: trf!("Prova 10s: {:?}", "10s test: {:?}", final_dest.file_name().unwrap_or_default()),
                    controller: controller.clone(),
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite: true, // la prova precedente non serve più
                    uses_gpu,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                };
                self.running_tasks.push(task);
                self.runner_controller = Some(controller);
            }
            Err(e) => {
                self.logs.push((trf!("Errore avvio test campione: {}", "Error starting the test: {}", e), true));
                self.exit_status = Some(Err(e.to_string()));
            }
        }
    }

    /// C'è qualcosa che la chiusura del programma interromperebbe?
    pub fn is_working(&self) -> bool {
        self.is_running || self.is_queue_running || self.upscale.running || self.upscale.engines.is_busy() || self.preview_tools.compare_running() || self.preview_tools.exporting()
    }

    /// Chiusura del programma: nessun ffmpeg deve continuare di nascosto, e un file a metà
    /// non serve a nessuno.
    pub fn stop_conversions(&mut self) {
        self.preview_tools.kill();
        self.is_queue_running = false;
        for task in self.running_tasks.drain(..) {
            task.controller.kill_now();
            if let Some((part, _)) = task.part_file {
                let _ = std::fs::remove_file(part);
            }
        }
        if let Some(c) = self.runner_controller.take() {
            c.kill_now();
        }
    }

    pub fn cancel_current_job(&mut self) {
        for task in &self.running_tasks {
            task.controller.cancel();
        }
        if let Some(ref controller) = self.runner_controller {
            controller.cancel();
        }
        self.logs.push((tr("Richiesta interruzione processo inviata...", "Process interrupt request sent...").into(), true));
    }

    pub fn start_queue(&mut self) {
        if !self.queue.has_pending() {
            self.set_toast(tr("Nessun lavoro in attesa nella coda", "No jobs waiting in the queue"));
            return;
        }

        self.is_queue_running = true;
        self.spawn_next_queue_jobs();
    }

    pub fn stop_queue(&mut self) {
        self.is_queue_running = false;
        for task in &self.running_tasks {
            task.controller.cancel();
        }
        if let Some(ref ctrl) = self.runner_controller {
            ctrl.cancel();
        }
        self.set_toast(tr("Coda fermata dall'utente", "Queue stopped by user"));
    }

    /// Prepares and starts an individual queue item as a RunningTask
    fn spawn_queue_item(&mut self, item_id: usize) -> Result<RunningTask, String> {
        let (step, desc, item_duration_s, is_mux) = {
            let Some(item) = self.queue.find_mut(item_id) else {
                return Err(tr("Elemento non trovato", "Item not found").to_string());
            };
            item.status = StepStatus::Running;
            // L'unico FfmpegArgs che dipende da un altro lavoro è l'inserimento dei sottotitoli.
            (item.step.clone(), item.description.clone(), item.duration_s, item.depends_on.is_some())
        };

        match step {
            StepKind::Ffmpeg(mut job) => {
                let (part_path, final_dest) = Self::prepare_output_part(&mut job)
                    .map_err(|e| trf!("Errore creazione cartella destinazione: {}", "Error creating destination folder: {}", e))?;

                let issues = validate_job(&job, &self.catalog);
                if let Some(err) = issues.iter().find(|i| i.is_error()) {
                    return Err(trf!("Errore validazione: {}", "Validation error: {}", err.message));
                }

                let uses_gpu = job.output.streams.iter().any(|s| self.is_stream_hw_encoded(s));
                let args = self.build_job_args(&job);
                let cmd_str = format!("$ {} {}", self.ffmpeg_bin().display(), args.join(" "));
                let dur = item_duration_s.or(job.input.duration);
                let (ctrl, rx) = Runner::start_ffmpeg_with_program(&self.ffmpeg_bin(), args, dur)
                    .map_err(|e| e.to_string())?;

                self.logs.push((format!("[#{}] {}", item_id, cmd_str), false));

                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller: ctrl,
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite: job.output.overwrite,
                    uses_gpu,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
            StepKind::Transcribe(transcribe_job) => {
                let (ctrl, rx) = WhisperBackend::start_transcription(&transcribe_job, None)
                    .map_err(|e| e.to_string())?;
                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller: ctrl,
                    rx,
                    part_file: None,
                    overwrite: false,
                    uses_gpu: false,
                    exclusive: Some(Exclusive::Whisper),
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
            StepKind::FfmpegArgs { mut args, duration_s } => {
                let dur = item_duration_s.or(duration_s);
                // Si scrive su un file provvisorio: un errore non lascia un video rotto col nome giusto.
                let part_file = args.last_mut().filter(|_| is_mux).map(|out| {
                    let (part, final_dest) = Self::part_name_for(Path::new(out.as_str()));
                    *out = part.to_string_lossy().into_owned();
                    (part, final_dest)
                });
                let cmd_str = format!("$ {} {}", self.ffmpeg_bin().display(), args.join(" "));
                let (ctrl, rx) = Runner::start_ffmpeg_with_program(&self.ffmpeg_bin(), args, dur)
                    .map_err(|e| e.to_string())?;

                self.logs.push((format!("[#{}] {}", item_id, cmd_str), false));

                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller: ctrl,
                    rx,
                    part_file,
                    overwrite: true, // il nome libero, o il consenso, è già deciso accodando
                    uses_gpu: false,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
            StepKind::BurnSubtitles { job, srt, pipeline_id } => {
                let sub_path = FfmpegBackend::prepare_safe_subtitle_file(&srt, &pipeline_id)
                    .map_err(|e| trf!("Errore preparazione sottotitoli: {}", "Error preparing subtitles: {}", e))?;
                let filter = FfmpegBackend::burn_subtitles_filter(&sub_path);

                let mut burn_job = *job;
                if let Some(v_stream) = burn_job.output.streams.iter_mut()
                    .find(|s| s.kind == StreamKind::Video)
                {
                    v_stream.filters.push(filter);
                }

                let (part_path, final_dest) = Self::prepare_output_part(&mut burn_job)
                    .map_err(|e| trf!("Errore creazione cartella: {}", "Error creating folder: {}", e))?;

                let issues = validate_job(&burn_job, &self.catalog);
                if let Some(err) = issues.iter().find(|i| i.is_error()) {
                    return Err(trf!("Errore validazione: {}", "Validation error: {}", err.message));
                }

                let uses_gpu = burn_job.output.streams.iter().any(|s| self.is_stream_hw_encoded(s));
                let args = self.build_job_args(&burn_job);
                let cmd_str = format!("$ {} {}", self.ffmpeg_bin().display(), args.join(" "));
                let dur = item_duration_s.or(burn_job.input.duration);
                let (ctrl, rx) = Runner::start_ffmpeg_with_program(&self.ffmpeg_bin(), args, dur)
                    .map_err(|e| e.to_string())?;

                self.logs.push((format!("[#{}] {}", item_id, cmd_str), false));

                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller: ctrl,
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite: burn_job.output.overwrite,
                    uses_gpu,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
            StepKind::FfmpegTemplate { input, output, template, batch } => {
                let overwrite = batch.overwrite;
                let (part_path, final_dest) = {
                    let parent = output.parent().unwrap_or_else(|| Path::new("."));
                    let stem = output.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
                    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("mkv");
                    let part = parent.join(format!("{}.part.{}", stem, ext));
                    (part, output.clone())
                };

                let uses_gpu = template.video_rule.as_ref().map(|v| {
                    self.catalog.get_codec(&v.codec_id).map(|c| c.hw.is_some()).unwrap_or(false)
                }).unwrap_or(false);

                let controller = ProcessController::new_empty();
                let controller_thread = controller.clone();

                let (tx, rx) = std::sync::mpsc::channel();
                let ffprobe_bin = self.ffprobe_bin();
                let ffmpeg_bin = self.ffmpeg_bin();
                let catalog = self.catalog.clone();
                let vaapi_device = self.settings.vaapi_device.clone();
                let hwaccel_decode = self.settings.hwaccel_decode.clone();
                let log_level = self.settings.log_level.clone();
                let det_has_gpu = self.gpu_detection.as_ref().map(|d| d.has_any_gpu()).unwrap_or(false);
                let part_path_clone = part_path.clone();
                let final_dest_clone = final_dest.clone();

                thread::spawn(move || {
                    let started = std::time::Instant::now();
                    let blog = batch.log.clone();
                    let mut record = ffgui_core::batch_log::FileRecord {
                        input: input.clone(),
                        output: final_dest_clone.clone(),
                        input_bytes: std::fs::metadata(&input).map(|m| m.len()).unwrap_or(0),
                        ..Default::default()
                    };
                    if !batch.profile_name.is_empty() {
                        record.details.push(trf!("Profilo: {}", "Profile: {}", ffgui_core::batch::profile_display_name(&batch.profile_name)));
                    }
                    let finish_record = |rec: &mut ffgui_core::batch_log::FileRecord, ok: bool, status: String| {
                        rec.ok = ok;
                        rec.status = status;
                        rec.elapsed_s = started.elapsed().as_secs_f64();
                        if let Some(ref l) = blog {
                            l.log(&format!("{} — {}", rec.input.display(), rec.status));
                            l.record(rec);
                        }
                    };
                    if let Some(ref l) = blog {
                        l.log(&trf!("Inizio: {}", "Start: {}", input.display()));
                    }
                    if controller_thread.is_cancelled() {
                        let _ = tx.send(Event::Failed {
                            reason: tr("Processo annullato dall'utente", "Process cancelled by user").to_string(),
                        });
                        return;
                    }

                    // Background probe without blocking GUI frame
                    let probe = match ffgui_core::probe::probe_file_with_program(&ffprobe_bin, &input) {
                        Ok(p) => p,
                        Err(e) => {
                            let _ = tx.send(Event::Failed {
                                reason: trf!("Errore analisi file {}: {}", "Error analyzing file {}: {}", input.display(), e),
                            });
                            return;
                        }
                    };

                    if controller_thread.is_cancelled() {
                        let _ = tx.send(Event::Failed {
                            reason: tr("Processo annullato dall'utente", "Process cancelled by user").to_string(),
                        });
                        return;
                    }

                    let mut job = template.instantiate(&input, &output, &probe.streams);
                    let parent = part_path_clone.parent().unwrap_or_else(|| Path::new("."));
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        let _ = tx.send(Event::Failed {
                            reason: trf!("Errore creazione cartella destinazione: {}", "Error creating destination folder: {}", e),
                        });
                        return;
                    }
                    job.output.path = part_path_clone.clone();

                    let src_size = std::fs::metadata(&input).ok().map(|m| m.len());
                    let quality_lines = ffgui_core::batch::apply_quality_to_job(
                        &mut job,
                        &template.video_quality,
                        &template.audio_quality,
                        Some(&probe),
                        src_size,
                    );
                    record.details.extend(quality_lines.iter().cloned());
                    record.warnings.extend(job.all_notes().cloned());
                    record.duration_s = probe.duration_s;
                    // Stima "grezza" (senza taratura) per aggiornare la taratura a fine lavoro
                    let estimate_raw = ffgui_core::size_estimator::estimate_job_size_raw(&job, &catalog, Some(&probe));
                    record.estimated_bytes = Some((estimate_raw as f64
                        * ffgui_core::calibration::main_encoder(&job)
                            .map(|e| ffgui_core::calibration::factor(&e))
                            .unwrap_or(1.0)) as u64);
                    for line in quality_lines.into_iter().chain(job.all_notes().map(|w| format!("⚠ {}", w))) {
                        if let Some(ref l) = blog {
                            l.log(&line);
                        }
                        let _ = tx.send(Event::Log { line, is_stderr: false });
                    }

                    let issues = validate_job(&job, &catalog);
                    if let Some(err) = issues.iter().find(|i| i.is_error()) {
                        let reason = trf!("Errore validazione: {}", "Validation error: {}", err.message);
                        finish_record(&mut record, false, trf!("ERRORE — {}", "ERROR — {}", reason));
                        let _ = tx.send(Event::Failed { reason });
                        return;
                    }

                    let hwaccel = if hwaccel_decode == "disabled" || hwaccel_decode == "none" {
                        None
                    } else if hwaccel_decode == "auto" {
                        let job_uses_gpu = job.output.streams.iter().any(|s| match &s.codec {
                            CodecConfig::Encode { id, .. } => catalog.get_codec(id).map(|c| c.hw.is_some()).unwrap_or(false),
                            _ => false,
                        });
                        if job_uses_gpu || det_has_gpu {
                            Some("auto")
                        } else {
                            None
                        }
                    } else {
                        Some(hwaccel_decode.as_str())
                    };

                    let mut args = CommandBuilder::build_with_options(
                        &job,
                        &catalog,
                        vaapi_device.as_deref(),
                        hwaccel,
                    );

                    if !args.iter().any(|a| a == "-loglevel") {
                        let lvl = if log_level.is_empty() {
                            "info".to_string()
                        } else {
                            log_level.clone()
                        };
                        args.insert(0, lvl);
                        args.insert(0, "-loglevel".to_string());
                    }

                    let cmd_str = format!("$ {} {}", ffmpeg_bin.display(), args.join(" "));
                    record.command = ffgui_core::builder::CommandBuilder::to_preview_string(&args);
                    if let Some(ref l) = blog {
                        l.log(&cmd_str);
                    }
                    let _ = tx.send(Event::Log {
                        line: cmd_str,
                        is_stderr: false,
                    });

                    let dur = item_duration_s.or(probe.duration_s);
                    let (sub_ctrl, sub_rx) = match Runner::start_ffmpeg_with_program(&ffmpeg_bin, args, dur) {
                        Ok(res) => res,
                        Err(e) => {
                            let reason = trf!("Errore avvio ffmpeg: {}", "Error starting ffmpeg: {}", e);
                            finish_record(&mut record, false, trf!("ERRORE — {}", "ERROR — {}", reason));
                            let _ = tx.send(Event::Failed { reason });
                            return;
                        }
                    };

                    controller_thread.attach_from(&sub_ctrl);
                    if controller_thread.is_cancelled() {
                        sub_ctrl.cancel();
                    }

                    let mut exit_code: Option<i32> = None;
                    while let Ok(event) = sub_rx.recv() {
                        match event {
                            Event::Finished { exit_code: c } => {
                                exit_code = Some(c);
                            }
                            Event::Failed { reason } => {
                                finish_record(&mut record, false, trf!("ERRORE — {}", "ERROR — {}", reason));
                                let _ = tx.send(Event::Failed { reason });
                                return;
                            }
                            Event::Log { ref line, is_stderr } => {
                                if let Some(ref l) = blog {
                                    if !ffgui_core::batch_log::is_ffmpeg_stats_line(line) && is_stderr {
                                        l.log(line);
                                    }
                                }
                                let _ = tx.send(event);
                            }
                            other => {
                                let _ = tx.send(other);
                            }
                        }
                    }
                    let code = exit_code.unwrap_or(-1);
                    if code != 0 {
                        let status = if controller_thread.is_cancelled() {
                            tr("ANNULLATO", "CANCELLED").to_string()
                        } else {
                            trf!("ERRORE — ffmpeg uscito con codice {}", "ERROR — ffmpeg exited with code {}", code)
                        };
                        finish_record(&mut record, false, status);
                        let _ = tx.send(Event::Finished { exit_code: code });
                        return;
                    }

                    // Verifica del file prodotto (D7): se non è integro resta come .part
                    if batch.verify {
                        let _ = tx.send(Event::Log { line: tr("Verifica del file prodotto...", "Verifying the produced file...").to_string(), is_stderr: false });
                        match ffgui_core::verify::verify_output(&ffmpeg_bin, &ffprobe_bin, &part_path_clone, &job, &probe) {
                            Ok(desc) => {
                                record.verification = Some(format!("OK ({})", desc));
                                let _ = tx.send(Event::Log { line: trf!("✔ Verifica superata: {}", "✔ Verification passed: {}", desc), is_stderr: false });
                            }
                            Err(e) => {
                                record.output = part_path_clone.clone();
                                record.output_bytes = std::fs::metadata(&part_path_clone).map(|m| m.len()).unwrap_or(0);
                                record.verification = Some(trf!("NON SUPERATA: {}", "FAILED: {}", e));
                                finish_record(&mut record, false, tr("ERRORE — verifica non superata (file lasciato come .part)", "ERROR — verification failed (file left as .part)").to_string());
                                let _ = tx.send(Event::Failed {
                                    reason: ffgui_core::verify::failure_reason(&e),
                                });
                                return;
                            }
                        }
                    }

                    // Controllo qualità (D2)
                    if batch.quality_check != ffgui_core::verify::QualityCheck::Off {
                        let _ = tx.send(Event::Log { line: tr("Misura della qualità rispetto al sorgente...", "Measuring quality against the source...").to_string(), is_stderr: false });
                        if let Some(q) = ffgui_core::verify::measure_quality(&ffmpeg_bin, &part_path_clone, &job, &probe, batch.quality_check) {
                            let _ = tx.send(Event::Log { line: trf!("Qualità: {}", "Quality: {}", q), is_stderr: false });
                            record.quality_score = Some(q);
                        }
                    }

                    // Taratura delle stime (D3)
                    record.output_bytes = std::fs::metadata(&part_path_clone).map(|m| m.len()).unwrap_or(0);
                    if job.input.start_time.is_none() && job.input.duration.is_none() {
                        if let Some(enc) = ffgui_core::calibration::main_encoder(&job) {
                            ffgui_core::calibration::record(&enc, estimate_raw, record.output_bytes);
                        }
                    }
                    finish_record(&mut record, true, "OK".to_string());
                    let _ = tx.send(Event::Finished { exit_code: 0 });
                });

                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller,
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite,
                    uses_gpu,
                    exclusive: None,
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
            StepKind::Upscale(upscale_job) => {
                let final_dest = upscale_job.output.clone();
                let parent = final_dest.parent().unwrap_or_else(|| Path::new("."));
                std::fs::create_dir_all(parent)
                    .map_err(|e| trf!("Errore creazione cartella destinazione: {}", "Error creating destination folder: {}", e))?;
                let (part_path, final_dest) = Self::part_name_for(&final_dest);
                let ffmpeg = self.ffmpeg_bin();
                let worker = std::env::current_exe()
                    .map_err(|e| trf!("percorso del programma: {}", "program path: {}", e))?;
                let (ctrl, rx) = upscale_job.start(&ffmpeg, &part_path, &worker)?;
                self.logs.push((
                    format!("[#{}] Upscaling: {} -> {}", item_id, upscale_job.input.display(), final_dest.display()),
                    false,
                ));
                Ok(RunningTask {
                    item_id: Some(item_id),
                    desc,
                    controller: ctrl,
                    rx,
                    part_file: Some((part_path, final_dest)),
                    overwrite: false,
                    uses_gpu: true,
                    exclusive: Some(Exclusive::Upscale),
                    progress: 0.0,
                    speed: None,
                    fps: None,
                })
            }
        }
    }

    /// Spawns pending queue jobs up to parallel_jobs limit, respecting GPU concurrency (Section 4.1)
    pub fn spawn_next_queue_jobs(&mut self) {
        if !self.is_queue_running {
            return;
        }

        let max_parallel = self.settings.parallel_jobs.max(1);
        let max_gpu = self.settings.max_gpu_sessions.max(1);

        while self.running_tasks.len() < max_parallel {
            // Gruppi già in esecuzione: un lavoro dello stesso gruppo aspetta,
            // senza fermare i lavori dietro di lui.
            let running_exclusive: Vec<Exclusive> = self.running_tasks.iter().filter_map(|t| t.exclusive).collect();
            // Un Upscale aspetta anche durante un singolo lavoro o un confronto.
            let single_upscale_running = self.upscale.running || self.preview_tools.upscale_compare_running();
            let next_id = self.queue.next_runnable_where(|step| match step.exclusive() {
                Some(Exclusive::Upscale) => !running_exclusive.contains(&Exclusive::Upscale) && !single_upscale_running,
                Some(group) => !running_exclusive.contains(&group),
                None => true,
            });
            let Some(next_id) = next_id else {
                break;
            };

            // Check GPU limit if next job uses GPU
            let next_uses_gpu = self.queue.items.iter().find(|i| i.id == next_id).map(|item| {
                match &item.step {
                    StepKind::Ffmpeg(job) => job.output.streams.iter().any(|s| {
                        match &s.codec {
                            CodecConfig::Encode { id, .. } => self.catalog.get_codec(id).map(|c| c.hw.is_some()).unwrap_or(false),
                            _ => false,
                        }
                    }),
                    StepKind::BurnSubtitles { job, .. } => job.output.streams.iter().any(|s| {
                        match &s.codec {
                            CodecConfig::Encode { id, .. } => self.catalog.get_codec(id).map(|c| c.hw.is_some()).unwrap_or(false),
                            _ => false,
                        }
                    }),
                    StepKind::FfmpegTemplate { template, .. } => {
                        template.video_rule.as_ref().map(|v| {
                            self.catalog.get_codec(&v.codec_id).map(|c| c.hw.is_some()).unwrap_or(false)
                        }).unwrap_or(false)
                    }
                    // L'upscaling usa la GPU (nessun ripiego CPU).
                    StepKind::Upscale(_) => true,
                    _ => false,
                }
            }).unwrap_or(false);

            if next_uses_gpu {
                let current_gpu_count = self.running_tasks.iter().filter(|t| t.uses_gpu).count();
                if current_gpu_count >= max_gpu {
                    break; // Wait for a GPU task to finish
                }
            }

            match self.spawn_queue_item(next_id) {
                Ok(task) => {
                    self.logs.push((trf!("[Coda #{}] Avvio: {}", "[Queue #{}] Start: {}", next_id, task.desc), false));
                    self.running_tasks.push(task);
                    self.is_running = true;
                }
                Err(err) => {
                    if let Some(it) = self.queue.find_mut(next_id) {
                        it.status = StepStatus::Failed;
                        it.error_message = Some(err.clone());
                    }
                    let cancelled = self.queue.cascade_cancel_dependencies();
                    for c_id in cancelled {
                        self.logs.push((
                            trf!("[Coda] Lavoro dipendente #{} annullato perché il lavoro #{} è fallito", "[Queue] Dependent job #{} cancelled because job #{} failed", c_id, next_id),
                            true,
                        ));
                    }
                    self.logs.push((trf!("[Coda #{}] Errore: {}", "[Queue #{}] Error: {}", next_id, err), true));
                }
            }
        }

        // La coda NON deve spegnersi mentre aspetta: la condizione finale usa
        // next_runnable_id senza filtro.
        if self.running_tasks.is_empty() && (!self.queue.has_pending() || self.queue.next_runnable_id().is_none()) {
            self.is_queue_running = false;
            self.is_running = false;
        }
    }

    #[allow(dead_code)]
    pub fn process_next_queue_item(&mut self) {
        self.spawn_next_queue_jobs();
    }

    pub fn start_subtitles_pipeline(&mut self) {
        if self.is_running {
            self.set_toast(tr("Un lavoro è già in esecuzione", "A job is already running"));
            return;
        }

        let Some(input_path) = self.input_path.clone() else {
            self.set_toast(tr("Seleziona prima un file video/audio di input", "Select a video or audio file first"));
            return;
        };

        let (Some(wanted_output), Some(output_path)) = (self.output_path.clone(), self.final_output()) else {
            self.set_toast(tr("Seleziona una destinazione di salvataggio", "Select a save destination"));
            return;
        };

        // Bug 3.1: Check if audio stream exists in input file
        if self.subtitle_options.custom_sub_file.is_none() {
            let has_audio = self
                .probe_result
                .as_ref()
                .map(|p| p.streams.iter().any(|s| s.kind == StreamKind::Audio))
                .unwrap_or(true);

            if !has_audio {
                self.set_toast(tr("Nessuna traccia audio presente nel file", "No audio track present in the file"));
                return;
            }
        }

        if self.subtitle_options.custom_sub_file.is_none()
            && !self.whisper_env_ready.load(Ordering::SeqCst)
        {
            self.set_toast(tr("L'ambiente Whisper non è pronto. Clicca su 'Installa ambiente Whisper'!", "The Whisper environment is not ready. Click 'Install Whisper environment'!"));
            return;
        }

        // Le tracce da tenere sono quelle attive nella pagina Converti.
        let enabled_track = |kind: StreamKind| {
            self.stream_controls.iter().find(|c| c.kind == kind && c.enabled).map(|c| c.source_index).unwrap_or(0)
        };
        let video_index = enabled_track(StreamKind::Video);
        let audio_index = enabled_track(StreamKind::Audio);
        let audio_track = self.subtitle_options.selected_audio_track;

        let overwrite = self.overwrite_ok.as_ref() == Some(&output_path);
        let src = SubtitleSource {
            input: input_path,
            output: output_path,
            custom_srt: self.subtitle_options.custom_sub_file.clone(),
            srt_output: (self.subtitle_options.mode == SubtitleMode::TranscribeOnly)
                .then(|| self.free_output(&wanted_output.with_extension("srt"))),
            overwrite,
            duration_s: self.duration.or_else(|| self.probe_result.as_ref().and_then(|p| p.duration_s)),
            start_time: self.start_time,
            duration: self.duration,
            video_index,
            audio_index,
            audio_track,
        };
        self.enqueue_subtitles(src);

        self.overwrite_ok = None;
        self.set_toast(tr("Pipeline sottotitoli accodata ed avviata!", "Subtitle pipeline queued and started!"));
        self.start_queue();
    }

    /// Accoda i tre passaggi (estrazione audio, trascrizione, mux/burn) di un
    /// lavoro sottotitoli. La coda può essere già in esecuzione.
    fn enqueue_subtitles(&mut self, src: SubtitleSource) {
        let lang_opt = if self.subtitle_options.language == "auto" || self.subtitle_options.language.trim().is_empty() {
            None
        } else {
            Some(self.subtitle_options.language.trim().to_string())
        };
        let mode = self.subtitle_options.mode;
        let name = src.input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

        // Bug 3.7: Generate unique pipeline ID for temporary files
        let pipeline_id = format!(
            "{}_{}",
            self.queue.len(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );

        let mut transcribe_id: Option<usize> = None;

        let srt_output = if let Some(ref custom_sub) = src.custom_srt {
            custom_sub.clone()
        } else {
            let _ = Storage::ensure_dirs();
            let cache_dir = Storage::cache_dir();
            let temp_wav = cache_dir.join(format!("sub_audio_{}.wav", pipeline_id));

            let srt_out = match mode {
                SubtitleMode::TranscribeOnly => src.srt_output.clone().unwrap_or_else(|| cache_dir.join(format!("sub_transcribed_{}.srt", pipeline_id))),
                _ => cache_dir.join(format!("sub_transcribed_{}.srt", pipeline_id)),
            };

            // Step 1: Extract Audio (Bug 3.1: pass selected_audio_track)
            let extract_args = FfmpegBackend::build_extract_audio_args(&src.input, &temp_wav, src.audio_track);
            let extract_id = self.queue.push_with_duration(
                trf!("1. Estrazione audio #{} per Whisper ({})", "1. Audio extraction #{} for Whisper ({})", src.audio_track, name),
                StepKind::FfmpegArgs {
                    args: extract_args,
                    duration_s: src.duration_s,
                },
                src.duration_s,
            );

            // Step 2: Transcribe
            let transcribe_job = TranscribeJob {
                audio_file: temp_wav,
                output_file: srt_out.clone(),
                model: self.subtitle_options.model.clone(),
                language: lang_opt.clone(),
                device: self.subtitle_options.device.clone(),
                compute_type: self.subtitle_options.compute_type.clone(),
                vad_filter: self.subtitle_options.vad_filter,
            };
            transcribe_id = Some(self.queue.push_dependent(
                trf!("2. Trascrizione Whisper ({}) — {}", "2. Whisper transcription ({}) — {}", self.subtitle_options.model, name),
                StepKind::Transcribe(transcribe_job),
                src.duration_s,
                extract_id,
            ));

            srt_out
        };

        // Step 3: Mux or Burn
        match mode {
            SubtitleMode::ExtractAndTranscribeTrack => {
                let mux_args = FfmpegBackend::build_mux_subtitles_args(
                    &src.input,
                    &srt_output,
                    &src.output,
                    lang_opt.as_deref(),
                    true,
                );
                let mux_step = StepKind::FfmpegArgs {
                    args: mux_args,
                    duration_s: src.duration_s,
                };
                let desc = trf!("3. Mux sottotitoli in {:?}", "3. Mux subtitles into {:?}", src.output.file_name().unwrap_or_default());
                match transcribe_id {
                    Some(dep) => {
                        self.queue.push_dependent(desc, mux_step, src.duration_s, dep);
                    }
                    None => {
                        self.queue.push_with_duration(desc, mux_step, src.duration_s);
                    }
                }
            }
            SubtitleMode::BurnIntoVideo => {
                let mut burn_job = Job::new(&src.input, &src.output);
                burn_job.output.overwrite = src.overwrite;
                burn_job.input.start_time = src.start_time;
                burn_job.input.duration = src.duration;

                // Codec della modalità "impressi": quello scelto nella pagina
                // Converti se c'è un file aperto, altrimenti il predefinito.
                let video_codec = if self.input_path.is_some() {
                    self.stream_controls.iter()
                        .find(|c| c.kind == StreamKind::Video && c.enabled)
                        .map(|c| {
                            if c.codec_id == "copy" {
                                self.catalog.default_for_kind(StreamKind::Video)
                                    .map(|d| d.id.clone())
                                    .unwrap_or_else(|| "libx264".to_string())
                            } else {
                                c.codec_id.clone()
                            }
                        })
                        .unwrap_or_else(|| "libx264".to_string())
                } else {
                    self.catalog.default_for_kind(StreamKind::Video)
                        .map(|d| d.id.clone())
                        .unwrap_or_else(|| "libx264".to_string())
                };

                let v_stream = OutStream::new_encode(StreamKind::Video, src.video_index, &video_codec, HashMap::new());
                burn_job.output.streams.push(v_stream);
                burn_job.output.streams.push(OutStream::new_copy(StreamKind::Audio, src.audio_index));

                // Bug 3.2 & 3.7: Queue BurnSubtitles step for execution-time safe copy
                let burn_step = StepKind::BurnSubtitles {
                    job: Box::new(burn_job),
                    srt: srt_output,
                    pipeline_id,
                };
                let desc = trf!("3. Codifica video con sottotitoli impressi in {:?}", "3. Video encoding with burned-in subtitles into {:?}", src.output.file_name().unwrap_or_default());
                match transcribe_id {
                    Some(dep) => {
                        self.queue.push_dependent(desc, burn_step, src.duration_s, dep);
                    }
                    None => {
                        self.queue.push_with_duration(desc, burn_step, src.duration_s);
                    }
                }
            }
            SubtitleMode::TranscribeOnly => {}
        }
    }

    /// Avvia la scansione multipla di una cartella o di una lista di file
    /// per i sottotitoli. Azzera la selezione precedente.
    pub fn start_subs_multi_scan(&mut self, what: ffgui_core::multi::Selection) {
        self.subs_multi = None;
        let (tx, rx) = std::sync::mpsc::channel();
        self.subs_multi_rx = Some(rx);
        let ffprobe = self.ffprobe_bin();
        thread::spawn(move || {
            let result = ffgui_core::multi::select(&ffprobe, &what, ffgui_core::multi::MultiKind::Subtitles);
            let _ = tx.send(result);
        });
    }

    /// Raccoglie il risultato della scansione multipla, se è pronto.
    pub fn poll_subs_multi(&mut self, ctx: &eframe::egui::Context) {
        if let Some(rx) = &self.subs_multi_rx {
            if let Ok(result) = rx.try_recv() {
                self.subs_multi = Some(result);
                self.subs_multi_rx = None;
                ctx.request_repaint();
            }
        }
    }

    /// Avvia i lavori sottotitoli per tutti i video della selezione multipla.
    /// Un video senza la traccia audio scelta viene saltato, non blocca gli altri.
    pub fn start_subtitles_multi(&mut self) {
        let Some(multi) = self.subs_multi.take() else {
            return;
        };
        let mode = self.subtitle_options.mode;
        let audio_track = self.subtitle_options.selected_audio_track;

        let default_dir = self.settings.default_output_dir.clone();
        let mut queued = 0usize;
        let mut skipped = 0usize;

        for (input, probe) in &multi.files {
            let name = input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

            // La n-esima traccia audio deve esistere in questo file.
            let audio_streams = probe.audio_streams();
            let Some(audio_stream) = audio_streams.get(audio_track) else {
                self.logs.push((
                    trf!("{}: manca la traccia audio {}", "{}: missing audio track {}", name, audio_track + 1),
                    true,
                ));
                skipped += 1;
                continue;
            };
            let audio_index = audio_stream.index;
            let video_index = probe
                .video_streams()
                .into_iter()
                .find(|s| !s.is_attached_pic)
                .map(|s| s.index)
                .unwrap_or(0);

            let dir = default_dir
                .clone()
                .or_else(|| input.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."));
            let wanted = subs_multi_output_path(&dir, input, mode);
            // Un file alla volta: free_output vede anche gli output già accodati,
            // così a.mp4 e a.avi non collidono.
            let output = self.free_output(&wanted);

            let src = SubtitleSource {
                input: input.clone(),
                output: output.clone(),
                custom_srt: None, // il .srt esterno è ignorato nel multi
                srt_output: (mode == SubtitleMode::TranscribeOnly).then(|| output.clone()),
                overwrite: false,
                duration_s: probe.duration_s,
                start_time: None,
                duration: None,
                video_index,
                audio_index,
                audio_track,
            };
            self.enqueue_subtitles(src);
            queued += 1;
        }
        // Il prossimo file singolo può avere una traccia sola.
        self.subtitle_options.selected_audio_track = 0;

        // Segnala i file non leggibili nel log.
        for (path, reason) in &multi.unreadable {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.logs.push((trf!("Non leggibile: {} — {}", "Unreadable: {} — {}", name, reason), true));
        }

        self.show_log_panel = true;
        self.dock_tab = DockTab::Queue;
        self.set_toast(trf!(
            "Sottotitoli: {} accodati, {} saltati",
            "Subtitles: {} queued, {} skipped",
            queued,
            skipped
        ));
        if queued > 0 {
            self.start_queue();
        }
    }
}

/// Nome d'uscita per un lavoro sottotitoli multiplo: `<nome>.srt` per
/// TranscribeOnly, `<nome>_sub.<ext>` per le altre modalità. L'estensione è
/// quella originale minuscola per mp4/mkv/mov/m4v, altrimenti mkv.
pub fn subs_multi_output_path(dir: &Path, input: &Path, mode: SubtitleMode) -> PathBuf {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into());
    match mode {
        SubtitleMode::TranscribeOnly => dir.join(format!("{}.srt", stem)),
        _ => {
            let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("");
            let ext = if matches!(ext.to_lowercase().as_str(), "mp4" | "mkv" | "mov" | "m4v") {
                ext.to_lowercase()
            } else {
                "mkv".to_string()
            };
            dir.join(format!("{}_sub.{}", stem, ext))
        }
    }
}

fn is_stats_line(s: &str) -> bool {
    let t = s.trim_start();
    let stripped = if t.starts_with('[') && t.contains("] ") {
        t.split_once("] ").map(|(_, r)| r).unwrap_or(t).trim_start()
    } else {
        t
    };
    stripped.starts_with("frame=") || stripped.starts_with("size=")
}

fn append_or_update_log(logs: &mut Vec<(String, bool)>, new_line: String, is_stderr: bool) {
    let is_stats = is_stats_line(&new_line);
    let can_update = if is_stats {
        if let Some((last, _)) = logs.last() {
            let last_prefix = if last.starts_with('[') && last.contains("] ") {
                last.split_once("] ").map(|(p, _)| p)
            } else {
                None
            };
            let new_prefix = if new_line.starts_with('[') && new_line.contains("] ") {
                new_line.split_once("] ").map(|(p, _)| p)
            } else {
                None
            };
            last_prefix == new_prefix && is_stats_line(last)
        } else {
            false
        }
    } else {
        false
    };

    if can_update {
        *logs.last_mut().unwrap() = (new_line, is_stderr);
    } else {
        logs.push((new_line, is_stderr));
        if logs.len() > 30000 {
            logs.drain(0..5000);
        }
    }
}

impl FfGuiApp {
    pub fn poll_runner_events(&mut self) {
        // Poll rx_events (for Whisper setup and direct runner channels)
        let mut toast_to_set = None;
        if let Some(ref rx) = self.rx_events {
            let mut finished = false;
            while let Ok(event) = rx.try_recv() {
                match event {
                    Event::Log { line, is_stderr } => {
                        append_or_update_log(&mut self.logs, line, is_stderr);
                    }
                    Event::Progress {
                        time_s,
                        percent,
                        speed,
                        fps,
                    } => {
                        self.current_time_s = Some(time_s);
                        self.current_progress = percent;
                        self.current_speed = speed;
                        self.current_fps = fps;
                    }
                    Event::Finished { exit_code } => {
                        finished = true;
                        self.exit_status = Some(Ok(exit_code));
                        if self.is_whisper_setup_running {
                            let ready = WhisperBackend::is_env_ready();
                            self.whisper_env_ready.store(ready, Ordering::SeqCst);
                            self.is_whisper_setup_running = false;
                            if ready {
                                toast_to_set = Some(tr("Ambiente Whisper installato con successo!", "Whisper environment installed successfully!").to_string());
                            } else {
                                toast_to_set = Some(tr("Installazione Whisper terminata ma ambiente non pronto.", "Whisper installation finished but environment not ready.").to_string());
                            }
                        }
                    }
                    Event::Failed { reason } => {
                        finished = true;
                        self.exit_status = Some(Err(reason.clone()));
                        self.logs.push((trf!("Errore: {}", "Error: {}", reason), true));
                        if self.is_whisper_setup_running {
                            self.is_whisper_setup_running = false;
                            toast_to_set = Some(trf!("Installazione Whisper fallita: {}", "Whisper installation failed: {}", reason));
                        }
                    }
                }
            }
            if finished {
                self.rx_events = None;
            }
        }
        if let Some(msg) = toast_to_set {
            self.set_toast(msg);
        }

        let mut finished_indices = Vec::new();

        for (idx, task) in self.running_tasks.iter_mut().enumerate() {
            let mut task_finished = false;
            let mut task_exit_code = None;
            let mut task_failed_reason = None;

            while let Ok(event) = task.rx.try_recv() {
                match event {
                    Event::Log { line, is_stderr } => {
                        let formatted_line = if let Some(id) = task.item_id {
                            format!("[#{}] {}", id, line)
                        } else {
                            line.clone()
                        };

                        if let Some(id) = task.item_id {
                            if let Some(item) = self.queue.find_mut(id) {
                                let is_stats = is_stats_line(&line);
                                if is_stats && item.logs.last().map(|l| is_stats_line(l)).unwrap_or(false) {
                                    *item.logs.last_mut().unwrap() = line.clone();
                                } else {
                                    item.logs.push(line.clone());
                                    if item.logs.len() > 10000 {
                                        item.logs.drain(0..1000);
                                    }
                                }
                            }
                        }

                        append_or_update_log(&mut self.logs, formatted_line, is_stderr);
                    }
                    Event::Progress {
                        time_s,
                        percent,
                        speed,
                        fps,
                    } => {
                        task.progress = percent.unwrap_or(0.0);
                        task.speed = speed;
                        task.fps = fps;

                        if task.item_id.is_none() {
                            self.current_time_s = Some(time_s);
                            self.current_progress = percent;
                            self.current_speed = speed;
                            self.current_fps = fps;
                        } else if let Some(id) = task.item_id {
                            if let Some(item) = self.queue.find_mut(id) {
                                if let Some(p) = percent {
                                    item.progress = p;
                                }
                            }
                        }
                    }
                    Event::Finished { exit_code } => {
                        task_finished = true;
                        task_exit_code = Some(exit_code);
                    }
                    Event::Failed { reason } => {
                        task_finished = true;
                        task_failed_reason = Some(reason);
                    }
                }
            }

            if task_finished {
                finished_indices.push((idx, task_exit_code, task_failed_reason));
            }
        }

        // Handle finished tasks in reverse order to preserve indices
        for (idx, mut exit_code_opt, mut failed_reason) in finished_indices.into_iter().rev() {
            let task = self.running_tasks.remove(idx);
            // Nessun parlato: la trascrizione è vuota e ffmpeg la rifiuterebbe con un errore oscuro.
            if exit_code_opt == Some(0) {
                if let Some(StepKind::Transcribe(t)) = task.item_id.and_then(|id| self.queue.find_mut(id)).map(|i| &i.step) {
                    if std::fs::metadata(&t.output_file).is_ok_and(|m| m.len() == 0) {
                        let _ = std::fs::remove_file(&t.output_file);
                        exit_code_opt = None;
                        failed_reason = Some(tr("Nessun parlato riconosciuto nel video", "No speech recognized in the video").to_string());
                    }
                }
            }
            let is_success = exit_code_opt == Some(0);

            if let Some((part_path, final_path)) = task.part_file {
                if is_success {
                    if part_path.exists() {
                        if let Some(parent) = final_path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        // Se nel frattempo è comparso un file con quel nome, non lo si tocca.
                        let wanted = final_path;
                        let final_path = if task.overwrite { wanted.clone() } else { naming::free_path(&wanted, naming::exists) };
                        if final_path != wanted {
                            self.logs.push((trf!("{} esiste già: salvato come {}", "{} already exists: saved as {}", wanted.display(), final_path.display()), false));
                        }
                        if let Err(e) = std::fs::rename(&part_path, &final_path) {
                            self.logs.push((trf!("Errore rinomina file definitivo: {}", "Error renaming final file: {}", e), true));
                        }
                    }
                } else if part_path.exists() {
                    if task.exclusive == Some(Exclusive::Upscale) {
                        // Per l'upscaling il file provvisorio non si cancella:
                        // si rinomina in <output>.partial, come mark_output_partial.
                        let partial = final_path.with_extension(format!(
                            "{}partial",
                            final_path.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
                        ));
                        match std::fs::rename(&part_path, &partial) {
                            Ok(()) => self.logs.push((
                                trf!("Output incompleto rinominato in {}", "Incomplete output renamed to {}", partial.display()),
                                false,
                            )),
                            Err(e) => self.logs.push((
                                trf!("ATTENZIONE: l'output {} potrebbe essere incompleto (rinominare in .partial: {})", "WARNING: output {} might be incomplete (rename to .partial: {})", part_path.display(), e),
                                true,
                            )),
                        }
                    } else {
                        let verify_failed = failed_reason.as_deref().is_some_and(ffgui_core::verify::is_verify_failure);
                        if verify_failed {
                            self.logs.push((
                                trf!("File non integro lasciato per controllo: {}", "Damaged file kept for inspection: {}", part_path.display()),
                                true,
                            ));
                        } else {
                            let _ = std::fs::remove_file(&part_path);
                        }
                    }
                }
            }

            if let Some(id) = task.item_id {
                if let Some(item) = self.queue.find_mut(id) {
                    if is_success {
                        item.step.discard_used_files();
                        item.status = StepStatus::Finished;
                        item.progress = 100.0;
                        item.exit_code = Some(0);
                    } else {
                        // Check automatic CPU fallback on GPU failure (B9)
                        let mut can_fallback_cpu = false;
                        let was_cancelled = task.controller.is_cancelled();
                        let gpu_failure =
                            ffgui_core::backends::gpu::GpuBackend::looks_like_gpu_failure(&item.logs);
                        if task.uses_gpu && self.settings.auto_cpu_fallback && !was_cancelled && gpu_failure {
                            match &mut item.step {
                                StepKind::Ffmpeg(job) => {
                                    for s in &mut job.output.streams {
                                        if let CodecConfig::Encode { id, params } = &mut s.codec {
                                            if let Some(cpu_codec) = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(id) {
                                                let new_params = ffgui_core::backends::gpu::GpuBackend::map_gpu_params_to_cpu(id, cpu_codec, params);
                                                *id = cpu_codec.to_string();
                                                *params = new_params;
                                                can_fallback_cpu = true;
                                            }
                                        }
                                    }
                                }
                                StepKind::BurnSubtitles { job, .. } => {
                                    for s in &mut job.output.streams {
                                        if let CodecConfig::Encode { id, params } = &mut s.codec {
                                            if let Some(cpu_codec) = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(id) {
                                                let new_params = ffgui_core::backends::gpu::GpuBackend::map_gpu_params_to_cpu(id, cpu_codec, params);
                                                *id = cpu_codec.to_string();
                                                *params = new_params;
                                                can_fallback_cpu = true;
                                            }
                                        }
                                    }
                                }
                                StepKind::FfmpegTemplate { template, .. } => {
                                    if let Some(ref mut v) = template.video_rule {
                                        if let Some(cpu_codec) = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(&v.codec_id) {
                                            let new_params = ffgui_core::backends::gpu::GpuBackend::map_gpu_params_to_cpu(&v.codec_id, cpu_codec, &v.params);
                                            v.codec_id = cpu_codec.to_string();
                                            v.params = new_params;
                                            can_fallback_cpu = true;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }

                        if can_fallback_cpu {
                            self.logs.push((
                                trf!("[GPU Fallback] Lavoro #{}: errore GPU rilevato. Riconversione automatica con CPU mappando la qualità richiesta...", "[GPU Fallback] Job #{}: GPU error detected. Converting again on the CPU with the same quality...", id),
                                true,
                            ));
                            item.status = StepStatus::Pending;
                            item.progress = 0.0;
                        } else {
                            if was_cancelled {
                                item.status = StepStatus::Cancelled;
                                item.error_message = Some(tr("Processo annullato dall'utente", "Process cancelled by user").to_string());
                            } else {
                                item.status = StepStatus::Failed;
                                item.exit_code = exit_code_opt;
                                // Per un Upscale fallito usa engines::explain_failure se dà un risultato.
                                let explained = matches!(item.step, StepKind::Upscale(_))
                                    .then(|| ffgui_core::engines::explain_failure(&item.logs))
                                    .flatten();
                                item.error_message = explained
                                    .or(failed_reason)
                                    .or_else(|| exit_code_opt.map(|c| trf!("Uscita con codice {}", "Exit code {}", c)));
                            }
                            let cancelled = self.queue.cascade_cancel_dependencies();
                            for c_id in cancelled {
                                self.logs.push((
                                    trf!("[Coda] Lavoro dipendente #{} annullato perché il lavoro #{} è fallito o annullato", "[Queue] Dependent job #{} cancelled because job #{} failed or was cancelled", c_id, id),
                                    true,
                                ));
                            }
                        }
                    }
                }
            } else {
                // Standalone single job
                if is_success {
                    self.exit_status = Some(Ok(0));
                } else if let Some(code) = exit_code_opt {
                    self.exit_status = Some(Ok(code));
                } else if let Some(reason) = failed_reason {
                    self.exit_status = Some(Err(reason));
                }
            }
        }

        // Section 4.1: Compute aggregated progress across queue items
        if self.is_queue_running && !self.queue.items.is_empty() {
            let running_sum: f64 = self.running_tasks.iter().map(|t| t.progress).sum();
            let done = self.queue.items.iter().filter(|i| i.status == StepStatus::Finished).count() as f64;
            let total = self.queue.items.len().max(1) as f64;
            self.current_progress = Some(((done * 100.0 + running_sum) / total).clamp(0.0, 100.0));
        }

        // Section 3.1: Clean exit condition only when both tasks and rx_events are idle
        if self.running_tasks.is_empty() && self.rx_events.is_none() {
            self.is_running = false;
            self.runner_controller = None;
        }

        if self.is_queue_running {
            self.spawn_next_queue_jobs();
        }
    }

    pub fn trigger_batch_scan(&mut self) {
        if self.batch_settings.source.folder.as_os_str().is_empty() || !self.batch_settings.source.folder.exists() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let settings = self.batch_settings.clone();
        self.is_batch_scanning = true;
        self.rx_batch_scan = Some(rx);
        thread::spawn(move || {
            let res = ffgui_core::batch::scan_and_plan_batch(&settings);
            let _ = tx.send(res);
        });
    }

    pub fn poll_batch_scan(&mut self) {
        if let Some(ref rx) = self.rx_batch_scan {
            if let Ok((exts, plan)) = rx.try_recv() {
                self.is_batch_scanning = false;
                self.rx_batch_scan = None;
                self.batch_discovered_exts = exts;
                self.batch_plan_v2 = Some(plan);
            }
        }
    }

    pub fn enqueue_batch_plan_v2(&mut self, auto_start: bool) {
        let Some(ref plan) = self.batch_plan_v2 else {
            self.set_toast(tr("Nessun piano batch disponibile", "No batch plan available"));
            return;
        };

        // File di log e di informazioni del batch (D9), nella radice della destinazione
        let to_run: Vec<&ffgui_core::batch::BatchPlanItem> = plan
            .items
            .iter()
            .filter(|i| i.state != ffgui_core::batch::PlanState::ExistsSkip && !i.is_copy_only)
            .collect();
        let batch_log = if self.batch_settings.run.generate_report && !to_run.is_empty() {
            let dir = ffgui_core::batch_log::common_dir(to_run.iter().map(|i| i.output.as_path()));
            match dir.map(|d| ffgui_core::batch_log::BatchLog::create(&d, to_run.len())) {
                Some(Ok(l)) => {
                    self.logs.push((trf!("Log del batch: {}", "Batch log: {}", l.log_path.display()), false));
                    self.logs.push((trf!("Informazioni per file: {}", "File information: {}", l.info_path.display()), false));
                    Some(l)
                }
                Some(Err(e)) => {
                    self.logs.push((trf!("Impossibile creare il log del batch: {}", "Cannot create the batch log: {}", e), true));
                    None
                }
                None => None,
            }
        } else {
            None
        };

        let mut queued_count = 0;
        for item in &plan.items {
            if item.state == ffgui_core::batch::PlanState::ExistsSkip {
                continue;
            }

            if item.is_copy_only {
                let src = item.input.clone();
                let dst = item.output.clone();
                if let Some(parent) = dst.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Err(e) = std::fs::copy(&src, &dst) {
                    self.logs.push((trf!("Errore copia file {}: {}", "Error copying file {}: {}", src.display(), e), true));
                } else {
                    self.logs.push((trf!("Copiato: {} -> {}", "Copied: {} -> {}", src.display(), dst.display()), false));
                }
                continue;
            }

            let template = if let Some(ov) = self.batch_settings.overrides.get(&item.input) {
                if ov.exclude {
                    continue;
                }
                if let Some(ref prof) = ov.profile {
                    prof.to_job_template()
                } else if let Some(prof) = self.batch_settings.profiles.get(&item.media_kind) {
                    prof.to_job_template()
                } else {
                    continue;
                }
            } else if let Some(prof) = self.batch_settings.profiles.get(&item.media_kind) {
                prof.to_job_template()
            } else {
                continue;
            };

            let desc = format!(
                "Batch [{}] {}",
                ffgui_core::i18n::lookup(item.media_kind.as_str()),
                item.input.file_name().unwrap_or_default().to_string_lossy()
            );

            self.queue.push(
                desc,
                StepKind::FfmpegTemplate {
                    input: item.input.clone(),
                    output: item.output.clone(),
                    template,
                    batch: ffgui_core::queue::BatchRunInfo {
                        log: batch_log.clone(),
                        verify: self.batch_settings.run.verify_outputs,
                        quality_check: if item.media_kind == MediaKind::Video {
                            self.batch_settings.run.quality_check
                        } else {
                            ffgui_core::verify::QualityCheck::Off
                        },
                        profile_name: item.assigned_profile_name.clone(),
                        overwrite: item.state == ffgui_core::batch::PlanState::ExistsOverwrite,
                    },
                },
            );
            queued_count += 1;
        }

        self.set_toast(trf!("Aggiunti {} elementi alla coda", "Added {} items to the queue", queued_count));
        if auto_start {
            self.start_queue();
        }
    }

    pub fn copy_main_panel_to_video_profile(&mut self) -> bool {
        let Some(ref _in_path) = self.input_path else {
            self.set_toast(tr("Nessun file aperto nella pagina Converti da cui copiare", "No file is open in the Convert page to copy from"));
            return false;
        };

        let v_ctrl = self.stream_controls.iter().find(|c| c.kind == StreamKind::Video && c.enabled);
        let a_ctrl = self.stream_controls.iter().find(|c| c.kind == StreamKind::Audio && c.enabled);

        let v_rule = v_ctrl.map(|c| ffgui_core::model::VideoRule {
            codec_id: c.codec_id.clone(),
            params: c.params.clone(),
            scale_preset: if c.scale_preset == "Originale" { None } else { Some(c.scale_preset.clone()) },
            custom_width: if c.scale_preset == "Personalizzato" { Some(c.custom_width) } else { None },
            custom_height: if c.scale_preset == "Personalizzato" { Some(c.custom_height) } else { None },
        });

        let a_rule = match a_ctrl {
            Some(c) if c.codec_id == "copy" => ffgui_core::model::AudioRule::CopyAll,
            Some(c) => ffgui_core::model::AudioRule::EncodeAll {
                codec_id: c.codec_id.clone(),
                params: c.params.clone(),
            },
            None => ffgui_core::model::AudioRule::CopyAll,
        };

        let ext = self.output_path.as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .unwrap_or("mkv")
            .to_string();

        let prof = BatchProfile {
            name: "Copiato da Converti".to_string(),
            target_container: ext,
            video_rule: v_rule,
            audio_rule: a_rule,
            subtitle_rule: ffgui_core::model::SubtitleRule::CopyCompatible,
            copy_cover_art: true,
            video_quality: self.settings.video_quality.clone(),
            audio_quality: self.settings.audio_quality,
            options: self.settings.processing.clone(),
        };

        self.batch_settings.profiles.insert(MediaKind::Video, prof);
        self.set_toast(tr("Profilo video aggiornato con le impostazioni della pagina Converti!", "Video profile updated with the Convert page settings!"));
        self.trigger_batch_scan();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_subs_multi_output_path() {
        let dir = Path::new("/out");
        // TranscribeOnly: <nome>.srt
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/film.mp4"), SubtitleMode::TranscribeOnly),
            PathBuf::from("/out/film.srt")
        );
        // mp4: estensione originale minuscola
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/film.mp4"), SubtitleMode::BurnIntoVideo),
            PathBuf::from("/out/film_sub.mp4")
        );
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/film.mkv"), SubtitleMode::ExtractAndTranscribeTrack),
            PathBuf::from("/out/film_sub.mkv")
        );
        // MOV maiuscolo: minuscolo
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/FILM.MOV"), SubtitleMode::BurnIntoVideo),
            PathBuf::from("/out/FILM_sub.mov")
        );
        // avi: non nella lista, diventa mkv
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/film.avi"), SubtitleMode::BurnIntoVideo),
            PathBuf::from("/out/film_sub.mkv")
        );
        // m4v: nella lista
        assert_eq!(
            subs_multi_output_path(dir, Path::new("/in/film.m4v"), SubtitleMode::ExtractAndTranscribeTrack),
            PathBuf::from("/out/film_sub.m4v")
        );
    }
}
