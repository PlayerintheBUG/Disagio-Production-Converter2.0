use crate::app::{AppMode, FfGuiApp, StreamControlState, SubtitleMode};
use eframe::egui::{self, Color32, RichText, Slider};
use ffgui_core::backends::whisper::WhisperBackend;
use ffgui_core::batch::{AudioQualityMode, AutoOptions, QualityMode, QualityTier, SizeCap};
use ffgui_core::catalog::{CodecDef, ParamDef, ParamType};
use ffgui_core::i18n::{lookup, tr};
use ffgui_core::model::StreamKind;
use ffgui_core::trf;
use std::sync::atomic::Ordering;

pub fn render(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.vertical(|ui| {
        // Mode selector
        ui.horizontal(|ui| {
            if ui.selectable_label(app.mode == AppMode::Video, RichText::new(tr("🎬 Video", "🎬 Video")).strong()).clicked() {
                app.set_mode(AppMode::Video);
            }
            if ui.selectable_label(app.mode == AppMode::Audio, RichText::new(tr("🎵 Audio", "🎵 Audio")).strong()).clicked() {
                app.set_mode(AppMode::Audio);
            }
            if ui.selectable_label(app.mode == AppMode::Image, RichText::new(tr("🖼 Immagine", "🖼 Image")).strong()).clicked() {
                app.set_mode(AppMode::Image);
            }
            if ui.selectable_label(app.mode == AppMode::Subtitles, RichText::new(tr("💬 Sottotitoli", "💬 Subtitles")).strong()).clicked() {
                app.set_mode(AppMode::Subtitles);
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        match app.mode {
            AppMode::Video => render_video_controls(ui, app),
            AppMode::Audio => render_audio_controls(ui, app),
            AppMode::Image => render_image_controls(ui, app),
            AppMode::Subtitles => render_subtitles_controls(ui, app),
        }

        let kind = match app.mode {
            AppMode::Video => Some(crate::ui::options_panel::OptKind::Video),
            AppMode::Audio => Some(crate::ui::options_panel::OptKind::Audio),
            AppMode::Image => Some(crate::ui::options_panel::OptKind::Image),
            AppMode::Subtitles => None,
        };
        if let Some(kind) = kind {
            ui.add_space(6.0);
            if crate::ui::options_panel::render(ui, &mut app.settings.processing, kind, "main") {
                let _ = ffgui_core::storage::Storage::save_settings(&app.settings);
            }
        }
    });
}

fn render_param(
    ui: &mut egui::Ui,
    ctrl: &mut StreamControlState,
    param: &ParamDef,
    codec_def: &CodecDef,
) {
    if !param.is_active(&ctrl.params, &codec_def.params) {
        return;
    }

    ui.group(|ui| {
        match param.param_type {
            ParamType::Int => {
                let min = param.min.unwrap_or(0.0) as i64;
                let max = param.max.unwrap_or(100.0) as i64;
                let mut current = ctrl
                    .params
                    .get(&param.id)
                    .and_then(|v| v.as_i64())
                    .unwrap_or_else(|| {
                        param.default.as_ref().and_then(|d| d.as_i64()).unwrap_or(min)
                    });

                ui.horizontal(|ui| {
                    ui.label(lookup(&param.label));
                    if ui.add(Slider::new(&mut current, min..=max)).changed() {
                        ctrl.params.insert(param.id.clone(), serde_json::json!(current));
                        ctrl.selected_preset = None;
                    }
                });
            }
            ParamType::Float => {
                let min = param.min.unwrap_or(0.0);
                let max = param.max.unwrap_or(100.0);
                let mut current = ctrl
                    .params
                    .get(&param.id)
                    .and_then(|v| v.as_f64())
                    .unwrap_or_else(|| {
                        param.default.as_ref().and_then(|d| d.as_f64()).unwrap_or(min)
                    });

                ui.horizontal(|ui| {
                    ui.label(lookup(&param.label));
                    if ui.add(Slider::new(&mut current, min..=max).step_by(0.1)).changed() {
                        ctrl.params.insert(param.id.clone(), serde_json::json!(current));
                        ctrl.selected_preset = None;
                    }
                });
            }
            ParamType::Choice => {
                let choices = param.choices.clone().unwrap_or_default();
                let mut current = ctrl
                    .params
                    .get(&param.id)
                    .and_then(|v| v.as_str())
                    .unwrap_or_else(|| {
                        param.default.as_ref().and_then(|d| d.as_str()).unwrap_or("")
                    })
                    .to_string();

                ui.horizontal(|ui| {
                    ui.label(lookup(&param.label));
                    egui::ComboBox::from_id_salt(format!("choice_{}_{}", param.id, ctrl.source_index))
                        .selected_text(&current)
                        .show_ui(ui, |ui| {
                            for ch in &choices {
                                if ui.selectable_value(&mut current, ch.clone(), ch).clicked() {
                                    ctrl.params.insert(param.id.clone(), serde_json::json!(current));
                                    ctrl.selected_preset = None;
                                }
                            }
                        });
                });
            }
            ParamType::Bool => {
                let mut current = ctrl
                    .params
                    .get(&param.id)
                    .and_then(|v| v.as_bool())
                    .unwrap_or_else(|| {
                        param.default.as_ref().and_then(|d| d.as_bool()).unwrap_or(false)
                    });

                if ui.checkbox(&mut current, lookup(&param.label)).changed() {
                    ctrl.params.insert(param.id.clone(), serde_json::json!(current));
                    ctrl.selected_preset = None;
                }
            }
            ParamType::Str => {
                let mut current = ctrl
                    .params
                    .get(&param.id)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                ui.horizontal(|ui| {
                    ui.label(lookup(&param.label));
                    if ui.add(egui::TextEdit::singleline(&mut current).desired_width(120.0)).changed() {
                        if current.trim().is_empty() {
                            ctrl.params.remove(&param.id);
                        } else {
                            ctrl.params.insert(param.id.clone(), serde_json::json!(current.trim()));
                        }
                        ctrl.selected_preset = None;
                    }
                });
            }
        }

        if let Some(ref hint) = param.hint {
            ui.small(RichText::new(lookup(hint)).color(Color32::from_rgb(180, 180, 180)));
        }
    });
}

/// UI condivisa per la scelta della modalità qualità video:
/// Manuale (parametri fissi scelti dall'utente), Preset, Fissa o Auto
/// (con eventuale limite di dimensione: MB massimi o riduzione percentuale).
pub fn render_quality_mode_ui(ui: &mut egui::Ui, mode: &mut QualityMode) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(2.0);
    ui.label(RichText::new(tr("🎯 Qualità:", "🎯 Quality:")).strong());

    ui.horizontal(|ui| {
        if ui.radio(*mode == QualityMode::Manual, tr("Manuale", "Manual")).clicked() {
            *mode = QualityMode::Manual;
        }
        if ui.radio(matches!(mode, QualityMode::Preset(QualityTier::High)), tr("Alta", "High")).clicked() {
            *mode = QualityMode::Preset(QualityTier::High);
        }
        if ui.radio(matches!(mode, QualityMode::Preset(QualityTier::Medium)), tr("Media", "Medium")).clicked() {
            *mode = QualityMode::Preset(QualityTier::Medium);
        }
        if ui.radio(matches!(mode, QualityMode::Preset(QualityTier::Low)), tr("Bassa", "Low")).clicked() {
            *mode = QualityMode::Preset(QualityTier::Low);
        }
        if ui.radio(matches!(mode, QualityMode::Auto(_)), tr("Auto (stessa qualità)", "Auto (same quality)")).clicked() && !matches!(mode, QualityMode::Auto(_)) {
            *mode = QualityMode::Auto(AutoOptions { size_cap: None, use_bpp_probe: true });
        }
    });

    match mode {
        QualityMode::Manual => {
            ui.small(RichText::new(tr("Usa i parametri fissi del codec scelti sopra (CRF/CQ, preset, ecc.)", "Uses the fixed codec parameters chosen above (CRF/CQ, preset, etc.)")).color(Color32::GRAY));
        }
        QualityMode::Preset(_) => {
            ui.small(RichText::new(tr("Il valore di qualità (CRF/CQ) viene impostato automaticamente dal preset scelto", "The quality value (CRF/CQ) is set automatically by the chosen preset")).color(Color32::GRAY));
        }
        QualityMode::Fixed { .. } => {}
        QualityMode::Auto(opts) => {
            let (mut kind_idx, mut val) = match &opts.size_cap {
                None => (0usize, 0.0f64),
                Some(SizeCap::Megabytes(mb)) => (1, *mb),
                Some(SizeCap::PercentReduction(p)) => (2, *p),
            };

            ui.horizontal(|ui| {
                ui.label(tr("Dimensione massima:", "Max size:"));
                egui::ComboBox::from_id_salt("quality_size_cap_kind")
                    .selected_text(match kind_idx {
                        0 => tr("Nessuno", "None"),
                        1 => tr("Dimensione massima (MB)", "Max size (MB)"),
                        _ => tr("Riduzione %", "Reduction %"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut kind_idx, 0, tr("Nessuno", "None"));
                        ui.selectable_value(&mut kind_idx, 1, tr("Dimensione massima (MB)", "Max size (MB)"));
                        ui.selectable_value(&mut kind_idx, 2, tr("Riduzione %", "Reduction %"));
                    });
                if kind_idx == 1 {
                    ui.add(egui::DragValue::new(&mut val).speed(1.0).range(1.0..=1_000_000.0).suffix(" MB"));
                } else if kind_idx == 2 {
                    ui.add(egui::DragValue::new(&mut val).speed(1.0).range(1.0..=99.0).suffix("%"));
                }
            });

            opts.size_cap = match kind_idx {
                1 => Some(SizeCap::Megabytes(val.max(1.0))),
                2 => Some(SizeCap::PercentReduction(val.clamp(1.0, 99.0))),
                _ => None,
            };

            ui.checkbox(&mut opts.use_bpp_probe, tr("Analizza il bitrate del sorgente", "Analyze the source bitrate"))
                .on_hover_text(tr("Consigliato: evita di spendere più bit di quanti ne abbia il sorgente e alza il CRF se è già molto compresso", "Recommended: avoids spending more bits than the source has and raises CRF if it is already heavily compressed"));
            ui.small(
                RichText::new(
                    tr("Obiettivo: la stessa qualità del sorgente con il nuovo codec. Con stesso codec e stessa risoluzione il video viene copiato senza perdita. Il limite di dimensione è solo un massimo: la qualità scende solo se serve per rispettarlo.",
                        "Goal: the same quality as the source with the new codec. With the same codec and same resolution the video is copied losslessly. The size limit is only a maximum: quality drops only if needed to respect it."),
                )
                .color(Color32::GRAY),
            );
        }
    }
}

fn render_video_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let video_ctrl_idx = app
        .stream_controls
        .iter()
        .position(|c| c.kind == StreamKind::Video && c.enabled);

    let Some(idx) = video_ctrl_idx else {
        ui.label(RichText::new(tr("Nessuno stream video abilitato", "No video stream enabled")).italics().color(Color32::GRAY));
        return;
    };

    let catalog = app.catalog.clone();
    let is_gpu = catalog.get_codec(&app.stream_controls[idx].codec_id).map(|c| c.hw.is_some()).unwrap_or(false);

    let mut toast_to_set = None;
    let mut new_codec_to_apply = None;

    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Codifica:", "Encoding:")).strong());

        let gpu_btn = ui.selectable_label(
            is_gpu,
            RichText::new(tr("⚡ GPU (Hardware)", "⚡ GPU (Hardware)")).strong().color(if is_gpu { Color32::from_rgb(100, 240, 150) } else { Color32::GRAY }),
        );
        if gpu_btn.clicked() && !is_gpu {
            let cur_codec = &app.stream_controls[idx].codec_id;
            // Use pick_gpu_encoder checking GpuDetectionResult, with fallback to get_gpu_counterpart
            let chosen_gpu = if let Some(ref det) = app.gpu_detection {
                ffgui_core::backends::gpu::GpuBackend::pick_gpu_encoder(det, cur_codec, &app.settings.gpu_mode)
            } else {
                None
            }.or_else(|| {
                ffgui_core::backends::gpu::GpuBackend::get_gpu_counterpart(cur_codec, &app.settings.gpu_mode).map(|s| s.to_string())
            });

            if let Some(gpu_codec) = chosen_gpu {
                app.settings.gpu_enabled = true;
                new_codec_to_apply = Some(gpu_codec);
            } else {
                toast_to_set = Some(trf!("Nessuna controparte GPU disponibile per {}", "No GPU counterpart available for {}", cur_codec));
            }
        }

        let cpu_btn = ui.selectable_label(
            !is_gpu,
            RichText::new(tr("🖥 CPU (Software)", "🖥 CPU (Software)")).strong().color(if !is_gpu { Color32::from_rgb(140, 180, 250) } else { Color32::GRAY }),
        );
        if cpu_btn.clicked() && is_gpu {
            app.settings.gpu_enabled = false;
            let cur_codec = &app.stream_controls[idx].codec_id;
            let cpu_codec = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(cur_codec).unwrap_or("libx264");
            new_codec_to_apply = Some(cpu_codec.to_string());
        }

        // Quick HW decode badge
        let hw_dec = app.settings.hwaccel_decode.as_str();
        if hw_dec != "disabled" && hw_dec != "none" && !hw_dec.is_empty() {
            ui.small(RichText::new(trf!("⚫ Decodifica HW: {}", "⚫ HW decoding: {}", hw_dec)).color(Color32::from_rgb(120, 220, 160)));
        }
    });

    if let Some(toast) = toast_to_set {
        app.set_toast(toast);
    }
    if let Some(codec) = new_codec_to_apply {
        app.stream_controls[idx].change_codec(&codec, &catalog);
    }

    let ctrl = &mut app.stream_controls[idx];

    ui.add_space(3.0);

    // Codec selector
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Codec Video:", "Video Codec:")).strong());
        egui::ComboBox::from_id_salt("video_codec_select")
            .selected_text(if ctrl.codec_id == "copy" {
                tr("Copia flusso (Stream Copy)", "Stream copy (no re-encoding)").to_string()
            } else if let Some(def) = catalog.get_codec(&ctrl.codec_id) {
                if def.hw.is_some() {
                    format!("⚡ {}", lookup(&def.label))
                } else {
                    lookup(&def.label).to_string()
                }
            } else {
                ctrl.codec_id.clone()
            })
            .show_ui(ui, |ui| {
                if ui.selectable_label(ctrl.codec_id == "copy", tr("Copia flusso (Stream Copy)", "Stream copy (no re-encoding)")).clicked() {
                    ctrl.codec_id = "copy".to_string();
                }

                // Partition codecs into CPU and GPU
                let video_codecs = catalog.by_kind(StreamKind::Video);
                let (gpu_codecs, cpu_codecs): (Vec<_>, Vec<_>) = video_codecs.into_iter().partition(|c| c.hw.is_some());

                // 1. GPU Encoders - grouped by backend and prioritizing CUDA / NVENC
                if !gpu_codecs.is_empty() {
                    ui.separator();
                    ui.colored_label(Color32::from_rgb(100, 220, 150), RichText::new(tr("⚡ Accelerazione GPU / Hardware", "⚡ GPU / Hardware acceleration")).strong());
                }

                let nvenc: Vec<_> = gpu_codecs.iter().filter(|c| c.id.ends_with("_nvenc")).collect();
                let qsv: Vec<_> = gpu_codecs.iter().filter(|c| c.id.ends_with("_qsv")).collect();
                let amf: Vec<_> = gpu_codecs.iter().filter(|c| c.id.ends_with("_amf")).collect();
                let vaapi: Vec<_> = gpu_codecs.iter().filter(|c| c.id.ends_with("_vaapi")).collect();
                let vulkan: Vec<_> = gpu_codecs.iter().filter(|c| c.id.ends_with("_vulkan")).collect();

                let groups = [
                    (tr("NVIDIA NVENC (CUDA - Priorità)", "NVIDIA NVENC (CUDA - Priority)"), nvenc),
                    ("Intel QuickSync (QSV)", qsv),
                    ("AMD (AMF)", amf),
                    ("Linux VAAPI", vaapi),
                    (tr("Vulkan (qualsiasi scheda recente)", "Vulkan (any recent GPU)"), vulkan),
                ];

                for (group_title, group_codecs) in groups {
                    if !group_codecs.is_empty() {
                        ui.label(RichText::new(format!("  ▪ {}", group_title)).small().color(Color32::from_rgb(160, 210, 180)));
                        for codec in group_codecs {
                            let is_avail = app.gpu_detection.as_ref()
                                .map(|d| d.is_encoder_available(&codec.id))
                                .unwrap_or(true);

                            let is_sel = ctrl.codec_id == codec.id;
                            let text = if is_avail {
                                format!("    ⚡ {}", lookup(&codec.label))
                            } else {
                                trf!("    ⚡ {} (non testato / fallback auto)", "    ⚡ {} (not tested / auto fallback)", lookup(&codec.label))
                            };
                            let color = if is_avail {
                                Color32::from_rgb(100, 220, 150)
                            } else {
                                Color32::from_rgb(160, 200, 180)
                            };
                            if ui.selectable_label(is_sel, RichText::new(text).color(color)).clicked() {
                                app.settings.gpu_enabled = true;
                                ctrl.change_codec(&codec.id, &catalog);
                            }
                        }
                    }
                }

                // 2. CPU Encoders
                ui.separator();
                ui.colored_label(Color32::from_rgb(140, 180, 250), RichText::new(tr("🖥 Codifica CPU (Software)", "🖥 CPU encoding (Software)")).strong());
                for codec in cpu_codecs {
                    let is_sel = ctrl.codec_id == codec.id;
                    if ui.selectable_label(is_sel, lookup(&codec.label)).clicked() {
                        ctrl.change_codec(&codec.id, &catalog);
                    }
                }
            });
    });

    // GPU notification & warning badge
    if let Some(codec_def) = catalog.get_codec(&ctrl.codec_id) {
        if codec_def.hw.is_some() {
            ui.horizontal(|ui| {
                ui.colored_label(Color32::from_rgb(100, 220, 150), tr("⚡ Modalità GPU attiva.", "⚡ GPU mode active."));
                ui.small(RichText::new(tr("(più veloce; 'Prova 10s' consigliata per verificare la qualità)", "(faster; use “Test 10 s” to check the quality)")).color(Color32::GRAY));
            });
        }
    }

    if ctrl.codec_id != "copy" {
        if let Some(codec_def) = catalog.get_codec(&ctrl.codec_id) {
            // Presets bar
            if !codec_def.presets.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Preset:");
                    for preset in &codec_def.presets {
                        let is_sel = ctrl.selected_preset.as_deref() == Some(&preset.id);
                        if ui.selectable_label(is_sel, lookup(&preset.label)).clicked() {
                            ctrl.apply_preset(&preset.id, &catalog);
                        }
                    }
                });
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            // Dynamic TOML parameters
            for param in &codec_def.params {
                render_param(ui, ctrl, param, codec_def);
            }

            render_quality_mode_ui(ui, &mut app.settings.video_quality);
        }
    }

    // Video filters & scaling (proportional scaling)
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Filtro Scala:", "Scale filter:")).strong());
        egui::ComboBox::from_id_salt("scale_preset_box")
            .selected_text(lookup(&ctrl.scale_preset))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut ctrl.scale_preset, "Originale".to_string(), tr("Originale (nessun filtro)", "Original (no filter)"));
                ui.selectable_value(&mut ctrl.scale_preset, "1080p (altezza 1080)".to_string(), tr("Full HD 1080p (proporzionale)", "Full HD 1080p (proportional)"));
                ui.selectable_value(&mut ctrl.scale_preset, "720p (altezza 720)".to_string(), tr("HD 720p (proporzionale)", "HD 720p (proportional)"));
                ui.selectable_value(&mut ctrl.scale_preset, "480p (altezza 480)".to_string(), tr("SD 480p (proporzionale)", "SD 480p (proportional)"));
                ui.selectable_value(&mut ctrl.scale_preset, "Personalizzato".to_string(), tr("Personalizzato...", "Custom..."));
            });
    });

    if ctrl.scale_preset == "Personalizzato" {
        ui.horizontal(|ui| {
            ui.label("L:");
            ui.add(egui::DragValue::new(&mut ctrl.custom_width).speed(1.0).range(16..=7680));
            ui.label("A:");
            ui.add(egui::DragValue::new(&mut ctrl.custom_height).speed(1.0).range(16..=4320));
        });
    }

    // Trimming / Taglio
    render_trim_controls(ui, app);
}

