//! Pagina Converti: file in alto, obiettivi a tessere per chi inizia,
//! impostazioni complete a richiesta per chi sa cosa vuole, riepilogo e avvio.

use crate::app::{AppMode, FfGuiApp};
use crate::ui::{theme, widgets};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use ffgui_core::batch::{AudioQualityMode, QualityMode, QualityTier};
use ffgui_core::i18n::tr;
use ffgui_core::model::StreamKind;
use ffgui_core::trf;

/// Obiettivi proposti come tessere. Ognuno imposta codec, qualità e formato.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    SameQuality,
    Share,
    Web,
    Edit,
    AudioOnly,
    AudioSame,
    AudioSmall,
    AudioCompatible,
    AudioLossless,
    ImageWeb,
    ImagePhoto,
    ImageLossless,
    ImageModern,
}

impl Goal {
    fn title(self) -> &'static str {
        match self {
            Goal::SameQuality => tr("Stessa qualità", "Same quality"),
            Goal::Share => tr("Da condividere", "For sharing"),
            Goal::Web => tr("Per il web", "For the web"),
            Goal::Edit => tr("Per il montaggio", "For editing"),
            Goal::AudioOnly => tr("Solo l'audio", "Audio only"),
            Goal::AudioSame => tr("Stessa qualità", "Same quality"),
            Goal::AudioSmall => tr("Più piccolo", "Smaller"),
            Goal::AudioCompatible => tr("Va ovunque", "Works everywhere"),
            Goal::AudioLossless => tr("Senza perdita", "Lossless"),
            Goal::ImageWeb => tr("Per il web", "For the web"),
            Goal::ImagePhoto => tr("Foto JPEG", "JPEG photo"),
            Goal::ImageLossless => tr("Senza perdita", "Lossless"),
            Goal::ImageModern => tr("Più leggera", "Smaller"),
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Goal::SameQuality => tr("più leggero, HEVC", "smaller, HEVC"),
            Goal::Share => "WhatsApp, mail, MP4",
            Goal::Web => tr("YouTube, siti, MP4", "YouTube, websites, MP4"),
            Goal::Edit => tr("ProRes, file grandi", "ProRes, large files"),
            Goal::AudioOnly => tr("MP3 dalla traccia", "MP3 of the audio track"),
            Goal::AudioSame => "AAC in M4A",
            Goal::AudioSmall => tr("Opus, voce e musica", "Opus, voice and music"),
            Goal::AudioCompatible => "MP3",
            Goal::AudioLossless => "FLAC",
            Goal::ImageWeb => "WebP",
            Goal::ImagePhoto => tr("per ogni programma", "opens anywhere"),
            Goal::ImageLossless => "PNG",
            Goal::ImageModern => "AVIF",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Goal::SameQuality | Goal::AudioSame => "⭐",
            Goal::Share => "📱",
            Goal::Web | Goal::ImageWeb => "🌐",
            Goal::Edit => "🎬",
            Goal::AudioOnly | Goal::AudioCompatible => "🎵",
            Goal::AudioSmall | Goal::ImageModern => "⬇",
            Goal::AudioLossless | Goal::ImageLossless => "💿",
            Goal::ImagePhoto => "📷",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Goal::SameQuality => tr("Mantiene la qualità del file con un codec più efficiente (HEVC): stesso aspetto, meno spazio. Audio e sottotitoli copiati senza perdita.", "Keeps the file quality with a more efficient codec (HEVC): same look, less space. Audio and subtitles copied losslessly."),
            Goal::Share => tr("H.264 in MP4, si apre su qualsiasi telefono e computer. Riduce a 1080p i video più grandi.", "H.264 in MP4, opens on any phone or computer. Larger videos are reduced to 1080p."),
            Goal::Web => tr("H.264 di alta qualità in MP4, adatto al caricamento su YouTube o su un sito.", "High-quality H.264 in MP4, ready to upload to YouTube or a website."),
            Goal::Edit => tr("ProRes in MOV con audio non compresso: file grandi ma fluidi nei programmi di montaggio.", "ProRes in MOV with uncompressed audio: large files but smooth in editing apps."),
            Goal::AudioOnly => tr("Salva solo l'audio in MP3, con la qualità scelta in base al sorgente.", "Saves only the audio as MP3, with the quality chosen from the source."),
            Goal::AudioSame => tr("AAC con la qualità del sorgente: suona uguale e occupa meno.", "AAC with source quality: sounds the same and takes less space."),
            Goal::AudioSmall => tr("Opus: il formato più efficiente, ottimo per voce e podcast.", "Opus: the most efficient format, great for voice and podcasts."),
            Goal::AudioCompatible => tr("MP3: si apre su qualsiasi lettore, anche vecchio.", "MP3: opens on any player, even old ones."),
            Goal::AudioLossless => tr("FLAC: identico all'originale, compresso senza perdere nulla.", "FLAC: identical to the original, compressed without losing anything."),
            Goal::ImageWeb => tr("WebP: leggera e con trasparenza, perfetta per siti e chat.", "WebP: small and with transparency, perfect for websites and chats."),
            Goal::ImagePhoto => tr("JPEG: il formato universale per le foto.", "JPEG: the universal format for photos."),
            Goal::ImageLossless => tr("PNG: nessuna perdita di qualità, mantiene la trasparenza.", "PNG: no quality loss, keeps transparency."),
            Goal::ImageModern => tr("AVIF: la più leggera a parità di qualità, supportata dai browser moderni.", "AVIF: the smallest at the same quality, supported by modern browsers."),
        }
    }
}

