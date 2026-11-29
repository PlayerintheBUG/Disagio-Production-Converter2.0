use eframe::egui::{self, Color32, RichText};
use ffgui_core::runner::{Event, ProcessController};
use ffgui_core::veyra::{VeyraEvent, StartParams};
use std::path::PathBuf;

/// Stato del pannello di upscaling: contiene sia lo stato della sessione
/// Veyra/Proton sia quello del motore alternativo Video2X (opzionale).
#[derive(Default)]
pub struct VeyraPanelState {
    pub fps: u32,
    pub cq: i32,
    pub container: String,
    pub output_path: Option<PathBuf>,
    pub input_for_veyra: Option<PathBuf>,
    pub session: Option<ffgui_core::veyra::SessionHandle>,
    pub rx: Option<std::sync::mpsc::Receiver<VeyraEvent>>,
    pub bridge_info: Option<ffgui_core::veyra::BridgeInfo>,
    pub frames: u64,
    pub dropped: u64,
    pub session_alive: bool,
    pub encoding: bool,
    pub log_tail: Vec<String>,
    pub error: Option<String>,

    // ---- Video2X (motore alternativo, opzionale) ---------------------------
    pub v2x_processor: String,
    pub v2x_scale: u32,
    pub v2x_extra_args: String,
    pub v2x_output_path: Option<PathBuf>,
    pub v2x_ctrl: Option<ProcessController>,
    pub v2x_rx: Option<std::sync::mpsc::Receiver<Event>>,
    pub v2x_running: bool,
    pub v2x_percent: Option<f64>,
    pub v2x_log_tail: Vec<String>,
    pub v2x_error: Option<String>,
}

impl VeyraPanelState {
    pub fn new() -> Self {
        Self {
            fps: 60,
            cq: 19,
            container: "mkv".into(),
            v2x_processor: "realesrgan".into(),
            v2x_scale: 2,
            ..Default::default()
        }
    }

    pub fn stop_session(&mut self) {
        if let Some(ref s) = self.session {
            s.cancel();
        }
        self.session_alive = false;
        self.encoding = false;
    }
}

/// Punto d'ingresso del pannello: sceglie il motore selezionato nelle
/// impostazioni (Veyra sotto Proton oppure Video2X nativo) e lo disegna.
/// Entrambi i motori sono opzionali: senza nessuno dei due il programma
/// continua a funzionare normalmente con solo FFmpeg.
pub fn render(ui: &mut egui::Ui, app: &mut crate::app::FfGuiApp) {
    poll(ui, app);

    // ---- selettore motore ---------------------------------------------------
    ui.horizontal(|ui| {
        ui.label("Motore di upscaling:");
        let is_v2x = app.settings.upscaler_engine == "video2x";
        let mut changed = false;
        if ui.radio(!is_v2x, "Veyra (Proton/RTX)").clicked() {
            app.settings.upscaler_engine = "veyra".into();
            changed = true;
        }
        if ui.radio(is_v2x, "Video2X (nativo)").clicked() {
            app.settings.upscaler_engine = "video2x".into();
            changed = true;
        }
        if changed {
            ffgui_core::storage::Storage::save_settings(&app.settings).ok();
        }
    });
    ui.separator();

    if app.settings.upscaler_engine == "video2x" {
        render_video2x(ui, app);
    } else {
        render_veyra(ui, app);
    }
}

