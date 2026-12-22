use crate::app::{AppMode, FfGuiApp};
use eframe::egui::{self, Color32, RichText};
use ffgui_core::i18n::tr;
use ffgui_core::model::StreamKind;
use ffgui_core::trf;

/// Elenco delle tracce del file (attivabili una per una), analisi in corso ed errori.
pub fn render_tracks(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.vertical(|ui| {
        if app.is_probing {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.colored_label(Color32::from_rgb(100, 200, 255), tr("Analisi file con ffprobe in corso...", "Analyzing the file with ffprobe..."));
            });
        }

        if let Some(ref err) = app.probe_error {
            ui.label(RichText::new(err).color(Color32::RED));
        }

        // File stats from probe
        if let Some(ref probe) = app.probe_result {

            let out_ext = app.output_path.as_ref()
                .and_then(|p| p.extension().and_then(|e| e.to_str()))
                .unwrap_or(match app.mode {
                    AppMode::Video | AppMode::Subtitles => "mp4",
                    AppMode::Audio => "mp3",
                    AppMode::Image => "webp",
                });
            let caps = ffgui_core::containers::container_caps(out_ext);

            egui::ScrollArea::vertical()
                .id_salt("stream_list").max_height(260.0)
                .show(ui, |ui| {
                    for (i, stream) in probe.streams.iter().enumerate() {
                        let unsupported_warning = if stream.kind == StreamKind::CoverArt && !caps.cover_art {
                            Some(trf!("⚠️ Copertina non supportata da .{}", "⚠️ Cover art not supported by .{}", out_ext))
                        } else if stream.kind == StreamKind::Subtitle && !caps.subtitles {
                            Some(trf!("⚠️ Sottotitoli non supportati da .{}", "⚠️ Subtitles not supported by .{}", out_ext))
                        } else if stream.kind == StreamKind::Video && !caps.video {
                            Some(trf!("⚠️ Video non supportato da .{}", "⚠️ Video not supported by .{}", out_ext))
                        } else {
                            None
                        };

                        let mut ctrl = app.stream_controls.get_mut(i);
                        if unsupported_warning.is_some() {
                            if let Some(ref mut c) = ctrl {
                                c.enabled = false;
                            }
                        }

                        crate::ui::widgets::subtle_frame(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(c) = ctrl {
                                    if unsupported_warning.is_some() {
                                        let mut disabled_val = false;
                                        ui.add_enabled(false, egui::Checkbox::new(&mut disabled_val, ""));
                                    } else {
                                        ui.checkbox(&mut c.enabled, "");
                                    }
                                }

                                let (badge_text, badge_color) = match stream.kind {
                                    StreamKind::Video => (tr("VIDEO", "VIDEO"), Color32::from_rgb(33, 150, 243)),
                                    StreamKind::Audio => (tr("AUDIO", "AUDIO"), Color32::from_rgb(76, 175, 80)),
                                    StreamKind::Subtitle => ("SUB", Color32::from_rgb(255, 152, 0)),
                                    StreamKind::Image => ("IMG", Color32::from_rgb(156, 39, 176)),
                                    StreamKind::Attachment => ("ATTACH", Color32::from_rgb(120, 144, 156)),
                                    StreamKind::CoverArt => (tr("COPERTINA", "COVER"), Color32::from_rgb(233, 30, 99)),
                                    StreamKind::Data => ("DATA", Color32::from_rgb(158, 158, 158)),
                                };

                                ui.colored_label(badge_color, RichText::new(format!("[{}]", badge_text)).strong());

                                let codec_desc = stream.codec_name.as_deref().unwrap_or("?");
                                ui.label(format!("#{} {}", stream.index, codec_desc));

                                if let Some(ref warn) = unsupported_warning {
                                    ui.colored_label(Color32::from_rgb(255, 189, 46), RichText::new(warn).small().italics());
                                }
                            });

                            // Stream specs
                            ui.horizontal_wrapped(|ui| {
                                if let (Some(w), Some(h)) = (stream.width, stream.height) {
                                    ui.small(format!("{}x{}", w, h));
                                }
                                if let Some(fps) = stream.fps {
                                    ui.small(format!("{:.1} fps", fps));
                                }
                                if let Some(ch) = stream.channels {
                                    ui.small(format!("{} ch", ch));
                                }
                                if let Some(sr) = stream.sample_rate {
                                    ui.small(format!("{} Hz", sr));
                                }
                                if let Some(ref lang) = stream.language {
                                    ui.small(format!("[{}]", lang));
                                }
                            });
                        });
                    }
                });
        }

    });
}