fn render_audio_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let audio_ctrl_idx = app
        .stream_controls
        .iter()
        .position(|c| c.kind == StreamKind::Audio && c.enabled);

    let Some(idx) = audio_ctrl_idx else {
        ui.label(RichText::new(tr("Nessuno stream audio abilitato", "No audio stream enabled")).italics().color(Color32::GRAY));
        return;
    };

    let catalog = app.catalog.clone();
    let ctrl = &mut app.stream_controls[idx];

    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Codec Audio:", "Audio Codec:")).strong());
        egui::ComboBox::from_id_salt("audio_codec_select")
            .selected_text(if ctrl.codec_id == "copy" {
                tr("Copia flusso (Stream Copy)", "Stream copy (no re-encoding)").to_string()
            } else if let Some(def) = catalog.get_codec(&ctrl.codec_id) {
                lookup(&def.label).to_string()
            } else {
                ctrl.codec_id.clone()
            })
            .show_ui(ui, |ui| {
                if ui.selectable_label(ctrl.codec_id == "copy", tr("Copia flusso (Stream Copy)", "Stream copy (no re-encoding)")).clicked() {
                    ctrl.codec_id = "copy".to_string();
                }
                for codec in catalog.by_kind(StreamKind::Audio) {
                    if ui.selectable_label(ctrl.codec_id == codec.id, lookup(&codec.label)).clicked() {
                        ctrl.change_codec(&codec.id, &catalog);
                    }
                }
            });
    });

    if ctrl.codec_id != "copy" {
        if let Some(codec_def) = catalog.get_codec(&ctrl.codec_id) {
            if !codec_def.presets.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Preset:");
                    for preset in &codec_def.presets {
                        let is_sel = ctrl.selected_preset.as_deref() == Some(&preset.id);
                        if ui.selectable_label(is_sel, lookup(&preset.label)).clicked() {
                            ctrl.apply_preset(&preset.id, &catalog);
                        }
                    }
                });
            }

            ui.add_space(6.0);
            ui.separator();

            for param in &codec_def.params {
                render_param(ui, ctrl, param, codec_def);
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bitrate:").strong());
                if ui.radio(app.settings.audio_quality == AudioQualityMode::Manual, tr("Manuale", "Manual")).clicked() {
                    app.settings.audio_quality = AudioQualityMode::Manual;
                }
                if ui.radio(app.settings.audio_quality == AudioQualityMode::Auto, tr("Automatico", "Automatic")).clicked() {
                    app.settings.audio_quality = AudioQualityMode::Auto;
                }
            });
            if app.settings.audio_quality == AudioQualityMode::Auto {
                ui.small(
                    RichText::new(tr("Bitrate calcolato dai canali della traccia sorgente (es. stereo 128k, 5.1 256k+)", "Bitrate worked out from the channels of the source track (e.g. stereo 128k, 5.1 256k+)"))
                        .color(Color32::GRAY),
                );
            }
        }
    }

    render_trim_controls(ui, app);
}