/// Che tipo di file è aperto, per proporre gli obiettivi giusti.
fn source_kind(app: &FfGuiApp) -> Option<AppMode> {
    app.probe_result.as_ref().map(crate::app::kind_of_source)
}

fn goals_for(kind: AppMode) -> &'static [Goal] {
    match kind {
        AppMode::Audio => &[Goal::AudioSame, Goal::AudioSmall, Goal::AudioCompatible, Goal::AudioLossless],
        AppMode::Image => &[Goal::ImageWeb, Goal::ImagePhoto, Goal::ImageLossless, Goal::ImageModern],
        _ => &[Goal::SameQuality, Goal::Share, Goal::Web, Goal::Edit, Goal::AudioOnly],
    }
}

fn first_available<'a>(app: &FfGuiApp, ids: &[&'a str]) -> Option<&'a str> {
    ids.iter().copied().find(|id| app.catalog.is_available(id))
}

/// Encoder GPU equivalente se la GPU è attiva nelle impostazioni e rilevata.
fn maybe_gpu(app: &FfGuiApp, cpu_id: &str) -> String {
    if app.settings.gpu_enabled {
        if let Some(det) = app.gpu_detection.as_ref() {
            if let Some(gpu) = ffgui_core::backends::gpu::GpuBackend::pick_gpu_encoder(det, cpu_id, &app.settings.gpu_mode) {
                if app.catalog.is_available(&gpu) {
                    return gpu;
                }
            }
        }
    }
    cpu_id.to_string()
}

fn set_codec(app: &mut FfGuiApp, kinds: &[StreamKind], codec: &str) {
    let catalog = app.catalog.clone();
    for ctrl in app.stream_controls.iter_mut().filter(|c| c.enabled && kinds.contains(&c.kind)) {
        if codec == "copy" {
            ctrl.codec_id = "copy".into();
        } else {
            ctrl.change_codec(codec, &catalog);
        }
    }
}

fn set_ext(app: &mut FfGuiApp, ext: &str) {
    if let Some(out) = app.output_path.as_mut() {
        out.set_extension(ext);
    }
}

fn set_scale(app: &mut FfGuiApp, preset: &str) {
    for ctrl in app.stream_controls.iter_mut().filter(|c| c.kind == StreamKind::Video) {
        ctrl.scale_preset = preset.to_string();
    }
}

