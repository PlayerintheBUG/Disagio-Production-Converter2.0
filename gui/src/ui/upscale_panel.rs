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
    pub upscale_input: Option<PathBuf>,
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
    /// Output effettivamente usato dall'ultima elaborazione (anche default):
    /// serve per rinominare in `*.partial` un output lasciato incompleto.
    pub v2x_output_used: Option<PathBuf>,
    pub v2x_ctrl: Option<ProcessController>,
    pub v2x_rx: Option<std::sync::mpsc::Receiver<Event>>,
    pub v2x_running: bool,
    pub v2x_percent: Option<f64>,
    pub v2x_log_tail: Vec<String>,
    pub v2x_error: Option<String>,
    /// Cache della disponibilità del binario (path → esito): evita di scandire
    /// il PATH a ogni frame di UI.
    pub v2x_avail_cache: Option<(String, bool)>,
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
    poll_events(ui.ctx(), app);

    // ---- selettore motore ---------------------------------------------------
    let busy = app.veyra.session_alive || app.veyra.v2x_running;
    ui.horizontal(|ui| {
        ui.label(app.t("upscale.engine"));
        let is_v2x = app.settings.upscaler_engine == "video2x";
        let mut changed = false;
        let veyra = ui
            .add_enabled(!busy, egui::RadioButton::new(!is_v2x, app.t("upscale.engine.veyra")))
            .clicked();
        let v2x = ui
            .add_enabled(!busy, egui::RadioButton::new(is_v2x, app.t("upscale.engine.video2x")))
            .clicked();
        if veyra {
            app.settings.upscaler_engine = "veyra".into();
            changed = true;
        }
        if v2x {
            app.settings.upscaler_engine = "video2x".into();
            changed = true;
        }
        if changed {
            save_settings(app);
        }
        if busy {
            ui.label(RichText::new(app.t("upscale.busy_hint")).small().color(Color32::from_rgb(230, 180, 80)));
        }
    });
    ui.separator();

    if app.settings.upscaler_engine == "video2x" {
        render_video2x(ui, app);
    } else {
        render_veyra(ui, app);
    }
}

/// Salva le impostazioni segnalando gli errori con un toast (invece di
/// inghiottirli con `.ok()`: un disco pieno non deve sembrare un salvataggio).
fn save_settings(app: &mut crate::app::FfGuiApp) {
    if let Err(e) = ffgui_core::storage::Storage::save_settings(&app.settings) {
        app.set_toast(format!("Impossibile salvare le impostazioni: {}", e));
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
                save_settings(app);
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
                save_settings(app);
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
                save_settings(app);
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
                app.veyra.upscale_input = Some(file);
            }
        }
        if let Some(ref f) = &app.veyra.upscale_input {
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
        .unwrap_or_else(|| default_output(veyra.upscale_input.as_ref(), &veyra_dir, &veyra.container));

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
        input: veyra.upscale_input.clone(),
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

/// Output predefinito per Veyra: `<input>-upscaled.<ext>` accanto al video di
/// input (come fa Video2X); solo se l'input manca si cade nella vecchia
/// posizione nella cartella di Veyra — inquinare la cartella portable del tool
/// non è desiderabile (mount read-only, confusione).
fn default_output(input: Option<&PathBuf>, veyra_dir: &std::path::Path, container: &str) -> PathBuf {
    if let Some(input) = input {
        let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = format!("{}-upscaled.{}", stem, container);
        return input.with_file_name(name);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    veyra_dir.join(format!("dpc-upscaling-{}.{}", stamp, container))
}

/// Drena gli eventi di entrambi i motori. PUBBLICA e chiamata da `update()`
/// a ogni frame, NON solo quando la tab upscaling è attiva: altrimenti con
/// una sessione in background i canali mpsc (unbounded) crescono illimitati
/// e lo stato mostrato resta congelato.
pub fn poll_events(ctx: &egui::Context, app: &mut crate::app::FfGuiApp) {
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
            ctx.request_repaint();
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
                        if exit_code == 0 {
                            push_v2x_log(st, format!("video2x terminato con successo (exit {})", exit_code));
                            st.v2x_percent = None;
                        } else {
                            // Uscita != 0: il file può essere incompleto, lo
                            // marchiamo per non confonderlo con un output finito.
                            mark_output_partial(st, &mut app.toast_message, exit_code);
                            st.v2x_percent = None;
                        }
                        st.v2x_running = false;
                    }
                    Event::Failed { reason } => {
                        // Il cancel volontario arriva come Failed ("Processo
                        // annullato dall'utente"): non è un errore da mostrare
                        // in rosso, è l'azione dell'utente.
                        let cancelled = st.v2x_ctrl.as_ref().map(|c| c.is_cancelled()).unwrap_or(false);
                        if cancelled {
                            push_v2x_log(st, "elaborazione annullata dall'utente".to_string());
                            mark_output_partial(st, &mut app.toast_message, 0);
                        } else {
                            st.v2x_error = Some(reason.clone());
                            push_v2x_log(st, format!("ERRORE: {}", reason));
                        }
                        st.v2x_running = false;
                    }
                }
            }
            ctx.request_repaint();
        }
    }
}

