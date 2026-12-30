//! Stima precisa a campioni e finestra di confronto prima/dopo su più punti.

use crate::app::FfGuiApp;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, RichText, Vec2};
use ffgui_core::engines::UpscaleEngine;
use ffgui_core::i18n::tr;
use ffgui_core::preview::{
    compare_points, heat_color, pick_points, with_heat_scale, CompareSource, Comparison, RgbaFrame, SampleEstimate, HEAT_TICKS,
};
use ffgui_core::queue::{Exclusive, UpscaleJob};
use ffgui_core::runner::ProcessController;
use ffgui_core::trf;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum CompareKind {
    #[default]
    Convert,
    Upscale,
}

struct ComparePoint {
    at: f64,
    // Arc: le immagini 4K non vanno clonate per l'esportazione.
    comparison: Option<Arc<Comparison>>,
    error: Option<String>,
    thumb_after: Option<egui::TextureHandle>,
    thumb_heat: Option<egui::TextureHandle>,
}

impl ComparePoint {
    fn new(at: f64) -> Self {
        Self {
            at,
            comparison: None,
            error: None,
            thumb_after: None,
            thumb_heat: None,
        }
    }
}

/// Stato dell'esportazione PNG, mostrato nella finestra del confronto.
#[derive(Clone)]
enum ExportStatus {
    Running,
    Done { folder: PathBuf, files: usize },
    Error(String),
}

pub struct PreviewTools {
    sample_rx: Option<Receiver<Result<SampleEstimate, String>>>,
    /// (chiave del lavoro, risultato): la stima vale solo per le impostazioni con cui è stata fatta.
    pub sample: Option<(String, Result<SampleEstimate, String>)>,
    sample_key_running: String,
    compare_rx: Option<Receiver<(usize, Result<Comparison, String>)>>,
    compare_controller: Option<ProcessController>,
    compare_source: Option<CompareSource>,
    compare_points: Vec<ComparePoint>,
    compare_selected: usize,
    compare_kind: CompareKind,
    compare_key: String,
    compare_duration: f64,
    pub(crate) compare_input: Option<PathBuf>,
    pub compare_open: bool,
    compare_at: f64,
    pub(crate) compare_heat: bool,
    pub(crate) compare_zoom: f32,
    compare_pan: Vec2,
    compare_split: f32,
    compare_drag: Option<bool>,
    full: Option<(usize, [egui::TextureHandle; 3])>,
    export_rx: Option<Receiver<Result<(PathBuf, usize), String>>>,
    export_status: Option<ExportStatus>,
}

impl Default for PreviewTools {
    fn default() -> Self {
        Self {
            sample_rx: None,
            sample: None,
            sample_key_running: String::new(),
            compare_rx: None,
            compare_controller: None,
            compare_source: None,
            compare_points: Vec::new(),
            compare_selected: 0,
            compare_kind: CompareKind::Convert,
            compare_key: String::new(),
            compare_duration: 0.0,
            compare_input: None,
            compare_open: false,
            compare_at: 0.0,
            compare_heat: false,
            compare_zoom: 1.0,
            compare_pan: Vec2::ZERO,
            compare_split: 0.5,
            compare_drag: None,
            full: None,
            export_rx: None,
            export_status: None,
        }
    }
}

impl PreviewTools {
    pub fn busy(&self) -> bool {
        // Usato solo per il repaint periodico: l'esportazione va contata.
        self.sample_rx.is_some() || self.compare_rx.is_some() || self.export_rx.is_some()
    }

    pub fn compare_running(&self) -> bool {
        self.compare_rx.is_some()
    }

    pub fn exporting(&self) -> bool {
        self.export_rx.is_some()
    }

    pub fn upscale_compare_running(&self) -> bool {
        self.compare_kind == CompareKind::Upscale && self.compare_rx.is_some()
    }

    fn stop_work(&mut self) {
        // Il controller resta al suo posto: poll() lo toglie a lavoro finito e kill() (chiusura
        // del programma) deve trovarlo per fermare il processo.
        if let Some(ctrl) = &self.compare_controller {
            ctrl.cancel();
        }
        self.compare_drag = None;
    }

    pub(crate) fn kill(&mut self) {
        if let Some(ctrl) = self.compare_controller.take() {
            ctrl.kill_now();
        }
        self.compare_rx = None;
    }
}

fn job_key(app: &FfGuiApp) -> Option<String> {
    let job = app.build_current_job()?;
    Some(app.build_job_args(&job).join("\u{1}"))
}

fn upscale_input(app: &FfGuiApp) -> Option<PathBuf> {
    if let Some(multi) = &app.upscale.multi {
        return multi.files.iter().find(|(p, _)| Some(p) == app.preview_tools.compare_input.as_ref())
            .or_else(|| multi.files.first()).map(|(p, _)| p.clone());
    }
    app.upscale.input.clone()
}

