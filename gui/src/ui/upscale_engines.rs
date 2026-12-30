//! Motori di upscaling nella pagina Upscaling: scelta (tessere), installazione
//! con un clic dei componenti opzionali e opzioni di ArtCNN e NVIDIA.
//! Video2X conserva le sue sezioni in `upscale_panel`.

use eframe::egui::{self, CornerRadius, RichText, Stroke};
use ffgui_core::batch::QualityTier;
use ffgui_core::components::{self, Component};
use ffgui_core::engines::{
    self, ArtCnnSize, ArtCnnStyle, EngineJob, NvQuality, NvRefine, UpscaleEngine, AUTO_CODEC,
};
use ffgui_core::nvvsr;
use ffgui_core::runner::{Event, ProcessController};
use ffgui_core::upscaler::{encoder_presets, quality_range, ENCODERS};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use ffgui_core::i18n::tr;
use ffgui_core::trf;
use super::theme;
use super::widgets::{self, ERR, OK, WARN};
use crate::app::FfGuiApp;

const NVIDIA_LICENSE: &str =
    "https://www.nvidia.com/en-us/agreements/enterprise-software/nvidia-software-license-agreement/";

/// Installazione in corso.
struct Installing {
    component: Component,
    ctrl: ProcessController,
    rx: Receiver<Event>,
    percent: f64,
    step: String,
}

/// Stato dei componenti opzionali.
#[derive(Default)]
pub struct EngineState {
    installing: Option<Installing>,
    error: Option<(Component, String)>,
    /// Componenti installati, riletti dal disco una volta al secondo.
    installed: Option<(Instant, [bool; 2])>,
    /// ffmpeg controllato → ha libplacebo con gli shader personalizzati.
    ffmpeg_ok: Option<(PathBuf, bool)>,
    ffmpeg_rx: Option<Receiver<(PathBuf, bool)>>,
    confirm_remove: Option<Component>,
    /// Driver NVIDIA presente (controllato una volta).
    nvidia_driver: Option<bool>,
}

impl EngineState {
    pub fn is_busy(&self) -> bool {
        self.installing.is_some() || self.ffmpeg_rx.is_some()
    }

    /// Ferma un'installazione in corso (chiusura dell'app). Riprenderà da dove era.
    pub fn stop(&mut self) {
        if let Some(i) = &self.installing {
            i.ctrl.cancel();
        }
    }

    pub fn installed(&mut self, c: Component) -> bool {
        let stale = self.installed.is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(1));
        if stale {
            self.installed = Some((Instant::now(), Component::ALL.map(Component::is_installed)));
        }
        let index = Component::ALL.iter().position(|x| *x == c).unwrap_or(0);
        self.installed.map(|(_, v)| v[index]).unwrap_or(false)
    }

    fn nvidia_driver(&mut self) -> bool {
        *self.nvidia_driver.get_or_insert_with(nvvsr::driver_present)
    }
}

/// Aggiorna installazione e controlli in background (a ogni fotogramma).
pub fn poll(ctx: &egui::Context, app: &mut FfGuiApp) {
    let st = &mut app.upscale.engines;
    if let Some(rx) = &st.ffmpeg_rx {
        if let Ok(res) = rx.try_recv() {
            st.ffmpeg_ok = Some(res);
            st.ffmpeg_rx = None;
            ctx.request_repaint();
        }
    }
    let Some(i) = &mut st.installing else { return };
    let mut end: Option<Result<(), String>> = None;
    while let Ok(ev) = i.rx.try_recv() {
        match ev {
            Event::Log { line, .. } => i.step = line,
            Event::Progress { percent, .. } => i.percent = percent.unwrap_or(i.percent),
            Event::Finished { .. } => end = Some(Ok(())),
            Event::Failed { reason } => end = Some(Err(reason)),
        }
    }
    let (Some(end), component) = (end, i.component) else { return };
    let cancelled = i.ctrl.is_cancelled();
    st.installing = None;
    st.installed = None;
    match end {
        Ok(()) => app.set_toast(format!("{} {}", engine_name(component), tr("installato", "installed"))),
        Err(_) if cancelled => {}
        Err(e) => st.error = Some((component, e)),
    }
    ctx.request_repaint();
}

