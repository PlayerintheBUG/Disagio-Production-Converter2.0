//! Cornice dell'applicazione: barra laterale di navigazione, barra del comando
//! sempre visibile in basso, pannello Log/Coda richiudibile e avvisi a scomparsa.

use crate::app::{DockTab, FfGuiApp, MainTab};
use crate::ui::theme;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use ffgui_core::i18n::tr;
use ffgui_core::trf;
use std::time::Duration;

const RAIL_WIDE: f32 = 184.0;
const RAIL_NARROW: f32 = 64.0;
const ROW_H: f32 = 40.0;

/// Barra laterale con le pagine. La "pillola" della pagina attiva scorre
/// dolcemente verso la voce scelta.
pub fn render_nav(ctx: &egui::Context, app: &mut FfGuiApp) {
    let wide = !app.nav_collapsed;
    let width = ctx.animate_value_with_time(egui::Id::new("nav_width"), if wide { RAIL_WIDE } else { RAIL_NARROW }, 0.18);
    let style = ctx.style();
    let fill = style.visuals.panel_fill;
    let edge = style.visuals.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.7);

    let items: Vec<(MainTab, &str, String)> = vec![
        (MainTab::SingleFile, "🎬", app.t("nav.convert").to_string()),
        (MainTab::Batch, "📚", app.t("nav.batch").to_string()),
        (MainTab::Tools, "🔧", app.t("nav.tools").to_string()),
        (MainTab::Upscaling, "✨", {
            let base = app.t("nav.upscaling").to_string();
            match (app.upscale.running, app.upscale.percent) {
                (true, Some(p)) => format!("{}  {:.0}%", base, p),
                _ => base,
            }
        }),
    ];

    egui::SidePanel::left("nav_rail")
        .resizable(false)
        .exact_width(width)
        .frame(egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(10, 14)).stroke(Stroke::new(1.0, edge)))
        .show(ctx, |ui| {
            let acc = theme::accent(ui);
            let show_labels = width > RAIL_NARROW + 60.0;

            // Marchio
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(theme::medium("DPC", 20.0).color(acc));
                if show_labels {
                    ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).small().weak());
                }
            });
            ui.add_space(18.0);

            // Voci di navigazione con pillola animata
            let top = ui.cursor().top();
            let left = ui.max_rect().left();
            let right = ui.max_rect().right();
            let sel_idx = items.iter().position(|(t, _, _)| *t == app.active_tab).unwrap_or(0);
            let pill_y = ui.ctx().animate_value_with_time(egui::Id::new("nav_pill"), sel_idx as f32 * ROW_H, 0.2);
            let pill = egui::Rect::from_min_size(egui::pos2(left, top + pill_y), egui::vec2(right - left, ROW_H - 4.0));
            ui.painter().rect_filled(pill, CornerRadius::same(10), theme::accent_soft(ui, 46));
            ui.painter().rect_filled(
                egui::Rect::from_min_size(pill.left_top() + egui::vec2(0.0, 10.0), egui::vec2(3.0, ROW_H - 24.0)),
                CornerRadius::same(2),
                acc,
            );

            for (i, (tab, icon, label)) in items.iter().enumerate() {
                let rect = egui::Rect::from_min_size(egui::pos2(left, top + i as f32 * ROW_H), egui::vec2(right - left, ROW_H - 4.0));
                let resp = ui.interact(rect, egui::Id::new(("nav", i)), egui::Sense::click());
                let selected = *tab == app.active_tab;
                let hover = ui.ctx().animate_bool_with_time(egui::Id::new(("nav_h", i)), resp.hovered() && !selected, 0.12);
                if hover > 0.0 {
                    ui.painter().rect_filled(rect, CornerRadius::same(10), ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.6 * hover));
                }
                let color = if selected { acc } else { ui.visuals().text_color() };
                ui.painter().text(
                    rect.left_center() + egui::vec2(14.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    *icon,
                    egui::FontId::proportional(17.0),
                    color,
                );
                if show_labels {
                    ui.painter().text(
                        rect.left_center() + egui::vec2(44.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::new(14.5, egui::FontFamily::Name(theme::MEDIUM.into())),
                        color,
                    );
                }
                let resp = if show_labels { resp } else { resp.on_hover_text(label) };
                if resp.clicked() && !selected {
                    app.active_tab = *tab;
                    if *tab == MainTab::Batch
                        && app.batch_plan_v2.is_none()
                        && !app.batch_settings.source.folder.as_os_str().is_empty()
                    {
                        app.trigger_batch_scan();
                    }
                }
            }
            ui.allocate_space(egui::vec2(right - left, items.len() as f32 * ROW_H));

            // In fondo: impostazioni e riduzione della barra
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                let collapse_lbl = if wide { tr("⏴  Riduci", "⏴  Collapse") } else { "⏵" };
                if ui
                    .add(egui::Button::new(RichText::new(collapse_lbl).weak()).frame(false))
                    .on_hover_text(if wide { tr("Mostra solo le icone", "Show icons only") } else { tr("Mostra i nomi delle pagine", "Show page names") })
                    .clicked()
                {
                    app.nav_collapsed = !app.nav_collapsed;
                }
                ui.add_space(4.0);
                let settings_lbl = if show_labels { format!("⚙   {}", app.t("nav.settings")) } else { "⚙".to_string() };
                if ui
                    .add(egui::Button::new(RichText::new(settings_lbl).size(14.5)).frame(false).min_size(egui::vec2(0.0, 34.0)))
                    .clicked()
                {
                    app.show_settings_window = true;
                }
            });
        });
}