fn upscale_key(app: &FfGuiApp, input: &Path) -> String {
    format!(
        "{:?}|{:?}|{}|{}",
        app.settings.upscale,
        app.settings.video2x,
        input.display(),
        super::upscale_engines::resolved_codec(app)
    )
}

fn current_compare_key(app: &FfGuiApp) -> String {
    match app.preview_tools.compare_kind {
        CompareKind::Convert => job_key(app).unwrap_or_default(),
        CompareKind::Upscale => upscale_input(app).map(|p| upscale_key(app, &p)).unwrap_or_default(),
    }
}

fn source_compare_key(app: &FfGuiApp, source: &CompareSource) -> String {
    match source {
        CompareSource::Convert { job, .. } => app.build_job_args(job).join("\u{1}"),
        CompareSource::Upscale { job, .. } => format!(
            "{:?}|{:?}|{}|{}", job.options, job.video2x, job.input.display(), job.codec
        ),
    }
}

fn new_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64).unwrap_or(1).max(1)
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

fn begin_compare(
    app: &mut FfGuiApp,
    source: CompareSource,
    points: Vec<f64>,
    auto: bool,
    duration: f64,
    add_at: Option<usize>,
) {
    if app.preview_tools.upscale_compare_running() {
        return;
    }
    let busy = app.upscale.running || app.running_tasks.iter().any(|t| t.exclusive == Some(Exclusive::Upscale));
    if busy && matches!(source, CompareSource::Upscale { .. }) {
        app.set_toast(tr("È in corso un upscaling: aspetta che finisca.", "An upscaling is running: wait for it to finish."));
        return;
    }
    let (ffmpeg, ffprobe) = (app.ffmpeg_bin(), app.ffprobe_bin());
    // Un confronto ancora in corso, sostituito da questo, va fermato con kill_now: cancel()
    // lascerebbe il processo vivo se il programma si chiudesse subito dopo.
    if app.preview_tools.compare_rx.is_some() {
        if let Some(ctrl) = &app.preview_tools.compare_controller {
            ctrl.kill_now();
        }
    }
    app.preview_tools.stop_work();
    app.preview_tools.compare_kind = match source {
        CompareSource::Convert { .. } => CompareKind::Convert,
        CompareSource::Upscale { .. } => CompareKind::Upscale,
    };
    let key = source_compare_key(app, &source);
    let t = &mut app.preview_tools;
    t.compare_duration = duration;
    if let Some(index) = add_at {
        t.compare_points.push(ComparePoint::new(points[0]));
        t.compare_selected = index;
    } else {
        t.compare_points = points.iter().copied().map(ComparePoint::new).collect();
        t.compare_selected = 0;
        t.compare_zoom = 1.0;
        t.compare_pan = Vec2::ZERO;
        t.compare_split = 0.5;
        t.compare_at = 0.0;
    }
    t.full = None;
    t.export_status = None;
    t.compare_source = Some(source.clone());
    t.compare_key = key;
    t.compare_open = true;

    let ctrl = ProcessController::new_empty();
    let thread_ctrl = ctrl.clone();
    let (tx, rx) = channel();
    let indices: Vec<usize> = add_at.map(|i| vec![i]).unwrap_or_else(|| (0..points.len()).collect());
    std::thread::spawn(move || {
        compare_points(&ffmpeg, &ffprobe, &source, &points, auto, &thread_ctrl, |i, result| {
            let index = indices.get(i).copied().unwrap_or(i);
            let _ = tx.send((index, result));
        });
    });
    t.compare_controller = Some(ctrl);
    t.compare_rx = Some(rx);
}

/// Conversione impostata adesso, con la durata da confrontare (0 = foto).
fn convert_source(app: &FfGuiApp) -> Option<(CompareSource, f64)> {
    let job = app.build_current_job()?;
    let image = job.output.streams.iter().any(|s| s.kind == ffgui_core::model::StreamKind::Image);
    let base = job.input.start_time.unwrap_or(0.0);
    let full = app.probe_result.as_ref().and_then(|p| p.duration_s).map(|d| (d - base).max(0.0));
    let duration = if image { 0.0 } else { job.input.duration.into_iter().chain(full).reduce(f64::min).unwrap_or(0.0) };
    Some((CompareSource::Convert { job, catalog: app.catalog.clone(), vaapi: app.settings.vaapi_device.clone() }, duration))
}

/// Upscaling impostato adesso sul video scelto, con la sua durata.
fn upscale_source(app: &FfGuiApp) -> Option<(CompareSource, f64)> {
    if app.settings.upscale.engine == UpscaleEngine::Video2x {
        return None;
    }
    let input = upscale_input(app)?;
    let probe = match &app.upscale.multi {
        Some(m) => m.files.iter().find(|(p, _)| *p == input).map(|(_, p)| p.clone())?,
        None => app.upscale.probe.clone()?,
    };
    let duration = probe.duration_s.unwrap_or(0.0);
    let job = UpscaleJob {
        input,
        output: PathBuf::new(),
        probe,
        options: app.settings.upscale.clone(),
        codec: super::upscale_engines::resolved_codec(app),
        video2x: app.settings.video2x.clone(),
        video2x_binary: String::new(), // qui Video2X non si usa
    };
    Some((CompareSource::Upscale { job, worker: std::env::current_exe().ok()? }, duration))
}

