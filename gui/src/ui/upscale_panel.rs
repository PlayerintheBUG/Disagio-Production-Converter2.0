//! Pannello Upscaling: tre motori opzionali (ArtCNN, NVIDIA RTX, Video2X).
//!
//! In alto si sceglie il motore, poi passaggi guidati: video sorgente, opzioni
//! del motore, uscita e codifica, avvio con progresso. Scelta e opzioni di
//! ArtCNN e NVIDIA (`AppSettings.upscale`) stanno in `upscale_engines`; qui c'è
//! la struttura della pagina e la parte Video2X (`AppSettings.video2x`).

use eframe::egui::{self, RichText};
use ffgui_core::engines::{self, SourceVideo, UpscaleEngine};
use ffgui_core::probe::ProbeResult;
use ffgui_core::runner::{Event, ProcessController};
use ffgui_core::upscaler::{
    self, Processor, SizeMode, Video2xParams, ENCODERS, LIBPLACEBO_SHADERS,
    PROFILES, REALCUGAN_MODELS, REALESRGAN_MODELS, RIFE_MODELS,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Instant;

use super::i18n::Lang;
use super::upscale_engines::{self, EngineState};
use super::widgets::{self, ERR, OK, WARN};
use crate::app::FfGuiApp;

/// Informazioni essenziali sul video sorgente (da ffprobe).
#[derive(Debug, Clone, Default)]
pub struct SourceInfo {
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
    pub duration_s: Option<f64>,
    pub codec: Option<String>,
}

/// Stato del pannello di upscaling.
#[derive(Default)]
pub struct UpscaleState {
    /// Componenti opzionali: installazione e disponibilità.
    pub engines: EngineState,
    pub input: Option<PathBuf>,
    /// Analisi completa del sorgente (tracce) e dati della traccia video.
    pub probe: Option<ProbeResult>,
    pub video: Option<SourceVideo>,
    pub source: Option<SourceInfo>,
    pub source_error: Option<String>,
    pub probing: bool,
    probe_rx: Option<Receiver<Result<ProbeResult, String>>>,
    /// Uscita scelta dall'utente; None = nome automatico accanto al sorgente.
    pub output_path: Option<PathBuf>,
    /// Output effettivamente usato dall'ultima elaborazione: serve per
    /// rinominare in `*.partial` un output lasciato incompleto.
    pub output_used: Option<PathBuf>,
    /// Ultimo output completato con successo (per il pulsante "Apri").
    pub last_done: Option<PathBuf>,
    pub ctrl: Option<ProcessController>,
    pub rx: Option<Receiver<Event>>,
    pub running: bool,
    pub percent: Option<f64>,
    /// Fotogrammi al secondo dell'elaborazione, se il motore li comunica.
    pub speed_fps: Option<f64>,
    pub started: Option<Instant>,
    pub log_tail: Vec<String>,
    pub error: Option<String>,
    /// Cache della disponibilità del binario (path → esito): evita di
    /// scandire il PATH a ogni frame di UI.
    pub avail_cache: Option<(String, bool)>,
    pub devices: Option<Result<Vec<String>, String>>,
    devices_rx: Option<Receiver<Result<Vec<String>, String>>>,
    /// Solo per gli screenshot di sviluppo: sezioni richiudibili aperte.
    pub expand: bool,
    /// Le opzioni sono cambiate e non ancora salvate su disco.
    pub settings_dirty: bool,
}

impl UpscaleState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ferma l'elaborazione in corso (anche alla chiusura dell'app).
    pub fn stop(&mut self) {
        if let Some(ref ctrl) = self.ctrl {
            ctrl.cancel();
        }
    }

    /// Chiusura dell'app: ferma elaborazione e installazioni.
    pub fn shutdown(&mut self) {
        self.stop();
        self.engines.stop();
    }

    /// Imposta un nuovo video sorgente e ne avvia l'analisi con ffprobe.
    pub fn set_input(&mut self, path: PathBuf, ffprobe: PathBuf) {
        self.input = Some(path.clone());
        self.source = None;
        self.probe = None;
        self.video = None;
        self.source_error = None;
        self.output_path = None;
        self.last_done = None;
        self.probing = true;
        let (tx, rx) = std::sync::mpsc::channel();
        self.probe_rx = Some(rx);
        std::thread::spawn(move || {
            let res = ffgui_core::probe::probe_file_with_program(&ffprobe, &path)
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
    }
}

fn tr(l: Lang, it: &'static str, en: &'static str) -> &'static str {
    match l {
        Lang::It => it,
        Lang::En => en,
    }
}

fn binary(app: &FfGuiApp) -> String {
    app.settings
        .video2x_path
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video2x".to_string())
}

// ================================================================ render ====

pub fn render(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    poll_events(ui.ctx(), app);
    let before = (app.settings.video2x.clone(), app.settings.upscale.clone());
    let video2x = video2x_ready(app);

    egui::ScrollArea::vertical()
        .id_salt("upscale_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            upscale_engines::render_picker(ui, app, video2x);
            ui.add_space(10.0);
            let engine = app.settings.upscale.engine;
            match engine.component() {
                Some(c) => upscale_engines::render_detail(ui, app, c),
                None => render_video2x_bar(ui, app, video2x),
            }
            ui.add_space(10.0);
            ui.columns(2, |cols| {
                // Le colonne di egui giustificano il testo: i percorsi lunghi
                // uscirebbero con le lettere distanziate.
                let left = egui::Layout::top_down(egui::Align::Min);
                let output_step = if engine == UpscaleEngine::Video2x { 4 } else { 3 };
                cols[0].with_layout(left, |ui| {
                    render_source(ui, app);
                    ui.add_space(10.0);
                    if engine == UpscaleEngine::Video2x {
                        render_profiles(ui, app);
                        ui.add_space(10.0);
                        render_algorithm(ui, app);
                    } else {
                        upscale_engines::render_options(ui, app, 2);
                    }
                });
                cols[1].with_layout(left, |ui| {
                    render_output(ui, app, output_step);
                    ui.add_space(10.0);
                    render_run(ui, app);
                });
            });
            ui.add_space(12.0);
        });

    if app.settings.video2x != before.0 {
        upscaler::normalize_options(&mut app.settings.video2x);
        app.upscale.settings_dirty = true;
    }
    if app.settings.upscale != before.1 {
        engines::normalize(&mut app.settings.upscale);
        app.upscale.settings_dirty = true;
    }
}