fn engine_name(c: Component) -> &'static str {
    match c {
        Component::ArtCnn => "ArtCNN",
        Component::NvidiaVsr => "NVIDIA RTX",
    }
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    let s = if mb < 10.0 { format!("{:.1}", mb) } else { format!("{:.0}", mb) };
    if ffgui_core::i18n::is_english() {
        format!("{} MB", s)
    } else {
        format!("{} MB", s.replace('.', ","))
    }
}

// ================================================================ tessere ===

/// Scelta del motore e riquadro con stato, installazione e spiegazione.
pub fn render_picker(ui: &mut egui::Ui, app: &mut FfGuiApp, video2x_available: bool) {
    widgets::section_title(ui, tr("Motore", "Engine"));
    ui.add_space(4.0);
    let gap = 10.0;
    let w = ((ui.available_width() - gap * 2.0) / 3.0).max(200.0);
    let running = app.upscale.running;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for e in UpscaleEngine::ALL {
            let (icon, title, subtitle) = match e {
                UpscaleEngine::ArtCnn => ("⚡", "ArtCNN", tr("Veloce, va su ogni scheda", "Fast, works on any GPU")),
                UpscaleEngine::Nvidia => ("🎮", "NVIDIA RTX", tr("Solo RTX, pulisce la compressione", "RTX only, cleans compression")),
                UpscaleEngine::Video2x => ("✨", "Video2X", tr("Altri modelli e più fotogrammi", "More models and extra frames")),
            };
            let ready = match e.component() {
                Some(c) => app.upscale.engines.installed(c),
                None => video2x_available,
            };
            let status = if ready { tr("Pronto", "Ready") } else { tr("Da installare", "Not installed") };
            let selected = app.settings.upscale.engine == e;
            let sense = if running { egui::Sense::hover() } else { egui::Sense::click() };
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 78.0), sense);
            let id = egui::Id::new(("engine_tile", e as u8));
            let sel = ui.ctx().animate_bool_with_time(id.with("sel"), selected, 0.18);
            let hov = ui.ctx().animate_bool_with_time(id.with("hov"), resp.hovered() && !running, 0.12);
            let acc = theme::accent(ui);
            let rect = rect.translate(egui::vec2(0.0, -2.0 * hov));
            let fill = theme::surface(ui).lerp_to_gamma(acc, 0.10 * sel + 0.03 * hov);
            let stroke = Stroke::new(1.0 + sel, theme::hairline(ui).lerp_to_gamma(acc, (0.25 * hov + sel).min(1.0)));
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            painter.rect(rect, CornerRadius::same(14), fill, stroke, egui::StrokeKind::Inside);
            let p = rect.left_top() + egui::vec2(14.0, 14.0);
            let muted = theme::muted(ui);
            painter.text(p, egui::Align2::LEFT_TOP, icon, egui::FontId::proportional(16.0), if selected { acc } else { muted });
            painter.text(
                p + egui::vec2(26.0, -1.0),
                egui::Align2::LEFT_TOP,
                title,
                egui::FontId::new(15.0, egui::FontFamily::Name(theme::MEDIUM.into())),
                ui.visuals().text_color(),
            );
            painter.text(p + egui::vec2(0.0, 30.0), egui::Align2::LEFT_TOP, subtitle, egui::FontId::proportional(13.0), muted);
            let r = painter.text(
                rect.right_top() + egui::vec2(-14.0, 16.0),
                egui::Align2::RIGHT_TOP,
                status,
                egui::FontId::proportional(12.0),
                if ready { ui.visuals().text_color() } else { muted },
            );
            painter.circle_filled(r.left_center() - egui::vec2(9.0, 0.0), 3.5, if ready { OK } else { muted });
            let help = match e {
                UpscaleEngine::ArtCnn => tr("Reti neurali leggere, nate per gli anime e buone anche sui video reali. Lavorano dentro ffmpeg.", "Light neural networks, made for anime and good on live action too. They run inside ffmpeg."),
                UpscaleEngine::Nvidia => tr("RTX Video Super Resolution: ingrandisce e toglie i difetti di compressione.", "RTX Video Super Resolution: upscales and removes compression artifacts."),
                UpscaleEngine::Video2x => tr("Programma separato: Real-ESRGAN, Real-CUGAN, Anime4K e RIFE (più fotogrammi).", "Separate program: Real-ESRGAN, Real-CUGAN, Anime4K and RIFE (more frames)."),
            };
            if resp.on_hover_text(help).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !selected {
                app.settings.upscale.engine = e;
                app.upscale.engines.confirm_remove = None;
                app.upscale.error = None;
            }
        }
    });
}