/// Punti fissi, uno per parte: cambiando un'opzione si confrontano gli stessi fotogrammi.
fn points_for(duration: f64, seed: Option<u64>) -> Vec<f64> {
    let points = pick_points(duration, seed);
    if points.is_empty() { vec![0.0] } else { points }
}

pub fn start_convert_compare(app: &mut FfGuiApp) {
    if let Some((source, duration)) = convert_source(app) {
        begin_compare(app, source, points_for(duration, None), true, duration, None);
    }
}

pub fn start_upscale_compare(app: &mut FfGuiApp) {
    if let Some((source, duration)) = upscale_source(app) {
        begin_compare(app, source, points_for(duration, None), true, duration, None);
    }
}

/// Ripete con le impostazioni di adesso, sugli stessi punti o su punti nuovi.
fn refresh_compare(app: &mut FfGuiApp, new_points: bool) {
    let source = match app.preview_tools.compare_kind {
        CompareKind::Convert => convert_source(app),
        CompareKind::Upscale => upscale_source(app),
    };
    let Some((source, duration)) = source else {
        app.set_toast(tr("Confronto non possibile con le impostazioni attuali", "Comparison not possible with the current settings"));
        return;
    };
    let input = |s: &CompareSource| match s {
        CompareSource::Convert { job, .. } => job.input.path.clone(),
        CompareSource::Upscale { job, .. } => job.input.clone(),
    };
    // Con un altro video, o un taglio diverso, i vecchi punti non valgono più.
    let same = app.preview_tools.compare_source.as_ref().is_some_and(|old| input(old) == input(&source))
        && app.preview_tools.compare_duration == duration;
    let (points, auto) = if new_points {
        (points_for(duration, Some(new_seed())), true)
    } else if same {
        (app.preview_tools.compare_points.iter().map(|p| p.at).collect(), false)
    } else {
        (points_for(duration, None), true)
    };
    begin_compare(app, source, points, auto, duration, None);
}

fn add_compare_point(app: &mut FfGuiApp) {
    if app.preview_tools.compare_points.len() >= 10 {
        return;
    }
    let at = app.preview_tools.compare_at.clamp(0.0, (app.preview_tools.compare_duration - 0.1).max(0.0));
    let Some(source) = app.preview_tools.compare_source.clone() else {
        return;
    };
    let index = app.preview_tools.compare_points.len();
    let duration = app.preview_tools.compare_duration;
    begin_compare(app, source, vec![at], false, duration, Some(index));
}

fn to_texture(ctx: &egui::Context, name: &str, f: &RgbaFrame) -> egui::TextureHandle {
    let img = egui::ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.pixels);
    ctx.load_texture(name, img, egui::TextureOptions::LINEAR)
}

fn thumbnail(frame: &RgbaFrame) -> RgbaFrame {
    if frame.width <= 240 {
        return frame.clone();
    }
    let w = 240;
    let h = ((frame.height as u64 * w as u64 / frame.width as u64).max(1)) as usize;
    let mut pixels = vec![0; w * h * 4];
    for y in 0..h {
        let sy = (y * frame.height / h).min(frame.height - 1);
        for x in 0..w {
            let sx = (x * frame.width / w).min(frame.width - 1);
            let from = (sy * frame.width + sx) * 4;
            let to = (y * w + x) * 4;
            pixels[to..to + 4].copy_from_slice(&frame.pixels[from..from + 4]);
        }
    }
    RgbaFrame { width: w, height: h, pixels }
}