/// `true` se il binario Video2X esiste (esito ricordato per percorso).
fn video2x_ready(app: &mut FfGuiApp) -> bool {
    let bin = binary(app);
    match &app.upscale.avail_cache {
        Some((cached, avail)) if cached == &bin => *avail,
        _ => {
            let avail = upscaler::video2x_available(&bin);
            app.upscale.avail_cache = Some((bin, avail));
            avail
        }
    }
}

/// Riquadro di Video2X: spiegazione, percorso del programma, come installarlo.
fn render_video2x_bar(ui: &mut egui::Ui, app: &mut FfGuiApp, available: bool) {
    let l = app.lang();
    widgets::card(ui, |ui| {
        ui.label(tr(
            l,
            "Programma separato con Real-ESRGAN, Real-CUGAN, Anime4K e RIFE, che aggiunge fotogrammi per un movimento più fluido. Serve una scheda con Vulkan.",
            "Separate program with Real-ESRGAN, Real-CUGAN, Anime4K and RIFE, which adds frames for smoother motion. Needs a Vulkan GPU.",
        ));
        ui.horizontal(|ui| {
            let shown = app
                .settings
                .video2x_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| tr(l, "video2x (dal PATH di sistema)", "video2x (from system PATH)").to_string());
            ui.label(RichText::new(shown).monospace().weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.settings.video2x_path.is_some() && ui.button(tr(l, "Usa PATH", "Use PATH")).clicked() {
                    app.settings.video2x_path = None;
                    save_settings(app);
                }
                if ui.button(tr(l, "📂 Scegli eseguibile…", "📂 Choose executable…")).clicked() {
                    let mut dlg = rfd::FileDialog::new();
                    if cfg!(windows) {
                        dlg = dlg.add_filter("video2x", &["exe"]);
                    }
                    if let Some(file) = dlg.pick_file() {
                        app.settings.video2x_path = Some(file);
                        app.upscale.devices = None;
                        save_settings(app);
                    }
                }
            });
        });
        if !available {
            ui.add_space(4.0);
            widgets::callout(
                ui,
                WARN,
                tr(
                    l,
                    "Video2X non è installato o non è nel PATH. Scaricalo da github.com/k4yt3x/video2x/releases (Windows: installer o .zip; Linux: AppImage o pacchetto) e poi indica l'eseguibile con «Scegli eseguibile…».",
                    "Video2X is not installed or not on PATH. Download it from github.com/k4yt3x/video2x/releases (Windows: installer or .zip; Linux: AppImage or package), then point to the executable with “Choose executable…”.",
                ),
            );
        }
    });
}

/// Passaggio 1: video sorgente.
fn render_source(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let l = app.lang();
    widgets::card(ui, |ui| {
        widgets::step_title(ui, 1, tr(l, "Video sorgente", "Source video"));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let busy = app.upscale.running;
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(tr(l, "📁 Scegli video…", "📁 Choose video…")),
                )
                .clicked()
            {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter(
                        "Video",
                        &[
                            "mp4", "mkv", "mov", "avi", "webm", "m4v", "ts", "wmv", "flv", "gif",
                        ],
                    )
                    .add_filter(tr(l, "Tutti i file", "All files"), &["*"])
                    .pick_file()
                {
                    let ffprobe = app.ffprobe_bin();
                    app.upscale.set_input(file, ffprobe);
                }
            }
            if let Some(path) = app.input_path.clone() {
                if app.upscale.input.as_ref() != Some(&path)
                    && ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(tr(l, "Usa il file aperto", "Use the open file")),
                        )
                        .on_hover_text(path.display().to_string())
                        .clicked()
                {
                    let ffprobe = app.ffprobe_bin();
                    app.upscale.set_input(path, ffprobe);
                }
            }
        });

        match &app.upscale.input {
            None => widgets::hint(
                ui,
                tr(
                    l,
                    "Nessun video scelto. Puoi anche trascinarlo nella finestra.",
                    "No video chosen. You can also drag it onto the window.",
                ),
            ),
            Some(input) => {
                let name = input
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ui.label(RichText::new(name).strong())
                    .on_hover_text(input.display().to_string());
                if app.upscale.probing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        widgets::hint(ui, tr(l, "Analisi con ffprobe…", "Analysing with ffprobe…"));
                    });
                } else if let Some(src) = &app.upscale.source {
                    ui.horizontal_wrapped(|ui| {
                        let acc = super::theme::accent(ui);
                        // Dimensioni come si vedono: i video dei telefoni sono ruotati.
                        let (w, h) = app.upscale.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((src.width, src.height));
                        widgets::badge(ui, &format!("{}×{}", w, h), acc);
                        if let Some(fps) = src.fps {
                            widgets::badge(ui, &format!("{:.3} fps", fps).replace(".000", ""), acc);
                        }
                        if let Some(d) = src.duration_s {
                            widgets::badge(ui, &format_duration(d), acc);
                        }
                        if let Some(c) = &src.codec {
                            widgets::badge(ui, c, acc);
                        }
                    });
                } else if let Some(err) = &app.upscale.source_error {
                    widgets::callout(
                        ui,
                        WARN,
                        &format!(
                            "{}: {}",
                            tr(l, "Impossibile leggere il video", "Cannot read the video"),
                            err
                        ),
                    );
                }
            }
        }
    });
}

