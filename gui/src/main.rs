mod app;
mod ui;

use app::{FfGuiApp, MainTab};
use eframe::egui;
use std::time::Duration;

fn main() -> eframe::Result<()> {
    // Il programma lancia sé stesso come processo separato per l'upscaling NVIDIA.
    if let Some(code) = ffgui_core::nvvsr::run_worker_if_requested() {
        std::process::exit(code);
    }
    // Renderer: OpenGL (glow) di base; con FFGUI_RENDERER=wgpu si forza wgpu.
    // Se OpenGL 2+ non c'è (VM senza GPU, desktop remoto, driver vecchi) si
    // riprova con wgpu, che su Windows usa Direct3D 12 anche via software.
    let forced_wgpu = std::env::var("FFGUI_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("wgpu"));
    let first = if forced_wgpu { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow };
    match run(first) {
        Err(e) if first == eframe::Renderer::Glow => {
            eprintln!("OpenGL non disponibile ({e}); riprovo con wgpu (Direct3D/Vulkan)…");
            run(eframe::Renderer::Wgpu)
        }
        other => other,
    }
}

fn run(renderer: eframe::Renderer) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([1000.0, 660.0])
            .with_title(concat!("Disagio Production Converter ", env!("CARGO_PKG_VERSION"))),
        renderer,
        ..Default::default()
    };

    eframe::run_native(
        "ffgui",
        native_options,
        Box::new(|cc| Ok(Box::new(FfGuiApp::new(cc)))),
    )
}

impl eframe::App for FfGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll runner events & async tasks
        self.poll_runner_events();
        self.poll_probe();
        self.poll_gpu_detection();
        self.poll_batch_scan();
        // Eventi di upscaling anche FUORI dalla sua tab: senza drain i canali
        // mpsc crescono illimitati e lo stato resta congelato.
        ui::upscale_panel::poll_events(ctx, self);
        ui::compare_view::poll(ctx, self);

        // Repaint periodico mentre ci sono lavori o attività in background
        if self.is_running
            || self.is_probing
            || self.is_detecting_gpu
            || self.rx_events.is_some()
            || !self.running_tasks.is_empty()
            || self.is_batch_scanning
            || self.upscale.running
            || self.upscale.probing
            || self.upscale.engines.is_busy()
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // Drag & drop: cartella → Batch; file → tab Upscaling se è quella
        // attiva, altrimenti File Singolo.
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(path) = dropped {
            if path.is_dir() {
                self.batch_settings.source.folder = path;
                self.active_tab = MainTab::Batch;
                self.trigger_batch_scan();
            } else if self.active_tab == MainTab::Upscaling {
                if !self.upscale.running {
                    let ffprobe = self.ffprobe_bin();
                    self.upscale.set_input(path, ffprobe);
                }
            } else {
                self.open_file(path);
                self.active_tab = MainTab::SingleFile;
            }
        }

        // Cornice: barra laterale, pannello Log/Coda, barra del comando, avvisi.
        ui::shell::render_nav(ctx, self);
        if self.active_tab != MainTab::Upscaling {
            ui::shell::render_dock(ctx, self);
            ui::shell::render_command_bar(ctx, self);
        }
        ui::shell::render_toast(ctx, self);
        ui::compare_view::render_window(ctx, self);
        ui::settings_dialog::render(ctx, self);

        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(26, 20)))
            .show(ctx, |ui| {
                // Cambio pagina: dissolvenza breve del contenuto.
                let now = ctx.input(|i| i.time);
                if self.active_tab != self.last_tab {
                    self.last_tab = self.active_tab;
                    self.tab_switch_time = now;
                }
                let t = ((now - self.tab_switch_time) / 0.18).clamp(0.0, 1.0) as f32;
                if t < 1.0 {
                    ctx.request_repaint();
                }
                ui.set_opacity(1.0 - (1.0 - t) * (1.0 - t));
                match self.active_tab {
                    MainTab::SingleFile => ui::convert_page::render(ui, self),
                    MainTab::Batch => ui::batch_dialog::render_batch_page(ui, self),
                    MainTab::Tools => ui::tools_panel::render(ui, self),
                    MainTab::Upscaling => ui::upscale_panel::render(ui, self),
                }
            });

        debug_screenshot(ctx, self);
    }
}