/// Riquadro del motore scelto (ArtCNN o NVIDIA): spiegazione, installazione,
/// requisiti mancanti.
pub fn render_detail(ui: &mut egui::Ui, app: &mut FfGuiApp, component: Component) {
    let ready = app.upscale.engines.installed(component);
    let missing = requirements(app, component);
    let quiet = app.upscale.engines.installing.is_none() && app.upscale.engines.error.is_none();
    // Tutto a posto: basta una riga, la pagina resta al lavoro da fare.
    if ready && quiet && missing.is_empty() {
        render_installed(ui, app, component);
        return;
    }
    widgets::card(ui, |ui| {
        ui.label(match component {
            Component::ArtCnn => tr("Reti neurali leggere, nate per gli anime e buone anche sui video reali. Lavorano dentro ffmpeg, su schede NVIDIA, AMD e Intel.",
                "Light neural networks, made for anime and good on live action too. They run inside ffmpeg on NVIDIA, AMD and Intel GPUs.",
            ),
            Component::NvidiaVsr => tr("RTX Video Super Resolution di NVIDIA: ingrandisce e toglie i difetti di compressione. Serve una scheda RTX (serie 20 o successiva) con driver recente.",
                "NVIDIA RTX Video Super Resolution: upscales and removes compression artifacts. Needs an RTX card (20 series or newer) with a recent driver.",
            ),
        });

        let installing = app.upscale.engines.installing.as_ref().map(|i| (i.component, i.percent, i.step.clone()));
        match installing {
            Some((c, percent, step)) if c == component => {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let bar = egui::ProgressBar::new((percent / 100.0) as f32)
                        .text(format!("{:.0}%", percent))
                        .desired_width((ui.available_width() - 120.0).max(120.0));
                    ui.add(bar);
                    if ui.button(tr("Annulla", "Cancel")).clicked() {
                        app.upscale.engines.stop();
                    }
                });
                widgets::hint(ui, &step);
            }
            other => {
                if ready {
                    render_installed(ui, app, component);
                } else {
                    render_install(ui, app, component, other.is_some());
                }
            }
        }

        if let Some((c, e)) = &app.upscale.engines.error {
            if *c == component {
                ui.add_space(4.0);
                widgets::callout(ui, ERR, &format!("{}: {}", tr("Installazione non riuscita", "Installation failed"), e));
            }
        }
        for p in missing {
            ui.add_space(4.0);
            widgets::callout(ui, WARN, &p);
        }
    });
}

fn render_installed(ui: &mut egui::Ui, app: &mut FfGuiApp, component: Component) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} · {}", tr("Installato", "Installed"), megabytes(component.installed_bytes()))).weak())
            .on_hover_text(component.dir().display().to_string());
        if app.upscale.running {
            return;
        }
        if app.upscale.engines.confirm_remove == Some(component) {
            ui.label(tr("Rimuovo i file?", "Remove the files?"));
            if ui.button(tr("Sì, rimuovi", "Yes, remove")).clicked() {
                let result = components::uninstall(component);
                app.upscale.engines.confirm_remove = None;
                app.upscale.engines.installed = None;
                match result {
                    Ok(()) => app.set_toast(format!("{} {}", engine_name(component), tr("rimosso", "removed"))),
                    Err(e) => app.upscale.engines.error = Some((component, e.to_string())),
                }
            }
            if ui.button(tr("Annulla", "Cancel")).clicked() {
                app.upscale.engines.confirm_remove = None;
            }
        } else if ui.add(egui::Button::new(RichText::new(tr("Rimuovi", "Remove")).weak()).frame(false)).clicked() {
            app.upscale.engines.confirm_remove = Some(component);
        }
    });
}