/// Applica un obiettivo: modalità, codec, qualità e contenitore.
pub fn apply_goal(app: &mut FfGuiApp, goal: Goal) {
    let src_height = app
        .probe_result
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.kind == StreamKind::Video).and_then(|s| s.height))
        .unwrap_or(0);
    let video_kinds = [StreamKind::Video];
    let audio_kinds = [StreamKind::Audio];
    match goal {
        Goal::SameQuality | Goal::Share | Goal::Web | Goal::Edit => {
            app.set_mode(AppMode::Video);
            let (cpu, quality, audio, ext) = match goal {
                Goal::SameQuality => (first_available(app, &["libx265", "libx264"]).unwrap_or("libx264"), QualityMode::auto_default(), "copy", "mkv"),
                Goal::Share => ("libx264", QualityMode::Preset(QualityTier::Medium), "aac", "mp4"),
                Goal::Web => ("libx264", QualityMode::Preset(QualityTier::High), "aac", "mp4"),
                _ => (first_available(app, &["prores_ks", "prores_aw", "dnxhr"]).unwrap_or("libx264"), QualityMode::auto_default(), "pcm_s16le", "mov"),
            };
            let codec = if goal == Goal::Edit { cpu.to_string() } else { maybe_gpu(app, cpu) };
            set_codec(app, &video_kinds, &codec);
            set_codec(app, &audio_kinds, audio);
            app.settings.video_quality = quality;
            app.settings.audio_quality = AudioQualityMode::Auto;
            set_scale(app, if goal == Goal::Share && src_height > 1080 { "1080p (altezza 1080)" } else { "Originale" });
            set_ext(app, ext);
        }
        Goal::AudioOnly | Goal::AudioSame | Goal::AudioSmall | Goal::AudioCompatible | Goal::AudioLossless => {
            app.set_mode(AppMode::Audio);
            let (codec, ext) = match goal {
                Goal::AudioSame => ("aac", "m4a"),
                Goal::AudioSmall => ("libopus", "opus"),
                Goal::AudioLossless => ("flac", "flac"),
                _ => ("libmp3lame", "mp3"),
            };
            set_codec(app, &audio_kinds, codec);
            app.settings.audio_quality = AudioQualityMode::Auto;
            set_ext(app, ext);
        }
        Goal::ImageWeb | Goal::ImagePhoto | Goal::ImageLossless | Goal::ImageModern => {
            app.set_mode(AppMode::Image);
            let (codec, ext) = match goal {
                Goal::ImageWeb => ("libwebp", "webp"),
                Goal::ImagePhoto => ("mjpeg", "jpg"),
                Goal::ImageLossless => ("png", "png"),
                _ => ("avif", "avif"),
            };
            if !app.catalog.is_available(codec) {
                app.set_toast(trf!("Il tuo ffmpeg non ha l'encoder {}", "Your ffmpeg does not have the {} encoder", codec));
                return;
            }
            set_codec(app, &[StreamKind::Video, StreamKind::Image], codec);
            set_ext(app, ext);
        }
    }
    app.goal = Some(goal);
    let _ = ffgui_core::storage::Storage::save_settings(&app.settings);
}

pub fn render(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    egui::ScrollArea::vertical()
        .id_salt("convert_page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(1180.0));
            if app.input_path.is_none() {
                render_empty(ui, app);
                if app.mode == AppMode::Subtitles {
                    ui.add_space(12.0);
                    widgets::card(ui, |ui| {
                        crate::ui::controls_panel::render_subtitles_controls(ui, app);
                    });
                }
                return;
            }
            render_file_header(ui, app);
            if app.probe_result.is_none() {
                return;
            }
            ui.add_space(18.0);
            render_goals(ui, app);
            ui.add_space(18.0);
            render_customize(ui, app);
            ui.add_space(18.0);
            render_summary(ui, app);
            ui.add_space(12.0);
        });
}

