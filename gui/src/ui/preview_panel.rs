use crate::app::FfGuiApp;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, RichText};
use ffgui_core::builder::CommandBuilder;
use ffgui_core::cmdview::{build_compact, part_path, CompactCommand, InputSummary, TokenKind};
use ffgui_core::i18n::tr;
use ffgui_core::runner::Runner;
use ffgui_core::size_estimator::{estimate_job_size, EstimatedSize};
use ffgui_core::validate::validate_job;
use std::time::{Duration, Instant};

/// Come mostrare il comando ffmpeg.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CmdViewMode {
    /// Una riga leggibile con {INPUT} e {OUTPUT}, senza specificatori inutili
    #[default]
    Compact,
    /// Esattamente ciò che esegue ffgui (file .part, -progress, -loglevel)
    Exact,
}

/// Tutto ciò che serve per mostrare e copiare il comando, calcolato una volta per frame.
struct Shown {
    input: String,
    output: String,
    compact: CompactCommand,
    exact: String,
}

fn compute(app: &FfGuiApp) -> Option<Shown> {
    let job = app.build_current_job()?;
    let args = app.build_job_args(&job);
    let summary = app
        .probe_result
        .as_ref()
        .map(|p| InputSummary::from_streams(&p.streams));
    let compact = build_compact(&job, &app.catalog, &args, summary.as_ref());

    // Comando eseguito davvero: scrive su .part e il runner aggiunge log e avanzamento
    let mut run_job = job.clone();
    run_job.output.path = part_path(&job.output.path);
    let exact_args = Runner::decorate_args(app.build_job_args(&run_job));
    let exact = CommandBuilder::to_preview_string(&exact_args);

    Some(Shown {
        input: job.input.path.to_string_lossy().to_string(),
        output: job.output.path.to_string_lossy().to_string(),
        compact,
        exact,
    })
}

fn compute_size_estimate(app: &FfGuiApp) -> Option<EstimatedSize> {
    let job = app.build_current_job()?;
    let estimate = estimate_job_size(&job, &app.catalog, app.probe_result.as_ref());
    Some(estimate)
}

/// Sui temi chiari i colori pastello del comando si scuriscono per restare leggibili.
pub fn readable(c: Color32, dark: bool) -> Color32 {
    if dark {
        c
    } else {
        Color32::from_rgb((c.r() as f32 * 0.55) as u8, (c.g() as f32 * 0.55) as u8, (c.b() as f32 * 0.55) as u8)
    }
}

fn kind_color(kind: TokenKind) -> Color32 {
    match kind {
        TokenKind::Program => Color32::from_rgb(150, 155, 165),
        TokenKind::Global => Color32::from_rgb(170, 175, 185),
        TokenKind::Hardware => Color32::from_rgb(185, 150, 255),
        TokenKind::Input => Color32::from_rgb(255, 205, 100),
        TokenKind::Map => Color32::from_rgb(150, 155, 165),
        TokenKind::Video => Color32::from_rgb(110, 190, 255),
        TokenKind::Audio => Color32::from_rgb(120, 220, 150),
        TokenKind::Subtitle => Color32::from_rgb(230, 205, 110),
        TokenKind::Filter => Color32::from_rgb(255, 150, 200),
        TokenKind::Output => Color32::from_rgb(255, 170, 90),
    }
}

/// Riga colorata per sezione; i pezzi cambiati da poco hanno lo sfondo evidenziato.
fn compact_layout(compact: &CompactCommand, changed: &[bool], flashing: bool, width: f32, dark: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let font = egui::FontId::monospace(13.0);

    for (i, token) in compact.tokens.iter().enumerate() {
        let highlight = flashing && changed.get(i).copied().unwrap_or(false);
        let format = TextFormat {
            font_id: font.clone(),
            color: readable(kind_color(token.kind), dark),
            background: if highlight { if dark { Color32::from_rgb(95, 82, 20) } else { Color32::from_rgb(250, 226, 130) } } else { Color32::TRANSPARENT },
            ..Default::default()
        };
        job.append(&token.display_text(), 0.0, format);
        job.append(
            " ",
            0.0,
            TextFormat { font_id: font.clone(), color: Color32::GRAY, ..Default::default() },
        );
    }
    job
}

/// Aggiorna i pezzi del comando cambiati da poco (per l'evidenziazione).
fn track_changes(app: &mut FfGuiApp, shown: &Option<Shown>) -> bool {
    if let Some(sh) = shown {
        let tokens: Vec<String> = sh.compact.tokens.iter().map(|t| t.text.clone()).collect();
        if tokens != app.cmd_prev_tokens {
            if !app.cmd_prev_tokens.is_empty() {
                let flags: Vec<bool> = tokens.iter().map(|t| !app.cmd_prev_tokens.contains(t)).collect();
                app.cmd_changed_flags = flags;
                app.cmd_changed_at = Some(Instant::now());
            }
            app.cmd_prev_tokens = tokens;
        }
    }
    app.cmd_changed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(900))
}