fn render_install(ui: &mut egui::Ui, app: &mut FfGuiApp, component: Component, busy: bool) {
    ui.add_space(4.0);
    if !component.supported() {
        widgets::callout(ui, WARN, tr("Non disponibile per questo tipo di computer.", "Not available for this kind of computer."));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let label = format!("{} ({})", tr("Installa", "Install"), megabytes(component.download_bytes()));
        if widgets::primary_button(ui, &label, !busy).clicked() {
            start_install(app);
        }
        if component == Component::NvidiaVsr {
            ui.label(
                RichText::new(tr("Si scarica dal sito di NVIDIA: installandolo accetti la sua licenza.",
                    "Downloaded from NVIDIA: by installing it you accept their license.",
                ))
                .weak(),
            );
            ui.hyperlink_to(tr("Leggi la licenza", "Read the license"), NVIDIA_LICENSE);
        } else {
            ui.label(RichText::new(tr("Gratuito e libero (licenza MIT).", "Free and open (MIT license).")).weak());
        }
    });
    egui::CollapsingHeader::new(tr("Installazione manuale", "Manual installation"))
        .id_salt(("engine_manual", component.id()))
        .default_open(app.upscale.expand)
        .show(ui, |ui| {
            let commands = manual_commands(component);
            widgets::hint(
                ui,
                if cfg!(windows) {
                    tr("Da incollare in PowerShell:", "Paste into PowerShell:")
                } else {
                    tr("Da incollare nel terminale:", "Paste into a terminal:")
                },
            );
            widgets::subtle_frame(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(commands.trim_end()).monospace().size(12.0)).wrap().selectable(true));
            });
            if ui.button(tr("📋 Copia", "📋 Copy")).clicked() {
                ui.ctx().copy_text(commands);
            }
        });
}

/// Avvia l'installazione del motore scelto.
pub fn start_install(app: &mut FfGuiApp) {
    let Some(component) = app.settings.upscale.engine.component() else {
        return;
    };
    let st = &mut app.upscale.engines;
    st.error = None;
    match components::install(component) {
        Ok((ctrl, rx)) => {
            st.installing = Some(Installing { component, ctrl, rx, percent: 0.0, step: String::new() });
        }
        Err(e) => st.error = Some((component, e)),
    }
}

/// Comandi equivalenti al pulsante «Installa», per chi preferisce farlo a mano.
fn manual_commands(component: Component) -> String {
    let dir = component.dir().display().to_string();
    let files = component.files();
    match (component, cfg!(windows)) {
        (Component::ArtCnn, false) => {
            let mut s = format!("mkdir -p \"{0}\" && cd \"{0}\"\n", dir);
            for f in files {
                s.push_str(&format!("curl -fLO {}\n", f.url));
            }
            s
        }
        (Component::ArtCnn, true) => {
            let mut s = format!("mkdir -Force \"{0}\"; cd \"{0}\"\n", dir);
            for f in files {
                s.push_str(&format!("curl.exe -fLO {}\n", f.url));
            }
            s
        }
        (Component::NvidiaVsr, false) => format!(
            "mkdir -p \"{0}\"\ncurl -fL -o /tmp/nvidia_vfx.zip {1}\nunzip -j -o /tmp/nvidia_vfx.zip 'nvvfx/libs/*' 'nvidia_vfx.libs/*' -d \"{0}\"\n",
            dir,
            files.first().map(|f| f.url).unwrap_or_default()
        ),
        (Component::NvidiaVsr, true) => format!(
            "mkdir -Force \"{0}\"\ncurl.exe -fL -o \"$env:TEMP\\nvidia_vfx.zip\" {1}\nExpand-Archive -Force \"$env:TEMP\\nvidia_vfx.zip\" \"$env:TEMP\\nvidia_vfx\"\ncopy \"$env:TEMP\\nvidia_vfx\\nvvfx\\libs\\*.dll\" \"{0}\"\n",
            dir,
            files.first().map(|f| f.url).unwrap_or_default()
        ),
    }
}

