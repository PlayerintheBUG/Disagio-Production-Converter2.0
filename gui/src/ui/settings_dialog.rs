use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::storage::Storage;

use super::i18n::{LANGUAGES, Lang};
use super::theme::THEMES;

/// Etichetta visibile del tema con il dato id.
fn theme_label(id: &str) -> &'static str {
    THEMES
        .iter()
        .find(|(tid, _)| *tid == id)
        .map(|(_, label)| *label)
        .unwrap_or("🌙 Dark")
}

pub fn render(ctx: &egui::Context, app: &mut FfGuiApp) {
    if !app.show_settings_window {
        return;
    }

    let mut is_open = app.show_settings_window;
    let mut settings_modified = false;

    egui::Window::new(app.t("settings.title"))
        .open(&mut is_open)
        .resizable(true)
        .default_size([580.0, 520.0])
        .max_height(ctx.screen_rect().height() * 0.85)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical(|ui| {
                    // ---- Aspetto & Lingua ----
                    ui.heading(app.t("settings.appearance"));
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.language"));
                        let mut sel = app.settings.ui_language.clone();
                        egui::ComboBox::from_id_salt("settings_ui_language_select")
                            .selected_text(Lang::from_setting(&sel).label())
                            .show_ui(ui, |ui| {
                                for (id, label) in LANGUAGES {
                                    if ui
                                        .selectable_value(&mut sel, (*id).to_string(), *label)
                                        .clicked()
                                    {
                                        app.settings.ui_language = sel.clone();
                                        settings_modified = true;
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
                                            *label,
                                        )
                                        .clicked()
                                    {
                                        // Applicazione immediata: anteprima dal vivo
                                        super::theme::apply_theme(ui.ctx(), id);
                                        settings_modified = true;
                                    }
                                }
                            });
                    });

                    // ---- Upscaling (opzionale) ----
                    ui.add_space(8.0);
                    ui.separator();
                    ui.heading(app.t("settings.upscaling"));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(app.t("settings.upscaling_optional_hint")).small().weak(),
                    );
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.upscaler_engine"));
                        // Cambiare motore mentre una sessione è attiva nasconderebbe
                        // i controlli di stop: meglio disabilitare la scelta.
                        let busy = app.veyra.session_alive || app.veyra.v2x_running;
                        let is_v2x = app.settings.upscaler_engine == "video2x";
                        if ui
                            .add_enabled(!busy, egui::RadioButton::new(!is_v2x, app.t("upscale.engine.veyra")))
                            .clicked()
                        {
                            app.settings.upscaler_engine = "veyra".into();
                            settings_modified = true;
                        }
                        if ui
                            .add_enabled(!busy, egui::RadioButton::new(is_v2x, app.t("upscale.engine.video2x")))
                            .clicked()
                        {
                            app.settings.upscaler_engine = "video2x".into();
                            settings_modified = true;
                        }
                        if busy {
                            ui.label(RichText::new(app.t("upscale.busy_hint")).small().weak());
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.video2x_binary"));
                        let label = app
                            .settings
                            .video2x_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "video2x (nel PATH)".into());
                        ui.label(RichText::new(label).small());
                        if ui.button("Sfoglia…").clicked() {
                            if let Some(file) = rfd::FileDialog::new().pick_file() {
                                app.settings.video2x_path = Some(file);
                                settings_modified = true;
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.heading(app.t("settings.general"));
                    ui.add_space(4.0);

                    // Default Output Directory
                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.output_dir"));
                        if ui.button(app.t("settings.browse")).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                app.settings.default_output_dir = Some(dir);
                                settings_modified = true;
                            }
                        }
                        if let Some(ref dir) = app.settings.default_output_dir {
                            ui.label(RichText::new(dir.to_string_lossy().to_string()).monospace());
                            if ui.small_button("✕").clicked() {
                                app.settings.default_output_dir = None;
                                settings_modified = true;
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
                                app.settings.ffmpeg_path = Some(file);
                                settings_modified = true;
                            }
                        }
                        if let Some(ref f) = app.settings.ffmpeg_path {
                            ui.label(RichText::new(f.to_string_lossy().to_string()).monospace());
                            if ui.small_button("✕").clicked() {
                                app.settings.ffmpeg_path = None;
                                settings_modified = true;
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
                                settings_modified = true;
                            }
                        }
                        if let Some(ref f) = app.settings.ffprobe_path {
                            ui.label(RichText::new(f.to_string_lossy().to_string()).monospace());
                            if ui.small_button("✕").clicked() {
                                app.settings.ffprobe_path = None;
                                settings_modified = true;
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
                                if ui.selectable_value(&mut app.settings.log_level, "info".to_string(), label).clicked() {
                                    settings_modified = true;
                                }
                                if ui.selectable_value(&mut app.settings.log_level, "warning".to_string(), "Warning").clicked() {
                                    settings_modified = true;
                                }
                                if ui.selectable_value(&mut app.settings.log_level, "error".to_string(), "Error").clicked() {
                                    settings_modified = true;
                                }
                                if ui.selectable_value(&mut app.settings.log_level, "debug".to_string(), "Debug").clicked() {
                                    settings_modified = true;
                                }
                            });
                    });

                    // Whisper preferred model
                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.whisper_model"));
                        egui::ComboBox::from_id_salt("settings_whisper_model_select")
                            .selected_text(&app.settings.preferred_whisper_model)
                            .show_ui(ui, |ui| {
                                for m in &["tiny", "base", "small", "medium", "large-v3"] {
                                    if ui.selectable_value(&mut app.settings.preferred_whisper_model, m.to_string(), *m).clicked() {
                                        settings_modified = true;
                                    }
                                }
                            });
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.heading(app.t("settings.gpu_section"));
                    ui.add_space(4.0);

                    // GPU toggle
                    let gpu_toggle_label = RichText::new(app.t("settings.gpu_toggle")).strong();
                    if ui.checkbox(&mut app.settings.gpu_enabled, gpu_toggle_label).changed() {
                        settings_modified = true;
                    }

                    if app.settings.gpu_enabled {
                        ui.horizontal(|ui| {
                            ui.label(app.t("settings.encoder_priority"));
                            let label = app.t("settings.gpu_auto");
                            if ui.selectable_value(&mut app.settings.gpu_mode, "auto".to_string(), label).clicked() { settings_modified = true; }
                            if ui.selectable_value(&mut app.settings.gpu_mode, "cuda".to_string(), "CUDA / NVENC (NVIDIA)").clicked() { settings_modified = true; }
                            if ui.selectable_value(&mut app.settings.gpu_mode, "qsv".to_string(), "QuickSync (Intel)").clicked() { settings_modified = true; }
                            if ui.selectable_value(&mut app.settings.gpu_mode, "amf".to_string(), "AMF (AMD)").clicked() { settings_modified = true; }
                            if ui.selectable_value(&mut app.settings.gpu_mode, "vaapi".to_string(), "VAAPI (Linux)").clicked() { settings_modified = true; }
                        });

                        // VAAPI custom device
                        ui.horizontal(|ui| {
                            ui.label(app.t("settings.vaapi_device"));
                            let mut dev_str = app.settings.vaapi_device.clone().unwrap_or_else(|| "/dev/dri/renderD128".to_string());
                            if ui.text_edit_singleline(&mut dev_str).changed() {
                                app.settings.vaapi_device = Some(dev_str);
                                settings_modified = true;
                            }
                        });

                        // Hardware Decoding (-hwaccel)
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(app.t("settings.hwaccel")).strong());
                            egui::ComboBox::from_id_salt("hwaccel_decode_select")
                                .selected_text(match app.settings.hwaccel_decode.as_str() {
                                    "auto" => app.t("settings.hwaccel_auto"),
                                    "cuda" => "CUDA / NVDEC (NVIDIA)",
                                    "vaapi" => "VAAPI (Linux Intel/AMD)",
                                    "qsv" => "Intel QuickSync (QSV)",
                                    "disabled" | "none" => app.t("settings.hwaccel_disabled"),
                                    other => other,
                                })
                                .show_ui(ui, |ui| {
                                    let label = app.t("settings.hwaccel_auto");
                                    if ui.selectable_value(&mut app.settings.hwaccel_decode, "auto".to_string(), label).clicked() { settings_modified = true; }
                                    if ui.selectable_value(&mut app.settings.hwaccel_decode, "cuda".to_string(), "CUDA / NVDEC (NVIDIA)").clicked() { settings_modified = true; }
                                    if ui.selectable_value(&mut app.settings.hwaccel_decode, "vaapi".to_string(), "VAAPI (Linux Intel/AMD)").clicked() { settings_modified = true; }
                                    if ui.selectable_value(&mut app.settings.hwaccel_decode, "qsv".to_string(), "Intel QuickSync (QSV)").clicked() { settings_modified = true; }
                                    let label = app.t("settings.hwaccel_disabled");
                                    if ui.selectable_value(&mut app.settings.hwaccel_decode, "disabled".to_string(), label).clicked() { settings_modified = true; }
                                });
                        });
                        ui.small(RichText::new(app.t("settings.hwaccel_note")).color(Color32::from_rgb(170, 170, 170)));

                        ui.add_space(4.0);

                        // Status of detection
                        if app.is_detecting_gpu {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.colored_label(Color32::from_rgb(100, 200, 255), app.t("settings.detecting"));
                            });
                        } else if let Some(ref det) = app.gpu_detection {
                            ui.label(RichText::new(app.t("settings.detection_title")).strong());
                            for enc in &det.encoders {
                                let (badge, color) = if enc.is_available {
                                    (app.t("settings.ok"), Color32::GREEN)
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

                    ui.add_space(8.0);
                    ui.separator();
                    ui.heading(app.t("settings.queue_section"));
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.parallel_jobs"));
                        if ui.add(egui::Slider::new(&mut app.settings.parallel_jobs, 1..=8).text("processi")).changed() {
                            settings_modified = true;
                        }
                    });
                    ui.small(RichText::new(app.t("settings.parallel_hint")).color(Color32::from_rgb(170, 170, 170)));

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(app.t("settings.max_gpu_sessions"));
                        if ui.add(egui::Slider::new(&mut app.settings.max_gpu_sessions, 1..=4).text("sessioni GPU")).changed() {
                            settings_modified = true;
                        }
                    });
                    ui.small(RichText::new(app.t("settings.sessions_hint")).color(Color32::from_rgb(170, 170, 170)));

                    ui.add_space(4.0);
                    let cpu_fallback_label = RichText::new(app.t("settings.cpu_fallback")).strong();
                    if ui.checkbox(&mut app.settings.auto_cpu_fallback, cpu_fallback_label).changed() {
                        settings_modified = true;
                    }
                    ui.small(RichText::new(app.t("settings.fallback_hint")).color(Color32::from_rgb(170, 170, 170)));

                    ui.add_space(12.0);
                    ui.separator();

                    // Save / Close buttons
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new(app.t("settings.save")).color(Color32::GREEN).strong()).clicked() {
                            if let Err(e) = Storage::save_settings(&app.settings) {
                                app.set_toast(format!("{} {}", app.t("toast.save_error"), e));
                            } else {
                                app.set_toast(app.t("toast.saved"));
                            }
                            app.show_settings_window = false;
                        }

                        if ui.button(app.t("settings.close")).clicked() {
                            let _ = Storage::save_settings(&app.settings);
                            app.show_settings_window = false;
                        }
                    });
                });
            });
        });

    if settings_modified {
        let _ = Storage::save_settings(&app.settings);
    }

    if app.show_settings_window && !is_open {
        let _ = Storage::save_settings(&app.settings);
    }
    app.show_settings_window = is_open;
}