fn render_image_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let img_ctrl_idx = app
        .stream_controls
        .iter()
        .position(|c| (c.kind == StreamKind::Image || c.kind == StreamKind::Video) && c.enabled);

    let Some(idx) = img_ctrl_idx else {
        ui.label(RichText::new(tr("Nessuno stream immagine/video abilitato", "No image/video stream enabled")).italics().color(Color32::GRAY));
        return;
    };

    let catalog = app.catalog.clone();
    let ctrl = &mut app.stream_controls[idx];
    let mut new_image_ext: Option<String> = None;

    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Formato Immagine:", "Image Format:")).strong());
        egui::ComboBox::from_id_salt("img_codec_select")
            .selected_text(if let Some(def) = catalog.get_codec(&ctrl.codec_id) {
                lookup(&def.label).to_string()
            } else {
                ctrl.codec_id.clone()
            })
            .show_ui(ui, |ui| {
                for codec in catalog.by_kind(StreamKind::Image) {
                    if ui.selectable_label(ctrl.codec_id == codec.id, lookup(&codec.label)).clicked() {
                        ctrl.change_codec(&codec.id, &catalog);
                        new_image_ext = codec.containers.first().cloned();
                    }
                }
            });
    });
    // L'estensione del file di uscita segue il formato immagine scelto
    if let Some(ext) = new_image_ext {
        if let Some(ref mut out) = app.output_path {
            out.set_extension(ext);
        }
    }
    let ctrl = &mut app.stream_controls[idx];

    let codec_now = ctrl.codec_id.clone();
    let opts = &mut app.settings.processing;
    let mut opts_changed = false;
    ui.horizontal(|ui| {
        ui.label(tr("Sfondo al posto della trasparenza:", "Background to replace transparency:"));
        let mut rgb = crate::ui::widgets::hex_to_rgb(&opts.background_color);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            opts.background_color = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
            opts_changed = true;
        }
        if !ffgui_core::model::codec_keeps_alpha(&codec_now) {
            ui.label(RichText::new(tr("(questo formato non ha trasparenza)", "(this format has no transparency)")).small().color(Color32::GRAY));
        }
    });
    if ui.checkbox(&mut opts.keep_animation, tr("Mantieni le animazioni (GIF, APNG, WebP)", "Keep animations (GIF, APNG, WebP)")).changed() {
        opts_changed = true;
    }
    if opts_changed {
        let _ = ffgui_core::storage::Storage::save_settings(&app.settings);
    }
    let ctrl = &mut app.stream_controls[idx];

    if let Some(codec_def) = catalog.get_codec(&ctrl.codec_id) {
        if !codec_def.presets.is_empty() {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Preset:");
                for preset in &codec_def.presets {
                    let is_sel = ctrl.selected_preset.as_deref() == Some(&preset.id);
                    if ui.selectable_label(is_sel, lookup(&preset.label)).clicked() {
                        ctrl.apply_preset(&preset.id, &catalog);
                    }
                }
            });
        }

        ui.add_space(6.0);
        ui.separator();

        for param in &codec_def.params {
            render_param(ui, ctrl, param, codec_def);
        }
    }
}

