mod app;
mod ui;

use app::{FfGuiApp, MainTab};
use eframe::egui;
use ffgui_core::i18n::tr;
use ffgui_core::trf;
use std::path::PathBuf;
use std::time::Duration;

fn main() -> eframe::Result<()> {
    // Prima di tutto la lingua: vale anche per il processo NVIDIA e per i messaggi d'avvio.
    let language = ffgui_core::storage::Storage::load_settings().ui_language;
    ffgui_core::i18n::set_english(ui::i18n::Lang::from_setting(&language) == ui::i18n::Lang::En);
    // Il programma lancia sé stesso come processo separato per l'upscaling NVIDIA.
    if let Some(code) = ffgui_core::nvvsr::run_worker_if_requested() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("Disagio Production Converter {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!("{}", tr("Uso: ffgui [FILE | CARTELLA]\n\nUn file si apre nella pagina Converti, una cartella nel Batch.", "Usage: ffgui [FILE | FOLDER]\n\nA file opens in the Convert page, a folder in Batch."));
            return Ok(());
        }
        _ => {}
    }
    let files = startup_paths(&args);
    // Renderer: OpenGL (glow) di base; con FFGUI_RENDERER=wgpu si forza wgpu.
    // Se OpenGL 2+ non c'è (VM senza GPU, desktop remoto, driver vecchi) si
    // riprova con wgpu, che su Windows usa Direct3D 12 anche via software.
    let forced_wgpu = std::env::var("FFGUI_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("wgpu"));
    let first = if forced_wgpu { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow };
    match run(first, files.clone()) {
        Err(e) if first == eframe::Renderer::Glow => {
            eprintln!("{}", trf!("OpenGL non disponibile ({e}); riprovo con wgpu (Direct3D/Vulkan)…", "OpenGL not available ({e}); retrying with wgpu (Direct3D/Vulkan)…"));
            run(eframe::Renderer::Wgpu, files)
        }
        other => other,
    }
}

/// File e cartelle passati all'avvio: «Apri con» del gestore file, o trascinati sull'icona.
/// Alcuni gestori file passano indirizzi `file://` invece dei percorsi.
fn startup_paths(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .filter(|a| !a.starts_with('-'))
        .map(|a| match a.strip_prefix("file://") {
            Some(url) => PathBuf::from(percent_decode(url)),
            None => std::path::absolute(a).unwrap_or_else(|_| PathBuf::from(a)),
        })
        .collect()
}