/// Il comando live su una riga, per la barra in basso. Passando il mouse si
/// vede intero, con le note su cosa significa.
pub fn command_line(ui: &mut egui::Ui, app: &mut FfGuiApp, width: f32) {
    let shown = compute(app);
    let flashing = track_changes(app, &shown);
    if flashing {
        ui.ctx().request_repaint_after(Duration::from_millis(60));
    }
    ui.label(RichText::new("$").monospace().color(Color32::from_rgb(120, 125, 135)));
    let Some(sh) = shown else {
        ui.label(RichText::new(tr("ffmpeg  (apri un file: il comando si costruisce mentre scegli)", "ffmpeg  (open a file: the command is built as you choose)")).monospace().weak());
        return;
    };
    let mut layout = match app.cmd_view_mode {
        CmdViewMode::Compact => compact_layout(&sh.compact, &app.cmd_changed_flags, flashing, width, ui.visuals().dark_mode),
        CmdViewMode::Exact => {
            let mut j = LayoutJob::default();
            j.append(&sh.exact, 0.0, TextFormat { font_id: egui::FontId::monospace(13.0), color: ui.visuals().text_color(), ..Default::default() });
            j
        }
    };
    layout.wrap.max_width = width;
    layout.wrap.max_rows = 1;
    layout.wrap.break_anywhere = true;
    layout.wrap.overflow_character = Some('…');

    let mut notes: Vec<&str> = Vec::new();
    match app.cmd_view_mode {
        CmdViewMode::Compact => {
            notes.push(tr("{INPUT} e {OUTPUT} sono i file scelti. Durante la conversione si scrive su un file .part e si aggiungono log e avanzamento (vista «Esatto»).", "{INPUT} and {OUTPUT} are the chosen files. During conversion it writes to a .part file and adds log and progress (“Exact” view)."));
            if sh.compact.map_hidden {
                notes.push(tr("-map omesso: coincide con la scelta automatica di ffmpeg.", "-map omitted: it matches ffmpeg's automatic choice."));
            }
            if sh.compact.kept_specifiers {
                notes.push(tr("Indici delle tracce mantenuti: ci sono più tracce dello stesso tipo.", "Track indices kept: there are multiple tracks of the same type."));
            }
        }
        CmdViewMode::Exact => notes.push(tr("Esattamente ciò che viene eseguito; il file .part viene rinominato a fine lavoro.", "Exactly what is executed; the .part file is renamed at the end of the job.")),
    }
    let full = match app.cmd_view_mode {
        CmdViewMode::Compact => sh.compact.to_text(),
        CmdViewMode::Exact => sh.exact.clone(),
    };
    ui.add(egui::Label::new(layout).truncate()).on_hover_ui(|ui| {
        ui.set_max_width(640.0);
        ui.label(RichText::new(full).monospace());
        ui.add_space(4.0);
        ui.label(RichText::new(notes.join(" ")).small().weak());
    });
}

/// Scelta vista (compatta/esatta) e copia del comando, a destra nella barra.
pub fn command_bar_actions(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let Some(sh) = compute(app) else {
        return;
    };
    let (text, tip) = match app.cmd_view_mode {
        CmdViewMode::Compact => (sh.compact.to_shell(&sh.input, &sh.output), tr("Copia il comando con i percorsi reali, pronto per il terminale", "Copy the command with real paths, ready for the terminal")),
        CmdViewMode::Exact => (sh.exact.clone(), tr("Copia il comando esatto, come lo esegue DPC", "Copy the exact command, as DPC executes it")),
    };
    if ui.button(tr("📋 Copia", "📋 Copy")).on_hover_text(tip).clicked() {
        ui.ctx().copy_text(text);
        app.set_toast(tr("Comando copiato", "Command copied"));
    }
    let exact = app.cmd_view_mode == CmdViewMode::Exact;
    if ui
        .selectable_label(exact, tr("Esatto", "Exact"))
        .on_hover_text(tr("Mostra il comando esattamente come lo esegue DPC (file .part, avanzamento)", "Show the command exactly as DPC executes it (.part file, progress)"))
        .clicked()
    {
        app.cmd_view_mode = if exact { CmdViewMode::Compact } else { CmdViewMode::Exact };
    }
}

/// Dimensione stimata del file di uscita, se calcolabile.
pub fn size_estimate(app: &FfGuiApp) -> Option<EstimatedSize> {
    compute_size_estimate(app).filter(|e| e.total.bytes > 0)
}

/// Che cosa dire all'utente prima di avviare.
#[derive(Default)]
pub struct Review {
    /// Problemi che bloccano l'avvio.
    pub errors: Vec<String>,
    /// Il lavoro parte, ma qualcosa andrà perso o non sarà come chiesto.
    pub alerts: Vec<String>,
    /// Scelte fatte in automatico (HDR, sottotitoli convertiti...).
    pub notes: Vec<String>,
}

pub fn review(app: &FfGuiApp) -> Review {
    let Some(job) = app.build_current_job() else {
        return Review::default();
    };
    let (errors, warnings): (Vec<_>, Vec<_>) = validate_job(&job, &app.catalog).into_iter().partition(|i| i.is_error());
    Review {
        errors: errors.into_iter().map(|i| i.message).collect(),
        alerts: job.alerts.into_iter().chain(warnings.into_iter().map(|i| i.message)).collect(),
        notes: job.warnings,
    }
}