pub fn poll(ctx: &egui::Context, app: &mut FfGuiApp) {
    let t = &mut app.preview_tools;
    if let Some(rx) = &t.sample_rx {
        if let Ok(r) = rx.try_recv() {
            t.sample = Some((std::mem::take(&mut t.sample_key_running), r));
            t.sample_rx = None;
        }
    }
    if let Some(rx) = t.export_rx.take() {
        match rx.try_recv() {
            Ok(Ok((folder, files))) => t.export_status = Some(ExportStatus::Done { folder, files }),
            Ok(Err(e)) => t.export_status = Some(ExportStatus::Error(e)),
            Err(std::sync::mpsc::TryRecvError::Empty) => t.export_rx = Some(rx),
            // Disconnected = errore: il pulsante non deve restare bloccato.
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                t.export_status = Some(ExportStatus::Error(tr("l'esportazione si è interrotta", "the export was interrupted").to_string()));
            }
        }
    }
    let rx = t.compare_rx.take();
    let mut disconnected = false;
    if let Some(receiver) = &rx {
        loop {
            match receiver.try_recv() {
                Ok((index, result)) => {
                    if let Some(point) = t.compare_points.get_mut(index) {
                        match result {
                            Ok(comparison) => {
                                let after = thumbnail(&comparison.after);
                                let heat = thumbnail(&comparison.heatmap);
                                point.thumb_after = Some(to_texture(ctx, "cmp_thumb_after", &after));
                                point.thumb_heat = Some(to_texture(ctx, "cmp_thumb_heat", &heat));
                                // Un punto buio può essere stato spostato.
                                point.at = comparison.at_s;
                                point.comparison = Some(Arc::new(comparison));
                                point.error = None;
                            }
                            Err(error) => point.error = Some(error),
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    if disconnected {
        t.compare_controller = None;
    } else {
        t.compare_rx = rx;
    }
    if t.busy() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if disconnected && t.compare_kind == CompareKind::Upscale && app.is_queue_running {
        app.spawn_next_queue_jobs();
    }
}

/// Rettangolo dell'immagine centrato, con zoom relativo all'adattamento alla finestra.
pub fn image_rect(area: Rect, image: Vec2, zoom: f32, pan: Vec2) -> Rect {
    let fit = (area.width() / image.x.max(1.0)).min(area.height() / image.y.max(1.0));
    let size = image * fit * zoom;
    Rect::from_center_size(area.center() + pan, size)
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
                .on_hover_text(tr("Confronta fino a 5 fotogrammi distribuiti sul taglio, con linea trascinabile, zoom e heatmap", "Compares up to 5 frames across the trim, with a draggable line, zoom and heatmap"))
                .clicked()
            {
                start_convert_compare(app);
            }
        }
    });
}

fn ensure_full(ctx: &egui::Context, t: &mut PreviewTools) {
    let selected = t.compare_selected;
    if t.full.as_ref().is_some_and(|(index, _)| *index == selected) {
        return;
    }
    let Some(comparison) = t.compare_points.get(selected).and_then(|p| p.comparison.as_ref()) else {
        t.full = None;
        return;
    };
    let textures = [
        to_texture(ctx, "cmp_before", &comparison.before),
        to_texture(ctx, "cmp_after", &comparison.after),
        to_texture(ctx, "cmp_heat", &comparison.heatmap),
    ];
    t.full = Some((selected, textures));
}

/// Spazio riservato sotto l'immagine con la heatmap attiva per la scala dei colori.
const HEAT_SCALE_H: f32 = 46.0;

fn heat_ui_color(v: u8) -> Color32 {
    let [r, g, b] = heat_color(v);
    Color32::from_rgb(r, g, b)
}

/// Scala dei colori della heatmap sotto l'immagine: barra a gradiente e tacche HEAT_TICKS,
/// con "identico"/"molto diverso" agli estremi. Stessa heat_color della mappa.
fn draw_heat_scale(ui: &mut egui::Ui, area: Rect) {
    let bar_w = (area.width() - 16.0).min(420.0);
    if bar_w < 40.0 {
        return;
    }
    let x0 = area.center().x - bar_w * 0.5;
    let y_bar = area.max.y + 16.0;
    let y1 = y_bar + 10.0;
    // Gradiente: mesh con vertici colorati, a segmenti per seguire heat_color.
    let n = 64usize;
    let mut mesh = egui::epaint::Mesh::default();
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let color = heat_ui_color((t * 255.0).round() as u8);
        let x = x0 + bar_w * t;
        mesh.colored_vertex(Pos2::new(x, y_bar), color);
        mesh.colored_vertex(Pos2::new(x, y1), color);
    }
    for i in 0..n {
        let idx = (2 * i) as u32;
        mesh.add_triangle(idx, idx + 2, idx + 1);
        mesh.add_triangle(idx + 1, idx + 2, idx + 3);
    }
    let painter = ui.painter();
    painter.add(mesh);
    let font = egui::TextStyle::Small.resolve(ui.style());
    painter.text(Pos2::new(x0, y_bar - 4.0), Align2::LEFT_BOTTOM, tr("identico", "identical"), font.clone(), Color32::LIGHT_GRAY);
    painter.text(
        Pos2::new(x0 + bar_w, y_bar - 4.0),
        Align2::RIGHT_BOTTOM,
        tr("molto diverso", "very different"),
        font.clone(),
        Color32::LIGHT_GRAY,
    );
    // Primo testo a sinistra, ultimo a destra, gli altri centrati sulla tacca.
    let last = HEAT_TICKS.len() - 1;
    for (i, &(t, label)) in HEAT_TICKS.iter().enumerate() {
        let (pos, align) = if i == 0 {
            (Pos2::new(x0, y1 + 3.0), Align2::LEFT_TOP)
        } else if i == last {
            (Pos2::new(x0 + bar_w, y1 + 3.0), Align2::RIGHT_TOP)
        } else {
            (Pos2::new(x0 + bar_w * t, y1 + 3.0), Align2::CENTER_TOP)
        };
        painter.text(pos, align, label, font.clone(), Color32::LIGHT_GRAY);
    }
}

/// Avvia in un thread l'esportazione PNG di tutti i punti pronti nella cartella `dir`.
pub(crate) fn start_export(app: &mut FfGuiApp, dir: PathBuf) {
    let t = &mut app.preview_tools;
    if t.export_rx.is_some() {
        return;
    }
    let Some(source) = &t.compare_source else { return };
    let input = match source {
        CompareSource::Convert { job, .. } => job.input.path.clone(),
        CompareSource::Upscale { job, .. } => job.input.clone(),
    };
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr("video", "video").to_string());
    let points: Vec<(f64, Arc<Comparison>)> =
        t.compare_points.iter().filter_map(|p| p.comparison.clone().map(|c| (p.at, c))).collect();
    if points.is_empty() {
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(write_export(&dir, &stem, &points));
    });
    t.export_status = Some(ExportStatus::Running);
    t.export_rx = Some(rx);
}