/// Solo per sviluppo: con FFGUI_SCREENSHOT=percorso.png salva uno screenshot
/// della finestra dopo qualche fotogramma ed esce (FFGUI_TAB e FFGUI_OPEN
/// scelgono pagina e file). Serve a controllare la grafica senza mouse.
fn debug_screenshot(ctx: &egui::Context, app: &mut FfGuiApp) {
    let Ok(path) = std::env::var("FFGUI_SCREENSHOT") else {
        return;
    };
    let frame = ctx.cumulative_pass_nr();
    if frame == 2 {
        match std::env::var("FFGUI_TAB").as_deref() {
            Ok("batch") => app.active_tab = MainTab::Batch,
            Ok("tools") => app.active_tab = MainTab::Tools,
            Ok("upscaling") => app.active_tab = MainTab::Upscaling,
            _ => {}
        }
        if let Ok(f) = std::env::var("FFGUI_OPEN") {
            let f = std::path::PathBuf::from(f);
            if app.active_tab == MainTab::Upscaling {
                let ffprobe = app.ffprobe_bin();
                app.upscale.set_input(f, ffprobe);
            } else {
                app.open_file(f);
            }
        }
        use ffgui_core::engines::UpscaleEngine;
        match std::env::var("FFGUI_ENGINE").as_deref() {
            Ok("artcnn") => app.settings.upscale.engine = UpscaleEngine::ArtCnn,
            Ok("nvidia") => app.settings.upscale.engine = UpscaleEngine::Nvidia,
            Ok("video2x") => app.settings.upscale.engine = UpscaleEngine::Video2x,
            _ => {}
        }
        if std::env::var("FFGUI_NODOCK").is_ok() {
            app.show_log_panel = false;
        }
        app.settings.ui_customize_open = std::env::var("FFGUI_CUSTOMIZE").is_ok();
        if std::env::var("FFGUI_COLLAPSED").is_ok() {
            app.nav_collapsed = true;
        }
        // Apre le sezioni richiudibili della pagina Upscaling.
        if std::env::var("FFGUI_EXPAND").is_ok() {
            app.upscale.expand = true;
        }
        if std::env::var("FFGUI_SETTINGS").is_ok() {
            app.show_settings_window = true;
        }
        if let Ok(t) = std::env::var("FFGUI_THEME") {
            ui::theme::apply_theme(ctx, &t);
        }
    }
    let env_frame = |name: &str, default: u64| std::env::var(name).ok().and_then(|f| f.parse().ok()).unwrap_or(default);
    if frame == 2 {
        // Batch di una cartella con H.265 sulla scheda NVIDIA.
        if let Ok(dir) = std::env::var("FFGUI_BATCH_DIR") {
            use ffgui_core::batch::{BatchProfile, MediaKind};
            app.batch_settings.source.folder = dir.into();
            app.batch_settings.profiles.insert(MediaKind::Video, BatchProfile::default_video_with(Some("hevc_nvenc")));
            app.trigger_batch_scan();
        }
    }
    if frame == env_frame("FFGUI_GOAL_FRAME", 40) {
        if let Ok(g) = std::env::var("FFGUI_GOAL") {
            use ui::convert_page::Goal;
            let goal = match g.as_str() {
                "share" => Goal::Share,
                "web" => Goal::Web,
                "edit" => Goal::Edit,
                "audio" => Goal::AudioOnly,
                _ => Goal::SameQuality,
            };
            ui::convert_page::apply_goal(app, goal);
        }
    }
    if frame == env_frame("FFGUI_ACTION_FRAME", 80) {
        match std::env::var("FFGUI_ACTION").as_deref() {
            Ok("convert") => app.start_current_job(),
            Ok("batch") => app.enqueue_batch_plan_v2(true),
            Ok("upscale") => ui::upscale_panel::start(app),
            Ok("install") => ui::upscale_engines::start_install(app),
            _ => {}
        }
    }
    ctx.request_repaint();
    if frame == env_frame("FFGUI_FRAME", 90) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
    }
    let shot = ctx.input(|i| {
        i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    if let Some(img) = shot {
        let [w, h] = img.size;
        let mut bytes = Vec::with_capacity(w * h * 4);
        for p in &img.pixels {
            bytes.extend_from_slice(&p.to_array());
        }
        if let Ok(file) = std::fs::File::create(&path) {
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut wr) = enc.write_header() {
                let _ = wr.write_image_data(&bytes);
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// All'uscita (anche per chiusura finestra) fermiamo l'upscaling: senza
/// questo video2x e i suoi worker resterebbero processi orfani che
/// continuano a scrivere il file di output. Salviamo anche le opzioni.
impl Drop for FfGuiApp {
    fn drop(&mut self) {
        self.upscale.shutdown();
        ui::upscale_panel::flush_settings(self);
    }
}