fn render_veyra(ui: &mut egui::Ui, app: &mut crate::app::FfGuiApp) {
    ui.label(
        RichText::new(
            "Usa le tecnologie NVIDIA di Veyra (Super Resolution/NR, RTX Video HDR, Frame Generation) \
             tramite Proton: il flusso migliorato viene intercettato alla swapchain e codificato con NVENC.",
        )
        .small()
        .color(Color32::GRAY),
    );
    ui.add_space(6.0);

    // ---- percorsi ----------------------------------------------------------
    ui.heading("📂 Percorsi");
    ui.add_space(4.0);
    egui::Grid::new("veyra_paths").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label("Cartella Veyra (portable, con Veyra.exe):");
        let veyra_label = app
            .settings
            .veyra_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "non impostata".into());
        ui.label(RichText::new(veyra_label).small());
        if ui.button("Sfoglia…").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.settings.veyra_dir = Some(dir);
                ffgui_core::storage::Storage::save_settings(&app.settings).ok();
            }
        }

        ui.label("Cartella del layer VBridge (con libvbridge.so):");
        let layer_label = app
            .settings
            .vbridge_layer_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| default_layer_dir().display().to_string());
        ui.label(RichText::new(layer_label).small());
        if ui.button("Sfoglia…").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.settings.vbridge_layer_dir = Some(dir);
                ffgui_core::storage::Storage::save_settings(&app.settings).ok();
            }
        }

        ui.label("Proton (opzionale):");
        let proton_label = app
            .settings
            .proton_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "rilevamento automatico".into());
        ui.label(RichText::new(proton_label).small());
        if ui.button("Sfoglia…").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.settings.proton_dir = Some(dir);
                ffgui_core::storage::Storage::save_settings(&app.settings).ok();
            }
        }
    });

    ui.add_space(8.0);
    ui.separator();

    // ---- sorgente e destinazione -------------------------------------------
    ui.heading("🎞 Video da migliorare e uscita");
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button("📁 Scegli video…").clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                app.veyra.input_for_veyra = Some(file);
            }
        }
        if let Some(ref f) = &app.veyra.input_for_veyra {
            ui.label(RichText::new(f.display().to_string()).small());
        } else {
            ui.label(RichText::new("(nessuno: apri il video manualmente in Veyra)").small().color(Color32::GRAY));
        }
    });

    ui.add_space(6.0);
    egui::Grid::new("veyra_enc").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label("FPS codifica:");
        ui.add(egui::DragValue::new(&mut app.veyra.fps).range(24..=240).speed(1));

        ui.label("Qualità (CQ, minore = migliore):");
        ui.add(egui::DragValue::new(&mut app.veyra.cq).range(14..=32).speed(0.5));

        ui.label("Contenitore:");
        egui::ComboBox::from_id_salt("veyra_container")
            .selected_text(format!(".{}", app.veyra.container))
            .width(70.0)
            .show_ui(ui, |ui| {
                let mut sel = app.veyra.container.clone();
                ui.selectable_value(&mut sel, "mkv".to_string(), ".mkv");
                ui.selectable_value(&mut sel, "mp4".to_string(), ".mp4");
                app.veyra.container = sel;
            });
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("📁 File di uscita…").clicked() {
            let ext = app.veyra.container.clone();
            if let Some(file) = rfd::FileDialog::new()
                .set_file_name(format!("upscaled.{}", ext))
                .save_file()
            {
                app.veyra.output_path = Some(file);
            }
        }
        if let Some(ref out) = &app.veyra.output_path {
            ui.label(RichText::new(format!("Uscita: {}", out.display())).small());
        }
    });

    ui.add_space(8.0);
    ui.separator();

    // ---- stato e controlli ---------------------------------------------------
    ui.heading("⚙ Esecuzione");
    ui.add_space(4.0);
    if let Some(ref info) = &app.veyra.bridge_info {
        ui.label(format!(
            "🟢 Bridge attivo: {}×{} {:?} (slot {}, frame {} persi {})",
            info.width, info.height, info.format, info.slots, app.veyra.frames, app.veyra.dropped
        ));
    } else if app.veyra.session_alive {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("In attesa del primo frame (apri un video in Veyra)…");
        });
    } else {
        ui.label(RichText::new("⚪ Sessione non avviata").color(Color32::GRAY));
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if !app.veyra.session_alive {
            if ui.button("▶ Avvia Veyra + cattura").clicked() {
                start_session(app);
            }
        } else {
            if app.veyra.encoding && ui.button("⏹ Ferma codifica (finalizza il file)").clicked() {
                if let Some(ref s) = &app.veyra.session {
                    s.stop_encoding();
                }
            }
            if ui.button("✖ Chiudi Veyra").clicked() {
                app.veyra.stop_session();
            }
        }
    });

    if let Some(ref err) = &app.veyra.error {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {}", err)).color(Color32::RED));
    }

    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new("Log").strong().small());
    egui::ScrollArea::vertical()
        .id_salt("veyra_log")
        .max_height(140.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &app.veyra.log_tail {
                ui.label(RichText::new(line).small().monospace());
            }
        });
}