/// Scrive i PNG in una nuova cartella "<stem>_confronto" (" (2)", " (3)"... se esiste, mai
/// sovrascrivere). Separata da egui per essere testabile; ogni errore di scrittura è riportato.
fn write_export(dir: &Path, stem: &str, points: &[(f64, Arc<Comparison>)]) -> Result<(PathBuf, usize), String> {
    let name = format!("{}_{}", stem, tr("confronto", "comparison"));
    let mut folder = dir.join(&name);
    let mut n = 2;
    loop {
        match std::fs::create_dir(&folder) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                folder = dir.join(format!("{} ({})", name, n));
                n += 1;
            }
            Err(e) => return Err(trf!("creazione cartella: {}", "could not create folder: {}", e)),
        }
    }
    let mut files = 0;
    for (i, (at, cmp)) in points.iter().enumerate() {
        let num = format!("{:02}", i + 1);
        let time = format!("{:.1}", at);
        // La heatmap esportata include la scala dei colori.
        let heat = with_heat_scale(&cmp.heatmap);
        let entries = [
            (tr("prima", "before"), &cmp.before),
            (tr("dopo", "after"), &cmp.after),
            (tr("heatmap", "heatmap"), &heat),
        ];
        for (tag, frame) in entries {
            let path = folder.join(format!("{}_{}s_{}.png", num, time, tag));
            // Al primo errore si ferma: a disco pieno fallirebbero anche gli altri.
            save_png(&path, frame).map_err(|e| trf!("{}: {}", "{}: {}", path.display(), e))?;
            files += 1;
        }
    }
    Ok((folder, files))
}

