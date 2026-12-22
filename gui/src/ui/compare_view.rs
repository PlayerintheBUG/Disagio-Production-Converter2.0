//! Stima precisa a campioni e finestra di confronto prima/dopo con mappa delle differenze.

use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::i18n::tr;
use ffgui_core::preview::{Comparison, RgbaFrame, SampleEstimate};
use ffgui_core::trf;
use std::sync::mpsc::{channel, Receiver};

#[derive(Default)]
pub struct PreviewTools {
    sample_rx: Option<Receiver<Result<SampleEstimate, String>>>,
    /// (chiave del lavoro, risultato): la stima vale solo per le impostazioni con cui è stata fatta.
    pub sample: Option<(String, Result<SampleEstimate, String>)>,
    sample_key_running: String,
    compare_rx: Option<Receiver<Result<Comparison, String>>>,
    pub compare_open: bool,
    pub compare_at: f64,
    textures: Option<[egui::TextureHandle; 3]>,
    psnr: Option<f64>,
    shown_at: f64,
    compare_error: Option<String>,
    view: u8,
}

impl PreviewTools {
    pub fn busy(&self) -> bool {
        self.sample_rx.is_some() || self.compare_rx.is_some()
    }
}

fn job_key(app: &FfGuiApp) -> Option<String> {
    let job = app.build_current_job()?;
    Some(app.build_job_args(&job).join("\u{1}"))
}

fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    } else {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    }
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, (s / 60) % 60)
    } else if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}s", s)
    }
}

pub fn start_sample(app: &mut FfGuiApp) {
    let (Some(job), Some(probe), Some(key)) = (app.build_current_job(), app.probe_result.clone(), job_key(app)) else {
        return;
    };
    let ffmpeg = app.ffmpeg_bin();
    let catalog = app.catalog.clone();
    let vaapi = app.settings.vaapi_device.clone();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(ffgui_core::preview::sample_estimate(&ffmpeg, &job, &catalog, &probe, vaapi.as_deref()));
    });
    app.preview_tools.sample_rx = Some(rx);
    app.preview_tools.sample_key_running = key;
}

pub fn start_compare(app: &mut FfGuiApp) {
    let Some(job) = app.build_current_job() else {
        return;
    };
    let ffmpeg = app.ffmpeg_bin();
    let ffprobe = app.ffprobe_bin();
    let catalog = app.catalog.clone();
    let vaapi = app.settings.vaapi_device.clone();
    let at = app.preview_tools.compare_at;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(ffgui_core::preview::compare_frame(&ffmpeg, &ffprobe, &job, &catalog, vaapi.as_deref(), at, 960));
    });
    app.preview_tools.compare_rx = Some(rx);
    app.preview_tools.compare_open = true;
    app.preview_tools.compare_error = None;
}

fn to_texture(ctx: &egui::Context, name: &str, f: &RgbaFrame) -> egui::TextureHandle {
    let img = egui::ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.pixels);
    ctx.load_texture(name, img, egui::TextureOptions::LINEAR)
}

pub fn poll(ctx: &egui::Context, app: &mut FfGuiApp) {
    let t = &mut app.preview_tools;
    if let Some(rx) = &t.sample_rx {
        if let Ok(r) = rx.try_recv() {
            t.sample = Some((std::mem::take(&mut t.sample_key_running), r));
            t.sample_rx = None;
        }
    }
    if let Some(rx) = &t.compare_rx {
        if let Ok(r) = rx.try_recv() {
            t.compare_rx = None;
            match r {
                Ok(c) => {
                    t.textures = Some([
                        to_texture(ctx, "cmp_before", &c.before),
                        to_texture(ctx, "cmp_after", &c.after),
                        to_texture(ctx, "cmp_heat", &c.heatmap),
                    ]);
                    t.psnr = c.psnr_db;
                    t.shown_at = c.at_s;
                }
                Err(e) => t.compare_error = Some(e),
            }
        }
    }
    if t.busy() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Riga con i pulsanti (sotto la stima nel pannello del comando).
pub fn render_buttons(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let has_video = app
        .build_current_job()
        .map(|j| j.output.streams.iter().any(|s| matches!(s.kind, ffgui_core::model::StreamKind::Video | ffgui_core::model::StreamKind::Image)))
        .unwrap_or(false);
    let key = job_key(app);
    ui.horizontal_wrapped(|ui| {
        let sampling = app.preview_tools.sample_rx.is_some();
        if sampling {
            ui.spinner();
            ui.label(RichText::new(tr("Codifica di 3 campioni da 8 s...", "Encoding 3 samples of 8 s...")).small());
        } else if ui
            .button(tr("Stima precisa", "Accurate estimate"))
            .on_hover_text(tr("Codifica 3 spezzoni da 8 secondi con questi parametri e proietta dimensione e tempo sull'intero file", "Encodes 3 clips of 8 seconds with these parameters and projects size and time over the whole file"))
            .clicked()
        {
            start_sample(app);
        }
        if let Some((k, r)) = &app.preview_tools.sample {
            let stale = key.as_deref() != Some(k.as_str());
            match r {
                Ok(e) => {
                    let txt = format!(
                        "~{} · tempo ~{} ({:.1}x){}",
                        fmt_bytes(e.bytes),
                        fmt_time(e.encode_time_s),
                        e.speed_x,
                        if stale { tr(" · impostazioni cambiate: ripeti", " · settings changed: run it again") } else { "" }
                    );
                    let color = if stale { Color32::GRAY } else { Color32::from_rgb(140, 230, 160) };
                    ui.colored_label(color, RichText::new(txt).monospace());
                }
                Err(e) => {
                    ui.colored_label(Color32::from_rgb(255, 140, 120), trf!("Stima non riuscita: {}", "Estimate failed: {}", e));
                }
            }
        }
        if has_video {
            ui.separator();
            let busy = app.preview_tools.compare_rx.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new(tr("🔍 Confronta prima/dopo", "🔍 Compare before/after")))
                .on_hover_text(tr("Codifica 2 secondi e mostra lo stesso fotogramma prima e dopo, con la mappa delle differenze", "Encodes 2 seconds and shows the same frame before and after, with the difference map"))
                .clicked()
            {
                if app.preview_tools.compare_at <= 0.0 {
                    let d = app.probe_result.as_ref().and_then(|p| p.duration_s).unwrap_or(0.0);
                    app.preview_tools.compare_at = (d * 0.3).max(0.0);
                }
                start_compare(app);
            }
        }
    });
}