/// Senza FFmpeg il programma non può convertire nulla: lo dice subito, con il comando per
/// installarlo, invece di lasciar comparire errori di sistema.
pub fn render_ffmpeg_missing(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let Some(status) = app.ffmpeg_status.as_ref().filter(|s| !s.is_ready()) else {
        return;
    };
    let missing = if status.ffmpeg.is_none() { "FFmpeg" } else { tr("ffprobe, che fa parte di FFmpeg", "ffprobe (part of FFmpeg)") };
    let command = ffgui_core::ffmpeg_status::install_command();
    let color = crate::ui::widgets::ERR;
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.5)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::medium(trf!("Manca {}", "{} is missing", missing), 16.0));
            ui.label(tr("È il motore che fa le conversioni: senza, il programma non può lavorare.", "It is the engine that does the conversions: the program cannot work without it."));
            ui.add_space(6.0);
            if let Some(cmd) = command {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Per installarlo:", "To install it:"));
                    ui.label(RichText::new(cmd).monospace().strong());
                    if ui.small_button(tr("📋 Copia", "📋 Copy")).clicked() {
                        ui.ctx().copy_text(cmd.to_string());
                        app.set_toast(tr("Comando copiato", "Command copied"));
                    }
                });
            } else {
                ui.label(tr("Installalo con il gestore dei pacchetti del tuo sistema.", "Install it with your system's package manager."));
            }
            if cfg!(windows) {
                ui.label(RichText::new(tr("Dopo l'installazione chiudi e riapri il programma.", "After installation, close and reopen the program.")).weak());
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Ricontrolla", "Check again")).clicked() {
                    app.check_ffmpeg();
                }
                if ui.button(tr("Ce l'ho già: scegli dov'è…", "I already have it: choose where it is…")).clicked() {
                    if let Some(file) = rfd::FileDialog::new().pick_file() {
                        app.use_ffmpeg_at(file);
                    }
                }
                if app.is_checking_ffmpeg() {
                    ui.spinner();
                }
            });
        });
    ui.add_space(14.0);
}

