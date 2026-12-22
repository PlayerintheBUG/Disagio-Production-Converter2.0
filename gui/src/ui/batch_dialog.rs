use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::batch::{AudioQualityMode, BatchProfile, BatchScope, CollisionPolicy, MediaKind, OnErrorPolicy, PlanState, QualityMode};
use ffgui_core::model::{AudioRule, StreamKind};

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

/// Full-page batch interface matching Section 12.4
pub fn render_batch_page(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let total_width = ui.available_width();
    let gap = 22.0;
    let col_left_w = ((total_width - gap) * 0.5).floor();
    let col_right_w = total_width - col_left_w - gap;

    // Due colonne a larghezza fissa: il contenuto troppo largo viene tagliato
    // dentro la propria colonna invece di spingere fuori l'altra.
    let area = ui.available_rect_before_wrap();
    let left = egui::Rect::from_min_size(area.min, egui::vec2(col_left_w, area.height()));
    let right = egui::Rect::from_min_size(area.min + egui::vec2(col_left_w + gap, 0.0), egui::vec2(col_right_w, area.height()));
    let clip = ui.clip_rect();

    let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(egui::Layout::top_down(egui::Align::Min)));
    lui.set_clip_rect(left.expand2(egui::vec2(2.0, 0.0)).intersect(clip));
    egui::ScrollArea::vertical()
        .id_salt("batch_left_scroll")
        .auto_shrink([false, false])
        .show(&mut lui, |ui| {
            render_scope_section(ui, app);
            ui.add_space(10.0);
            render_source_section(ui, app);
            ui.add_space(10.0);
            render_profiles_section(ui, app);
            ui.add_space(10.0);
            render_destination_section(ui, app);
            ui.add_space(12.0);
        });

    let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::top_down(egui::Align::Min)));
    rui.set_clip_rect(right.expand2(egui::vec2(2.0, 0.0)).intersect(clip));
    egui::ScrollArea::vertical()
        .id_salt("batch_right_scroll")
        .auto_shrink([false, false])
        .show(&mut rui, |ui| {
            render_plan_section(ui, app);
            ui.add_space(10.0);
            render_summary_section(ui, app);
            ui.add_space(10.0);
            render_cmd_preview_section(ui, app);
            ui.add_space(10.0);
            render_execution_controls(ui, app);
            ui.add_space(12.0);
        });

    ui.allocate_rect(area, egui::Sense::hover());
}

// ---------------------------------------------------------------------------
// 1. COSA CONVERTIRE
// ---------------------------------------------------------------------------
fn render_scope_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        crate::ui::widgets::step_title(ui, 1, "Cosa vuoi convertire?");
        ui.add_space(4.0);
        let changed = crate::ui::widgets::segmented(
            ui,
            &mut app.batch_settings.scope,
            &[
                (BatchScope::Video, "🎬 Video"),
                (BatchScope::Audio, "🎵 Solo audio"),
                (BatchScope::Image, "🖼 Immagini"),
                (BatchScope::All, "📁 Tutto, regole per tipo"),
            ],
        );
        let text = match app.batch_settings.scope {
            BatchScope::Video => "Converte solo i file video (con le loro tracce audio e i sottotitoli). Audio e immagini della cartella vengono ignorati.",
            BatchScope::Audio => "Converte solo i file audio (musica, podcast, registrazioni). Video e immagini vengono ignorati.",
            BatchScope::Image => "Converte solo le immagini (foto, screenshot, grafica). Video e audio vengono ignorati.",
            BatchScope::All => "Converte tutto in un colpo solo: i video in un modo, gli audio in un altro, le immagini in un altro ancora.",
        };
        crate::ui::widgets::hint(ui, text);
        if changed {
            app.trigger_batch_scan();
        }
    });
}

// ---------------------------------------------------------------------------
// 2. SORGENTE & TIPI DI FILE
// ---------------------------------------------------------------------------
fn render_source_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            crate::ui::widgets::step_title(ui, 2, "Sorgente");
            if app.is_batch_scanning {
                ui.spinner();
                ui.colored_label(Color32::from_rgb(100, 200, 255), "Scansione...");
            }
        });
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Cartella:").strong());
            let path_str = if app.batch_settings.source.folder.as_os_str().is_empty() {
                "Nessuna cartella selezionata".to_string()
            } else {
                app.batch_settings.source.folder.to_string_lossy().to_string()
            };
            ui.label(RichText::new(path_str).monospace());

            if ui.button("📂 Sfoglia...").clicked() {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    app.batch_settings.source.folder = folder;
                    app.trigger_batch_scan();
                }
            }
        });

        ui.add_space(2.0);
        if ui.checkbox(&mut app.batch_settings.source.recursive, "Includi sottocartelle (scansione ricorsiva)").changed() {
            app.trigger_batch_scan();
        }

        if let Some(ref plan) = app.batch_plan_v2 {
            ui.add_space(4.0);
            ui.colored_label(
                Color32::from_rgb(160, 215, 255),
                format!(
                    "Rilevati: {} video · {} audio · {} immagini · {} altri",
                    plan.video_count, plan.audio_count, plan.image_count, plan.other_count
                ),
            );
        }

        // Extension chips with counts
        if !app.batch_discovered_exts.is_empty() {
            ui.add_space(4.0);
            let mut re_scan = false;
            let discovered = app.batch_discovered_exts.clone();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Estensioni trovate (clicca per attivare/disattivare):").small().strong());
                if ui.small_button("Tutte").clicked() {
                    for (ext, _) in &discovered {
                        app.batch_settings.source.active_exts.insert(ext.clone());
                    }
                    re_scan = true;
                }
                if ui.small_button("Nessuna").clicked() {
                    app.batch_settings.source.active_exts.clear();
                    re_scan = true;
                }
            });

            ui.horizontal_wrapped(|ui| {
                for (ext, count) in &discovered {
                    let is_active = app.batch_settings.source.active_exts.contains(ext);
                    let label = format!("{}: {}", ext, count);
                    let color = if is_active {
                        Color32::from_rgb(100, 220, 150)
                    } else {
                        Color32::GRAY
                    };
                    if ui.selectable_label(is_active, RichText::new(label).color(color)).clicked() {
                        if is_active {
                            app.batch_settings.source.active_exts.remove(ext);
                        } else {
                            app.batch_settings.source.active_exts.insert(ext.clone());
                        }
                        re_scan = true;
                    }
                }
            });

            if re_scan {
                app.trigger_batch_scan();
            }
        }
    });
}