pub(crate) fn render_subtitles_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.label(RichText::new(tr("Generazione e gestione sottotitoli con Whisper", "Create and manage subtitles with Whisper")).strong());
    ui.add_space(4.0);

    let is_ready = app.whisper_env_ready.load(Ordering::SeqCst);
    ui.horizontal(|ui| {
        if is_ready {
            ui.label(RichText::new(tr("⚫ faster-whisper pronto", "⚫ faster-whisper ready")).color(Color32::GREEN));
        } else {
            ui.label(RichText::new(tr("○ faster-whisper non installato", "○ faster-whisper not installed")).color(Color32::YELLOW));
            if ui.button(tr("Installa ambiente Whisper", "Install Whisper environment")).clicked() {
                if let Ok((ctrl, rx)) = WhisperBackend::setup_env() {
                    app.is_running = true;
                    app.is_whisper_setup_running = true; // Bug 3.5: track setup completion
                    app.runner_controller = Some(ctrl);
                    app.rx_events = Some(rx);
                    app.logs.clear();
                }
            }
        }
    });

    ui.add_space(6.0);

    // ---- Scelta multipla di video
    let scanning = app.subs_multi_rx.is_some();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!scanning, egui::Button::new(tr("🎞 Scegli più video…", "🎞 Choose multiple videos…")))
            .clicked()
        {
            if let Some(files) = rfd::FileDialog::new()
                .add_filter("Video", &["mp4", "mkv", "mov", "avi", "webm", "m4v", "ts", "wmv", "flv"])
                .add_filter(tr("Tutti i file", "All files"), &["*"])
                .pick_files()
            {
                if !files.is_empty() {
                    app.start_subs_multi_scan(ffgui_core::multi::Selection::Files(files));
                }
            }
        }
        if ui
            .add_enabled(!scanning, egui::Button::new(tr("📂 Scegli cartella…", "📂 Choose folder…")))
            .clicked()
        {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                app.start_subs_multi_scan(ffgui_core::multi::Selection::Folder(folder));
            }
        }
    });
    if scanning {
        ui.horizontal(|ui| {
            ui.spinner();
            crate::ui::widgets::hint(ui, tr("Scansione dei video…", "Scanning videos…"));
        });
    }

    let multi_active = app.subs_multi.is_some();
    if multi_active {
        let Some(multi) = app.subs_multi.take() else {
            unreachable!();
        };
        let clear = crate::ui::upscale_panel::render_multi_selection(ui, &multi, "subs_multi_list");
        if !clear {
            app.subs_multi = Some(multi);
        }
    }

    ui.add_space(6.0);
    ui.group(|ui| {
        if multi_active {
            // ---- Modalità multi-video: traccia audio come numero
            ui.horizontal(|ui| {
                ui.label(tr("Traccia audio (stessa per tutti i video):", "Audio track (same for all videos):"));
                let mut track_display = app.subtitle_options.selected_audio_track + 1;
                ui.add(egui::DragValue::new(&mut track_display).range(1..=99));
                app.subtitle_options.selected_audio_track = track_display.saturating_sub(1);
            });
            ui.small(RichText::new(tr("Il file .srt esterno è ignorato nel lavoro multiplo.", "The external .srt file is ignored in the multi job.")).color(Color32::GRAY));
        } else {
            // Bug 3.1: Audio track selection if multiple audio tracks exist
            let audio_tracks: Vec<(usize, usize, String)> = if let Some(ref probe) = app.probe_result {
                probe.streams
                    .iter()
                    .filter(|s| s.kind == StreamKind::Audio)
                    .enumerate()
                    .map(|(track_idx, s)| {
                        let lang = s.language.clone().unwrap_or_else(|| "ind".to_string());
                        let title = s.title.clone().unwrap_or_else(|| trf!("Traccia {}", "Track {}", track_idx + 1));
                        let codec = s.codec_name.clone().unwrap_or_else(|| "audio".to_string());
                        (track_idx, s.index, format!("#{} {} ({}, {})", track_idx, title, lang, codec))
                    })
                    .collect()
            } else {
                Vec::new()
            };

            if audio_tracks.len() > 1 {
                ui.horizontal(|ui| {
                    ui.label(tr("Traccia audio sorgente:", "Source audio track:"));
                    let current_label = audio_tracks
                        .iter()
                        .find(|(t, _, _)| *t == app.subtitle_options.selected_audio_track)
                        .map(|(_, _, l)| l.as_str())
                        .unwrap_or(tr("Seleziona traccia", "Select track"));

                    egui::ComboBox::from_id_salt("sub_audio_track_select")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for (track_idx, _stream_idx, label) in &audio_tracks {
                                ui.selectable_value(
                                    &mut app.subtitle_options.selected_audio_track,
                                    *track_idx,
                                    label,
                                );
                            }
                        });
                });
                ui.add_space(4.0);
            }
        }

        ui.horizontal(|ui| {
            ui.label(tr("Modalità sottotitoli:", "Subtitle mode:"));
            ui.selectable_value(
                &mut app.subtitle_options.mode,
                SubtitleMode::ExtractAndTranscribeTrack,
                tr("Traccia nel contenitore (Soft)", "Track in the container (soft)"),
            );
            ui.selectable_value(
                &mut app.subtitle_options.mode,
                SubtitleMode::BurnIntoVideo,
                tr("Incorporati nel video (Burned-in)", "Burned into the video"),
            );
            ui.selectable_value(
                &mut app.subtitle_options.mode,
                SubtitleMode::TranscribeOnly,
                tr("Solo file SRT/VTT", "SRT/VTT files only"),
            );
        });

        ui.horizontal(|ui| {
            ui.label(tr("Modello:", "Model:"));
            egui::ComboBox::from_id_salt("whisper_model_combo")
                .selected_text(&app.subtitle_options.model)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut app.subtitle_options.model, "tiny".to_string(), tr("tiny (rapidissimo, 39M)", "tiny (very fast, 39M)"));
                    ui.selectable_value(&mut app.subtitle_options.model, "base".to_string(), tr("base (consigliato, 74M)", "base (recommended, 74M)"));
                    ui.selectable_value(&mut app.subtitle_options.model, "small".to_string(), tr("small (buona precisione, 244M)", "small (good accuracy, 244M)"));
                    ui.selectable_value(&mut app.subtitle_options.model, "medium".to_string(), tr("medium (alta precisione, 769M)", "medium (high accuracy, 769M)"));
                    ui.selectable_value(&mut app.subtitle_options.model, "large-v3".to_string(), tr("large-v3 (massima qualità, 1550M)", "large-v3 (maximum quality, 1550M)"));
                });
        });

        ui.horizontal(|ui| {
            ui.label(tr("Dispositivo:", "Device:"));
            ui.selectable_value(&mut app.subtitle_options.device, "cpu".to_string(), "CPU");
            ui.selectable_value(&mut app.subtitle_options.device, "cuda".to_string(), "CUDA (GPU)");
            ui.checkbox(&mut app.subtitle_options.vad_filter, tr("Filtro VAD (salta silenzi)", "VAD filter (skip silences)"));
        });

        ui.horizontal(|ui| {
            ui.label(tr("Lingua:", "Language:"));
            ui.text_edit_singleline(&mut app.subtitle_options.language);
            ui.small(tr("(es. 'it', 'en', oppure 'auto')", "(e.g. 'it', 'en', or 'auto')"));
        });

        if !multi_active {
            ui.horizontal(|ui| {
                ui.label(tr("Sottotitoli esterni (.srt/.vtt):", "External subtitles (.srt/.vtt):"));
                if ui.button(tr("📂 Sfoglia...", "📂 Browse...")).clicked() {
                    if let Some(sub) = rfd::FileDialog::new()
                        .add_filter(tr("Sottotitoli", "Subtitles"), &["srt", "vtt", "ass"])
                        .pick_file()
                    {
                        app.subtitle_options.custom_sub_file = Some(sub);
                    }
                }
                if let Some(ref sub) = app.subtitle_options.custom_sub_file {
                    let name = sub.file_name().and_then(|n| n.to_str()).unwrap_or("sub.srt");
                    ui.label(RichText::new(name).monospace());
                    if ui.small_button("✖").clicked() {
                        app.subtitle_options.custom_sub_file = None;
                    }
                } else {
                    ui.small(tr("(opzionale: se presente, salta la trascrizione)", "(optional: if present, skips transcription)"));
                }
            });
        }

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        if multi_active {
            let n = app.subs_multi.as_ref().map(|m| m.files.len()).unwrap_or(0);
            let installing = app.is_whisper_setup_running;
            let can_start = n > 0 && is_ready && !installing;
            if ui
                .add_enabled(
                    can_start,
                    egui::Button::new(
                        RichText::new(trf!("▶ Crea sottotitoli per {} video", "▶ Create subtitles for {} videos", n))
                            .color(Color32::GREEN)
                            .strong(),
                    ),
                )
                .clicked()
            {
                app.start_subtitles_multi();
            }
            if !is_ready && !installing {
                ui.small(RichText::new(tr("Whisper non è pronto: installa l'ambiente per creare i sottotitoli.", "Whisper is not ready: install the environment to create subtitles.")).color(Color32::GRAY));
            } else if installing {
                ui.small(RichText::new(tr("Installazione Whisper in corso…", "Whisper installation in progress…")).color(Color32::GRAY));
            } else if n == 0 {
                ui.small(RichText::new(tr("Nessun video valido nella selezione.", "No valid videos in the selection.")).color(Color32::GRAY));
            }
        } else {
            let can_start_sub = app.input_path.is_some() && app.output_path.is_some() && !app.is_running;
            if ui.add_enabled(can_start_sub, egui::Button::new(RichText::new(tr("▶ Avvia Pipeline Sottotitoli", "▶ Create subtitles")).color(Color32::GREEN).strong())).clicked() {
                app.start_subtitles_pipeline();
            }
        }
    });
}

fn render_trim_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Taglio temporale (Trim):", "Trim:")).strong());

        let mut has_start = app.start_time.is_some();
        if ui.checkbox(&mut has_start, tr("Inizio (-ss)", "Start (-ss)")).changed() {
            app.start_time = if has_start { Some(0.0) } else { None };
        }
        if let Some(ref mut st) = app.start_time {
            ui.add(egui::DragValue::new(st).speed(1.0).range(0.0..=86400.0).suffix("s"));
        }

        let mut has_dur = app.duration.is_some();
        if ui.checkbox(&mut has_dur, tr("Durata (-t)", "Duration (-t)")).changed() {
            app.duration = if has_dur { Some(10.0) } else { None };
        }
        if let Some(ref mut d) = app.duration {
            ui.add(egui::DragValue::new(d).speed(1.0).range(0.1..=86400.0).suffix("s"));
        }
    });
}
