mod app;
mod ui;

use app::{FfGuiApp, MainTab};
use eframe::egui::{self, RichText};
use std::time::Duration;
use ui::widgets;

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([1000.0, 660.0])
            .with_title(concat!("ffgui ", env!("CARGO_PKG_VERSION"), " - FFmpeg GUI")),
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

        self.render_header(ctx);
        ui::compare_view::render_window(ctx, self);

        // Terminale/log di FFmpeg in basso, ridimensionabile. Nascosto nella
        // scheda Upscaling, che ha un proprio log di Video2X.
        if self.show_log_panel && self.active_tab != MainTab::Upscaling {
            egui::TopBottomPanel::bottom("bottom_terminal_panel")
                .resizable(true)
                .min_height(150.0)
                .max_height(ctx.screen_rect().height() * 0.45)
                .default_height(220.0)
                .frame(
                    egui::Frame::side_top_panel(&ctx.style())
                        .inner_margin(egui::Margin::symmetric(14, 8)),
                )
                .show(ctx, |ui| {
                    ui::log_panel::render(ui, self);
                });
        }

        ui::settings_dialog::render(ctx, self);

        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::same(14)))
            .show(ctx, |ui| match self.active_tab {
                MainTab::SingleFile => self.render_single_file(ui),
                MainTab::Batch => ui::batch_dialog::render_batch_page(ui, self),
                MainTab::Tools => ui::tools_panel::render(ui, self),
                MainTab::Upscaling => ui::upscale_panel::render(ui, self),
            });
    }
}

impl FfGuiApp {
    /// Barra superiore: marchio, navigazione a schede, azioni e notifiche.
    fn render_header(&mut self, ctx: &egui::Context) {
        let lbl_tagline = self.t("app.tagline");
        let tabs = [
            (MainTab::SingleFile, self.t("tab.single").to_string()),
            (MainTab::Batch, self.t("tab.batch").to_string()),
            (MainTab::Tools, self.t("tab.tools").to_string()),
            (MainTab::Upscaling, {
                let base = self.t("tab.upscaling");
                match (self.upscale.running, self.upscale.percent) {
                    (true, Some(p)) => format!("{}  ·  {:.0}%", base, p),
                    (true, None) => format!("{}  ·  …", base),
                    _ => base.to_string(),
                }
            }),
        ];
        let lbl_settings = self.t("btn.settings");
        let lbl_term = if self.show_log_panel { self.t("btn.hide_terminal") } else { self.t("btn.show_terminal") };

        let style = ctx.style();
        let frame = egui::Frame::new()
            .fill(style.visuals.window_fill)
            .inner_margin(egui::Margin::symmetric(16, 10))
            .stroke(egui::Stroke::new(1.0, style.visuals.widgets.noninteractive.bg_stroke.color));

        egui::TopBottomPanel::top("top_header").frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let acc = ui::theme::accent(ui);
                ui.label(RichText::new("ffgui").strong().size(22.0).color(acc));
                ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).small().weak());
                ui.label(RichText::new(lbl_tagline).small().weak());
                ui.add_space(24.0);

                for (tab, label) in tabs {
                    let selected = self.active_tab == tab;
                    let text = if selected {
                        RichText::new(label).strong().color(ui::theme::on_color(acc))
                    } else {
                        RichText::new(label).strong()
                    };
                    let mut btn = egui::Button::new(text).min_size(egui::vec2(0.0, 32.0)).corner_radius(16);
                    btn = if selected { btn.fill(acc) } else { btn.frame(false) };
                    if ui.add(btn).clicked() && !selected {
                        self.active_tab = tab;
                        if tab == MainTab::Batch
                            && self.batch_plan_v2.is_none()
                            && !self.batch_settings.source.folder.as_os_str().is_empty()
                        {
                            self.trigger_batch_scan();
                        }
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(lbl_settings).clicked() {
                        self.show_settings_window = true;
                    }
                    if self.active_tab != MainTab::Upscaling
                        && ui.add(egui::Button::new(lbl_term).selected(self.show_log_panel)).clicked()
                    {
                        self.show_log_panel = !self.show_log_panel;
                    }
                    if let Some((ref msg, time)) = self.toast_message {
                        if time.elapsed() < Duration::from_secs(4) {
                            ui.add_space(8.0);
                            widgets::badge(ui, &format!("ℹ {}", msg), widgets::OK);
                            ctx.request_repaint_after(Duration::from_millis(250));
                        }
                    }
                });
            });
        });
    }

    /// Scheda File Singolo: tre colonne in card + comando live.
    fn render_single_file(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let gap = 12.0;
                let total = ui.available_width() - 2.0 * gap;
                let col1_w = (total * 0.29).max(260.0);
                let col2_w = (total * 0.45).max(340.0);
                let col3_w = (total - col1_w - col2_w).max(220.0);

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (i, w) in [col1_w, col2_w, col3_w].into_iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(w, 360.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                widgets::card(ui, |ui| match i {
                                    0 => ui::stream_panel::render(ui, self),
                                    1 => ui::controls_panel::render(ui, self),
                                    _ => ui::queue_panel::render(ui, self),
                                });
                            },
                        );
                    }
                });

                ui.add_space(12.0);
                ui::preview_panel::render(ui, self);
            });
    }
}

/// All'uscita (anche per chiusura finestra) fermiamo l'upscaling: senza
/// questo video2x e i suoi worker resterebbero processi orfani che
/// continuano a scrivere il file di output. Salviamo anche le opzioni.
impl Drop for FfGuiApp {
    fn drop(&mut self) {
        self.upscale.stop();
        ui::upscale_panel::flush_settings(self);
    }
}