// ---------------------------------------------------------------------------
// 3. REGOLE PER TIPO (VIDEO, AUDIO, IMMAGINI) — tutte con modalità Auto
// ---------------------------------------------------------------------------
const AUTO_EXPLAINED: &str = "Auto = stessa qualità del sorgente. Se il file è già nel formato scelto viene copiato senza perdita; altrimenti si usano i bit che servono al nuovo codec per eguagliarlo, senza sprecarne.";

fn render_profiles_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let mut trigger_rescan = false;
    let scope = app.batch_settings.scope;

    crate::ui::widgets::card(ui, |ui| {
        let title = match scope {
            BatchScope::Video => "Regole video",
            BatchScope::Audio => "Regole audio",
            BatchScope::Image => "Regole immagini",
            BatchScope::All => "Regole per tipo",
        };
        crate::ui::widgets::step_title(ui, 3, title);
        crate::ui::widgets::hint(ui, AUTO_EXPLAINED);
        ui.add_space(4.0);

        // Preset salvati dall'utente
        trigger_rescan |= render_batch_presets(ui, app);
        ui.add_space(4.0);

        if scope.includes(MediaKind::Video) {
            trigger_rescan |= render_video_rules(ui, app);
            ui.add_space(4.0);
        }
        if scope.includes(MediaKind::Audio) {
            trigger_rescan |= render_audio_rules(ui, app);
            ui.add_space(4.0);
        }
        if scope.includes(MediaKind::Image) {
            trigger_rescan |= render_image_rules(ui, app);
            ui.add_space(4.0);
        }

        if ui
            .checkbox(
                &mut app.batch_settings.dest.copy_other_files,
                "Copia anche i file non multimediali (.srt, .nfo, .txt…)",
            )
            .changed()
        {
            trigger_rescan = true;
        }
    });

    if trigger_rescan {
        app.trigger_batch_scan();
    }
}