/// Nessun file: un'unica area grande da cliccare o su cui trascinare.
fn render_empty(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let h = (ui.available_height() - 40.0).clamp(260.0, 460.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let hot = ui.ctx().animate_bool_with_time(egui::Id::new("drop_hot"), resp.hovered() || hovering_files, 0.15);
    let acc = theme::accent(ui);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(18), theme::accent_soft(ui, (10.0 + 22.0 * hot) as u8));
    let stroke = Stroke::new(1.5, theme::hairline(ui).lerp_to_gamma(acc, 0.35 + 0.65 * hot));
    let r = rect.shrink(1.0);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], stroke, 8.0, 6.0));
    }
    let c = rect.center();
    painter.text(c - egui::vec2(0.0, 52.0), egui::Align2::CENTER_CENTER, "📂", egui::FontId::proportional(40.0), acc.gamma_multiply(0.8 + 0.2 * hot));
    painter.text(
        c,
        egui::Align2::CENTER_CENTER,
        tr("Trascina qui un video, un audio o un'immagine", "Drag a video, audio or image file here"),
        egui::FontId::new(21.0, egui::FontFamily::Name(theme::MEDIUM.into())),
        ui.visuals().text_color(),
    );
    painter.text(
        c + egui::vec2(0.0, 30.0),
        egui::Align2::CENTER_CENTER,
        tr("oppure fai clic per sceglierlo. Una cartella intera va nella pagina Batch.", "or click to choose one. Whole folders go in the Batch page."),
        egui::FontId::proportional(14.0),
        theme::muted(ui),
    );
    if resp.clicked() {
        if let Some(file) = rfd::FileDialog::new().pick_file() {
            app.open_file(file);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button(tr("💬 Sottotitoli per più video…", "💬 Subtitles for multiple videos…")).clicked() {
            app.set_mode(AppMode::Subtitles);
        }
    });
}

fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} kB", b / 1e3)
    }
}

fn human_duration(s: f64) -> String {
    let s = s.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Riga del file: nome, caratteristiche principali, tracce a richiesta.
fn render_file_header(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let name = app
        .input_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // Una foto non ha fotogrammi al secondo né durata (una GIF animata sì).
    let is_photo = source_kind(app) == Some(AppMode::Image)
        && !app.probe_result.as_ref().is_some_and(|p| p.streams.iter().any(ffgui_core::model::is_animated_source));
    let mut meta: Vec<String> = Vec::new();
    let mut tracks_n = 0;
    if let Some(p) = app.probe_result.as_ref() {
        tracks_n = p.streams.len();
        if let Some(v) = p.streams.iter().find(|s| s.kind == StreamKind::Video) {
            if let (Some(w), Some(h)) = (v.width, v.height) {
                meta.push(format!("{}×{}", w, h));
            }
            if let Some(c) = &v.codec_name {
                meta.push(c.to_uppercase());
            }
            if let Some(f) = v.fps.filter(|_| !is_photo) {
                meta.push(format!("{:.0} fps", f));
            }
        }
        if let Some(a) = p.streams.iter().find(|s| s.kind == StreamKind::Audio) {
            let ch = match a.channels {
                Some(1) => " mono".to_string(),
                Some(2) => " stereo".to_string(),
                Some(6) => " 5.1".to_string(),
                Some(8) => " 7.1".to_string(),
                Some(n) => format!(" {}ch", n),
                None => String::new(),
            };
            meta.push(format!("{}{}", a.codec_name.clone().unwrap_or_default().to_uppercase(), ch));
        }
        if let Some(d) = p.duration_s.filter(|_| !is_photo) {
            meta.push(human_duration(d));
        }
    }
    if let Some(size) = app.input_path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()) {
        meta.push(human_size(size));
    }

    widgets::card(ui, |ui| {
        ui.horizontal(|ui| {
            let icon = match source_kind(app) {
                Some(AppMode::Audio) => "🎵",
                Some(AppMode::Image) => "🖼",
                _ => "🎞",
            };
            let (r, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(12), theme::accent_soft(ui, 40));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(22.0), theme::accent(ui));
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(theme::medium(&name, 18.0));
                if app.is_probing {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(tr("Analisi del file…", "Analyzing file…")).weak());
                    });
                } else if let Some(err) = &app.probe_error {
                    ui.label(RichText::new(err).color(widgets::ERR));
                } else {
                    ui.label(RichText::new(meta.join("  ·  ")).weak());
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Cambia file", "Change file")).clicked() {
                    if let Some(file) = rfd::FileDialog::new().pick_file() {
                        app.open_file(file);
                        app.goal = None;
                    }
                }
                if tracks_n > 0 {
                    let lbl = if app.show_tracks { trf!("Tracce ({}) ⏶", "Tracks ({}) ⏶", tracks_n) } else { trf!("Tracce ({}) ⏷", "Tracks ({}) ⏷", tracks_n) };
                    if ui.add(egui::Button::new(lbl).selected(app.show_tracks)).on_hover_text(tr("Scegli quali tracce video, audio e sottotitoli tenere", "Choose which video, audio and subtitle tracks to keep")).clicked() {
                        app.show_tracks = !app.show_tracks;
                    }
                }
            });
        });
        let open = ui.ctx().animate_bool_with_time(egui::Id::new("tracks_open"), app.show_tracks, 0.18);
        if open > 0.0 {
            ui.add_space(10.0 * open);
            if open >= 1.0 {
                crate::ui::stream_panel::render_tracks(ui, app);
            } else {
                ui.allocate_space(egui::vec2(ui.available_width(), 60.0 * open));
            }
        }
    });
}