/// Pannello in basso con Log e Coda, ridimensionabile e richiudibile. Va
/// aggiunto prima della barra del comando, così la barra resta sopra.
pub fn render_dock(ctx: &egui::Context, app: &mut FfGuiApp) {
    let open = ctx.animate_bool_with_time(egui::Id::new("dock_open"), app.show_log_panel, 0.18);
    if open <= 0.0 {
        return;
    }
    let style = ctx.style();
    let frame = egui::Frame::new()
        .fill(style.visuals.panel_fill)
        .inner_margin(Margin { left: 16, right: 16, top: 6, bottom: 10 });
    let max_h = ctx.screen_rect().height() * 0.5;
    let panel = if open < 1.0 {
        egui::TopBottomPanel::bottom("dock_panel")
            .resizable(false)
            .exact_height(app.dock_height * open)
    } else {
        egui::TopBottomPanel::bottom("dock_panel")
            .resizable(true)
            .min_height(120.0)
            .max_height(max_h)
            .default_height(app.dock_height)
    };
    let resp = panel.frame(frame).show_separator_line(false).show(ctx, |ui| {
        if open < 1.0 {
            return;
        }
        ui.horizontal(|ui| {
            let n = app.queue.items.len();
            let tabs = [(DockTab::Log, "Log".to_string()), (DockTab::Queue, if n > 0 { trf!("Coda ({})", "Queue ({})", n) } else { tr("Coda", "Queue").to_string() })];
            for (tab, label) in tabs {
                if ui.selectable_label(app.dock_tab == tab, RichText::new(label).strong()).clicked() {
                    app.dock_tab = tab;
                }
            }
        });
        ui.add_space(2.0);
        match app.dock_tab {
            DockTab::Log => crate::ui::log_panel::render_terminal(ui, app),
            DockTab::Queue => crate::ui::queue_panel::render_queue_list(ui, app),
        }
    });
    if open >= 1.0 {
        app.dock_height = resp.response.rect.height().clamp(120.0, max_h);
    }
}

/// Barra del comando sempre visibile: comando live (o stato della coda),
/// avanzamento che riempie la barra, copia e apertura del pannello Log/Coda.
pub fn render_command_bar(ctx: &egui::Context, app: &mut FfGuiApp) {
    let style = ctx.style();
    let edge = style.visuals.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.7);
    egui::TopBottomPanel::bottom("command_bar")
        .resizable(false)
        .exact_height(46.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(style.visuals.extreme_bg_color)
                .stroke(Stroke::new(1.0, edge))
                .inner_margin(Margin::symmetric(14, 6)),
        )
        .show(ctx, |ui| {
            // Avanzamento: riempimento tenue d'accento da sinistra, animato.
            let progress = current_progress(app);
            let target = progress.unwrap_or(0.0);
            let shown = ui.ctx().animate_value_with_time(egui::Id::new("cmd_progress"), target, 0.35);
            if progress.is_some() || shown > 0.001 {
                let full = ui.max_rect().expand2(egui::vec2(14.0, 6.0));
                let mut fill = full;
                fill.set_width(full.width() * shown.clamp(0.0, 1.0));
                ui.painter().rect_filled(fill, CornerRadius::ZERO, theme::accent_soft(ui, 34));
                let mut line = full;
                line.set_top(full.bottom() - 2.0);
                line.set_width(full.width() * shown.clamp(0.0, 1.0));
                ui.painter().rect_filled(line, CornerRadius::ZERO, theme::accent(ui));
            }

            ui.horizontal_centered(|ui| {
                if app.is_running || app.is_queue_running {
                    let pct = progress.map(|p| format!("{:.0}%", p * 100.0)).unwrap_or_else(|| "…".into());
                    ui.spinner();
                    let mut txt = pct;
                    if let Some(s) = app.current_speed {
                        txt.push_str(&format!("  {:.1}x", s));
                    }
                    ui.label(theme::medium(txt, 14.0));
                    if app.is_running && ui.button(tr("⏹ Interrompi", "⏹ Stop")).clicked() {
                        app.cancel_current_job();
                    }
                    ui.add_space(6.0);
                }

                let right_w = if app.active_tab == MainTab::SingleFile { 330.0 } else { 170.0 };
                let cmd_w = (ui.available_width() - right_w).max(120.0);
                ui.allocate_ui_with_layout(egui::vec2(cmd_w, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                    if app.active_tab == MainTab::SingleFile {
                        crate::ui::preview_panel::command_line(ui, app, cmd_w - 20.0);
                    } else {
                        queue_summary(ui, app);
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let n = app.queue.items.len();
                    let lbl = if app.show_log_panel { tr("Log e coda ⏷", "Log and queue ⏷").to_string() } else if n > 0 { trf!("Log e coda ({}) ⏶", "Log and queue ({}) ⏶", n) } else { tr("Log e coda ⏶", "Log and queue ⏶").to_string() };
                    if ui.add(egui::Button::new(lbl).selected(app.show_log_panel)).clicked() {
                        app.show_log_panel = !app.show_log_panel;
                    }
                    if app.active_tab == MainTab::SingleFile {
                        crate::ui::preview_panel::command_bar_actions(ui, app);
                    }
                });
            });
        });
}