/// Nome del file di uscita, cambio destinazione e formato del contenitore.
pub fn render_output(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.horizontal_wrapped(|ui| {
        // Output file configuration
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Salva come", "Save as")).weak());
            if let Some(out) = app.final_output() {
                ui.label(RichText::new(file_name(&out)).strong())
                    .on_hover_text(out.display().to_string());
            }
            if ui.button(tr("Cambia…", "Change…")).clicked() {
                let mut dialog = rfd::FileDialog::new();
                if let Some(ref current_out) = app.output_path {
                    if let Some(parent) = current_out.parent() {
                        dialog = dialog.set_directory(parent);
                    }
                    if let Some(name) = current_out.file_name().and_then(|n| n.to_str()) {
                        dialog = dialog.set_file_name(name);
                    }
                }
                if let Some(file) = dialog.save_file() {
                    // Se il file c'era già, la finestra ha appena chiesto conferma
                    app.overwrite_ok = Some(file.clone());
                    app.output_path = Some(file);
                }
            }

        });

        // Quick container extension changer
        if let Some(ref current_out) = app.output_path {
            let mut selected_ext = current_out
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mkv")
                .to_lowercase();

            let orig_ext = selected_ext.clone();
            egui::ComboBox::from_id_salt("out_container")
                .selected_text(format!(".{}", selected_ext))
                .show_ui(ui, |ui| {
                    match app.mode {
                        AppMode::Video | AppMode::Subtitles => {
                            ui.selectable_value(&mut selected_ext, "mkv".to_string(), ".mkv (Matroska)");
                            ui.selectable_value(&mut selected_ext, "mp4".to_string(), ".mp4 (MPEG-4)");
                            ui.selectable_value(&mut selected_ext, "mov".to_string(), ".mov (QuickTime)");
                            ui.selectable_value(&mut selected_ext, "webm".to_string(), ".webm (WebM)");
                            ui.selectable_value(&mut selected_ext, "avi".to_string(), ".avi (AVI)");
                            ui.selectable_value(&mut selected_ext, "mpg".to_string(), ".mpg (MPEG-PS, DVD)");
                            ui.selectable_value(&mut selected_ext, "ts".to_string(), ".ts (MPEG-TS)");
                            ui.separator();
                            ui.selectable_value(&mut selected_ext, "srt".to_string(), tr(".srt (solo sottotitoli)", ".srt (subtitles only)"));
                            ui.selectable_value(&mut selected_ext, "ass".to_string(), tr(".ass (solo sottotitoli)", ".ass (subtitles only)"));
                            ui.selectable_value(&mut selected_ext, "vtt".to_string(), tr(".vtt (solo sottotitoli)", ".vtt (subtitles only)"));
                        }
                        AppMode::Audio => {
                            ui.selectable_value(&mut selected_ext, "mp3".to_string(), ".mp3 (MP3)");
                            ui.selectable_value(&mut selected_ext, "flac".to_string(), ".flac (FLAC Lossless)");
                            ui.selectable_value(&mut selected_ext, "opus".to_string(), ".opus (Opus)");
                            ui.selectable_value(&mut selected_ext, "m4a".to_string(), ".m4a (AAC)");
                            ui.selectable_value(&mut selected_ext, "wav".to_string(), ".wav (PCM Wave)");
                            ui.selectable_value(&mut selected_ext, "ogg".to_string(), ".ogg (Vorbis)");
                            ui.selectable_value(&mut selected_ext, "ac3".to_string(), ".ac3 (Dolby Digital)");
                            ui.selectable_value(&mut selected_ext, "eac3".to_string(), ".eac3 (Dolby Digital Plus)");
                            ui.selectable_value(&mut selected_ext, "mka".to_string(), ".mka (Matroska audio)");
                            ui.selectable_value(&mut selected_ext, "mp2".to_string(), ".mp2 (MPEG Layer II)");
                        }
                        AppMode::Image => {
                            ui.selectable_value(&mut selected_ext, "webp".to_string(), ".webp (WebP)");
                            ui.selectable_value(&mut selected_ext, "png".to_string(), ".png (PNG)");
                            ui.selectable_value(&mut selected_ext, "jpg".to_string(), ".jpg (JPEG)");
                            ui.selectable_value(&mut selected_ext, "avif".to_string(), ".avif (AVIF)");
                            ui.selectable_value(&mut selected_ext, "jxl".to_string(), ".jxl (JPEG XL)");
                            ui.selectable_value(&mut selected_ext, "tif".to_string(), ".tif (TIFF)");
                            ui.selectable_value(&mut selected_ext, "gif".to_string(), ".gif (GIF)");
                            ui.selectable_value(&mut selected_ext, "apng".to_string(), tr(".apng (PNG animato)", ".apng (animated PNG)"));
                            ui.selectable_value(&mut selected_ext, "bmp".to_string(), ".bmp (BMP)");
                        }
                    }
                });

            if selected_ext != orig_ext {
                let mut new_path = current_out.clone();
                new_path.set_extension(&selected_ext);
                app.output_path = Some(new_path);
            }
        }
    });
    render_existing_file(ui, app);
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Se il nome scelto è già occupato lo dice, e lascia decidere se sostituire il file.
fn render_existing_file(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let (Some(wanted), Some(actual)) = (app.output_path.clone(), app.final_output()) else {
        return;
    };
    let on_disk = wanted.exists();
    if !on_disk && wanted == actual {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if wanted == actual {
            ui.colored_label(crate::ui::widgets::WARN, tr("Il file che c'è già verrà sostituito.", "The existing file will be replaced."));
            if ui.small_button(tr("Tieni entrambi", "Keep both")).clicked() {
                app.overwrite_ok = None;
            }
        } else if on_disk {
            ui.label(RichText::new(trf!("«{}» esiste già.", "“{}” already exists.", file_name(&wanted))).weak());
            if ui.small_button(tr("Sostituiscilo", "Replace it")).clicked() {
                app.overwrite_ok = Some(wanted.clone());
            }
        } else {
            ui.label(RichText::new(trf!("«{}» è già in lavorazione.", "“{}” is already being created.", file_name(&wanted))).weak());
        }
    });
}