fn render_video_rules(ui: &mut egui::Ui, app: &mut FfGuiApp) -> bool {
    let mut trigger_rescan = false;
    let video_codecs: Vec<(String, String)> = app
        .catalog
        .by_kind(StreamKind::Video)
        .into_iter()
        .map(|c| (c.id.clone(), c.label.clone()))
        .collect();
    let cur_video_profile_name = app
        .batch_settings
        .profiles
        .get(&MediaKind::Video)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "Nessuno".to_string());
    let gpu_enc = if app.settings.gpu_enabled {
        app.gpu_detection.as_ref().and_then(|d| d.first_available_gpu_encoder()).map(|s| s.to_string())
    } else {
        None
    };
    let video_summary = app.batch_settings.profiles.get(&MediaKind::Video).map(|p| p.describe(&app.catalog));

    crate::ui::widgets::card(ui, |ui| {
        let mut set_profile: Option<BatchProfile> = None;
        let mut do_copy_main = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("🎬 Video").strong());
            egui::ComboBox::from_id_salt("batch_video_preset_combo")
                .selected_text(&cur_video_profile_name)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur_video_profile_name.contains("Archivio"), "Video Archivio (H.265 / MKV)").clicked() {
                        set_profile = Some(BatchProfile::archive_video(gpu_enc.as_deref()));
                    }
                    if ui.selectable_label(cur_video_profile_name.contains("Compatibile"), "Video Compatibile (H.264 / MP4)").clicked() {
                        set_profile = Some(BatchProfile::compatible_video(gpu_enc.as_deref()));
                    }
                });
            if ui
                .button("📥 Copia da File singolo")
                .on_hover_text("Copia codec e parametri impostati nella scheda File singolo")
                .clicked()
            {
                do_copy_main = true;
            }
        });

        if let Some(mut prof) = set_profile {
            // Le opzioni avanzate scelte restano anche cambiando profilo
            if let Some(old) = app.batch_settings.profiles.get(&MediaKind::Video) {
                prof.options = old.options.clone();
            }
            app.batch_settings.profiles.insert(MediaKind::Video, prof);
            trigger_rescan = true;
        }
        if do_copy_main {
            app.copy_main_panel_to_video_profile();
            trigger_rescan = true;
        }

        if let Some(ref summary) = video_summary {
            for line in &summary.lines {
                ui.label(RichText::new(format!("  • {}", line)).small());
            }
            for warn in &summary.warnings {
                ui.colored_label(crate::ui::widgets::WARN, format!("  ⚠ {}", warn));
            }
        }

        if let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Video) {
            let before = prof.video_quality.clone();
            crate::ui::controls_panel::render_quality_mode_ui(ui, &mut prof.video_quality);
            if prof.video_quality != before {
                trigger_rescan = true;
            }

            ui.horizontal_wrapped(|ui| {
                ui.label("Audio dei video:");
                if ui.radio(prof.audio_quality == AudioQualityMode::Auto, "Auto (stessa qualità)").clicked() {
                    prof.audio_quality = AudioQualityMode::Auto;
                }
                if ui.radio(prof.audio_quality == AudioQualityMode::Manual, "Manuale (bitrate del profilo)").clicked() {
                    prof.audio_quality = AudioQualityMode::Manual;
                }
            });

            ui.collapsing("Contenitore, codec e risoluzione…", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Contenitore:");
                    for c in &["mkv", "mp4", "webm", "mov"] {
                        if ui.selectable_value(&mut prof.target_container, c.to_string(), *c).clicked() {
                            trigger_rescan = true;
                        }
                    }
                });

                if let Some(ref mut v) = prof.video_rule {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Codec video:");
                        egui::ComboBox::from_id_salt("batch_v_codec_edit")
                            .selected_text(&v.codec_id)
                            .show_ui(ui, |ui| {
                                for (cid, clabel) in &video_codecs {
                                    if ui.selectable_value(&mut v.codec_id, cid.clone(), clabel).clicked() {
                                        trigger_rescan = true;
                                    }
                                }
                            });
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label("Risoluzione massima:");
                        let cur_scale = v.scale_preset.clone().unwrap_or_else(|| "Originale".to_string());
                        egui::ComboBox::from_id_salt("batch_v_scale_edit")
                            .selected_text(&cur_scale)
                            .show_ui(ui, |ui| {
                                for (value, label) in [
                                    (None, "Originale"),
                                    (Some("1080p (altezza 1080)"), "1080p"),
                                    (Some("720p (altezza 720)"), "720p"),
                                    (Some("480p (altezza 480)"), "480p"),
                                ] {
                                    let selected = v.scale_preset.as_deref() == value;
                                    if ui.selectable_label(selected, label).clicked() && !selected {
                                        v.scale_preset = value.map(|s| s.to_string());
                                        trigger_rescan = true;
                                    }
                                }
                            });
                    });
                }
            });
        }
    });
    if let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Video) {
        if crate::ui::options_panel::render(ui, &mut prof.options, crate::ui::options_panel::OptKind::Video, "batch_v") {
            trigger_rescan = true;
        }
    }
    trigger_rescan
}

fn render_audio_rules(ui: &mut egui::Ui, app: &mut FfGuiApp) -> bool {
    let mut trigger_rescan = false;
    let catalog = app.catalog.clone();

    crate::ui::widgets::card(ui, |ui| {
        ui.label(RichText::new("🎵 Audio").strong());
        let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Audio) else {
            return;
        };

        let cur_codec = prof.audio_codec().unwrap_or("").to_string();
        ui.horizontal_wrapped(|ui| {
            ui.label("Formato:");
            for (_, codec, label) in BatchProfile::AUDIO_FORMATS {
                if !catalog.codecs.iter().any(|c| c.id == *codec) {
                    continue; // encoder non presente in questo ffmpeg
                }
                if ui.selectable_label(cur_codec == *codec, *label).clicked() && cur_codec != *codec {
                    let q = prof.audio_quality;
                    let opts = prof.options.clone();
                    *prof = BatchProfile::audio_profile(codec);
                    prof.audio_quality = q;
                    prof.options = opts;
                    trigger_rescan = true;
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Qualità:");
            if ui.radio(prof.audio_quality == AudioQualityMode::Auto, "Auto (stessa qualità del sorgente)").clicked() {
                prof.audio_quality = AudioQualityMode::Auto;
                trigger_rescan = true;
            }
            if ui.radio(prof.audio_quality == AudioQualityMode::Manual, "Manuale").clicked() {
                prof.audio_quality = AudioQualityMode::Manual;
                trigger_rescan = true;
            }
        });

        let codec = prof.audio_codec().unwrap_or("").to_string();
        if prof.audio_quality == AudioQualityMode::Auto {
            let text = match codec.as_str() {
                "libopus" => "Da FLAC/WAV: 160k stereo (trasparente). Da MP3/AAC: bitrate equivalente (es. MP3 128k = Opus 96k). Da Opus: copia.",
                "aac" => "Da FLAC/WAV: 256k stereo. Da MP3/Opus: bitrate equivalente. Da AAC: copia. Frequenza di campionamento conservata.",
                "libmp3lame" => "Da FLAC/WAV: VBR V0 (~245k). Da AAC/Opus: livello VBR equivalente. Da MP3: copia.",
                "libvorbis" => "Da FLAC/WAV: 192k stereo (trasparente). Da formati con perdita: bitrate equivalente. Da Vorbis: copia.",
                "ac3" => "Stereo 224k, 5.1 640k (massimo AC-3). Da AC-3: copia.",
                _ => "Senza perdita: frequenza conservata, compressione massima. Da FLAC: copia. Da formati con perdita non si recupera qualità.",
            };
            crate::ui::widgets::hint(ui, text);
        } else if let AudioRule::EncodeAll { params, .. } = &mut prof.audio_rule {
            if codec == "libmp3lame" {
                let mut q = params.get("qscale").and_then(|v| v.as_i64()).unwrap_or(2) as i32;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Qualità VBR (0 = migliore):");
                    if ui.add(egui::Slider::new(&mut q, 0..=9)).changed() {
                        params.insert("rate_control".to_string(), serde_json::json!("vbr"));
                        params.insert("qscale".to_string(), serde_json::json!(q));
                        trigger_rescan = true;
                    }
                });
            } else if codec == "flac" {
                let mut lvl = params.get("compression_level").and_then(|v| v.as_i64()).unwrap_or(5) as i32;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Compressione (sempre senza perdita):");
                    if ui.add(egui::Slider::new(&mut lvl, 0..=12)).changed() {
                        params.insert("compression_level".to_string(), serde_json::json!(lvl));
                    }
                });
            } else {
                let choices = catalog
                    .get_codec(&codec)
                    .and_then(|c| c.get_param("bitrate"))
                    .and_then(|p| p.choices.clone())
                    .unwrap_or_default();
                let cur = params.get("bitrate").and_then(|v| v.as_str()).unwrap_or("128k").to_string();
                ui.horizontal_wrapped(|ui| {
                    ui.label("Bitrate:");
                    egui::ComboBox::from_id_salt("batch_audio_bitrate")
                        .selected_text(&cur)
                        .show_ui(ui, |ui| {
                            for c in &choices {
                                if ui.selectable_label(&cur == c, c).clicked() {
                                    params.insert("bitrate".to_string(), serde_json::json!(c));
                                    trigger_rescan = true;
                                }
                            }
                        });
                });
            }
        }
    });
    if let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Audio) {
        if crate::ui::options_panel::render(ui, &mut prof.options, crate::ui::options_panel::OptKind::Audio, "batch_a") {
            trigger_rescan = true;
        }
    }
    trigger_rescan
}