fn current_progress(app: &FfGuiApp) -> Option<f32> {
    if app.is_running {
        return app.current_progress.map(|p| (p / 100.0) as f32);
    }
    if app.is_queue_running {
        let running: Vec<f64> = app.running_tasks.iter().map(|t| t.progress).collect();
        if !running.is_empty() {
            return Some((running.iter().sum::<f64>() / running.len() as f64 / 100.0) as f32);
        }
    }
    None
}

fn queue_summary(ui: &mut egui::Ui, app: &FfGuiApp) {
    use ffgui_core::queue::StepStatus;
    let total = app.queue.items.len();
    if total == 0 {
        ui.label(RichText::new(tr("Nessun lavoro in coda", "No jobs in queue")).weak());
        return;
    }
    let done = app.queue.items.iter().filter(|i| i.status == StepStatus::Finished).count();
    let failed = app.queue.items.iter().filter(|i| i.status == StepStatus::Failed).count();
    let running: Vec<&str> = app.running_tasks.iter().map(|t| t.desc.as_str()).collect();
    let mut txt = trf!("Coda: {} di {} completati", "Queue: {} of {} completed", done, total);
    if failed > 0 {
        txt.push_str(&trf!(", {} non riusciti", ", {} failed", failed));
    }
    ui.label(txt);
    if let Some(first) = running.first() {
        ui.label(RichText::new(trf!("in corso: {}", "in progress: {}", first)).weak().monospace());
    }
}

/// Chiudere la finestra con un lavoro in corso lo interrompe: prima si chiede.
pub fn confirm_close(ctx: &egui::Context, app: &mut FfGuiApp) {
    if ctx.input(|i| i.viewport().close_requested()) && app.is_working() && !app.close_confirmed {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        app.asking_to_close = true;
    }
    if !app.asking_to_close {
        return;
    }
    egui::Modal::new(egui::Id::new("confirm_close")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(theme::medium(tr("C'è un lavoro in corso", "A job is still running"), 18.0));
        ui.add_space(6.0);
        ui.label(tr(
            "Se chiudi adesso si interrompe, e il file lasciato a metà viene cancellato.",
            "If you close now it stops, and the unfinished file is deleted.",
        ));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if crate::ui::widgets::primary_button(ui, tr("Continua a lavorare", "Keep working"), true).clicked() {
                app.asking_to_close = false;
            }
            if ui.button(tr("Interrompi e chiudi", "Stop and close")).clicked() {
                app.close_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    });
    // Se intanto il lavoro è finito non c'è più nulla da chiedere
    if !app.is_working() {
        app.asking_to_close = false;
    }
}

/// Avvisi brevi in basso a destra: entrano scorrendo e svaniscono da soli.
pub fn render_toast(ctx: &egui::Context, app: &mut FfGuiApp) {
    let Some((msg, time)) = app.toast_message.clone() else {
        return;
    };
    let alive = time.elapsed() < Duration::from_millis(3600);
    let t = ctx.animate_bool_with_time(egui::Id::new("toast_anim"), alive, 0.22);
    if t <= 0.0 {
        if !alive {
            app.toast_message = None;
        }
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let offset = egui::vec2(-18.0, -64.0 + (1.0 - t) * 24.0);
    egui::Area::new(egui::Id::new("toast_area"))
        .anchor(egui::Align2::RIGHT_BOTTOM, offset)
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            let window_fill = ui.visuals().window_fill;
            let text = ui.visuals().text_color();
            egui::Frame::new()
                .fill(window_fill.gamma_multiply(t))
                .stroke(Stroke::new(1.0, theme::accent(ui).gamma_multiply(0.6 * t)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 10))
                .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha((70.0 * t) as u8) })
                .show(ui, |ui| {
                    ui.label(RichText::new(msg).color(text.gamma_multiply(t)));
                });
        });
}
