use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::i18n::tr;
use ffgui_core::storage::Storage;

use super::i18n::{Lang, LANGUAGES};
use super::theme::THEMES;
use super::widgets;

/// Etichetta visibile del tema con il dato id.
fn theme_label(id: &str) -> &'static str {
    THEMES
        .iter()
        .find(|(tid, _)| *tid == id)
        .map(|(_, label)| ffgui_core::i18n::lookup(label))
        .unwrap_or("🎨 Studio")
}

/// Sezioni della finestra impostazioni (navigazione a sinistra).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Appearance,
    General,
    Gpu,
    Queue,
    Upscaling,
}

/// Apre la finestra sulla sezione GPU (per gli screenshot di prova).
pub fn open_gpu_page(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings_page"), Page::Gpu));
}

pub fn render(ctx: &egui::Context, app: &mut FfGuiApp) {
    if !app.show_settings_window {
        return;
    }

    let mut is_open = app.show_settings_window;
    let mut settings_modified = false;
    let page_id = egui::Id::new("settings_page");
    let mut page: Page = ctx.data(|d| d.get_temp(page_id)).unwrap_or_default();

    egui::Window::new(app.t("settings.title"))
        .open(&mut is_open)
        .resizable(true)
        .collapsible(false)
        .default_size([760.0, 520.0])
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .max_height(ctx.screen_rect().height() * 0.85)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                // ---- navigazione
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    let pages = [
                        (Page::Appearance, tr("🎨 Aspetto", "🎨 Appearance")),
                        (Page::General, tr("📂 Generali e percorsi", "📂 General & paths")),
                        (Page::Gpu, "⚡ GPU"),
                        (Page::Queue, tr("📋 Coda", "📋 Queue")),
                        (Page::Upscaling, "✨ Upscaling"),
                    ];
                    for (p, label) in pages {
                        if widgets::list_item(ui, page == p, label, 190.0).clicked() {
                            page = p;
                        }
                    }
                    ui.add_space(16.0);
                    if widgets::primary_button(ui, app.t("settings.close"), true).clicked() {
                        app.show_settings_window = false;
                    }
                });
                ui.separator();

                // ---- contenuto
                // Colonna verticale: senza, il contenuto erediterebbe il
                // layout orizzontale della riga.
                ui.vertical(|ui| egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let modified = &mut settings_modified;
                        match page {
                            Page::Appearance => {
                                widgets::section_title(ui, app.t("settings.appearance"));
                                ui.add_space(6.0);
                                {
                                    ui.horizontal(|ui| {
                                        ui.label(app.t("settings.language"));
                                        let mut sel = app.settings.ui_language.clone();
                                        egui::ComboBox::from_id_salt("settings_ui_language_select")
                                            .selected_text(Lang::from_setting(&sel).label())
                                            .show_ui(ui, |ui| {
                                                for (id, label) in LANGUAGES {
                                                    if ui
                                                        .selectable_value(
                                                            &mut sel,
                                                            (*id).to_string(),
                                                            *label,
                                                        )
                                                        .clicked()
                                                    {
                                                        app.settings.ui_language = sel.clone();
                                                        ffgui_core::i18n::set_english(Lang::from_setting(&sel) == Lang::En);
                                                        *modified = true;
                                                    }
                                                }
                                            });
                                    });

                                    ui.horizontal(|ui| {
                                        ui.label(app.t("settings.theme"));
                                        egui::ComboBox::from_id_salt("settings_theme_select")
                                            .selected_text(theme_label(&app.settings.theme))
                                            .show_ui(ui, |ui| {
                                                for (id, label) in THEMES {
                                                    if ui
                                                        .selectable_value(
                                                            &mut app.settings.theme,
                                                            (*id).to_string(),
                                                            ffgui_core::i18n::lookup(label),
                                                        )
                                                        .clicked()
                                                    {
                                                        // Applicazione immediata: anteprima dal vivo
                                                        super::theme::apply_theme(ui.ctx(), id);
                                                        *modified = true;
                                                    }
                                                }
                                            });
                                    });
                                }
                            }
                            Page::General => {
                                widgets::section_title(ui, app.t("settings.general"));
                                ui.add_space(6.0);
                                // Default Output Directory
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.output_dir"));
                                    if ui.button(app.t("settings.browse")).clicked() {
                                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                            app.settings.default_output_dir = Some(dir);
                                            *modified = true;
                                        }
                                    }
                                    if let Some(ref dir) = app.settings.default_output_dir {
                                        ui.label(
                                            RichText::new(dir.to_string_lossy().to_string())
                                                .monospace(),
                                        );
                                        if ui.small_button("✖").clicked() {
                                            app.settings.default_output_dir = None;
                                            *modified = true;
                                        }
                                    } else {
                                        ui.small(app.t("settings.output_dir_hint"));
                                    }
                                });

                                // Custom ffmpeg binary
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.ffmpeg_path"));
                                    if ui.button(app.t("settings.browse")).clicked() {
                                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                                            app.use_ffmpeg_at(file);
                                        }
                                    }
                                    if let Some(ref f) = app.settings.ffmpeg_path {
                                        ui.label(
                                            RichText::new(f.to_string_lossy().to_string())
                                                .monospace(),
                                        );
                                        if ui.small_button("✖").clicked() {
                                            app.settings.ffmpeg_path = None;
                                            app.check_ffmpeg();
                                            *modified = true;
                                        }
                                    } else {
                                        ui.small(app.t("settings.ffmpeg_hint"));
                                    }
                                });

                                // Custom ffprobe binary
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.ffprobe_path"));
                                    if ui.button(app.t("settings.browse")).clicked() {
                                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                                            app.settings.ffprobe_path = Some(file);
                                            app.check_ffmpeg();
                                            *modified = true;
                                        }
                                    }
                                    if let Some(ref f) = app.settings.ffprobe_path {
                                        ui.label(
                                            RichText::new(f.to_string_lossy().to_string())
                                                .monospace(),
                                        );
                                        if ui.small_button("✖").clicked() {
                                            app.settings.ffprobe_path = None;
                                            app.check_ffmpeg();
                                            *modified = true;
                                        }
                                    } else {
                                        ui.small(app.t("settings.ffprobe_hint"));
                                    }
                                });

                                // Log level control
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.log_level"));
                                    egui::ComboBox::from_id_salt("settings_log_level_select")
                                        .selected_text(&app.settings.log_level)
                                        .show_ui(ui, |ui| {
                                            let label = app.t("settings.log_info");
                                            if ui
                                                .selectable_value(
                                                    &mut app.settings.log_level,
                                                    "info".to_string(),
                                                    label,
                                                )
                                                .clicked()
                                            {
                                                *modified = true;
                                            }
                                            if ui
                                                .selectable_value(
                                                    &mut app.settings.log_level,
                                                    "warning".to_string(),
                                                    "Warning",
                                                )
                                                .clicked()
                                            {
                                                *modified = true;
                                            }
                                            if ui
                                                .selectable_value(
                                                    &mut app.settings.log_level,
                                                    "error".to_string(),
                                                    "Error",
                                                )
                                                .clicked()
                                            {
                                                *modified = true;
                                            }
                                            if ui
                                                .selectable_value(
                                                    &mut app.settings.log_level,
                                                    "debug".to_string(),
                                                    "Debug",
                                                )
                                                .clicked()
                                            {
                                                *modified = true;
                                            }
                                        });
                                });

                                // Whisper preferred model
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.whisper_model"));
                                    egui::ComboBox::from_id_salt("settings_whisper_model_select")
                                        .selected_text(&app.settings.preferred_whisper_model)
                                        .show_ui(ui, |ui| {
                                            for m in
                                                &["tiny", "base", "small", "medium", "large-v3"]
                                            {
                                                if ui
                                                    .selectable_value(
                                                        &mut app.settings.preferred_whisper_model,
                                                        m.to_string(),
                                                        *m,
                                                    )
                                                    .clicked()
                                                {
                                                    app.subtitle_options.model = m.to_string();
                                                    *modified = true;
                                                }
                                            }
                                        });
                                });
                            }
                            Page::Gpu => {
                                widgets::section_title(ui, app.t("settings.gpu_section"));
                                ui.add_space(6.0);
                                // GPU toggle
                                let gpu_toggle_label =
                                    RichText::new(app.t("settings.gpu_toggle")).strong();
                                if ui
                                    .checkbox(&mut app.settings.gpu_enabled, gpu_toggle_label)
                                    .changed()
                                {
                                    *modified = true;
                                }

                                if app.settings.gpu_enabled {
                                    ui.horizontal(|ui| {
                                        ui.label(app.t("settings.encoder_priority"));
                                        let label = app.t("settings.gpu_auto");
                                        if ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "auto".to_string(),
                                                label,
                                            )
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                        if (app.offers_gpu("nvenc") || app.settings.gpu_mode == "cuda") && ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "cuda".to_string(),
                                                "CUDA / NVENC (NVIDIA)",
                                            )
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                        if (app.offers_gpu("qsv") || app.settings.gpu_mode == "qsv") && ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "qsv".to_string(),
                                                "QuickSync (Intel)",
                                            )
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                        if (app.offers_gpu("amf") || app.settings.gpu_mode == "amf") && ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "amf".to_string(),
                                                "AMF (AMD)",
                                            )
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                        if (app.offers_gpu("vaapi") || app.settings.gpu_mode == "vaapi") && ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "vaapi".to_string(),
                                                "VAAPI (Linux)",
                                            )
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                        if (app.offers_gpu("vulkan") || app.settings.gpu_mode == "vulkan") && ui
                                            .selectable_value(
                                                &mut app.settings.gpu_mode,
                                                "vulkan".to_string(),
                                                tr("Vulkan (tutte)", "Vulkan (all)"),
                                            )
                                            .on_hover_text(tr("Vulkan Video: funziona con NVIDIA, AMD e Intel con driver recenti", "Vulkan Video: works with NVIDIA, AMD and Intel with recent drivers"))
                                            .clicked()
                                        {
                                            *modified = true;
                                        }
                                    });

                                    if ui
                                        .checkbox(
                                            &mut app.settings.show_all_gpu_codecs,
                                            tr("Mostra anche i codec per altre schede video", "Also show codecs for other GPUs"),
                                        )
                                        .on_hover_text(tr(
                                            "Di norma si vedono solo quelli che funzionano su questo computer",
                                            "Normally only the ones that work on this computer are listed",
                                        ))
                                        .changed()
                                    {
                                        app.update_codec_lists();
                                        *modified = true;
                                    }

                                    // VAAPI custom device
                                    if app.offers_gpu("vaapi") { ui.horizontal(|ui| {
                                        ui.label(app.t("settings.vaapi_device"));
                                        let mut dev_str =
                                            app.settings.vaapi_device.clone().unwrap_or_else(
                                                || "/dev/dri/renderD128".to_string(),
                                            );
                                        if ui.text_edit_singleline(&mut dev_str).changed() {
                                            app.settings.vaapi_device = Some(dev_str);
                                            *modified = true;
                                        }
                                    }); }

                                    // Hardware Decoding (-hwaccel)
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(app.t("settings.hwaccel")).strong());
                                        egui::ComboBox::from_id_salt("hwaccel_decode_select")
                                            .selected_text(
                                                match app.settings.hwaccel_decode.as_str() {
                                                    "auto" => app.t("settings.hwaccel_auto"),
                                                    "cuda" => "CUDA / NVDEC (NVIDIA)",
                                                    "vaapi" => "VAAPI (Linux Intel/AMD)",
                                                    "qsv" => "Intel QuickSync (QSV)",
                                                    "disabled" | "none" => {
                                                        app.t("settings.hwaccel_disabled")
                                                    }
                                                    other => other,
                                                },
                                            )
                                            .show_ui(ui, |ui| {
                                                let label = app.t("settings.hwaccel_auto");
                                                if ui
                                                    .selectable_value(
                                                        &mut app.settings.hwaccel_decode,
                                                        "auto".to_string(),
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    *modified = true;
                                                }
                                                if (app.offers_gpu("nvenc") || app.settings.hwaccel_decode == "cuda") && ui
                                                    .selectable_value(
                                                        &mut app.settings.hwaccel_decode,
                                                        "cuda".to_string(),
                                                        "CUDA / NVDEC (NVIDIA)",
                                                    )
                                                    .clicked()
                                                {
                                                    *modified = true;
                                                }
                                                if (app.offers_gpu("vaapi") || app.settings.hwaccel_decode == "vaapi") && ui
                                                    .selectable_value(
                                                        &mut app.settings.hwaccel_decode,
                                                        "vaapi".to_string(),
                                                        "VAAPI (Linux Intel/AMD)",
                                                    )
                                                    .clicked()
                                                {
                                                    *modified = true;
                                                }
                                                if (app.offers_gpu("qsv") || app.settings.hwaccel_decode == "qsv") && ui
                                                    .selectable_value(
                                                        &mut app.settings.hwaccel_decode,
                                                        "qsv".to_string(),
                                                        "Intel QuickSync (QSV)",
                                                    )
                                                    .clicked()
                                                {
                                                    *modified = true;
                                                }
                                                let label = app.t("settings.hwaccel_disabled");
                                                if ui
                                                    .selectable_value(
                                                        &mut app.settings.hwaccel_decode,
                                                        "disabled".to_string(),
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    *modified = true;
                                                }
                                            });
                                    });
                                    widgets::hint(ui, app.t("settings.hwaccel_note"));

                                    ui.add_space(4.0);

                                    // Status of detection
                                    if app.is_detecting_gpu {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label(app.t("settings.detecting"));
                                        });
                                    } else if let Some(ref det) = app.gpu_detection {
                                        ui.label(
                                            RichText::new(app.t("settings.detection_title"))
                                                .strong(),
                                        );
                                        for enc in det.encoders.iter().filter(|e| e.is_available || app.settings.show_all_gpu_codecs) {
                                            let (badge, color) = if enc.is_available {
                                                (app.t("settings.ok"), widgets::OK)
                                            } else {
                                                (app.t("settings.unavailable"), Color32::GRAY)
                                            };
                                            ui.horizontal(|ui| {
                                                ui.colored_label(color, badge);
                                                ui.label(&enc.label);
                                            });
                                        }
                                    }
                                }
                            }
                            Page::Queue => {
                                widgets::section_title(ui, app.t("settings.queue_section"));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.parallel_jobs"));
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut app.settings.parallel_jobs,
                                                1..=8,
                                            )
                                            .text(tr("processi", "processes")),
                                        )
                                        .changed()
                                    {
                                        *modified = true;
                                    }
                                });
                                widgets::hint(ui, app.t("settings.parallel_hint"));

                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.max_gpu_sessions"));
                                    if ui
                                        .add(
                                            egui::Slider::new(
                                                &mut app.settings.max_gpu_sessions,
                                                1..=4,
                                            )
                                            .text(tr("sessioni GPU", "GPU sessions")),
                                        )
                                        .changed()
                                    {
                                        *modified = true;
                                    }
                                });
                                widgets::hint(ui, app.t("settings.sessions_hint"));

                                ui.add_space(4.0);
                                let cpu_fallback_label =
                                    RichText::new(app.t("settings.cpu_fallback")).strong();
                                if ui
                                    .checkbox(
                                        &mut app.settings.auto_cpu_fallback,
                                        cpu_fallback_label,
                                    )
                                    .changed()
                                {
                                    *modified = true;
                                }
                                widgets::hint(ui, app.t("settings.fallback_hint"));
                            }
                            Page::Upscaling => {
                                widgets::section_title(ui, app.t("settings.upscaling"));
                                ui.add_space(6.0);
                                widgets::hint(ui, app.t("settings.upscaling_optional_hint"));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(app.t("settings.video2x_binary"));
                                    let label = app
                                        .settings
                                        .video2x_path
                                        .as_ref()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_else(|| {
                                            app.t("upscale.v2x.path_default").to_string()
                                        });
                                    ui.label(RichText::new(label).monospace());
                                    if ui.button(app.t("settings.browse")).clicked() {
                                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                                            app.settings.video2x_path = Some(file);
                                            *modified = true;
                                        }
                                    }
                                    if app.settings.video2x_path.is_some()
                                        && ui.small_button("✖").clicked()
                                    {
                                        app.settings.video2x_path = None;
                                        *modified = true;
                                    }
                                });
                                widgets::hint(ui, app.t("settings.upscaling_panel_hint"));
                            }
                        }
                    }));
            });
        });

    ctx.data_mut(|d| d.insert_temp(page_id, page));

    // Ogni modifica è salvata subito: niente pulsante "Salva" da ricordare.
    if settings_modified || (app.show_settings_window && !is_open) || !app.show_settings_window {
        if let Err(e) = Storage::save_settings(&app.settings) {
            app.set_toast(format!("{} {}", app.t("toast.save_error"), e));
        }
    }
    if !app.show_settings_window {
        is_open = false;
    }
    app.show_settings_window = is_open;
}