fn render_image_rules(ui: &mut egui::Ui, app: &mut FfGuiApp) -> bool {
    let mut trigger_rescan = false;
    let catalog = app.catalog.clone();
    crate::ui::widgets::card(ui, |ui| {
        ui.label(RichText::new("🖼 Immagini").strong());
        let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Image) else {
            return;
        };

        let cur_ext = prof.target_container.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label("Formato:");
            for (ext, codec, label) in BatchProfile::IMAGE_FORMATS {
                if !catalog.codecs.iter().any(|c| c.id == *codec) {
                    continue; // encoder non presente in questo ffmpeg
                }
                if ui.selectable_label(cur_ext == *ext, *label).clicked() && cur_ext != *ext {
                    let q = prof.video_quality.clone();
                    let opts = prof.options.clone();
                    *prof = BatchProfile::image_profile(ext);
                    prof.video_quality = q;
                    prof.options = opts;
                    trigger_rescan = true;
                }
            }
        });

        // Trasparenza e animazioni
        ui.horizontal_wrapped(|ui| {
            ui.label("Sfondo al posto della trasparenza:");
            let mut rgb = crate::ui::widgets::hex_to_rgb(&prof.options.background_color);
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                prof.options.background_color = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
            }
            for (name, hex) in [("Bianco", "#FFFFFF"), ("Nero", "#000000")] {
                if ui.small_button(name).clicked() {
                    prof.options.background_color = hex.to_string();
                }
            }
        });
        crate::ui::widgets::hint(
            ui,
            "Usato solo quando il formato scelto non supporta la trasparenza (JPEG, AVIF, BMP). PNG, WebP, TIFF, JPEG XL e GIF la conservano.",
        );
        ui.checkbox(&mut prof.options.keep_animation, "Mantieni le animazioni (GIF, APNG, WebP animati)")
            .on_hover_text("Con GIF, WebP o APNG come destinazione l'animazione resta intatta; con gli altri formati si salva il primo fotogramma");

        let is_auto = matches!(prof.video_quality, QualityMode::Auto(_));
        ui.horizontal_wrapped(|ui| {
            ui.label("Qualità:");
            if ui.radio(is_auto, "Auto (stessa qualità del sorgente)").clicked() && !is_auto {
                prof.video_quality = QualityMode::auto_default();
                trigger_rescan = true;
            }
            if ui.radio(!is_auto, "Manuale").clicked() && is_auto {
                prof.video_quality = QualityMode::Manual;
                trigger_rescan = true;
            }
        });

        let Some(ref mut v) = prof.video_rule else {
            return;
        };
        if is_auto {
            let text = match v.codec_id.as_str() {
                "avif" => "Da PNG/BMP/TIFF: AVIF CRF 18 4:4:4. Da JPEG: CRF 24. Circa la metà di un JPEG a pari qualità.",
                "jxl" => "Da PNG/BMP/TIFF: JPEG XL senza perdita. Da JPEG: distanza 1.0 (visivamente identico).",
                "tiff" | "bmp" | "gif" | "apng" => "Formato senza parametri di qualità: conversione diretta.",
                "libwebp" => "Da PNG/BMP/TIFF: WebP senza perdita. Da JPEG: WebP qualità 90. File già WebP: copiati.",
                "mjpeg" => "Qualità JPEG massima pratica (q 2). File già JPEG: copiati (ricomprimerli peggiora). La trasparenza si perde.",
                _ => "PNG è sempre senza perdita: compressione massima. File già PNG: copiati.",
            };
            crate::ui::widgets::hint(ui, text);
        } else {
            match v.codec_id.as_str() {
                "libwebp" => {
                    let mut lossless = v.params.get("lossless").and_then(|x| x.as_bool()).unwrap_or(false);
                    let mut q = v.params.get("quality").and_then(|x| x.as_i64()).unwrap_or(80) as i32;
                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut lossless, "Senza perdita").changed() {
                            v.params.insert("lossless".to_string(), serde_json::json!(lossless));
                            trigger_rescan = true;
                        }
                        if !lossless {
                            ui.label("Qualità:");
                            if ui.add(egui::Slider::new(&mut q, 0..=100)).changed() {
                                v.params.insert("quality".to_string(), serde_json::json!(q));
                                trigger_rescan = true;
                            }
                        }
                    });
                }
                "mjpeg" => {
                    let mut q = v.params.get("qscale").and_then(|x| x.as_i64()).unwrap_or(2) as i32;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("q (2 = migliore):");
                        if ui.add(egui::Slider::new(&mut q, 2..=31)).changed() {
                            v.params.insert("qscale".to_string(), serde_json::json!(q));
                            trigger_rescan = true;
                        }
                    });
                }
                "avif" => {
                    let mut q = v.params.get("crf").and_then(|x| x.as_i64()).unwrap_or(24) as i32;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("CRF (più basso = migliore):");
                        if ui.add(egui::Slider::new(&mut q, 0..=63)).changed() {
                            v.params.insert("crf".to_string(), serde_json::json!(q));
                            trigger_rescan = true;
                        }
                    });
                }
                "jxl" => {
                    let mut d = v.params.get("distance").and_then(|x| x.as_f64()).unwrap_or(1.0) as f32;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Distanza (0 = senza perdita, 1 = identico a vista):");
                        if ui.add(egui::Slider::new(&mut d, 0.0..=6.0).step_by(0.1)).changed() {
                            v.params.insert("distance".to_string(), serde_json::json!(d));
                            trigger_rescan = true;
                        }
                    });
                }
                "tiff" => {
                    let cur = v.params.get("compression_algo").and_then(|x| x.as_str()).unwrap_or("deflate").to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Compressione (senza perdita):");
                        for c in ["deflate", "lzw", "packbits", "raw"] {
                            if ui.selectable_label(cur == c, c).clicked() {
                                v.params.insert("compression_algo".to_string(), serde_json::json!(c));
                                trigger_rescan = true;
                            }
                        }
                    });
                }
                "gif" | "apng" | "bmp" => {
                    crate::ui::widgets::hint(ui, "Questo formato non ha parametri di qualità.");
                }
                _ => {
                    let mut lvl = v.params.get("compression_level").and_then(|x| x.as_i64()).unwrap_or(9) as i32;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Compressione:");
                        if ui.add(egui::Slider::new(&mut lvl, 0..=9)).changed() {
                            v.params.insert("compression_level".to_string(), serde_json::json!(lvl));
                        }
                    });
                }
            }
        }
    });
    if let Some(prof) = app.batch_settings.profiles.get_mut(&MediaKind::Image) {
        if crate::ui::options_panel::render(ui, &mut prof.options, crate::ui::options_panel::OptKind::Image, "batch_i") {
            trigger_rescan = true;
        }
    }
    trigger_rescan
}