/// PNG RGBA 8 bit a compressione veloce, con finish del writer e flush del buffer.
fn save_png(path: &Path, f: &RgbaFrame) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut buf = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(&mut buf, f.width as u32, f.height as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&f.pixels).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())?;
    buf.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn open_in_file_manager(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Ok(mut child) = std::process::Command::new(program).arg(folder).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Finestra del confronto.
pub fn render_window(ctx: &egui::Context, app: &mut FfGuiApp) {
    if !app.preview_tools.compare_open {
        return;
    }
    let mut open = true;
    let mut cancel = false;
    let mut refresh = false;
    let mut random = false;
    let mut add = false;
    let mut actual_size = false;
    let mut export = false;
    egui::Window::new(tr("Confronto prima / dopo", "Before / after comparison"))
        .open(&mut open)
        .default_size([1100.0, 720.0])
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let busy = app.preview_tools.compare_rx.is_some();
                // Foto (durata 0): un solo fotogramma, niente slider né punti aggiuntivi.
                let photo = app.preview_tools.compare_duration <= 0.0;
                if busy && ui.button(tr("Annulla", "Cancel")).clicked() {
                    cancel = true;
                }
                if ui.add_enabled(!busy, egui::Button::new(tr("Aggiorna", "Refresh"))).clicked() {
                    refresh = true;
                }
                if !photo
                    && ui.add_enabled(!busy, egui::Button::new(tr("🎲 Altri punti", "🎲 Other points"))).clicked()
                {
                    random = true;
                }
                if !photo {
                    ui.label(tr("Momento:", "Moment:"));
                    ui.add(
                        egui::Slider::new(&mut app.preview_tools.compare_at, 0.0..=(app.preview_tools.compare_duration - 0.1).max(0.0))
                            .suffix(" s")
                            .max_decimals(1),
                    );
                    // Massimo 10 punti: oltre, il pulsante si spiega al passaggio del mouse.
                    let too_many = app.preview_tools.compare_points.len() >= 10;
                    let add_button = ui.add_enabled(
                        !busy && !too_many,
                        egui::Button::new(tr("Prova questo punto", "Try this point")),
                    );
                    if add_button.clicked() {
                        add = true;
                    }
                    if too_many {
                        add_button.on_disabled_hover_text(tr("Massimo 10 punti di confronto", "Maximum 10 comparison points"));
                    }
                }
                ui.selectable_value(&mut app.preview_tools.compare_heat, false, tr("Prima | Dopo", "Before | After"));
                ui.selectable_value(&mut app.preview_tools.compare_heat, true, tr("Heatmap", "Heatmap"));
                if ui.button("1:1").clicked() {
                    actual_size = true;
                }
                let ready = app.preview_tools.compare_points.iter().any(|p| p.comparison.is_some());
                let exporting = app.preview_tools.export_rx.is_some();
                if ui
                    .add_enabled(!busy && !exporting && ready, egui::Button::new(tr("💾 Esporta", "💾 Export")))
                    .on_hover_text(tr(
                        "Salva in PNG prima, dopo e heatmap (con scala) di ogni punto pronto in una cartella",
                        "Saves PNGs of before, after and heatmap (with scale) of every ready point into a folder",
                    ))
                    .clicked()
                {
                    export = true;
                }
            });
            let export_status = app.preview_tools.export_status.clone();
            ui.horizontal_wrapped(|ui| match export_status {
                Some(ExportStatus::Running) => {
                    ui.spinner();
                    ui.label(tr("Esportazione...", "Exporting..."));
                }
                Some(ExportStatus::Done { folder, files }) => {
                    ui.label(trf!("Salvate {} immagini in {}", "Saved {} images in {}", files, folder.display()));
                    if ui.button(tr("Apri cartella", "Open folder")).clicked() {
                        open_in_file_manager(&folder);
                    }
                }
                Some(ExportStatus::Error(e)) => {
                    ui.colored_label(Color32::from_rgb(255, 140, 120), trf!("Esportazione non riuscita: {}", "Export failed: {}", e));
                }
                None => {}
            });
            if app.preview_tools.compare_key != current_compare_key(app) {
                ui.colored_label(Color32::YELLOW, tr("impostazioni cambiate: ripeti", "settings changed: repeat"));
            }

            egui::ScrollArea::horizontal().id_salt("compare_points").show(ui, |ui| {
                ui.horizontal(|ui| {
                    for i in 0..app.preview_tools.compare_points.len() {
                        let selected = i == app.preview_tools.compare_selected;
                        let at = app.preview_tools.compare_points[i].at;
                        let waiting = app.preview_tools.compare_points[i].comparison.is_none()
                            && app.preview_tools.compare_points[i].error.is_none();
                        let error = app.preview_tools.compare_points[i].error.clone();
                        let texture = if app.preview_tools.compare_heat {
                            app.preview_tools.compare_points[i].thumb_heat.clone()
                        } else {
                            app.preview_tools.compare_points[i].thumb_after.clone()
                        };
                        let fill = if selected { Color32::from_rgb(45, 65, 85) } else { ui.visuals().faint_bg_color };
                        let frame = egui::Frame::new().fill(fill).inner_margin(4).show(ui, |ui| ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{at:.1} s")).strong());
                                if waiting {
                                    if app.preview_tools.compare_rx.is_some() {
                                        ui.spinner();
                                    }
                                    ui.label(tr("in attesa", "waiting"));
                                } else if error.is_some() {
                                    ui.label(tr("errore", "error"));
                                } else {
                                    ui.label(tr("pronto", "ready"));
                                }
                            });
                            if let Some(texture) = texture {
                                let size = texture.size_vec2();
                                let w = 180.0;
                                ui.add(egui::Image::new((texture.id(), egui::vec2(w, w * size.y / size.x.max(1.0)))));
                            }
                        }));
                        let click = ui.interact(frame.response.rect, ui.id().with(("compare_point", i)), egui::Sense::click());
                        if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            app.preview_tools.compare_selected = i;
                            app.preview_tools.full = None;
                        }
                    }
                });
            });

            ensure_full(ctx, &mut app.preview_tools);
            let selected = app.preview_tools.compare_selected;
            let full = app.preview_tools.full.as_ref().filter(|(i, _)| *i == selected).map(|(_, textures)| textures.clone());
            if let Some(textures) = full {
                let heat = app.preview_tools.compare_heat;
                let texture = if heat { &textures[2] } else { &textures[1] };
                // Con la heatmap serve spazio in più per la scala; nota e PSNR restano visibili.
                let reserved = if heat { 50.0 + HEAT_SCALE_H } else { 50.0 };
                let (area, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), (ui.available_height() - reserved).max(300.0)),
                    egui::Sense::click_and_drag(),
                );
                let image_size = texture.size_vec2();
                let mut rect = image_rect(area, image_size, app.preview_tools.compare_zoom, app.preview_tools.compare_pan);

                let wheel = ctx.input(|i| i.smooth_scroll_delta.y);
                if response.hovered() && wheel != 0.0 {
                    let old_zoom = app.preview_tools.compare_zoom;
                    let new_zoom = (old_zoom * (wheel * 0.005).exp()).clamp(1.0, 8.0);
                    let ratio = new_zoom / old_zoom;
                    let pointer = ctx.input(|i| i.pointer.hover_pos()).unwrap_or(area.center());
                    let delta = pointer - area.center();
                    app.preview_tools.compare_pan = app.preview_tools.compare_pan * ratio + delta * (1.0 - ratio);
                    app.preview_tools.compare_zoom = new_zoom;
                    rect = image_rect(area, image_size, new_zoom, app.preview_tools.compare_pan);
                }
                if actual_size {
                    let fit = (area.width() / image_size.x.max(1.0)).min(area.height() / image_size.y.max(1.0));
                    app.preview_tools.compare_zoom = (1.0 / fit / ctx.pixels_per_point()).max(0.01);
                    app.preview_tools.compare_pan = Vec2::ZERO;
                    rect = image_rect(area, image_size, app.preview_tools.compare_zoom, Vec2::ZERO);
                }
                let line_x = area.left() + area.width() * app.preview_tools.compare_split;
                let on_line = |p: Option<Pos2>| !heat && p.is_some_and(|p| (p.x - line_x).abs() <= 10.0);
                if on_line(response.hover_pos()) {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if response.drag_started() {
                    app.preview_tools.compare_drag = Some(on_line(ctx.input(|i| i.pointer.press_origin())));
                }
                if response.dragged() {
                    if app.preview_tools.compare_drag == Some(true) {
                        if let Some(pointer) = ctx.input(|i| i.pointer.interact_pos()) {
                            app.preview_tools.compare_split = ((pointer.x - area.left()) / area.width()).clamp(0.0, 1.0);
                        }
                    } else {
                        app.preview_tools.compare_pan += response.drag_delta();
                    }
                    rect = image_rect(area, image_size, app.preview_tools.compare_zoom, app.preview_tools.compare_pan);
                }
                if response.double_clicked() {
                    app.preview_tools.compare_zoom = 1.0;
                    app.preview_tools.compare_pan = Vec2::ZERO;
                    rect = image_rect(area, image_size, 1.0, Vec2::ZERO);
                }

                let painter = ui.painter();
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                let p = painter.with_clip_rect(area);
                if heat {
                    p.image(texture.id(), rect, uv, Color32::WHITE);
                } else {
                    let split_x = area.left() + area.width() * app.preview_tools.compare_split;
                    let left = Rect::from_min_max(area.min, Pos2::new(split_x, area.max.y));
                    let right = Rect::from_min_max(Pos2::new(split_x, area.min.y), area.max);
                    p.with_clip_rect(left).image(textures[0].id(), rect, uv, Color32::WHITE);
                    p.with_clip_rect(right).image(textures[1].id(), rect, uv, Color32::WHITE);
                    p.line_segment([Pos2::new(split_x, area.min.y), Pos2::new(split_x, area.max.y)], (2.0, Color32::WHITE));
                }
                p.text(area.left_top() + egui::vec2(8.0, 8.0), Align2::LEFT_TOP,
                    if heat { tr("Heatmap", "Heatmap") } else { tr("Prima", "Before") },
                    egui::TextStyle::Body.resolve(ui.style()), Color32::WHITE);
                if !heat {
                    p.text(area.right_top() + egui::vec2(-8.0, 8.0), Align2::RIGHT_TOP,
                        tr("Dopo", "After"), egui::TextStyle::Body.resolve(ui.style()), Color32::WHITE);
                }
                if heat {
                    draw_heat_scale(ui, area);
                    ui.add_space(HEAT_SCALE_H);
                }
            } else if let Some(error) = app.preview_tools.compare_points.get(selected).and_then(|p| p.error.clone()) {
                ui.colored_label(Color32::from_rgb(255, 140, 120), trf!("Confronto non riuscito: {}", "Comparison failed: {}", error));
            } else if app.preview_tools.compare_rx.is_some() {
                ui.spinner();
                ui.label(tr("Codifica in corso...", "Encoding in progress..."));
            } else {
                ui.label(tr("in attesa", "waiting"));
            }

            let comparison = app.preview_tools.compare_points.get(selected).and_then(|p| p.comparison.as_ref());
            match app.preview_tools.compare_kind {
                CompareKind::Convert => {
                    if app.preview_tools.compare_heat {
                        ui.label(RichText::new(tr("Mappa delle differenze amplificate 8 volte: scuro = identico, giallo/rosso = dove la compressione ha cambiato di più.", "Difference map amplified 8 times: dark = identical, yellow/red = where compression changed the most.")).small().color(Color32::GRAY));
                    }
                    if let Some(psnr) = comparison.and_then(|c| c.psnr_db) {
                        let verdict = match psnr {
                            p if p >= 45.0 => tr("praticamente identico", "practically identical"),
                            p if p >= 38.0 => tr("differenze minime", "minimal differences"),
                            p if p >= 32.0 => tr("differenze visibili da vicino", "differences visible up close"),
                            _ => tr("differenze evidenti", "obvious differences"),
                        };
                        ui.label(RichText::new(trf!("PSNR {:.1} dB · {} · a {:.1} s", "PSNR {:.1} dB · {} · at {:.1} s", psnr, verdict, comparison.map(|c| c.at_s).unwrap_or(0.0))).strong());
                    }
                }
                CompareKind::Upscale => {
                    // A scala 1 il lavoro rifinisce: il termine di confronto è l'originale.
                    let refine = matches!(&app.preview_tools.compare_source,
                        Some(CompareSource::Upscale { job, .. }) if job.options.scale == 1);
                    let note = if refine {
                        tr("Colori caldi: dove la rifinitura ha cambiato di più rispetto all'originale. Non sono errori.",
                            "Warm colors: where refining changed most compared with the original. These are not errors.")
                    } else {
                        tr("Colori caldi: dove l'upscaling ha cambiato di più rispetto all'ingrandimento normale. Non sono errori.",
                            "Warm colors: where upscaling changed most compared with normal scaling. These are not errors.")
                    };
                    ui.label(RichText::new(note).small().color(Color32::GRAY));
                }
            }
        });
    if cancel {
        app.preview_tools.stop_work();
        if app.is_queue_running {
            app.spawn_next_queue_jobs();
        }
    }
    if refresh {
        refresh_compare(app, false);
    }
    if random {
        refresh_compare(app, true);
    }
    if add {
        add_compare_point(app);
    }
    if export {
        // Fuori dalla closure della finestra, come refresh/add.
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            start_export(app, dir);
        }
    }
    if !open {
        app.preview_tools.stop_work();
        app.preview_tools.compare_open = false;
        // Libera immagini e stato conclusi; compare_rx resta finché il thread non finisce
        // (upscale_compare_running protegge la coda) e l'esportazione in corso tiene i suoi
        // Arc: non toccare export_rx né lo stato Running.
        app.preview_tools.compare_points.clear();
        app.preview_tools.full = None;
        if !matches!(app.preview_tools.export_status, Some(ExportStatus::Running)) {
            app.preview_tools.export_status = None;
        }
        if app.is_queue_running {
            app.spawn_next_queue_jobs();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_rect_fits_and_zooms_around_center() {
        let area = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0));
        let image = egui::vec2(400.0, 200.0);
        let fitted = image_rect(area, image, 1.0, Vec2::ZERO);
        assert_eq!(fitted.size(), egui::vec2(800.0, 400.0));
        let zoomed = image_rect(area, image, 2.0, Vec2::ZERO);
        assert_eq!(zoomed.size(), egui::vec2(1600.0, 800.0));
        assert_eq!(zoomed.center(), area.center());
    }

    fn temp_dir() -> PathBuf {
        // tempfile non è una dev-dependency di gui: cartella temporanea con nome unico.
        let dir = std::env::temp_dir().join(format!(
            "ffgui_export_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn frame(w: usize, h: usize, v: u8) -> RgbaFrame {
        let mut pixels = vec![v; w * h * 4];
        for px in pixels.chunks_exact_mut(4) {
            px[3] = 255;
        }
        RgbaFrame { width: w, height: h, pixels }
    }

    fn read_png_size(path: &Path) -> (u32, u32) {
        let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        (info.width, info.height)
    }

    #[test]
    fn export_writes_numbered_pngs_and_never_overwrites() {
        let dir = temp_dir();
        let comparison = || {
            Arc::new(Comparison {
                before: frame(8, 4, 10),
                after: frame(8, 4, 20),
                heatmap: frame(8, 4, 30),
                psnr_db: Some(40.0),
                at_s: 5.7,
            })
        };
        let points = vec![(5.7, comparison()), (12.0, comparison())];
        let (folder, files) = write_export(&dir, "film", &points).unwrap();
        assert_eq!(files, 6);
        assert_eq!(folder, dir.join(format!("film_{}", tr("confronto", "comparison"))));
        for (num, at) in [("01", "5.7"), ("02", "12.0")] {
            for tag in [tr("prima", "before"), tr("dopo", "after"), tr("heatmap", "heatmap")] {
                let path = folder.join(format!("{}_{}s_{}.png", num, at, tag));
                assert!(path.exists(), "manca {}", path.display());
            }
        }
        let before = folder.join(format!("01_5.7s_{}.png", tr("prima", "before")));
        assert_eq!(read_png_size(&before), (8, 4));
        // La heatmap esportata passa da with_heat_scale: striscia della scala in più.
        let heat = folder.join(format!("01_5.7s_{}.png", tr("heatmap", "heatmap")));
        let (w, h) = read_png_size(&heat);
        assert_eq!(w, 8);
        assert!(h > 4);
        // Seconda esportazione in " (2)", senza toccare la prima.
        let original = std::fs::read(&before).unwrap();
        let (folder2, _) = write_export(&dir, "film", &points).unwrap();
        assert!(folder2.file_name().unwrap().to_string_lossy().ends_with(" (2)"));
        assert_eq!(std::fs::read(&before).unwrap(), original);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
