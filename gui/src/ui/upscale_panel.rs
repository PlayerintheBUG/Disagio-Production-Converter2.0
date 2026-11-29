use eframe::egui::{self, Color32, RichText};
use ffgui_core::veyra::{VeyraEvent, StartParams};
use std::path::PathBuf;

/// Stato del pannello di upscaling via Veyra/Proton.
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
}

impl VeyraPanelState {
    pub fn new() -> Self {
        Self {
            fps: 60,
            cq: 19,
            container: "mkv".into(),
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

pub fn render(ctx: &egui::Context, app: &mut crate::app::FfGuiApp) {
    poll(ctx, app);
    let mut window_open = app.show_upscale_window;

    egui::Window::new(RichText::new("🪄 Upscaling — Veyra via Proton").strong())
        .open(&mut window_open)
        .default_width(520.0)
        .default_height(420.0)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(
                    "Usa le tecnologie NVIDIA di Veyra (Super Resolution/NR, RTX Video HDR, Frame Generation) \
                     tramite Proton: il flusso migliorato viene intercettato e codificato con NVENC.",
                )
                .small()
                .color(Color32::GRAY),
            );
            ui.add_space(6.0);

            // ---- percorsi ------------------------------------------------------
            egui::Grid::new("veyra_paths").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
                ui.label("Cartella Veyra:");
                let path_label = app
                    .settings
                    .veyra_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "non impostata".into());
                ui.label(RichText::new(path_label).small());
                if ui.button("Sfoglia…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        app.settings.veyra_dir = Some(dir.clone());
                        ffgui_core::storage::Storage::save_settings(&app.settings).ok();
                    }
                }

                ui.label("Layer VBridge:");
                let layer_label = app
                    .settings
                    .vbridge_layer_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| default_layer_dir().display().to_string());
                ui.label(RichText::new(layer_label).small());
                if ui.button("Sfoglia…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        app.settings.vbridge_layer_dir = Some(dir.clone());
                        ffgui_core::storage::Storage::save_settings(&app.settings).ok();
                    }
                }

                ui.label("Proton (opz.):");
                let proton_label = app
                    .settings
                    .proton_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "rilevamento automatico".into());
                ui.label(RichText::new(proton_label).small());
                if ui.button("Sfoglia…").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        app.settings.proton_dir = Some(dir.clone());
                        ffgui_core::storage::Storage::save_settings(&app.settings).ok();
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();

            // ---- file da migliorare ---------------------------------------------
            ui.horizontal(|ui| {
                if ui.button("📂 Video da migliorare…").clicked() {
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

            // ---- parametri codifica ---------------------------------------------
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
                ui.end_row();
            });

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

            ui.add_space(8.0);
            ui.separator();

            // ---- stato e controlli ------------------------------------------------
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
                .max_height(120.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &app.veyra.log_tail {
                        ui.label(RichText::new(line).small().monospace());
                    }
                });
        });

    app.show_upscale_window = window_open;
}

fn default_layer_dir() -> PathBuf {
    // La repo include i sorgenti del layer in veyra-bridge/; l'eseguibile va
    // compilato lì con `make`.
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
            veyra.error = Some("Imposta prima la cartella di Veyra (con Veyra.exe)".into());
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

/// Drena gli eventi della sessione (chiamato a ogni frame di UI).
fn poll(ctx: &egui::Context, app: &mut crate::app::FfGuiApp) {
    let veyra = &mut app.veyra;
    let mut events = Vec::new();
    if let Some(ref rx) = veyra.rx {
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
    }
    if events.is_empty() {
        return;
    }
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

fn push_log(state: &mut VeyraPanelState, line: String) {
    if state.log_tail.len() > 200 {
        state.log_tail.remove(0);
    }
    state.log_tail.push(line);
}