// ---------------------------------------------------------------------------
// 3. DESTINAZIONE & NOMI
// ---------------------------------------------------------------------------
fn render_destination_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        crate::ui::widgets::step_title(ui, 4, "Destinazione");
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            let is_subfolder = app.batch_settings.dest.folder.is_none();
            if ui.radio(is_subfolder, "Sottocartella dentro l'origine:").clicked() {
                app.batch_settings.dest.folder = None;
                app.trigger_batch_scan();
            }
            if is_subfolder && ui.text_edit_singleline(&mut app.batch_settings.dest.subfolder_name).changed() {
                app.trigger_batch_scan();
            }
        });

        ui.horizontal_wrapped(|ui| {
            let is_custom = app.batch_settings.dest.folder.is_some();
            if ui.radio(is_custom, "Cartella personalizzata:").clicked() && !is_custom {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    app.batch_settings.dest.folder = Some(dir);
                    app.trigger_batch_scan();
                }
            }
            if let Some(ref dir) = app.batch_settings.dest.folder {
                ui.label(RichText::new(dir.to_string_lossy().to_string()).monospace());
                if ui.button("Cambia...").clicked() {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        app.batch_settings.dest.folder = Some(d);
                        app.trigger_batch_scan();
                    }
                }
                if ui.small_button("✖").clicked() {
                    app.batch_settings.dest.folder = None;
                    app.trigger_batch_scan();
                }
            }
        });

        ui.add_space(2.0);
        if ui.checkbox(&mut app.batch_settings.dest.keep_tree, "Mantieni la struttura ad albero delle cartelle").changed() {
            app.trigger_batch_scan();
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Modello nome file:");
            if ui.text_edit_singleline(&mut app.batch_settings.dest.naming_template).changed() {
                app.trigger_batch_scan();
            }
        });
        ui.small(RichText::new("Segnaposti: {nome}, {codec}, {qualita}, {risoluzione}, {n}").color(Color32::GRAY));

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Se il file esiste già:");
            egui::ComboBox::from_id_salt("batch_collision_combo")
                .selected_text(match app.batch_settings.dest.collision_policy {
                    CollisionPolicy::Rename => "Rinomina aggiungendo (2)",
                    CollisionPolicy::Skip => "Salta file",
                    CollisionPolicy::Overwrite => "Sovrascrivi",
                })
                .show_ui(ui, |ui| {
                    if ui.selectable_value(&mut app.batch_settings.dest.collision_policy, CollisionPolicy::Rename, "Rinomina aggiungendo (2)").clicked() {
                        app.trigger_batch_scan();
                    }
                    if ui.selectable_value(&mut app.batch_settings.dest.collision_policy, CollisionPolicy::Skip, "Salta file").clicked() {
                        app.trigger_batch_scan();
                    }
                    if ui.selectable_value(&mut app.batch_settings.dest.collision_policy, CollisionPolicy::Overwrite, "Sovrascrivi").clicked() {
                        app.trigger_batch_scan();
                    }
                });
        });

        if app.batch_settings.dest.collision_policy == CollisionPolicy::Overwrite {
            ui.colored_label(Color32::from_rgb(255, 170, 80), "⚠ Attenzione: i file di output esistenti con lo stesso nome verranno sovrascritti!");
        }
    });
}