fn profile_text(l: Lang, id: &str) -> (&'static str, &'static str) {
    match id {
        "anime_fast" => (
            tr(l, "🎌 Anime · veloce", "🎌 Anime · fast"),
            tr(
                l,
                "Real-ESRGAN animevideov3, 2×",
                "Real-ESRGAN animevideov3, 2×",
            ),
        ),
        "anime_quality" => (
            tr(l, "✨ Anime · qualità", "✨ Anime · quality"),
            tr(
                l,
                "Real-CUGAN SE, 2×, riduce il rumore",
                "Real-CUGAN SE, 2×, denoise",
            ),
        ),
        "live_action" => (
            tr(l, "🎥 Film e video reali", "🎥 Live action"),
            tr(l, "Real-ESRGAN generalv3, 4×", "Real-ESRGAN generalv3, 4×"),
        ),
        "shader_4k" => (
            tr(l, "⚡ Anime in 4K · rapido", "⚡ Anime in 4K · fast"),
            tr(l, "Shader Anime4K, 3840×2160", "Anime4K shader, 3840×2160"),
        ),
        "smooth_fps" => (
            tr(l, "🌊 Più fluido (2× FPS)", "🌊 Smoother (2× FPS)"),
            tr(
                l,
                "RIFE v4.26, raddoppia i fotogrammi",
                "RIFE v4.26, doubles frame rate",
            ),
        ),
        _ => ("", ""),
    }
}

/// Passaggio 2: profili rapidi.
fn render_profiles(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let l = app.lang();
    widgets::card(ui, |ui| {
        widgets::step_title(ui, 2, tr(l, "Cosa vuoi ottenere?", "What do you want?"));
        widgets::hint(
            ui,
            tr(
                l,
                "Un clic imposta algoritmo e modello; poi puoi rifinire sotto.",
                "One click sets algorithm and model; fine-tune below.",
            ),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for id in PROFILES {
                let (title, desc) = profile_text(l, id);
                let mut probe = app.settings.video2x.clone();
                upscaler::apply_profile(&mut probe, id);
                upscaler::normalize_options(&mut probe);
                let active = probe == app.settings.video2x;
                let btn = egui::Button::new(RichText::new(title).strong())
                    .selected(active)
                    .min_size(egui::vec2(150.0, 30.0));
                if ui
                    .add_enabled(!app.upscale.running, btn)
                    .on_hover_text(desc)
                    .clicked()
                {
                    upscaler::apply_profile(&mut app.settings.video2x, id);
                }
            }
        });
    });
}

fn processor_text(l: Lang, p: Processor) -> (&'static str, &'static str) {
    match p {
        Processor::RealEsrgan => (
            "Real-ESRGAN",
            tr(l, "Upscaling AI di alta qualità. Ottimo per anime e video generici; più lento.", "High-quality AI upscaling. Great for anime and general video; slower."),
        ),
        Processor::RealCugan => (
            "Real-CUGAN",
            tr(l, "Upscaling AI pensato per anime, con riduzione del rumore regolabile.", "AI upscaling tuned for anime, with adjustable denoise."),
        ),
        Processor::Libplacebo => (
            "Anime4K",
            tr(l, "Shader GPU (libplacebo): molto veloce, qualunque risoluzione di uscita.", "GPU shaders (libplacebo): very fast, any output resolution."),
        ),
        Processor::Rife => (
            tr(l, "RIFE (FPS)", "RIFE (FPS)"),
            tr(l, "Interpolazione: aggiunge fotogrammi per un movimento più fluido. Non cambia la risoluzione.", "Interpolation: adds frames for smoother motion. Does not change resolution."),
        ),
    }
}

fn model_desc(l: Lang, id: &str) -> &'static str {
    match id {
        "realesr-animevideov3" => tr(
            l,
            "anime/video, veloce · 2×/3×/4×",
            "anime/video, fast · 2×/3×/4×",
        ),
        "realesrgan-plus-anime" => tr(l, "anime, dettaglio massimo · 4×", "anime, max detail · 4×"),
        "realesrgan-plus" => tr(l, "generico/foto · 4×", "general/photo · 4×"),
        "realesr-generalv3" => tr(l, "video reali · 4×", "live action · 4×"),
        "models-se" => tr(l, "standard · 2×/3×/4×", "standard · 2×/3×/4×"),
        "models-pro" => tr(l, "pro, più nitido · 2×/3×", "pro, sharper · 2×/3×"),
        "models-nose" => tr(l, "senza denoise · 2×", "no denoise · 2×"),
        _ => "",
    }
}

fn noise_label(l: Lang, n: i32) -> &'static str {
    match n {
        -1 => tr(l, "Nessuna", "None"),
        0 => tr(l, "Conservativa", "Conservative"),
        1 => tr(l, "Leggera", "Light"),
        2 => tr(l, "Media", "Medium"),
        _ => tr(l, "Forte", "Strong"),
    }
}