fn default_layer_dir() -> PathBuf {
    PathBuf::from("veyra-bridge")
}

fn start_session(app: &mut crate::app::FfGuiApp) {
    let veyra = &mut app.veyra;
    veyra.error = None;
    veyra.bridge_info = None;
    veyra.frames = 0;
    veyra.dropped = 0;
    veyra.log_tail.clear();

    let veyra_dir = match app.settings.veyra_dir.clone() {
        Some(d) => d,
        None => {
            veyra.error = Some("Imposta prima la cartella di Veyra (portable, con Veyra.exe)".into());
            return;
        }
    };
    let layer_dir = app.settings.vbridge_layer_dir.clone().unwrap_or_else(default_layer_dir);
    let output = veyra
        .output_path
        .clone()
        .unwrap_or_else(|| default_output(&veyra_dir, &veyra.container));

    let ffmpeg = app.settings.ffmpeg_path.as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "ffmpeg".to_string());

    let params = StartParams {
        veyra_dir,
        layer_dir,
        proton_dir: app.settings.proton_dir.clone(),
        ffmpeg,
        fps: veyra.fps,
        cq: veyra.cq,
        container: veyra.container.clone(),
        output,
        input: veyra.input_for_veyra.clone(),
        enable_audio: false,
    };

    let (tx, rx) = std::sync::mpsc::channel();
    match ffgui_core::veyra::start(params, tx) {
        Ok(handle) => {
            veyra.session = Some(handle);
            veyra.rx = Some(rx);
            veyra.session_alive = true;
            veyra.encoding = true;
        }
        Err(e) => {
            veyra.error = Some(e);
        }
    }
}

fn default_output(veyra_dir: &std::path::Path, container: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    veyra_dir.join(format!("dpc-upscaling-{}.{}", stamp, container))
}

/// Drena gli eventi di entrambi i motori (chiamato a ogni frame di UI).
fn poll(ui: &mut egui::Ui, app: &mut crate::app::FfGuiApp) {
    // ---- eventi Veyra -------------------------------------------------------
    {
        let veyra = &mut app.veyra;
        let mut events = Vec::new();
        if let Some(ref rx) = veyra.rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        if !events.is_empty() {
            for ev in events {
                match ev {
                    VeyraEvent::Log { line } => push_log(veyra, line),
                    VeyraEvent::BridgeReady { info } => {
                        veyra.bridge_info = Some(info);
                        push_log(veyra, "bridge pronto".to_string());
                    }
                    VeyraEvent::Progress { frames, dropped } => {
                        veyra.frames = frames;
                        veyra.dropped = dropped;
                    }
                    VeyraEvent::Finished { exit_code } => {
                        push_log(veyra, format!("codifica terminata (exit {})", exit_code));
                        veyra.session_alive = false;
                        veyra.encoding = false;
                    }
                    VeyraEvent::Failed { reason } => {
                        veyra.error = Some(reason.clone());
                        push_log(veyra, format!("ERRORE: {}", reason));
                        veyra.session_alive = false;
                        veyra.encoding = false;
                    }
                }
            }
            ui.ctx().request_repaint();
        }
    }

    // ---- eventi Video2X -----------------------------------------------------
    {
        let st = &mut app.veyra;
        let mut events = Vec::new();
        if let Some(ref rx) = st.v2x_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        if !events.is_empty() {
            for ev in events {
                match ev {
                    Event::Log { line, .. } => push_v2x_log(st, line),
                    Event::Progress { percent, .. } => {
                        if let Some(p) = percent {
                            st.v2x_percent = Some(p);
                        }
                    }
                    Event::Finished { exit_code } => {
                        push_v2x_log(st, format!("video2x terminato (exit {})", exit_code));
                        st.v2x_running = false;
                        st.v2x_percent = None;
                    }
                    Event::Failed { reason } => {
                        st.v2x_error = Some(reason.clone());
                        push_v2x_log(st, format!("ERRORE: {}", reason));
                        st.v2x_running = false;
                    }
                }
            }
            ui.ctx().request_repaint();
        }
    }
}