// ---------------------------------------------------------------------------
// RIGHT COLUMN: PIANO LIVE
// ---------------------------------------------------------------------------
fn render_plan_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            crate::ui::widgets::section_title(ui, "Piano di conversione (live)");
            if let Some(ref plan) = app.batch_plan_v2 {
                ui.label(RichText::new(format!("({} elementi)", plan.items.len())).small().color(Color32::GRAY));
            }
        });
        ui.add_space(2.0);

        let Some(plan) = app.batch_plan_v2.clone() else {
            ui.label(RichText::new("Seleziona una cartella per generare il piano in tempo reale.").italics().color(Color32::GRAY));
            return;
        };

        if plan.out_of_scope_count > 0 {
            ui.label(
                RichText::new(format!(
                    "{} file di altro tipo ignorati (sezione «{}»)",
                    plan.out_of_scope_count,
                    app.batch_settings.scope.label()
                ))
                .small()
                .color(Color32::GRAY),
            );
        }

        if plan.raw_count > 0 {
            crate::ui::widgets::callout(
                ui,
                crate::ui::widgets::WARN,
                &format!(
                    "{} foto RAW non verranno convertite: ffmpeg ne sbaglierebbe i colori. Esportale prima in TIFF o JPEG con darktable, RawTherapee o Lightroom.",
                    plan.raw_count
                ),
            );
            ui.add_space(4.0);
        }

        if plan.items.is_empty() {
            ui.colored_label(crate::ui::widgets::WARN, "Nessun file da convertire per la sezione e le estensioni scelte.");
            return;
        }

        let mut toggle_exclude_path = None;

        // Table showing plan items
        egui::ScrollArea::vertical()
            .id_salt("batch_plan_items_scroll")
            .max_height(220.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("File sorgente").strong());
                    ui.separator();
                    ui.label(RichText::new("Tipo").strong());
                    ui.separator();
                    ui.label(RichText::new("Stato").strong());
                    ui.separator();
                    ui.label(RichText::new("Dimensione ▶ stima").strong());
                });
                ui.separator();

                for item in &plan.items {
                    let file_name = item.input.file_name().unwrap_or_default().to_string_lossy().to_string();
                    let is_excluded = app.batch_settings.overrides.get(&item.input).map(|o| o.exclude).unwrap_or(false);

                    ui.horizontal_wrapped(|ui| {
                        let name_label = if is_excluded {
                            RichText::new(&file_name).strikethrough().color(Color32::GRAY)
                        } else {
                            RichText::new(&file_name)
                        };
                        ui.label(name_label);

                        ui.label(RichText::new(item.media_kind.as_str()).small().color(Color32::from_rgb(140, 200, 255)));

                        let (badge_text, badge_color) = if is_excluded {
                            ("ESCLUSO", Color32::GRAY)
                        } else {
                            match item.state {
                                PlanState::New => ("NUOVO", Color32::GREEN),
                                PlanState::ExistsSkip => ("SALTA (Esiste)", Color32::from_rgb(180, 180, 80)),
                                PlanState::ExistsOverwrite => ("SOVRASCRIVI", Color32::from_rgb(255, 120, 80)),
                                PlanState::Renamed => ("RINOMINA", Color32::from_rgb(100, 180, 255)),
                            }
                        };
                        ui.colored_label(badge_color, RichText::new(badge_text).small().strong());

                        let est = if item.is_copy_only {
                            format!("{} ▶ copia", format_bytes(item.input_size_bytes))
                        } else {
                            format!(
                                "{} ▶ ~{}",
                                format_bytes(item.input_size_bytes),
                                format_bytes(item.estimated_output_bytes)
                            )
                        };
                        ui.label(RichText::new(est).small().color(Color32::GRAY));

                        // Quick exclude / include toggle
                        if ui.small_button(if is_excluded { "Ripristina" } else { "Escludi" }).clicked() {
                            toggle_exclude_path = Some(item.input.clone());
                        }
                    });
                }
            });

        if let Some(path) = toggle_exclude_path {
            let entry = app.batch_settings.overrides.entry(path).or_insert_with(|| {
                ffgui_core::batch::BatchProfileOverride { exclude: false, profile: None }
            });
            entry.exclude = !entry.exclude;
            app.trigger_batch_scan();
        }
    });
}