/// Passaggio 3: algoritmo, modello e parametri specifici.
fn render_algorithm(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let l = app.lang();
    let enabled = !app.upscale.running;
    widgets::card(ui, |ui| {
        widgets::step_title(ui, 3, tr(l, "Algoritmo", "Algorithm"));
        ui.add_space(6.0);
        ui.add_enabled_ui(enabled, |ui| {
            let opts = &mut app.settings.video2x;
            let options: Vec<(Processor, &str)> = Processor::ALL.iter().map(|p| (*p, processor_text(l, *p).0)).collect();
            widgets::segmented(ui, &mut opts.processor, &options);
            widgets::hint(ui, processor_text(l, opts.processor).1);
            ui.add_space(6.0);

            egui::Grid::new("v2x_algo").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                match opts.processor {
                    Processor::RealEsrgan | Processor::RealCugan => {
                        let (table, model) = if opts.processor == Processor::RealEsrgan {
                            (REALESRGAN_MODELS, &mut opts.realesrgan_model)
                        } else {
                            (REALCUGAN_MODELS, &mut opts.realcugan_model)
                        };
                        widgets::grid_label(ui, tr(l, "Modello", "Model"));
                        egui::ComboBox::from_id_salt("v2x_model")
                            .selected_text(model.as_str())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for (id, _) in table {
                                    ui.selectable_value(model, id.to_string(), format!("{}  —  {}", id, model_desc(l, id)));
                                }
                            });
                        ui.end_row();

                        let scales = upscaler::supported_scales(opts).unwrap_or(&[2, 3, 4]);
                        widgets::grid_label(ui, tr(l, "Ingrandimento", "Scale"));
                        ui.horizontal(|ui| {
                            for s in [2u32, 3, 4] {
                                let ok = scales.contains(&s);
                                let r = ui.add_enabled(ok, egui::Button::new(format!("{}×", s)).selected(opts.scale == s));
                                if r.clicked() {
                                    opts.scale = s;
                                }
                            }
                        });
                        ui.end_row();

                        if opts.processor == Processor::RealCugan {
                            widgets::grid_label(ui, tr(l, "Riduzione rumore", "Denoise"));
                            let levels = upscaler::realcugan_noise_levels(&opts.realcugan_model, opts.scale);
                            egui::ComboBox::from_id_salt("v2x_noise")
                                .selected_text(noise_label(l, opts.realcugan_noise))
                                .width(220.0)
                                .show_ui(ui, |ui| {
                                    for n in levels {
                                        ui.selectable_value(&mut opts.realcugan_noise, *n, format!("{} ({})", noise_label(l, *n), n));
                                    }
                                });
                            ui.end_row();
                        }
                    }
                    Processor::Libplacebo => {
                        widgets::grid_label(ui, "Shader");
                        egui::ComboBox::from_id_salt("v2x_shader")
                            .selected_text(opts.libplacebo_shader.as_str())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for s in LIBPLACEBO_SHADERS {
                                    ui.selectable_value(&mut opts.libplacebo_shader, s.to_string(), *s);
                                }
                            });
                        ui.end_row();

                        widgets::grid_label(ui, tr(l, "Dimensione", "Size"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut opts.libplacebo_size_mode, SizeMode::Scale, tr(l, "Fattore", "Factor"));
                            ui.radio_value(&mut opts.libplacebo_size_mode, SizeMode::Resolution, tr(l, "Risoluzione", "Resolution"));
                        });
                        ui.end_row();

                        if opts.libplacebo_size_mode == SizeMode::Scale {
                            widgets::grid_label(ui, tr(l, "Ingrandimento", "Scale"));
                            ui.horizontal(|ui| {
                                for s in [2u32, 3, 4] {
                                    if ui.add(egui::Button::new(format!("{}×", s)).selected(opts.scale == s)).clicked() {
                                        opts.scale = s;
                                    }
                                }
                            });
                        } else {
                            widgets::grid_label(ui, tr(l, "Larghezza × altezza", "Width × height"));
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut opts.width).range(16..=16384).speed(8));
                                ui.label("×");
                                ui.add(egui::DragValue::new(&mut opts.height).range(16..=16384).speed(8));
                                egui::ComboBox::from_id_salt("v2x_res_preset")
                                    .selected_text(tr(l, "Preset", "Preset"))
                                    .width(90.0)
                                    .show_ui(ui, |ui| {
                                        for (name, w, h) in [("1080p", 1920, 1080), ("1440p", 2560, 1440), ("4K UHD", 3840, 2160), ("8K", 7680, 4320)] {
                                            if ui.selectable_label(opts.width == w && opts.height == h, name).clicked() {
                                                opts.width = w;
                                                opts.height = h;
                                            }
                                        }
                                    });
                            });
                        }
                        ui.end_row();
                    }
                    Processor::Rife => {
                        widgets::grid_label(ui, tr(l, "Modello", "Model"));
                        egui::ComboBox::from_id_salt("v2x_rife")
                            .selected_text(opts.rife_model.as_str())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for m in RIFE_MODELS {
                                    ui.selectable_value(&mut opts.rife_model, m.to_string(), *m);
                                }
                            });
                        ui.end_row();

                        widgets::grid_label(ui, tr(l, "Moltiplica FPS", "FPS multiplier"));
                        ui.horizontal(|ui| {
                            for m in [2u32, 3, 4] {
                                if ui.add(egui::Button::new(format!("{}×", m)).selected(opts.frame_rate_mul == m)).clicked() {
                                    opts.frame_rate_mul = m;
                                }
                            }
                        });
                        ui.end_row();

                        widgets::grid_label(ui, tr(l, "Rilevamento cambi scena", "Scene-cut detection"));
                        ui.add(egui::Slider::new(&mut opts.scene_thresh, 0.0..=100.0).step_by(1.0).suffix(" %"))
                            .on_hover_text(tr(
                                l,
                                "Differenza tra fotogrammi oltre la quale si considera un cambio scena (e non si interpola). 100 = disattivato. Consigliato 10–20.",
                                "Frame difference above which a scene cut is assumed (no interpolation). 100 = disabled. 10–20 recommended.",
                            ));
                        ui.end_row();
                    }
                }
            });
        });
    });
}