fn push_log(state: &mut VeyraPanelState, line: String) {
    if state.log_tail.len() > 200 {
        state.log_tail.remove(0);
    }
    state.log_tail.push(line);
}

fn push_v2x_log(state: &mut VeyraPanelState, line: String) {
    if state.v2x_log_tail.len() > 200 {
        state.v2x_log_tail.remove(0);
    }
    state.v2x_log_tail.push(line);
}

// =============================================================== Video2X =====

/// Sezione Video2X: upscaler AI nativo, opzionale (nessuna dipendenza da
/// Proton/Veyra/NVIDIA). Se il binario manca si mostra solo un avviso.
fn render_video2x(ui: &mut egui::Ui, app: &mut crate::app::FfGuiApp) {
    let binary = app
        .settings
        .video2x_path
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video2x".to_string());
    let available = ffgui_core::upscaler::video2x_available(&binary);

    ui.label(
        RichText::new(
            "Upscaling AI nativo con Video2X (Real-ESRGAN / Real-CUGAN / libplacebo): \
             non richiede Proton né Veyra. Componente OPZIONALE: senza di esso \
             il programma continua a funzionare normalmente con solo FFmpeg.",
        )
        .small()
        .color(Color32::GRAY),
    );
    ui.add_space(6.0);

    // ---- binario ------------------------------------------------------------
    egui::Grid::new("v2x_binary").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label("Binario video2x:");
        let label = app
            .settings
            .video2x_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "video2x (nel PATH)".into());
        ui.label(RichText::new(label).small());
        if ui.button("Sfoglia…").clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                app.settings.video2x_path = Some(file);
                ffgui_core::storage::Storage::save_settings(&app.settings).ok();
            }
        }
    });
    ui.add_space(2.0);
    if available {
        ui.label(RichText::new("🟢 Video2X disponibile").small().color(Color32::from_rgb(80, 200, 120)));
    } else {
        ui.label(
            RichText::new(
                "⚪ Video2X non trovato: è opzionale. Installalo da github.com/K4yt3x/video2x \
                 (release con AppImage o binario) oppure indica il percorso qui sopra.",
            )
            .small()
            .color(Color32::from_rgb(230, 180, 80)),
        );
    }

    ui.add_space(8.0);
    ui.separator();
    ui.heading("🎞 Video da migliorare e uscita");
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button("📁 Scegli video…").clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                app.veyra.input_for_veyra = Some(file);
            }
        }
        if let Some(ref f) = &app.veyra.input_for_veyra {
            ui.label(RichText::new(f.display().to_string()).small());
        } else {
            ui.label(RichText::new("(nessun video scelto)").small().color(Color32::GRAY));
        }
    });

    ui.add_space(6.0);
    egui::Grid::new("v2x_opts").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label("Processore:");
        egui::ComboBox::from_id_salt("v2x_processor")
            .selected_text(app.veyra.v2x_processor.clone())
            .width(140.0)
            .show_ui(ui, |ui| {
                let mut sel = app.veyra.v2x_processor.clone();
                ui.selectable_value(&mut sel, "realesrgan".into(), "realesrgan (consigliato)");
                ui.selectable_value(&mut sel, "realcugan".into(), "realcugan");
                ui.selectable_value(&mut sel, "libplacebo".into(), "libplacebo (filtri shader)");
                app.veyra.v2x_processor = sel;
            });

        ui.label("Fattore di scala:");
        ui.add(egui::DragValue::new(&mut app.veyra.v2x_scale).range(2..=4).speed(1));

        ui.label("Argomenti extra (opzionali):");
        ui.add(
            egui::TextEdit::singleline(&mut app.veyra.v2x_extra_args)
                .desired_width(280.0)
                .hint_text("es. --verbose"),
        );
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("📁 File di uscita…").clicked() {
            if let Some(file) = rfd::FileDialog::new()
                .set_file_name("upscaled.mp4")
                .save_file()
            {
                app.veyra.v2x_output_path = Some(file);
            }
        }
        if let Some(ref out) = &app.veyra.v2x_output_path {
            ui.label(RichText::new(format!("Uscita: {}", out.display())).small());
        }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.heading("⚙ Esecuzione");
    ui.add_space(4.0);
    if app.veyra.v2x_running {
        ui.horizontal(|ui| {
            ui.spinner();
            match app.veyra.v2x_percent {
                Some(p) => {
                    ui.add(
                        egui::ProgressBar::new((p / 100.0).clamp(0.0, 1.0) as f32)
                            .show_percentage()
                            .desired_width(220.0),
                    );
                }
                None => {
                    ui.label("Elaborazione in corso…");
                }
            }
        });
    } else {
        ui.label(RichText::new("⚪ Nessuna elaborazione in corso").color(Color32::GRAY));
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if !app.veyra.v2x_running {
            if ui.button("▶ Avvia Video2X").clicked() {
                start_video2x_session(app);
            }
        } else if ui.button("⏹ Ferma").clicked() {
            if let Some(ref ctrl) = app.veyra.v2x_ctrl {
                ctrl.cancel();
            }
        }
    });

    if let Some(ref err) = &app.veyra.v2x_error {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {}", err)).color(Color32::RED));
    }

    ui.add_space(6.0);
    ui.separator();
    ui.label(RichText::new("Log").strong().small());
    egui::ScrollArea::vertical()
        .id_salt("v2x_log")
        .max_height(140.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &app.veyra.v2x_log_tail {
                ui.label(RichText::new(line).small().monospace());
            }
        });
}