/// Requisiti del computer che mancano per il motore scelto.
fn requirements(app: &mut FfGuiApp, component: Component) -> Vec<String> {
    let mut out = Vec::new();
    match component {
        Component::NvidiaVsr => {
            if !app.upscale.engines.nvidia_driver() {
                out.push(tr("Non trovo il driver NVIDIA su questo computer: questo motore non può funzionare.", "No NVIDIA driver found on this computer: this engine cannot work.").to_string());
            }
        }
        Component::ArtCnn => {
            let ffmpeg = app.ffmpeg_bin();
            let known = app.upscale.engines.ffmpeg_ok.as_ref().filter(|(p, _)| *p == ffmpeg).map(|(_, ok)| *ok);
            match known {
                Some(true) => {}
                Some(false) => out.push(
                    tr("Il tuo ffmpeg non ha il filtro libplacebo, che serve ad ArtCNN: installa una versione completa di ffmpeg.",
                        "Your ffmpeg lacks the libplacebo filter that ArtCNN needs: install a full ffmpeg build.",
                    )
                    .to_string(),
                ),
                None if app.upscale.engines.ffmpeg_rx.is_none() => {
                    let (tx, rx) = std::sync::mpsc::channel();
                    app.upscale.engines.ffmpeg_rx = Some(rx);
                    std::thread::spawn(move || {
                        let ok = engines::ffmpeg_supports_artcnn(&ffmpeg);
                        let _ = tx.send((ffmpeg, ok));
                    });
                }
                None => {}
            }
        }
    }
    out
}

// ================================================================ opzioni ===

/// Riga di pulsanti a scelta singola.
fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, label, help) in options {
            let r = ui.selectable_label(*value == *v, *label);
            let r = if help.is_empty() { r } else { r.on_hover_text(*help) };
            if r.clicked() {
                *value = *v;
            }
        }
    });
}