/// `Il%20mio%20video.mkv` → `Il mio video.mkv`
fn percent_decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn run(renderer: eframe::Renderer, files: Vec<PathBuf>) -> eframe::Result<()> {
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
        Box::new(move |cc| {
            let mut app = FfGuiApp::new(cc);
            app.open_startup_files(files);
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for FfGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll runner events & async tasks
        self.poll_runner_events();
        self.poll_probe();
        self.poll_gpu_detection();
        self.poll_ffmpeg_status();
        self.poll_batch_scan();
        // Eventi di upscaling anche FUORI dalla sua tab: senza drain i canali
        // mpsc crescono illimitati e lo stato resta congelato.
        ui::upscale_panel::poll_events(ctx, self);
        self.poll_subs_multi(ctx);
        ui::compare_view::poll(ctx, self);

        // Repaint periodico mentre ci sono lavori o attività in background
        if self.is_running
            || self.is_probing
            || self.is_detecting_gpu
            || self.is_checking_ffmpeg()
            || self.rx_events.is_some()
            || !self.running_tasks.is_empty()
            || self.is_batch_scanning
            || self.upscale.running
            || self.upscale.probing
            || self.upscale.engines.is_busy()
            || self.upscale.multi_rx.is_some()
            || self.subs_multi_rx.is_some()
            || self.preview_tools.busy()
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // Drag & drop: cartella → Batch (o scansione multipla se la pagina
        // Upscaling è attiva); file → tab Upscaling se è quella attiva,
        // altrimenti File Singolo.
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(path) = dropped {
            if path.is_dir() {
                if self.active_tab == MainTab::Upscaling && !self.upscale.running && self.upscale.multi_rx.is_none() {
                    let ffprobe = self.ffprobe_bin();
                    self.upscale.start_multi_scan(ffgui_core::multi::Selection::Folder(path), ffprobe);
                } else {
                    self.open_folder(path);
                }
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
        if self.active_tab != MainTab::Upscaling || !self.queue.is_empty() {
            ui::shell::render_dock(ctx, self);
        }
        if self.active_tab != MainTab::Upscaling {
            ui::shell::render_command_bar(ctx, self);
        }
        ui::shell::render_toast(ctx, self);
        ui::shell::confirm_close(ctx, self);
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
                ui::shell::render_ffmpeg_missing(ui, self);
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
/// FFGUI_COMPARE_EXPORT=cartella esporta i confronti 900 fotogrammi prima.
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
        // Scansione multipla di una cartella (per gli screenshot di sviluppo).
        if let Ok(dir) = std::env::var("FFGUI_MULTI_DIR") {
            app.active_tab = MainTab::Upscaling;
            let ffprobe = app.ffprobe_bin();
            app.upscale.start_multi_scan(ffgui_core::multi::Selection::Folder(dir.into()), ffprobe);
        }
        // Sottotitoli multi-video: pagina Converti, modalità Subtitles.
        if let Ok(dir) = std::env::var("FFGUI_SUBS_MULTI_DIR") {
            app.active_tab = MainTab::SingleFile;
            app.mode = app::AppMode::Subtitles;
            app.start_subs_multi_scan(ffgui_core::multi::Selection::Folder(dir.into()));
        }
        if let Ok(m) = std::env::var("FFGUI_SUBS_MODE") {
            app.subtitle_options.mode = match m.as_str() {
                "srt" => app::SubtitleMode::TranscribeOnly,
                "burn" => app::SubtitleMode::BurnIntoVideo,
                "soft" => app::SubtitleMode::ExtractAndTranscribeTrack,
                _ => app.subtitle_options.mode,
            };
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
        if let Ok(page) = std::env::var("FFGUI_SETTINGS") {
            if page == "gpu" {
                ui::settings_dialog::open_gpu_page(ctx);
            }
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
            Ok("subtitles") => app.start_subtitles_pipeline(),
            Ok("subtitles_multi") => app.start_subtitles_multi(),
            Ok("batch") => app.enqueue_batch_plan_v2(true),
            Ok("upscale") => ui::upscale_panel::start(app),
            Ok("upscale_multi") => ui::upscale_panel::start_multi(app),
            Ok("compare") => {
                if app.active_tab == MainTab::Upscaling {
                    ui::compare_view::start_upscale_compare(app);
                } else {
                    ui::compare_view::start_convert_compare(app);
                }
                if std::env::var("FFGUI_COMPARE_VIEW").as_deref() == Ok("heat") {
                    app.preview_tools.compare_heat = true;
                }
                if let Ok(zoom) = std::env::var("FFGUI_COMPARE_ZOOM") {
                    if let Ok(zoom) = zoom.parse() {
                        app.preview_tools.compare_zoom = zoom;
                    }
                }
            }
            Ok("install") => ui::upscale_engines::start_install(app),
            _ => {}
        }
    }
    // Esportazione dei confronti per sviluppo: FFGUI_COMPARE_EXPORT=cartella avvia
    // start_export 900 fotogrammi prima di quello dello screenshot.
    if let Ok(dir) = std::env::var("FFGUI_COMPARE_EXPORT") {
        let shot = env_frame("FFGUI_FRAME", 90);
        if shot >= 900 && frame == shot - 900 {
            ui::compare_view::start_export(app, PathBuf::from(dir));
        }
    }
    // Come premere la X della finestra
    if frame == env_frame("FFGUI_CLOSE_FRAME", u64::MAX) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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
        app.close_confirmed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// All'uscita (anche per chiusura finestra) fermiamo conversioni e upscaling: senza
/// questo ffmpeg, video2x e i suoi worker resterebbero processi orfani che
/// continuano a scrivere il file di output. Salviamo anche le opzioni.
impl Drop for FfGuiApp {
    fn drop(&mut self) {
        self.stop_conversions();
        self.upscale.shutdown();
        ui::upscale_panel::flush_settings(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_paths_accept_what_file_managers_send() {
        let args = |a: &[&str]| startup_paths(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&["/video/Il mio film.mkv"]), [PathBuf::from("/video/Il mio film.mkv")]);
        assert_eq!(args(&["file:///video/Il%20mio%20film%20%C3%A8.mkv"]), [PathBuf::from("/video/Il mio film è.mkv")]);
        assert_eq!(args(&["--opzione", "/a.mkv", "/b.mkv"]).len(), 2);
        assert!(args(&["film.mkv"])[0].is_absolute());
        // un «%» che non è un codice resta com'è
        assert_eq!(percent_decode("100%.mkv"), "100%.mkv");
        assert_eq!(percent_decode("50%è.mkv"), "50%è.mkv");
    }
}