/// Risoluzione/fps di uscita previsti, come testo riassuntivo.
fn output_summary(app: &FfGuiApp) -> Option<String> {
    // ArtCNN e NVIDIA lo mostrano accanto all'ingrandimento.
    if app.settings.upscale.engine != UpscaleEngine::Video2x {
        return None;
    }
    let o = &app.settings.video2x;
    let src = app.upscale.source.as_ref()?;
    Some(match o.processor {
        Processor::Rife => match src.fps {
            Some(f) => {
                format!("{:.3} ⏵ {:.3} fps", f, f * o.frame_rate_mul as f64).replace(".000", "")
            }
            None => format!("{}× fps", o.frame_rate_mul),
        },
        Processor::Libplacebo if o.libplacebo_size_mode == SizeMode::Resolution => {
            format!("{}×{}  ⏵  {}×{}", src.width, src.height, o.width, o.height)
        }
        _ => format!(
            "{}×{}  ⏵  {}×{}",
            src.width,
            src.height,
            src.width * o.scale,
            src.height * o.scale
        ),
    })
}

/// Uscita, codifica e opzioni avanzate.
fn render_output(ui: &mut egui::Ui, app: &mut FfGuiApp, step: u32) {
    let l = app.lang();
    let enabled = !app.upscale.running;
    let auto_out = auto_output(app);
    widgets::card(ui, |ui| {
        widgets::step_title(ui, step, tr(l, "Uscita e codifica", "Output and encoding"));
        ui.add_space(6.0);

        if let Some(summary) = output_summary(app) {
            ui.horizontal(|ui| {
                widgets::grid_label(ui, tr(l, "Risultato:", "Result:"));
                ui.label(RichText::new(summary).strong().monospace());
            });
        }

        // ---- file di uscita
        ui.horizontal(|ui| {
            widgets::grid_label(ui, tr(l, "File:", "File:"));
            let shown = app.upscale.output_path.clone().or(auto_out.clone());
            match shown {
                Some(p) => {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    ui.label(RichText::new(name).monospace())
                        .on_hover_text(p.display().to_string());
                    if app.upscale.output_path.is_none() {
                        widgets::badge(ui, "auto", super::theme::accent(ui));
                    }
                }
                None => widgets::hint(
                    ui,
                    tr(l, "(scegli prima il video)", "(choose the video first)"),
                ),
            }
        });
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal(|ui| {
                if ui.button(tr(l, "💾 Salva come…", "💾 Save as…")).clicked() {
                    let mut dlg =
                        rfd::FileDialog::new().add_filter("Video", &["mkv", "mp4", "mov"]);
                    if let Some(p) = &auto_out {
                        if let Some(dir) = p.parent() {
                            dlg = dlg.set_directory(dir);
                        }
                        if let Some(n) = p.file_name() {
                            dlg = dlg.set_file_name(n.to_string_lossy());
                        }
                    }
                    if let Some(file) = dlg.save_file() {
                        app.upscale.output_path = Some(file);
                    }
                }
                if app.upscale.output_path.is_some()
                    && ui
                        .button(tr(l, "Nome automatico", "Automatic name"))
                        .clicked()
                {
                    app.upscale.output_path = None;
                }
            });
        });

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        ui.add_enabled_ui(enabled, |ui| {
            if app.settings.upscale.engine != UpscaleEngine::Video2x {
                upscale_engines::render_encoder(ui, app);
                return;
            }
            let opts = &mut app.settings.video2x;
            egui::Grid::new("v2x_enc").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                widgets::grid_label(ui, tr(l, "Encoder", "Encoder"));
                let current_desc = ENCODERS.iter().find(|(c, _)| *c == opts.codec).map(|(_, d)| *d).unwrap_or("");
                egui::ComboBox::from_id_salt("v2x_codec")
                    .selected_text(format!("{}  ·  {}", opts.codec, current_desc))
                    .width(280.0)
                    .show_ui(ui, |ui| {
                        for (c, d) in ENCODERS {
                            ui.selectable_value(&mut opts.codec, c.to_string(), format!("{}  —  {}", c, d));
                        }
                    });
                ui.end_row();

                let (qmin, qmax) = upscaler::quality_range(&opts.codec);
                widgets::grid_label(ui, tr(l, "Qualità", "Quality"));
                ui.vertical(|ui| {
                    ui.add(egui::Slider::new(&mut opts.quality, qmin..=qmax).text(tr(l, "CRF/CQ", "CRF/CQ")));
                    widgets::hint(ui, tr(l, "Più basso = qualità migliore e file più grande (16–20 consigliato).", "Lower = better quality and bigger file (16–20 recommended)."));
                });
                ui.end_row();

                let presets = upscaler::encoder_presets(&opts.codec);
                if !presets.is_empty() {
                    widgets::grid_label(ui, tr(l, "Velocità", "Speed"));
                    egui::ComboBox::from_id_salt("v2x_preset")
                        .selected_text(opts.preset.as_str())
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for p in presets {
                                ui.selectable_value(&mut opts.preset, p.to_string(), *p);
                            }
                        })
                        .response
                        .on_hover_text(tr(l, "Preset più lenti = file più piccoli a parità di qualità.", "Slower presets = smaller files at the same quality."));
                    ui.end_row();
                }

                widgets::grid_label(ui, tr(l, "Copia tracce", "Copy tracks"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut opts.copy_audio, tr(l, "Audio", "Audio"));
                    ui.checkbox(&mut opts.copy_subtitles, tr(l, "Sottotitoli", "Subtitles"));
                });
                ui.end_row();
            });

            ui.add_space(4.0);
            egui::CollapsingHeader::new(RichText::new(tr(l, "⚙ Avanzate: GPU, decodifica, argomenti extra", "⚙ Advanced: GPU, decoding, extra arguments")).strong())
                .id_salt("v2x_advanced")
                .show(ui, |ui| render_advanced(ui, app));
        });
    });
}