/// Ingrandimento e qualità del motore scelto.
pub fn render_options(ui: &mut egui::Ui, app: &mut FfGuiApp, step: u32) {
    let enabled = !app.upscale.running;
    let source = app.upscale.video.as_ref().map(|v| (v.width, v.height, v.is_hdr()));
    widgets::card(ui, |ui| {
        widgets::step_title(ui, step, tr("Ingrandimento", "Upscaling"));
        ui.add_space(6.0);
        ui.add_enabled_ui(enabled, |ui| {
            let o = &mut app.settings.upscale;
            egui::Grid::new("engine_options").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
                widgets::grid_label(ui, tr("Dimensione", "Size"));
                ui.vertical(|ui| {
                    choice(ui, &mut o.scale, &[
                        (1, tr("1× · Rifinisci", "1× · Refine"), tr("Stessa risoluzione, immagine migliorata.", "Same resolution, improved image.")),
                        (2, "2×", ""),
                        (3, "3×", ""),
                        (4, "4×", ""),
                    ]);
                    if let Some((w, h, _)) = source {
                        widgets::hint(ui, &format!("{}×{}  ⏵  {}×{}", w, h, (w & !1) * o.scale, (h & !1) * o.scale));
                    }
                });
                ui.end_row();

                match o.engine {
                    UpscaleEngine::ArtCnn => {
                        widgets::grid_label(ui, tr("Rete", "Network"));
                        choice(ui, &mut o.artcnn_size, &[
                            (ArtCnnSize::Fast, tr("Veloce", "Fast"), tr("Consigliata: qualità quasi uguale, circa quattro volte più rapida.", "Recommended: almost the same quality, about four times faster.")),
                            (ArtCnnSize::Quality, tr("Accurata", "Accurate"), tr("La rete più grande: un filo più precisa, molto più lenta.", "The larger network: slightly more precise, much slower.")),
                        ]);
                        ui.end_row();
                        widgets::grid_label(ui, tr("Aspetto", "Look"));
                        ui.vertical(|ui| {
                            choice(ui, &mut o.artcnn_style, &[
                                (ArtCnnStyle::Sharp, tr("Nitido", "Sharp"), tr("Toglie il rumore e definisce i contorni.", "Removes noise and sharpens edges.")),
                                (ArtCnnStyle::Neutral, tr("Neutro", "Neutral"), tr("Ingrandisce senza cambiare l'aspetto.", "Upscales without changing the look.")),
                                (ArtCnnStyle::Soft, tr("Morbido", "Soft"), tr("Toglie il rumore e ammorbidisce.", "Removes noise and softens.")),
                            ]);
                            if o.scale == 1 {
                                widgets::hint(ui, tr("Dimezza l'immagine e la ricostruisce. Adatto ai video ingranditi male (4K finti); su un video già nitido può togliere dettagli fini.",
                                    "Halves the image and rebuilds it. Suitable for badly upscaled video (fake 4K); on already sharp video it can remove fine details."));
                            }
                        });
                        ui.end_row();
                    }
                    UpscaleEngine::Nvidia if o.scale == 1 => {
                        widgets::grid_label(ui, tr("Rifinitura", "Refine"));
                        ui.vertical(|ui| {
                            choice(ui, &mut o.nv_refine, &[
                                (NvRefine::Sharpen, tr("Nitidezza", "Sharpen"), ""),
                                (NvRefine::Clean, tr("Pulizia", "Clean"), ""),
                                (NvRefine::Both, tr("Pulizia + Nitidezza", "Clean + Sharpen"), ""),
                            ]);
                            widgets::hint(ui, match o.nv_refine {
                                NvRefine::Sharpen => tr("Per immagini morbide o 4K ricavati da video più piccoli. Oltre il 50% può rendere ruvidi i bordi e rinforzare il rumore.",
                                    "For soft images or 4K made from smaller videos. Over 50% can make edges rough and reinforce noise."),
                                NvRefine::Clean => tr("Per rumore e blocchi di compressione. Ammorbidisce un po'.",
                                    "For noise and compression blocks. Softens a bit."),
                                NvRefine::Both => tr("Prima toglie il rumore, poi definisce i bordi. Per video morbidi e rumorosi; impiega circa il doppio.",
                                    "First removes noise, then defines edges. For soft and noisy video; takes about twice as long."),
                            });
                        });
                        ui.end_row();
                        match o.nv_refine {
                            NvRefine::Sharpen => {
                                widgets::grid_label(ui, tr("Intensità", "Intensity"));
                                ui.add(egui::Slider::new(&mut o.nv_sharpen, 0..=100).suffix("%").text(tr("Nitidezza", "Sharpen")));
                                ui.end_row();
                            }
                            NvRefine::Clean => {
                                widgets::grid_label(ui, tr("Intensità", "Intensity"));
                                ui.add(egui::Slider::new(&mut o.nv_clean, 0..=100).suffix("%").text(tr("Pulizia", "Clean")));
                                ui.end_row();
                            }
                            NvRefine::Both => {
                                widgets::grid_label(ui, tr("Forza pulizia", "Clean strength"));
                                ui.add(egui::Slider::new(&mut o.nv_clean, 0..=100).suffix("%"));
                                ui.end_row();
                                widgets::grid_label(ui, tr("Forza nitidezza", "Sharpen strength"));
                                ui.add(egui::Slider::new(&mut o.nv_sharpen, 0..=100).suffix("%"));
                                ui.end_row();
                            }
                        }
                    }
                    UpscaleEngine::Nvidia => {
                        widgets::grid_label(ui, tr("Qualità", "Quality"));
                        ui.vertical(|ui| {
                            choice(ui, &mut o.nv_quality, &[
                                (NvQuality::Fast, tr("Veloce", "Fast"), ""),
                                (NvQuality::High, tr("Alta", "High"), ""),
                                (NvQuality::Ultra, tr("Massima", "Ultra"), ""),
                                (NvQuality::Clean, tr("Video pulito", "Clean video"), ""),
                            ]);
                            widgets::hint(ui, match o.nv_quality {
                                NvQuality::Fast => tr("Per schede meno potenti.", "For less powerful cards."),
                                NvQuality::High => tr("Consigliata: la più fedele all'originale nelle nostre prove.", "Recommended: closest to the original in our tests."),
                                NvQuality::Ultra => tr("Interviene di più: per video compressi male.", "Stronger: for badly compressed video."),
                                NvQuality::Clean => tr("Per sorgenti di ottima qualità: non cerca difetti da togliere.", "For high quality sources: does not look for artifacts."),
                            });
                        });
                        ui.end_row();
                    }
                    UpscaleEngine::Video2x => {}
                }
            });
        });
        if let (Some((_, _, true)), UpscaleEngine::Nvidia) = (source, app.settings.upscale.engine) {
            ui.add_space(4.0);
            widgets::callout(ui, WARN, tr("Video HDR: il modello NVIDIA è pensato per l'SDR. Per l'HDR è più adatto ArtCNN.", "HDR video: the NVIDIA model is made for SDR. ArtCNN suits HDR better."));
        }
    });
}