/// Finestra del confronto.
pub fn render_window(ctx: &egui::Context, app: &mut FfGuiApp) {
    if !app.preview_tools.compare_open {
        return;
    }
    let mut open = true;
    let duration = app.probe_result.as_ref().and_then(|p| p.duration_s).unwrap_or(0.0);
    let mut regenerate = false;
    egui::Window::new(tr("Confronto prima / dopo", "Before / after comparison"))
        .open(&mut open)
        .default_size([1000.0, 640.0])
        .resizable(true)
        .show(ctx, |ui| {
            let t = &mut app.preview_tools;
            ui.horizontal(|ui| {
                if duration > 1.0 {
                    ui.label(tr("Posizione:", "Position:"));
                    ui.add(egui::Slider::new(&mut t.compare_at, 0.0..=(duration - 0.5).max(0.0)).suffix(" s"));
                }
                let busy = t.compare_rx.is_some();
                if ui.add_enabled(!busy, egui::Button::new(tr("Aggiorna", "Refresh"))).clicked() {
                    regenerate = true;
                }
                if busy {
                    ui.spinner();
                    ui.label(tr("Codifica in corso...", "Encoding in progress..."));
                }
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut t.view, 0, tr("Affiancati", "Side by side"));
                ui.selectable_value(&mut t.view, 1, tr("Prima", "Before"));
                ui.selectable_value(&mut t.view, 2, tr("Dopo", "After"));
                ui.selectable_value(&mut t.view, 3, tr("Differenze", "Differences"));
                if let Some(p) = t.psnr {
                    let verdict = match p {
                        p if p >= 45.0 => tr("praticamente identico", "practically identical"),
                        p if p >= 38.0 => tr("differenze minime", "minimal differences"),
                        p if p >= 32.0 => tr("differenze visibili da vicino", "differences visible up close"),
                        _ => tr("differenze evidenti", "obvious differences"),
                    };
                    ui.separator();
                    ui.label(RichText::new(trf!("PSNR {:.1} dB · {} · a {:.1} s", "PSNR {:.1} dB · {} · at {:.1} s", p, verdict, t.shown_at)).strong());
                }
            });
            ui.label(
                RichText::new(tr("Mappa delle differenze amplificate 8 volte: blu = identico, giallo/rosso = dove la compressione ha cambiato di più.", "Difference map amplified 8 times: blue = identical, yellow/red = where compression changed the most."))
                    .small()
                    .color(Color32::GRAY),
            );
            if let Some(e) = &t.compare_error {
                ui.colored_label(Color32::from_rgb(255, 140, 120), trf!("Confronto non riuscito: {}", "Comparison failed: {}", e));
            }
            if let Some(tex) = &t.textures {
                egui::ScrollArea::both().id_salt("compare_scroll").show(ui, |ui| {
                    let avail = ui.available_width();
                    let size = tex[0].size_vec2();
                    match t.view {
                        0 => {
                            let w = ((avail - 16.0) / 3.0).max(120.0);
                            let s = egui::vec2(w, w * size.y / size.x);
                            ui.horizontal(|ui| {
                                for (i, label) in [tr("Prima (sorgente)", "Before (source)"), tr("Dopo (risultato)", "After (result)"), tr("Differenze", "Differences")].iter().enumerate() {
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(*label).strong());
                                        ui.add(egui::Image::new((tex[i].id(), s)));
                                    });
                                }
                            });
                        }
                        v => {
                            let i = (v - 1) as usize;
                            let w = avail.min(size.x * 1.5);
                            ui.add(egui::Image::new((tex[i].id(), egui::vec2(w, w * size.y / size.x))));
                        }
                    }
                });
            }
        });
    if regenerate {
        start_compare(app);
    }
    if !open {
        app.preview_tools.compare_open = false;
    }
}