fn render_advanced(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let l = app.lang();
    // Risultato della ricerca GPU (in background).
    if let Some(rx) = &app.upscale.devices_rx {
        if let Ok(res) = rx.try_recv() {
            app.upscale.devices = Some(res);
            app.upscale.devices_rx = None;
        }
    }
    let bin = binary(app);
    let opts = &mut app.settings.video2x;
    egui::Grid::new("v2x_adv")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            widgets::grid_label(ui, tr(l, "GPU (Vulkan)", "GPU (Vulkan)"));
            ui.horizontal(|ui| {
                match &app.upscale.devices {
                    Some(Ok(list)) if !list.is_empty() => {
                        let sel = list
                            .get(opts.device as usize)
                            .cloned()
                            .unwrap_or_else(|| format!("#{}", opts.device));
                        egui::ComboBox::from_id_salt("v2x_device")
                            .selected_text(sel)
                            .width(240.0)
                            .show_ui(ui, |ui| {
                                for (i, d) in list.iter().enumerate() {
                                    ui.selectable_value(&mut opts.device, i as u32, d);
                                }
                            });
                    }
                    _ => {
                        ui.add(
                            egui::DragValue::new(&mut opts.device)
                                .range(0..=15)
                                .prefix("#"),
                        );
                    }
                }
                let searching = app.upscale.devices_rx.is_some();
                if searching {
                    ui.spinner();
                } else if ui.button(tr(l, "🔍 Rileva", "🔍 Detect")).clicked() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    app.upscale.devices_rx = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(upscaler::list_devices(&bin));
                    });
                }
            });
            ui.end_row();
            if let Some(Err(e)) = &app.upscale.devices {
                ui.label("");
                ui.label(RichText::new(e).small().color(WARN));
                ui.end_row();
            }

            widgets::grid_label(ui, tr(l, "Decodifica HW", "HW decoding"));
            let hw: &[&str] = if cfg!(windows) {
                &["none", "d3d11va", "dxva2", "cuda", "qsv", "vulkan"]
            } else {
                &["none", "vaapi", "cuda", "qsv", "vulkan"]
            };
            egui::ComboBox::from_id_salt("v2x_hwaccel")
                .selected_text(opts.hwaccel.as_str())
                .width(140.0)
                .show_ui(ui, |ui| {
                    for h in hw {
                        ui.selectable_value(&mut opts.hwaccel, h.to_string(), *h);
                    }
                });
            ui.end_row();

            widgets::grid_label(ui, tr(l, "Formato pixel", "Pixel format"));
            ui.add(
                egui::TextEdit::singleline(&mut opts.pix_fmt)
                    .desired_width(140.0)
                    .hint_text(tr(l, "automatico", "automatic")),
            );
            ui.end_row();

            widgets::grid_label(ui, tr(l, "Argomenti extra", "Extra arguments"));
            ui.add(
                egui::TextEdit::singleline(&mut opts.extra_args)
                    .desired_width(260.0)
                    .hint_text("-e tune=film --log-level debug"),
            );
            ui.end_row();
        });
}

/// Avvio, progresso, anteprima comando e log.
fn render_run(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let l = app.lang();
    let mut problems = match app.settings.upscale.engine.component() {
        Some(c) => upscale_engines::problems(app, c),
        None => {
            let mut p = upscaler::validate_options(&app.settings.video2x);
            if !video2x_ready(app) {
                p.push(tr(l, "Video2X non disponibile.", "Video2X not available.").to_string());
            }
            p
        }
    };
    let command = current_command(app);
    if app.upscale.input.is_none() {
        problems.insert(
            0,
            tr(
                l,
                "Scegli il video sorgente (passaggio 1).",
                "Choose the source video (step 1).",
            )
            .to_string(),
        );
    }
    if let (Some(_), Some(e)) = (&app.upscale.input, &app.upscale.source_error) {
        problems.push(format!("{}: {}", tr(l, "Il video non si può leggere", "The video cannot be read"), e));
    }

    widgets::card(ui, |ui| {
        widgets::section_title(ui, tr(l, "Avvio", "Run"));
        ui.add_space(6.0);

        if app.upscale.running {
            let p = app.upscale.percent.unwrap_or(0.0);
            let mut text = format!("{:.1}%", p);
            if let (Some(start), true) = (app.upscale.started, p > 0.5) {
                let el = start.elapsed().as_secs_f64();
                let eta = el * (100.0 - p) / p;
                text = format!(
                    "{:.1}%  ·  {} {}  ·  {} {}",
                    p,
                    tr(l, "trascorso", "elapsed"),
                    format_duration(el),
                    tr(l, "rimanente ~", "remaining ~"),
                    format_duration(eta)
                );
                if let Some(f) = app.upscale.speed_fps.filter(|f| *f >= 1.0) {
                    text.push_str(&format!("  ·  {:.0} fps", f));
                }
            }
            ui.add(
                egui::ProgressBar::new((p / 100.0).clamp(0.0, 1.0) as f32)
                    .text(text)
                    .animate(app.upscale.percent.is_none()),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::danger_button(ui, tr(l, "⏹ Ferma", "⏹ Stop")).clicked() {
                    app.upscale.stop();
                }
            });
        } else {
            for p in &problems {
                widgets::callout(ui, WARN, p);
                ui.add_space(2.0);
            }
            ui.horizontal(|ui| {
                if widgets::primary_button(
                    ui,
                    tr(l, "▶ Avvia upscaling", "▶ Start upscaling"),
                    problems.is_empty(),
                )
                .clicked()
                {
                    start(app);
                }
                if let Some(done) = app.upscale.last_done.clone() {
                    if ui
                        .button(tr(l, "🎬 Apri in File Singolo", "🎬 Open in Single File"))
                        .on_hover_text(done.display().to_string())
                        .clicked()
                    {
                        app.open_file(done);
                        app.active_tab = crate::app::MainTab::SingleFile;
                    }
                }
            });
        }

        if let Some(err) = &app.upscale.error {
            ui.add_space(4.0);
            widgets::callout(ui, ERR, &format!("⚠ {}", err));
        }
        if let (Some(done), false) = (&app.upscale.last_done, app.upscale.running) {
            ui.add_space(4.0);
            let name = done.file_name().unwrap_or_default().to_string_lossy();
            ui.scope(|ui| widgets::callout(ui, OK, &format!("✔ {} {}", tr(l, "Completato:", "Done:"), name)))
                .response
                .on_hover_text(done.display().to_string());
        }

        // ---- anteprima del comando
        if let Some(cmd) = &command {
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tr(l, "Comando", "Command")).strong())
                .id_salt("upscale_cmd")
                .default_open(app.upscale.expand)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(ui.visuals().extreme_bg_color)
                        .corner_radius(6)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(cmd).monospace().size(12.0)).wrap());
                        });
                    if ui.button(tr(l, "📋 Copia", "📋 Copy")).clicked() {
                        ui.ctx().copy_text(cmd.clone());
                    }
                });
        }

        // ---- log
        egui::CollapsingHeader::new(
            RichText::new(format!("Log ({})", app.upscale.log_tail.len())).strong(),
        )
        .id_salt("v2x_log_hdr")
        .default_open(app.upscale.running)
        .show(ui, |ui| {
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .corner_radius(6)
                .inner_margin(8)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("v2x_log")
                        .max_height(180.0)
                        .auto_shrink([false, true])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            if app.upscale.log_tail.is_empty() {
                                widgets::hint(ui, tr(l, "(vuoto)", "(empty)"));
                            }
                            for line in &app.upscale.log_tail {
                                ui.label(RichText::new(line).small().monospace());
                            }
                        });
                });
        });
    });
}