/// Tessere degli obiettivi + preset utente.
fn render_goals(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let Some(kind) = source_kind(app) else {
        return;
    };
    let goals = goals_for(kind);
    ui.horizontal(|ui| {
        widgets::section_title(ui, tr("Cosa vuoi ottenere", "What do you want?"));
        if app.goal.is_none() {
            ui.label(RichText::new(tr("scegli una tessera, oppure imposta tutto a mano in Personalizza", "choose a tile, or set everything by hand in Customize")).weak());
        }
    });
    ui.add_space(6.0);
    let gap = 10.0;
    let n = goals.len() as f32;
    let w = ((ui.available_width() - gap * (n - 1.0)) / n).max(130.0);
    let acc = theme::accent(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for g in goals {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 78.0), egui::Sense::click());
            let selected = app.goal == Some(*g);
            let sel = ui.ctx().animate_bool_with_time(egui::Id::new(("goal_sel", *g as u8)), selected, 0.18);
            let hov = ui.ctx().animate_bool_with_time(egui::Id::new(("goal_hov", *g as u8)), resp.hovered(), 0.12);
            let rect_draw = rect.translate(egui::vec2(0.0, -2.0 * hov));
            let base = theme::surface(ui);
            let fill = base.lerp_to_gamma(acc, 0.10 * sel + 0.03 * hov);
            let stroke = Stroke::new(1.0 + sel, theme::hairline(ui).lerp_to_gamma(acc, (0.25 * hov + sel).min(1.0)));
            ui.painter().rect(rect_draw, CornerRadius::same(14), fill, stroke, egui::StrokeKind::Inside);
            let p = rect_draw.left_top() + egui::vec2(14.0, 14.0);
            ui.painter().text(p, egui::Align2::LEFT_TOP, g.icon(), egui::FontId::proportional(16.0), if selected { acc } else { theme::muted(ui) });
            ui.painter().text(
                p + egui::vec2(26.0, -1.0),
                egui::Align2::LEFT_TOP,
                g.title(),
                egui::FontId::new(15.0, egui::FontFamily::Name(theme::MEDIUM.into())),
                ui.visuals().text_color(),
            );
            ui.painter().text(p + egui::vec2(0.0, 30.0), egui::Align2::LEFT_TOP, g.subtitle(), egui::FontId::proportional(13.0), theme::muted(ui));
            let resp = resp.on_hover_text(g.help()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                apply_goal(app, *g);
            }
        }
    });

    // Preset utente come etichette cliccabili
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tr("I miei preset", "My presets")).weak());
        let mut load = None;
        let mut delete = None;
        for (i, p) in app.user_presets.iter().enumerate() {
            let r = ui
                .add(egui::Button::new(&p.name).corner_radius(CornerRadius::same(14)))
                .on_hover_text(tr("Clic per applicarlo, clic destro per eliminarlo", "Click to apply it, right-click to delete it"));
            if r.clicked() {
                load = Some(i);
            }
            r.context_menu(|ui| {
                if ui.button(tr("🗑 Elimina", "🗑 Delete")).clicked() {
                    delete = Some(p.name.clone());
                    ui.close_menu();
                }
            });
        }
        if let Some(i) = load {
            crate::ui::queue_panel::load_preset(app, i);
            app.goal = None;
        }
        if let Some(n) = delete {
            crate::ui::queue_panel::delete_preset(app, &n);
        }
        if app.saving_preset {
            let r = ui.add(egui::TextEdit::singleline(&mut app.new_preset_name).hint_text(tr("Nome del preset", "Preset name")).desired_width(160.0));
            if !r.has_focus() && r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let name = app.new_preset_name.clone();
                crate::ui::queue_panel::save_preset(app, &name);
                app.saving_preset = false;
            } else {
                r.request_focus();
            }
            if ui.button(tr("Annulla", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                app.saving_preset = false;
                app.new_preset_name.clear();
            }
        } else if ui.add(egui::Button::new(RichText::new(tr("+ Salva le impostazioni come preset", "+ Save settings as preset")).weak()).frame(false)).clicked() {
            app.saving_preset = true;
        }
    });
}