/// Nome breve dell'encoder scelto da "automatica".
fn codec_label(codec: &str) -> &'static str {
    match codec {
        "hevc_nvenc" => "H.265 · NVIDIA",
        "hevc_qsv" => "H.265 · Intel",
        "hevc_amf" => "H.265 · AMD",
        _ => "H.264 · CPU",
    }
}

/// `true` se l'encoder hardware si può usare. Il rilevamento completo dura
/// qualche secondo: nel frattempo, con un driver NVIDIA presente, l'H.265 della
/// scheda si dà per buono (c'è su tutte da anni).
fn encoder_available(app: &FfGuiApp, codec: &str) -> bool {
    app.settings.gpu_enabled
        && match &app.gpu_detection {
            Some(d) => d.is_encoder_available(codec),
            None => codec == "hevc_nvenc" && nvvsr::driver_present(),
        }
}

/// Encoder effettivo secondo le opzioni e le schede rilevate.
pub fn resolved_codec(app: &FfGuiApp) -> String {
    engines::resolve_codec(&app.settings.upscale.codec, |c| encoder_available(app, c))
}

/// La codifica automatica non sa ancora quale scheda c'è.
fn still_detecting(app: &FfGuiApp) -> bool {
    app.settings.gpu_enabled && app.is_detecting_gpu && !encoder_available(app, "hevc_nvenc")
}

/// Codifica del risultato per ArtCNN e NVIDIA.
pub fn render_encoder(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let codec = resolved_codec(app);
    let automatic = if still_detecting(app) {
        tr("rilevo la scheda…", "detecting GPU…")
    } else {
        codec_label(&engines::resolve_codec(AUTO_CODEC, |c| encoder_available(app, c)))
    };
    let auto_label = format!("{} ({})", tr("Automatica", "Automatic"), automatic);
    let notes = job(app).map(|j| j.notes()).unwrap_or_default();
    let o = &mut app.settings.upscale;
    egui::Grid::new("engine_encoder").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
        widgets::grid_label(ui, tr("Codifica", "Encoding"));
        let shown = if o.codec == AUTO_CODEC {
            auto_label.clone()
        } else {
            ENCODERS.iter().find(|(c, _)| *c == o.codec).map(|(_, d)| d.to_string()).unwrap_or_else(|| o.codec.clone())
        };
        egui::ComboBox::from_id_salt("engine_codec").selected_text(shown).width(280.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut o.codec, AUTO_CODEC.to_string(), &auto_label);
            for (c, d) in ENCODERS {
                ui.selectable_value(&mut o.codec, c.to_string(), *d);
            }
        });
        ui.end_row();

        widgets::grid_label(ui, tr("Qualità del file", "File quality"));
        ui.vertical(|ui| {
            choice(ui, &mut o.quality_tier, &[
                (Some(QualityTier::High), tr("Alta", "High"), ""),
                (Some(QualityTier::Medium), tr("Media", "Medium"), ""),
                (Some(QualityTier::Low), tr("Bassa", "Low"), ""),
                (None, tr("Manuale", "Manual"), ""),
            ]);
            if o.quality_tier.is_none() {
                let (min, max) = quality_range(&codec);
                ui.add(egui::Slider::new(&mut o.quality, min..=max).text("CRF/CQ"));
                widgets::hint(ui, tr("Più basso = qualità migliore e file più grande.", "Lower = better quality and bigger file."));
            }
        });
        ui.end_row();

        // Con la codifica automatica anche la velocità è automatica.
        let presets = encoder_presets(&o.codec);
        if !presets.is_empty() {
            widgets::grid_label(ui, tr("Velocità", "Speed"));
            let auto = format!("{} ({})", tr("Automatica", "Automatic"), engines::default_preset(&codec));
            egui::ComboBox::from_id_salt("engine_preset")
                .selected_text(if o.preset.is_empty() { auto.clone() } else { o.preset.clone() })
                .width(160.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut o.preset, String::new(), auto);
                    for p in presets {
                        ui.selectable_value(&mut o.preset, p.to_string(), *p);
                    }
                });
            ui.end_row();
        }

        widgets::grid_label(ui, tr("Conserva", "Keep"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut o.copy_audio, tr("Audio", "Audio"));
            ui.checkbox(&mut o.copy_subtitles, tr("Sottotitoli", "Subtitles"));
        });
        ui.end_row();
    });
    for n in notes {
        widgets::hint(ui, &format!("• {}", n));
    }
    egui::CollapsingHeader::new(tr("Avanzate", "Advanced")).id_salt("engine_advanced").show(ui, |ui| {
        ui.horizontal(|ui| {
            widgets::grid_label(ui, tr("Argomenti ffmpeg", "ffmpeg arguments"));
            ui.add(egui::TextEdit::singleline(&mut o.extra_args).desired_width(260.0).hint_text("-metadata title=\"…\""));
        });
    });
}