// ============================================================== logica ======

fn format_duration(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, sec)
    } else {
        format!("{}:{:02}", m, sec)
    }
}

/// Comando del motore scelto, com'è mostrato nella pagina e nel log.
fn current_command(app: &FfGuiApp) -> Option<String> {
    match app.settings.upscale.engine {
        UpscaleEngine::Video2x => current_params(app).as_ref().map(command_line),
        _ => upscale_engines::job(app).map(|j| j.preview()),
    }
}

/// Riga di comando leggibile (argomenti con spazi tra virgolette).
fn command_line(p: &Video2xParams) -> String {
    std::iter::once(p.binary.clone())
        .chain(upscaler::build_video2x_args(p))
        .map(|a| {
            if a.contains(char::is_whitespace) || a.is_empty() {
                format!("\"{}\"", a)
            } else {
                a
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Nome automatico: `<nome>_<suffisso>.<ext>` nella cartella di output
/// predefinita o accanto al sorgente. Se il file c'è già aggiunge un numero:
/// un nome scelto dal programma non deve sovrascrivere un risultato precedente.
pub fn auto_output(app: &FfGuiApp) -> Option<PathBuf> {
    if app.upscale.running {
        return app.upscale.output_used.clone();
    }
    let input = app.upscale.input.as_ref()?;
    let o = &app.settings.video2x;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into());
    let suffix = match o.processor {
        _ if app.settings.upscale.engine != UpscaleEngine::Video2x => format!("x{}", app.settings.upscale.scale),
        Processor::Rife => format!("{}xfps", o.frame_rate_mul),
        Processor::Libplacebo if o.libplacebo_size_mode == SizeMode::Resolution => {
            format!("{}p", o.height)
        }
        _ => format!("x{}", o.scale),
    };
    let ext = input
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| matches!(e.as_str(), "mp4" | "mkv" | "mov"))
        .unwrap_or_else(|| "mkv".into());
    let dir = app
        .settings
        .default_output_dir
        .clone()
        .unwrap_or_else(|| input.parent().unwrap_or(Path::new(".")).to_path_buf());
    Some(free_name(&dir, &format!("{}_{}", stem, suffix), &ext))
}

/// Primo nome libero tra `base.ext`, `base (2).ext`, `base (3).ext`…
fn free_name(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{}.{}", base, ext));
    if !first.exists() {
        return first;
    }
    (2..1000)
        .map(|n| dir.join(format!("{} ({}).{}", base, n, ext)))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

fn current_params(app: &FfGuiApp) -> Option<Video2xParams> {
    let input = app.upscale.input.clone()?;
    let output = app
        .upscale
        .output_path
        .clone()
        .or_else(|| auto_output(app))?;
    Some(Video2xParams {
        binary: binary(app),
        input,
        output,
        source_size: app.upscale.source.as_ref().map(|s| (s.width, s.height)),
        options: app.settings.video2x.clone(),
    })
}

fn save_settings(app: &mut FfGuiApp) {
    match ffgui_core::storage::Storage::save_settings(&app.settings) {
        Ok(()) => app.upscale.settings_dirty = false,
        Err(e) => app.set_toast(format!("Impossibile salvare le impostazioni: {}", e)),
    }
}

/// Salva le opzioni se modificate (chiamata alla chiusura dell'app).
pub fn flush_settings(app: &mut FfGuiApp) {
    if app.upscale.settings_dirty {
        save_settings(app);
    }
}

pub fn start(app: &mut FfGuiApp) {
    flush_settings(app);
    let engine = app.settings.upscale.engine;
    let (started, output) = match engine {
        UpscaleEngine::Video2x => {
            let Some(params) = current_params(app) else {
                return;
            };
            (upscaler::start_video2x(&params), params.output)
        }
        _ => {
            let Some(output) = app.upscale.output_path.clone().or_else(|| auto_output(app)) else {
                return;
            };
            (upscale_engines::start(app), output)
        }
    };
    let command = current_command(app).unwrap_or_default();
    let st = &mut app.upscale;
    st.error = None;
    st.percent = None;
    st.speed_fps = None;
    st.last_done = None;
    st.log_tail.clear();
    st.log_tail.push(format!("$ {}", command));
    st.output_used = Some(output);
    match started {
        Ok((ctrl, rx)) => {
            st.ctrl = Some(ctrl);
            st.rx = Some(rx);
            st.running = true;
            st.started = Some(Instant::now());
        }
        Err(e) => st.error = Some(e),
    }
}

/// Drena gli eventi del motore e del probe. PUBBLICA e chiamata da `update()`
/// a ogni frame, NON solo quando la tab è attiva: altrimenti con
/// un'elaborazione in background i canali mpsc crescono illimitati e lo stato
/// mostrato resta congelato.
pub fn poll_events(ctx: &egui::Context, app: &mut FfGuiApp) {
    upscale_engines::poll(ctx, app);
    // ---- probe del sorgente
    if let Some(rx) = &app.upscale.probe_rx {
        if let Ok(res) = rx.try_recv() {
            let st = &mut app.upscale;
            st.probe_rx = None;
            st.probing = false;
            match res {
                Ok(probe) => {
                    st.video = SourceVideo::from_probe(&probe);
                    match probe
                    .video_streams()
                    .into_iter()
                    .find(|s| !s.is_attached_pic)
                {
                    Some(v) => {
                        st.source = Some(SourceInfo {
                            width: v.width.unwrap_or(0),
                            height: v.height.unwrap_or(0),
                            fps: v.fps,
                            duration_s: probe.duration_s.or(v.duration_s),
                            codec: v.codec_name.clone(),
                        })
                    }
                    None => st.source_error = Some("nessuna traccia video".into()),
                    }
                    st.probe = Some(probe);
                }
                Err(e) => st.source_error = Some(e),
            }
            ctx.request_repaint();
        }
    }

    // ---- eventi del motore
    let mut events = Vec::new();
    if let Some(ref rx) = app.upscale.rx {
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
    }
    if events.is_empty() {
        return;
    }
    let st = &mut app.upscale;
    for ev in events {
        match ev {
            Event::Log { line, .. } => push_log(st, line),
            Event::Progress { percent, fps, .. } => {
                if let Some(p) = percent {
                    st.percent = Some(p);
                }
                st.speed_fps = fps.or(st.speed_fps);
            }
            Event::Finished { exit_code } => {
                if exit_code == 0 {
                    push_log(st, "terminato con successo".to_string());
                    st.last_done = st.output_used.clone();
                    app.toast_message = Some(("Upscaling completato".into(), Instant::now()));
                } else {
                    // Uscita != 0: il file può essere incompleto, lo
                    // marchiamo per non confonderlo con un output finito.
                    st.error = Some(engines::explain_failure(&st.log_tail).unwrap_or_else(|| {
                        format!("l'elaborazione è terminata con errore (exit {}): controlla il log", exit_code)
                    }));
                    mark_output_partial(st, &mut app.toast_message, exit_code);
                }
                st.percent = None;
                st.running = false;
            }
            Event::Failed { reason } => {
                // Il cancel volontario arriva come Failed: non è un errore
                // da mostrare in rosso, è l'azione dell'utente.
                let cancelled = st.ctrl.as_ref().map(|c| c.is_cancelled()).unwrap_or(false);
                if cancelled {
                    push_log(st, "elaborazione annullata dall'utente".to_string());
                    mark_output_partial(st, &mut app.toast_message, 0);
                } else {
                    st.error = Some(reason.clone());
                    push_log(st, format!("ERRORE: {}", reason));
                }
                st.percent = None;
                st.running = false;
            }
        }
    }
    ctx.request_repaint();
}

/// Rinomina l'output incompleto in `*.partial` (se esiste) e avvisa con un
/// log + toast. `exit_code` 0 = annullato dall'utente, altro = errore.
fn mark_output_partial(
    st: &mut UpscaleState,
    toast: &mut Option<(String, Instant)>,
    exit_code: i32,
) {
    if let Some(ref out) = st.output_used {
        if out.is_file() {
            let partial = out.with_extension(format!(
                "{}partial",
                out.extension()
                    .map(|e| format!("{}.", e.to_string_lossy()))
                    .unwrap_or_default()
            ));
            match std::fs::rename(out, &partial) {
                Ok(()) => {
                    let msg = format!("Output incompleto rinominato in {}", partial.display());
                    push_log(st, msg.clone());
                    *toast = Some((
                        if exit_code == 0 {
                            format!("Elaborazione annullata: {}", msg)
                        } else {
                            format!("Upscaling non riuscito: {}", msg)
                        },
                        Instant::now(),
                    ));
                }
                Err(e) => push_log(
                    st,
                    format!("ATTENZIONE: l'output {} potrebbe essere incompleto (rinominare in .partial: {})", out.display(), e),
                ),
            }
        }
    }
}

fn push_log(state: &mut UpscaleState, line: String) {
    if state.log_tail.len() > 300 {
        state.log_tail.remove(0);
    }
    state.log_tail.push(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_free_name_never_reuses_existing_files() {
        let dir = std::env::temp_dir().join(format!("ffgui_free_name_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "film_x2", "mkv"), dir.join("film_x2.mkv"));
        std::fs::write(dir.join("film_x2.mkv"), b"").unwrap();
        std::fs::write(dir.join("film_x2 (2).mkv"), b"").unwrap();
        assert_eq!(free_name(&dir, "film_x2", "mkv"), dir.join("film_x2 (3).mkv"));
        assert_eq!(free_name(&dir, "film_x2", "mp4"), dir.join("film_x2.mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