/// Breve descrizione delle impostazioni attuali, mostrata a sezione chiusa.
fn settings_summary(app: &FfGuiApp) -> String {
    let mut parts: Vec<String> = Vec::new();
    let label = |id: &str| app.catalog.get_codec(id).map(|c| c.label.clone()).unwrap_or_else(|| if id == "copy" { tr("copia", "copy").into() } else { id.to_string() });
    let first = |k: StreamKind| app.stream_controls.iter().find(|c| c.enabled && c.kind == k);
    match app.mode {
        AppMode::Video => {
            if let Some(v) = first(StreamKind::Video) {
                parts.push(label(&v.codec_id));
                parts.push(match &app.settings.video_quality {
                    QualityMode::Auto(_) => tr("qualità Auto", "Auto quality").into(),
                    QualityMode::Preset(QualityTier::High) => tr("qualità alta", "high quality").into(),
                    QualityMode::Preset(QualityTier::Medium) => tr("qualità media", "medium quality").into(),
                    QualityMode::Preset(QualityTier::Low) => tr("qualità bassa", "low quality").into(),
                    _ => tr("parametri manuali", "manual settings").into(),
                });
                if v.scale_preset != "Originale" {
                    parts.push(ffgui_core::i18n::lookup(&v.scale_preset).to_string());
                }
            }
            if let Some(a) = first(StreamKind::Audio) {
                parts.push(format!("audio {}", label(&a.codec_id)));
            }
        }
        AppMode::Audio => {
            if let Some(a) = first(StreamKind::Audio) {
                parts.push(label(&a.codec_id));
            }
        }
        AppMode::Image => {
            if let Some(v) = app.stream_controls.iter().find(|c| c.enabled && matches!(c.kind, StreamKind::Video | StreamKind::Image)) {
                parts.push(label(&v.codec_id));
            }
        }
        AppMode::Subtitles => parts.push(tr("sottotitoli", "subtitles").into()),
    }
    if let Some(ext) = app.output_path.as_ref().and_then(|p| p.extension()) {
        parts.push(ext.to_string_lossy().to_uppercase());
    }
    parts.join("  ·  ")
}