// ================================================================= lavoro ===

/// Lavoro descritto dalle impostazioni attuali (None finché manca il video).
pub fn job(app: &FfGuiApp) -> Option<EngineJob<'_>> {
    let st = &app.upscale;
    Some(EngineJob {
        ffmpeg: app.ffmpeg_bin(),
        input: st.input.clone()?,
        output: st.output_path.clone().or_else(|| super::upscale_panel::auto_output(app))?,
        probe: st.probe.as_ref()?,
        source: st.video.clone()?,
        options: app.settings.upscale.clone(),
        codec: resolved_codec(app),
    })
}

/// Motivi per cui non si può ancora avviare.
pub fn problems(app: &mut FfGuiApp, component: Component) -> Vec<String> {
    let mut out = engines::validate(&app.settings.upscale, &resolved_codec(app), app.upscale.video.as_ref());
    let st = &app.upscale;
    if st.input.is_some() && st.video.is_none() && st.source_error.is_none() {
        out.push(tr("Analizzo il video, un momento…", "Analysing the video, one moment…").to_string());
    }
    if !app.upscale.engines.installed(component) {
        out.push(format!("{} {}.", tr("Installa prima", "First install"), engine_name(component)));
    }
    // Partendo prima del rilevamento la codifica automatica userebbe la CPU.
    if app.settings.upscale.codec == AUTO_CODEC && still_detecting(app) {
        out.push(tr("Rilevo la scheda video, un momento…", "Detecting the GPU, one moment…").to_string());
    }
    if component == Component::NvidiaVsr && !app.upscale.engines.nvidia_driver() {
        out.push(tr("Manca il driver NVIDIA.", "NVIDIA driver missing.").to_string());
    }
    if component == Component::ArtCnn && app.upscale.engines.ffmpeg_ok.as_ref().is_some_and(|(p, ok)| !ok && *p == app.ffmpeg_bin()) {
        out.push(tr("ffmpeg non ha il filtro libplacebo.", "ffmpeg lacks the libplacebo filter.").to_string());
    }
    out
}

/// Avvia l'elaborazione con il motore scelto.
pub fn start(app: &FfGuiApp) -> Result<(ProcessController, Receiver<Event>), String> {
    let job = job(app).ok_or_else(|| tr("Scegli il video sorgente.", "Choose the source video.").to_string())?;
    let exe = std::env::current_exe().map_err(|e| trf!("percorso del programma: {}", "program path: {}", e))?;
    engines::start(&job, &exe)
}