fn start_video2x_session(app: &mut crate::app::FfGuiApp) {
    let st = &mut app.veyra;
    st.v2x_error = None;
    st.v2x_percent = None;
    st.v2x_log_tail.clear();

    let input = match st.input_for_veyra.clone() {
        Some(f) => f,
        None => {
            st.v2x_error = Some("Scegli prima il video da migliorare".into());
            return;
        }
    };
    let output = st.v2x_output_path.clone().unwrap_or_else(|| default_v2x_output(&input));

    let binary = app
        .settings
        .video2x_path
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video2x".to_string());

    let params = ffgui_core::upscaler::Video2xParams {
        binary,
        input,
        output,
        processor: if st.v2x_processor.trim().is_empty() {
            None
        } else {
            Some(st.v2x_processor.clone())
        },
        scale: Some(st.v2x_scale),
        extra_args: st.v2x_extra_args.split_whitespace().map(|s| s.to_string()).collect(),
    };

    match ffgui_core::upscaler::start_video2x(&params) {
        Ok((ctrl, rx)) => {
            st.v2x_ctrl = Some(ctrl);
            st.v2x_rx = Some(rx);
            st.v2x_running = true;
        }
        Err(e) => {
            st.v2x_error = Some(e);
        }
    }
}

/// Output predefinito per Video2X: `<input>-upscaled.<ext>` accanto all'input.
fn default_v2x_output(input: &std::path::Path) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = input
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mp4".into());
    input.with_file_name(format!("{}-upscaled.{}", stem, ext))
}