// ---------------------------------------------------------------------------
// RIGHT COLUMN: RIEPILOGO & CONTROLLO DISCO
// ---------------------------------------------------------------------------
fn render_summary_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        crate::ui::widgets::section_title(ui, "Riepilogo e spazio");
        ui.add_space(2.0);

        let Some(ref plan) = app.batch_plan_v2 else {
            ui.label(RichText::new("Nessun piano attivo").italics().color(Color32::GRAY));
            return;
        };

        let to_process = plan.items.iter().filter(|i| i.state != PlanState::ExistsSkip).count();
        let skipped = plan.items.len() - to_process;

        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "Totale: {} file ({} da convertire, {} saltati)",
                plan.items.len(), to_process, skipped
            ));
        });

        let est_output_str = format_bytes(plan.total_estimated_output_bytes);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("Spazio stimato output: ~{}", est_output_str)).strong())
                .on_hover_text("Stima veloce dai formati (±40%): la dimensione reale dipende dal contenuto");
            if plan.total_input_bytes > 0 {
                let ratio = plan.total_estimated_output_bytes as f64 / plan.total_input_bytes as f64;
                ui.label(RichText::new(format!("({:.0}% del sorgente)", ratio * 100.0)).small());
            }

            if let Some(free_bytes) = plan.available_dest_space_bytes {
                let free_str = format_bytes(free_bytes);
                if plan.total_estimated_output_bytes > free_bytes {
                    ui.colored_label(Color32::RED, RichText::new(format!("✖ Spazio insufficiente (libero: {})", free_str)).strong());
                } else {
                    ui.colored_label(Color32::GREEN, RichText::new(format!("✔ Spazio libero: {}", free_str)).strong());
                }
            }
        });
    });
}

// ---------------------------------------------------------------------------
// RIGHT COLUMN: ANTEPRIMA COMANDO
// ---------------------------------------------------------------------------
fn render_cmd_preview_section(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            crate::ui::widgets::section_title(ui, "Anteprima comando FFmpeg");
            if app.settings.gpu_enabled {
                ui.colored_label(Color32::from_rgb(100, 220, 150), RichText::new("⚡ GPU").small().strong());
            }
        });
        ui.add_space(2.0);

        let preview_kind = match app.batch_settings.scope {
            BatchScope::Audio => MediaKind::Audio,
            BatchScope::Image => MediaKind::Image,
            _ => MediaKind::Video,
        };
        let cmd_preview = if let Some(prof) = app.batch_settings.profiles.get(&preview_kind) {
            let hw_flag = match app.settings.hwaccel_decode.as_str() {
                "disabled" | "none" => "",
                "cuda" => "-hwaccel cuda ",
                "vaapi" => "-hwaccel vaapi ",
                "qsv" => "-hwaccel qsv ",
                _ => "-hwaccel auto ",
            };

            let a_codec = match &prof.audio_rule {
                AudioRule::CopyAll => "copy",
                AudioRule::EncodeAll { codec_id, .. } => codec_id.as_str(),
                AudioRule::EncodeFirstCopyRest { codec_id, .. } => codec_id.as_str(),
            };
            let auto_note = if matches!(prof.video_quality, QualityMode::Auto(_)) || prof.audio_quality == AudioQualityMode::Auto {
                "   # qualità Auto: calcolata per ogni file"
            } else {
                ""
            };

            match preview_kind {
                MediaKind::Audio => format!("ffmpeg -i {{INPUT}} -vn -c:a {} {{OUTPUT}}.{}{}", a_codec, prof.target_container, auto_note),
                MediaKind::Image => format!(
                    "ffmpeg -i {{INPUT}} -c:v {} -frames:v 1 {{OUTPUT}}.{}{}",
                    prof.video_rule.as_ref().map(|v| v.codec_id.as_str()).unwrap_or("copy"),
                    prof.target_container,
                    auto_note
                ),
                _ => {
                    let v_codec = prof.video_rule.as_ref().map(|v| v.codec_id.as_str()).unwrap_or("copy");
                    format!(
                        "ffmpeg {}-i {{INPUT}} -c:v {} -c:a {} {{OUTPUT}}.{}{}",
                        hw_flag, v_codec, a_codec, prof.target_container, auto_note
                    )
                }
            }
        } else {
            "ffmpeg -i {INPUT} -c copy {OUTPUT}".to_string()
        };

        egui::Frame::canvas(ui.style())
            .fill(Color32::from_rgb(20, 22, 26))
            .stroke(egui::Stroke::new(1.0, Color32::from_rgb(50, 54, 62)))
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&cmd_preview).monospace().color(Color32::from_rgb(210, 225, 245)));
            });
    });
}