/// Impostazioni complete, aperte a richiesta (lo stato resta salvato).
fn render_customize(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    widgets::card(ui, |ui| {
        let header = ui.horizontal(|ui| {
            let arrow = if app.settings.ui_customize_open { "⏷" } else { "⏵" };
            ui.label(RichText::new(arrow).weak());
            ui.label(theme::medium(tr("Personalizza", "Customize"), 15.5));
            ui.label(RichText::new(settings_summary(app)).weak());
        });
        let resp = ui.interact(header.response.rect, egui::Id::new("customize_hdr"), egui::Sense::click());
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Codec, qualità, risoluzione, tracce e opzioni avanzate", "Codec, quality, resolution, tracks and advanced options")).clicked() {
            app.settings.ui_customize_open = !app.settings.ui_customize_open;
            let _ = ffgui_core::storage::Storage::save_settings(&app.settings);
        }
        let open = ui.ctx().animate_bool_with_time(egui::Id::new("customize_open"), app.settings.ui_customize_open, 0.2);
        if open > 0.0 {
            ui.add_space(10.0 * open);
            if open >= 1.0 {
                let before = settings_summary(app);
                crate::ui::controls_panel::render(ui, app);
                if settings_summary(app) != before {
                    app.goal = None;
                }
            } else {
                ui.allocate_space(egui::vec2(ui.available_width(), 120.0 * open));
            }
        }
    });
}

/// Uscita, stima, problemi da risolvere e pulsanti d'avvio.
fn render_summary(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let review = crate::ui::preview_panel::review(app);
    for msg in &review.errors {
        widgets::callout(ui, widgets::ERR, msg);
        ui.add_space(4.0);
    }
    for msg in &review.alerts {
        widgets::callout(ui, widgets::WARN, msg);
        ui.add_space(4.0);
    }
    let has_errors = !review.errors.is_empty();

    egui::Frame::new()
        .fill(theme::surface(ui))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(18, 14))
        .stroke(Stroke::new(1.0, theme::hairline(ui).gamma_multiply(0.6)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            crate::ui::stream_panel::render_output(ui, app);
            for note in &review.notes {
                widgets::hint(ui, note);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if let Some(est) = crate::ui::preview_panel::size_estimate(app) {
                    let src = app.input_path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(tr("Dimensione stimata", "Estimated size")).small().weak());
                        ui.horizontal(|ui| {
                            ui.label(theme::medium(format!("~{}", est.total.format_short()), 17.0));
                            if src > 0 {
                                let pct = (est.total.bytes as f64 / src as f64 - 1.0) * 100.0;
                                let color = if pct <= 0.0 { widgets::OK } else { widgets::WARN };
                                ui.label(RichText::new(format!("{:+.0}%", pct)).color(color));
                            }
                        })
                        .response
                        .on_hover_text(est.format_compact());
                    });
                    ui.add_space(18.0);
                }
                ui.vertical(|ui| {
                    crate::ui::log_panel::render_status(ui, app);
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_start = app.input_path.is_some() && app.output_path.is_some() && !has_errors;
                    if app.is_running {
                        if widgets::danger_button(ui, tr("⏹ Interrompi", "⏹ Stop")).clicked() {
                            app.cancel_current_job();
                        }
                    } else {
                        if widgets::primary_button(ui, tr("▶  Converti", "▶  Convert"), can_start).clicked() {
                            app.start_current_job();
                            app.dock_tab = crate::app::DockTab::Log;
                        }
                        if ui.add_enabled(can_start, egui::Button::new(tr("Accoda", "Add to queue")).min_size(egui::vec2(0.0, 38.0))).on_hover_text(tr("Aggiungi alla coda e prepara altre conversioni", "Add to queue and prepare other conversions")).clicked() {
                            crate::ui::queue_panel::enqueue_current(app);
                        }
                        if ui
                            .add_enabled(can_start, egui::Button::new(tr("⏱ Prova 10 s", "⏱ Test 10 s")).min_size(egui::vec2(0.0, 38.0)))
                            .on_hover_text(tr("Converte solo 10 secondi per controllare qualità e velocità", "Converts only 10 seconds to check quality and speed"))
                            .clicked()
                        {
                            app.start_sample_test_job(10.0);
                        }
                    }
                });
            });
            if !app.is_running {
                ui.add_space(6.0);
                crate::ui::compare_view::render_buttons(ui, app);
            }
        });
    let _ = Color32::TRANSPARENT;
}