/// Rinomina l'output incompleto in `*.partial` (se esiste) e avvisa con un
/// log + toast. `exit_code` 0 = annullato dall'utente, altro = errore.
fn mark_output_partial(st: &mut VeyraPanelState, toast: &mut Option<(String, std::time::Instant)>, exit_code: i32) {
    if let Some(ref out) = st.v2x_output_used {
        if out.is_file() {
            let partial = out.with_extension(format!(
                "{}partial",
                out.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
            ));
            match std::fs::rename(out, &partial) {
                Ok(()) => {
                    let msg = format!("Output incompleto rinominato in {}", partial.display());
                    push_v2x_log(st, msg.clone());
                    *toast = Some((
                        if exit_code == 0 {
                            format!("Elaborazione annullata: {} ", msg)
                        } else {
                            format!("video2x è terminato con errore (exit {}): {}", exit_code, msg)
                        },
                        std::time::Instant::now(),
                    ));
                }
                Err(e) => push_v2x_log(st, format!("ATTENZIONE: l'output {} potrebbe essere incompleto ({}: {})", out.display(), "rinominare in .partial", e)),
            }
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
    // Disponibilità con cache (path → esito): il PATH non cambia durante la
    // sessione e scandirlo a ogni frame costa decine di stat per repaint.
    let available = match &app.veyra.v2x_avail_cache {
        Some((cached_path, avail)) if cached_path == &binary => *avail,
        _ => {
            let avail = ffgui_core::upscaler::video2x_available(&binary);
            app.veyra.v2x_avail_cache = Some((binary.clone(), avail));
            avail
        }
    };

    ui.label(RichText::new(app.t("upscale.v2x.desc")).small().color(Color32::GRAY));
    ui.add_space(6.0);

    // ---- binario ------------------------------------------------------------
    egui::Grid::new("v2x_binary").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label(app.t("upscale.v2x.binary"));
        let label = app
            .settings
            .video2x_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| app.t("upscale.v2x.path_default").to_string());
        ui.label(RichText::new(label).small());
        if ui.button(app.t("upscale.browse")).clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                app.settings.video2x_path = Some(file);
                app.veyra.v2x_avail_cache = None; // invalida la cache
                save_settings(app);
            }
        }
    });
    ui.add_space(2.0);
    if available {
        ui.label(RichText::new(app.t("upscale.v2x.available")).small().color(Color32::from_rgb(80, 200, 120)));
    } else {
        ui.label(RichText::new(app.t("upscale.v2x.missing")).small().color(Color32::from_rgb(230, 180, 80)));
    }

    ui.add_space(8.0);
    ui.separator();
    ui.heading("🎞 Video da migliorare e uscita");
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button(app.t("upscale.v2x.pick_video")).clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                app.veyra.upscale_input = Some(file);
            }
        }
        if let Some(ref f) = &app.veyra.upscale_input {
            ui.label(RichText::new(f.display().to_string()).small());
        } else {
            ui.label(RichText::new(app.t("upscale.v2x.no_video")).small().color(Color32::GRAY));
        }
    });

    ui.add_space(6.0);
    let extra_hint = app.t("upscale.v2x.extra_hint").to_string();
    egui::Grid::new("v2x_opts").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        ui.label(app.t("upscale.v2x.processor"));
        egui::ComboBox::from_id_salt("v2x_processor")
            .selected_text(app.veyra.v2x_processor.clone())
            .width(140.0)
            .show_ui(ui, |ui| {
                let mut sel = app.veyra.v2x_processor.clone();
                ui.selectable_value(&mut sel, "realesrgan".into(), app.t("upscale.v2x.realesrgan"));
                ui.selectable_value(&mut sel, "realcugan".into(), "realcugan");
                ui.selectable_value(&mut sel, "libplacebo".into(), "libplacebo");
                app.veyra.v2x_processor = sel;
            });

        ui.label(app.t("upscale.v2x.scale"));
        ui.add(egui::DragValue::new(&mut app.veyra.v2x_scale).range(2..=4).speed(1));

        ui.label(app.t("upscale.v2x.extra"));
        ui.add(
            egui::TextEdit::singleline(&mut app.veyra.v2x_extra_args)
                .desired_width(280.0)
                .hint_text(extra_hint),
        );
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button(app.t("upscale.v2x.output")).clicked() {
            if let Some(file) = rfd::FileDialog::new()
                .set_file_name("upscaled.mp4")
                .save_file()
            {
                app.veyra.v2x_output_path = Some(file);
            }
        }
        if let Some(ref out) = &app.veyra.v2x_output_path {
            ui.label(RichText::new(format!("{}: {}", app.t("upscale.v2x.out_label"), out.display())).small());
        }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.heading(app.t("upscale.v2x.exec"));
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
                    ui.label(app.t("upscale.v2x.processing"));
                }
            }
        });
    } else {
        ui.label(RichText::new(app.t("upscale.v2x.idle")).color(Color32::GRAY));
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if !app.veyra.v2x_running {
            if ui.button(app.t("upscale.v2x.start")).clicked() {
                start_video2x_session(app);
            }
        } else if ui.button(app.t("upscale.v2x.stop")).clicked() {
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

    let input = match st.upscale_input.clone() {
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
    st.v2x_output_used = Some(params.output.clone());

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