// ---------------------------------------------------------------------------
// RIGHT COLUMN: CONTROLLI DI ESECUZIONE & AVVIO
// ---------------------------------------------------------------------------
fn render_execution_controls(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    crate::ui::widgets::card(ui, |ui| {
        crate::ui::widgets::section_title(ui, "Esecuzione");
        ui.add_space(4.0);

        egui::Grid::new("batch_exec_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("File in parallelo");
            ui.add(egui::Slider::new(&mut app.settings.parallel_jobs, 1..=8));
            ui.end_row();
            ui.label("Sessioni GPU al massimo");
            ui.add(egui::Slider::new(&mut app.settings.max_gpu_sessions, 1..=4));
            ui.end_row();
        });

        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Se un file fallisce:");
            ui.selectable_value(&mut app.batch_settings.run.on_error, OnErrorPolicy::Continue, "Continua");
            ui.selectable_value(&mut app.batch_settings.run.on_error, OnErrorPolicy::Stop, "Interrompi");
        });

        ui.add_space(2.0);
        ui.checkbox(&mut app.settings.auto_cpu_fallback, RichText::new("Fallback automatico su CPU se la codifica GPU fallisce").strong());

        ui.add_space(2.0);
        ui.checkbox(&mut app.batch_settings.run.verify_outputs, "Verifica ogni file prodotto (durata, tracce, integrità)")
            .on_hover_text("Un file che non supera la verifica resta come .part e viene segnalato come errore");
        ui.checkbox(&mut app.batch_settings.run.generate_report, "Crea file di log e di informazioni del batch")
            .on_hover_text("Nella cartella di destinazione: ffgui_batch_<data>.log e ..._info.txt con, per ogni file, cosa è stato fatto e con quali parametri");
        ui.horizontal_wrapped(|ui| {
            use ffgui_core::verify::QualityCheck;
            ui.label("Misura qualità video:");
            let has_vmaf = ffgui_core::catalog::has_ffmpeg_filter("libvmaf");
            ui.selectable_value(&mut app.batch_settings.run.quality_check, QualityCheck::Off, "No");
            ui.selectable_value(&mut app.batch_settings.run.quality_check, QualityCheck::Ssim, "SSIM (veloce)");
            let vmaf_label = if has_vmaf { "VMAF (preciso)" } else { "VMAF (non disponibile: userà SSIM)" };
            ui.selectable_value(&mut app.batch_settings.run.quality_check, QualityCheck::Vmaf, vmaf_label);
        });
        if app.batch_settings.run.quality_check != ffgui_core::verify::QualityCheck::Off {
            crate::ui::widgets::hint(ui, "Confronta ogni video con il sorgente dopo la conversione: allunga i tempi (circa +30-60%).");
        }
        ui.horizontal_wrapped(|ui| {
            crate::ui::widgets::hint(ui, "Le stime di dimensione si tarano da sole confrontandole con i file reali.");
            if ui.small_button("Azzera taratura").clicked() {
                ffgui_core::calibration::reset();
                app.set_toast("Taratura delle stime azzerata");
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        // Big Action Buttons
        let has_plan = app.batch_plan_v2.as_ref().map(|p| !p.items.is_empty()).unwrap_or(false);
        ui.horizontal_wrapped(|ui| {
            let start_btn = egui::Button::new(RichText::new("▶ Avvia Batch Adesso").color(Color32::GREEN).strong())
                .min_size(egui::vec2(160.0, 32.0));
            if ui.add_enabled(has_plan && !app.is_running, start_btn).clicked() {
                app.enqueue_batch_plan_v2(true);
            }

            let queue_btn = egui::Button::new(RichText::new("➕ Aggiungi a Coda").color(Color32::from_rgb(100, 200, 255)).strong())
                .min_size(egui::vec2(140.0, 32.0));
            if ui.add_enabled(has_plan, queue_btn).clicked() {
                app.enqueue_batch_plan_v2(false);
            }
        });
    });
}

/// Riga dei preset batch: carica, salva con nome, elimina.
fn render_batch_presets(ui: &mut egui::Ui, app: &mut FfGuiApp) -> bool {
    use ffgui_core::storage::Storage;
    let mut changed = false;
    if app.batch_presets.is_none() {
        app.batch_presets = Some(Storage::list_batch_presets());
    }
    let list = app.batch_presets.clone().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("I miei preset:").strong());
        if list.is_empty() {
            ui.label(RichText::new("nessuno salvato").small().weak());
        }
        for name in &list {
            let resp = ui
                .button(name)
                .on_hover_text("Carica queste regole (le cartelle restano quelle scelte). Clic destro per eliminare");
            if resp.clicked() {
                if let Some(p) = Storage::load_batch_preset(name) {
                    p.apply_to(&mut app.batch_settings);
                    app.batch_preset_name = name.clone();
                    app.set_toast(format!("Preset «{}» caricato", name));
                    changed = true;
                }
            }
            resp.context_menu(|ui| {
                if ui.button("🗑 Elimina").clicked() {
                    let _ = Storage::delete_batch_preset(name);
                    app.batch_presets = None;
                    ui.close_menu();
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.batch_preset_name).hint_text("nome del preset").desired_width(180.0));
        let can_save = !app.batch_preset_name.trim().is_empty();
        if ui
            .add_enabled(can_save, egui::Button::new("💾 Salva regole come preset"))
            .on_hover_text("Salva regole per tipo, opzioni avanzate, ambito, nomi dei file e opzioni di esecuzione")
            .clicked()
        {
            let preset = ffgui_core::batch::BatchPreset::from_settings(&app.batch_preset_name, &app.batch_settings);
            match Storage::save_batch_preset(&preset) {
                Ok(()) => {
                    app.set_toast(format!("Preset «{}» salvato", preset.name));
                    app.batch_presets = None;
                }
                Err(e) => app.set_toast(format!("Salvataggio non riuscito: {}", e)),
            }
        }
    });
    changed
}
