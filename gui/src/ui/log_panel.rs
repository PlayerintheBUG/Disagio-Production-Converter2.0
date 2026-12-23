use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::i18n::tr;
use ffgui_core::model::StreamKind;
use ffgui_core::trf;

/// Stato dell'ultima conversione (esito, codice d'uscita) con il pulsante
/// "Riprova con CPU" quando una codifica GPU fallisce.
pub fn render_status(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.horizontal(|ui| {
            // Status indication
            if app.is_running {
                ui.colored_label(Color32::from_rgb(100, 255, 150), RichText::new(tr("⚫ In esecuzione...", "⚫ Running...")).strong());
            } else if let Some(ref status) = app.exit_status {
                let is_failure = match status {
                    Ok(code) => *code != 0,
                    Err(_) => true,
                };

                match status {
                    Ok(code) => {
                        if *code == 0 {
                            ui.colored_label(Color32::GREEN, RichText::new(tr("✔ Completato con successo (0)", "✔ Completed successfully (0)")).strong());
                        } else {
                            ui.colored_label(Color32::RED, RichText::new(trf!("✖ Uscita con codice {}", "✖ Exit code {}", code)).strong());
                        }
                    }
                    Err(err) => {
                        ui.colored_label(Color32::RED, RichText::new(format!("✖ {}", err)).strong());
                    }
                }

                // When GPU encoding fails, offer "Riprova con la CPU"
                if is_failure {
                    let current_gpu_codec = app.stream_controls.iter()
                        .find(|c| c.kind == StreamKind::Video && c.enabled)
                        .and_then(|c| {
                            if let Some(def) = app.catalog.get_codec(&c.codec_id) {
                                if def.hw.is_some() {
                                    return Some(c.codec_id.clone());
                                }
                            }
                            None
                        });

                    if let Some(gpu_id) = current_gpu_codec {
                        if let Some(cpu_counterpart) = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(&gpu_id) {
                            if ui.button(RichText::new(trf!("🔄 Riprova con CPU ({})", "🔄 Retry with CPU ({})", cpu_counterpart)).color(Color32::from_rgb(255, 180, 50)).strong()).clicked() {
                                let catalog = app.catalog.clone();
                                if let Some(v_ctrl) = app.stream_controls.iter_mut().find(|c| c.kind == StreamKind::Video && c.enabled) {
                                    v_ctrl.change_codec(cpu_counterpart, &catalog);
                                }
                                app.start_current_job();
                            }
                        }
                    }
                }
            }
        });
}

/// Terminale di ffmpeg: filtro, copia, righe colorate e rimedi a un clic.
pub fn render_terminal(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    ui.vertical(|ui| {
        // Terminal Window Container
        egui::Frame::canvas(ui.style())
            .fill(ui.visuals().extreme_bg_color)
            .stroke(egui::Stroke::NONE)
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(0.0)
            .show(ui, |ui| {
                // Terminal Header Bar
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("🔍").color(Color32::GRAY));
                            ui.add(
                                egui::TextEdit::singleline(&mut app.log_filter)
                                    .hint_text(tr("Filtra output log...", "Filter log output..."))
                                    .desired_width(140.0),
                            );
                            if !app.log_filter.is_empty() && ui.small_button("✖").clicked() {
                                app.log_filter.clear();
                            }

                            // Total lines / Filtered stats
                            let total_lines = app.logs.len();
                            let filter_lower = app.log_filter.trim().to_lowercase();
                            let is_filtered = !filter_lower.is_empty();
                            if is_filtered {
                                let match_count = app.logs.iter().filter(|(l, _)| l.to_lowercase().contains(&filter_lower)).count();
                                ui.small(RichText::new(trf!("({}/{} righe)", "({}/{} lines)", match_count, total_lines)).color(Color32::from_rgb(100, 200, 255)));
                            } else {
                                ui.small(RichText::new(trf!("({} righe)", "({} lines)", total_lines)).color(Color32::GRAY));
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(tr("Pulisci", "Clear")).clicked() {
                                    app.logs.clear();
                                    app.exit_status = None;
                                }

                                if ui.button(tr("Copia log", "Copy log")).clicked() {
                                    let full_log: String = if is_filtered {
                                        app.logs.iter()
                                            .filter(|(l, _)| l.to_lowercase().contains(&filter_lower))
                                            .map(|(l, _)| l.as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    } else {
                                        app.logs.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join("\n")
                                    };
                                    ui.ctx().copy_text(full_log);
                                    app.set_toast(tr("Log terminale copiato negli appunti!", "Terminal log copied to clipboard!"));
                                }

                                ui.checkbox(&mut app.auto_scroll_log, "Auto-scroll");
                            });
                        });
                    });

                // Terminal Body
                let avail_h = (ui.available_height() - 8.0).max(140.0);
                let scroll_area = egui::ScrollArea::vertical()
                    .stick_to_bottom(app.auto_scroll_log)
                    .max_height(avail_h);

                let filter_lower = app.log_filter.trim().to_lowercase();
                let filtered_indices: Vec<usize> = if filter_lower.is_empty() {
                    (0..app.logs.len()).collect()
                } else {
                    app.logs
                        .iter()
                        .enumerate()
                        .filter(|(_, (l, _))| l.to_lowercase().contains(&filter_lower))
                        .map(|(i, _)| i)
                        .collect()
                };

                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        if app.logs.is_empty() {
                            scroll_area.show(ui, |ui| {
                                ui.label(
                                    RichText::new(tr("Terminal log pronto. I messaggi e l'output in tempo reale di ffmpeg appariranno qui.", "Terminal log ready. ffmpeg messages and real-time output will appear here."))
                                        .monospace()
                                        .color(Color32::from_rgb(110, 115, 125)),
                                );
                            });
                        } else if filtered_indices.is_empty() {
                            scroll_area.show(ui, |ui| {
                                ui.label(
                                    RichText::new(tr("Nessuna riga di log corrisponde al filtro inserito.", "No log line matches the entered filter."))
                                        .monospace()
                                        .color(Color32::from_rgb(180, 150, 100)),
                                );
                            });
                        } else {
                            let row_height = 16.0;
                            let num_rows = filtered_indices.len();
                            scroll_area.show_rows(ui, row_height, num_rows, |ui, row_range| {
                                for r in row_range {
                                    if let Some(&orig_idx) = filtered_indices.get(r) {
                                        if let Some((line, is_stderr)) = app.logs.get(orig_idx) {
                                            let line_lower = line.to_lowercase();
                                            let stripped = {
                                                let t = line.trim_start();
                                                if t.starts_with('[') && t.contains("] ") {
                                                    t.split_once("] ").map(|(_, r)| r).unwrap_or(t).trim_start()
                                                } else {
                                                    t
                                                }
                                            };
                                            let stripped_lower = stripped.to_lowercase();

                                            let is_cmd = line.starts_with("$ ") || stripped.starts_with("$ ");
                                            let is_err = line.contains("[error]")
                                                || line.contains("[fatal]")
                                                || line.contains("[panic]")
                                                || line_lower.starts_with("error:")
                                                || line_lower.contains("conversion failed")
                                                || (line_lower.contains("failed") && !line_lower.contains("0 failed"));
                                            let is_warn = line.contains("[warning]")
                                                || line_lower.starts_with("warning:")
                                                || line_lower.contains("deprecated");
                                            let is_stream = stripped.starts_with("Stream #")
                                                || stripped.starts_with("Input #")
                                                || stripped.starts_with("Output #")
                                                || stripped.starts_with("Duration:")
                                                || stripped.starts_with("Metadata:")
                                                || stripped.starts_with("Stream mapping:");
                                            let is_banner = stripped_lower.starts_with("ffmpeg version")
                                                || stripped_lower.starts_with("built with")
                                                || stripped_lower.starts_with("configuration:")
                                                || stripped_lower.starts_with("libav");
                                            let is_progress = stripped.starts_with("frame=")
                                                || stripped.starts_with("size=")
                                                || (stripped.contains("fps=") && stripped.contains("time="));

                                            let color = if is_cmd {
                                                Color32::from_rgb(255, 220, 100) // Golden Yellow for command line
                                            } else if is_err {
                                                Color32::from_rgb(255, 95, 87) // Terminal Red
                                            } else if is_warn {
                                                Color32::from_rgb(255, 189, 46) // Terminal Yellow
                                            } else if is_banner {
                                                Color32::from_rgb(140, 160, 180) // Steel gray for banner
                                            } else if is_stream {
                                                Color32::from_rgb(90, 200, 250) // Sky Blue
                                            } else if is_progress {
                                                Color32::from_rgb(57, 211, 83) // Soft Green
                                            } else if *is_stderr {
                                                Color32::from_rgb(215, 225, 235) // Terminal Light Gray
                                            } else {
                                                Color32::from_rgb(100, 220, 255) // Cyan
                                            };

                                            let color = crate::ui::preview_panel::readable(color, ui.visuals().dark_mode);
                                            ui.label(RichText::new(line).monospace().size(12.0).color(color));
                                        }
                                    }
                                }
                            });
                        }
                    });
            });

        // 4.4: Common Error Catalog with 1-Click Remediation
        render_common_error_remediation(ui, app);

        // 4.4: Common Error Catalog with 1-Click Remediation
        render_common_error_remediation(ui, app);
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RemediationAction {
    DisableCoverArt,
    SwitchToCpu(String),
    CreateOutputDir(std::path::PathBuf),
    FixFilterStreamcopyConflict,
    SingleWaveAudio,
    DisableHwAccel,
}

fn render_common_error_remediation(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    if app.is_running {
        return;
    }

    let is_failure = match app.exit_status {
        Some(Ok(code)) => code != 0,
        Some(Err(_)) => true,
        None => false,
    };

    if !is_failure || app.logs.is_empty() {
        return;
    }

    let log_text = app.logs.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(" ");
    let mut detected_issue: Option<(&str, &str, &str, RemediationAction)> = None;

    if log_text.contains("Unsupported codec id in stream")
        || (log_text.contains("Automatic encoder selection failed") && app.stream_controls.iter().any(|c| c.kind == StreamKind::CoverArt && c.enabled))
    {
        detected_issue = Some((
            tr("🖼️ Flusso Copertina non supportato dal contenitore", "🖼️ Cover art stream not supported by the container"),
            tr("Il formato del file di uscita non supporta l'inclusione di immagini di copertina come traccia video.", "The output file format does not support including cover art images as a video track."),
            tr("🛠️ Disattiva Copertina e Riprova", "🛠️ Turn off cover art and retry"),
            RemediationAction::DisableCoverArt,
        ));
    } else if log_text.contains("libcuda.so.1")
        || log_text.contains("cudaErrorNoDevice")
        || log_text.contains("No NVENC capable")
        || log_text.contains("Device creation failed")
        || log_text.contains("Driver does not support the required nvenc API")
    {
        let current_codec = app.stream_controls.iter()
            .find(|c| c.kind == StreamKind::Video && c.enabled)
            .map(|c| c.codec_id.clone())
            .unwrap_or_else(|| "hevc_nvenc".to_string());

        let cpu_target = ffgui_core::backends::gpu::GpuBackend::get_cpu_counterpart(&current_codec)
            .unwrap_or("libx264")
            .to_string();

        detected_issue = Some((
            tr("⚡ Accelerazione Hardware GPU (NVIDIA) non disponibile", "⚡ GPU hardware acceleration (NVIDIA) not available"),
            tr("I driver GPU o la scheda video non supportano o non permettono l'accesso all'encoder hardware NVENC.", "GPU drivers or the graphics card do not support or do not allow access to the NVENC hardware encoder."),
            tr("🔄 Passa alla codifica CPU e Riprova", "🔄 Switch to CPU encoding and retry"),
            RemediationAction::SwitchToCpu(cpu_target),
        ));
    } else if log_text.contains("No such file or directory") {
        if let Some(ref out_path) = app.output_path {
            if let Some(parent) = out_path.parent() {
                detected_issue = Some((
                    tr("📁 Cartella di destinazione mancante o non raggiungibile", "📁 Destination folder missing or unreachable"),
                    tr("La cartella in cui salvare il file convertito non esiste ancora sul disco.", "The folder for the converted file does not exist yet."),
                    tr("📁 Crea Cartella e Riprova", "📁 Create the folder and retry"),
                    RemediationAction::CreateOutputDir(parent.to_path_buf()),
                ));
            }
        }
    } else if log_text.contains("Filtering and streamcopy cannot be used together") {
        detected_issue = Some((
            tr("⚙ Conflitto tra Filtri Video e Copia Flusso (Streamcopy)", "⚙ Video filters and stream copy cannot be used together"),
            tr("Non è possibile applicare filtri (come il ridimensionamento) mantenendo la modalità 'Copia Flusso'.", "It is not possible to apply filters (such as resizing) while keeping 'Stream Copy' mode."),
            tr("🛠️ Passa a Codifica Attiva (libx264) e Riprova", "🛠️ Switch to encoding (libx264) and retry"),
            RemediationAction::FixFilterStreamcopyConflict,
        ));
    } else if log_text.contains("WAVE files have exactly one stream") || log_text.contains("too many streams for wave") {
        detected_issue = Some((
            tr("🎵 Il contenitore WAV supporta esclusivamente un flusso audio", "🎵 The WAV container supports exactly one audio stream"),
            tr("Nel file sono stati selezionati più flussi audio o flussi video non compatibili con WAV.", "More than one audio stream, or a video stream, is selected: WAV does not accept them."),
            tr("🛠️ Mantieni solo 1° Traccia Audio e Riprova", "🛠️ Keep only the first audio track and retry"),
            RemediationAction::SingleWaveAudio,
        ));
    } else if log_text.contains("Device setup failed for pb")
        || log_text.contains("Cannot open /dev/dri")
        || log_text.contains("Failed to initialise VAAPI")
    {
        detected_issue = Some((
            tr("🔌 Dispositivo di Decodifica Hardware (VAAPI) non accessibile", "🔌 Hardware decoding device (VAAPI) not accessible"),
            tr("Il dispositivo grafico /dev/dri non è accessibile o non supporta la decodifica richiesta.", "The graphics device /dev/dri is not accessible or does not support the requested decoding."),
            tr("🛠️ Disabilita Decodifica Hardware e Riprova", "🛠️ Turn off hardware decoding and retry"),
            RemediationAction::DisableHwAccel,
        ));
    }

    if let Some((title, explanation, btn_label, action)) = detected_issue {
        ui.add_space(4.0);
        egui::Frame::canvas(ui.style())
            .fill(Color32::from_rgb(32, 24, 20))
            .stroke(egui::Stroke::new(1.0, Color32::from_rgb(255, 120, 60)))
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(title).strong().color(Color32::from_rgb(255, 180, 80)));
                        ui.label(RichText::new(explanation).size(11.5).color(Color32::from_rgb(220, 220, 220)));
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(RichText::new(btn_label).color(Color32::GREEN).strong()).clicked() {
                            match action {
                                RemediationAction::DisableCoverArt => {
                                    for c in &mut app.stream_controls {
                                        if c.kind == StreamKind::CoverArt {
                                            c.enabled = false;
                                        }
                                    }
                                    app.set_toast(tr("Copertina disattivata. Riavvio codifica...", "Cover art disabled. Restarting encoding..."));
                                    app.start_current_job();
                                }
                                RemediationAction::SwitchToCpu(cpu_codec) => {
                                    let catalog = app.catalog.clone();
                                    app.settings.gpu_enabled = false;
                                    if let Some(v) = app.stream_controls.iter_mut().find(|c| c.kind == StreamKind::Video && c.enabled) {
                                        v.change_codec(&cpu_codec, &catalog);
                                    }
                                    app.set_toast(trf!("Passato alla codifica CPU ({cpu_codec}). Riavvio...", "Switched to CPU encoding ({cpu_codec}). Restarting..."));
                                    app.start_current_job();
                                }
                                RemediationAction::CreateOutputDir(dir) => {
                                    let _ = std::fs::create_dir_all(&dir);
                                    app.set_toast(tr("Cartella creata con successo. Riavvio...", "Folder created successfully. Restarting..."));
                                    app.start_current_job();
                                }
                                RemediationAction::FixFilterStreamcopyConflict => {
                                    let catalog = app.catalog.clone();
                                    if let Some(v) = app.stream_controls.iter_mut().find(|c| c.kind == StreamKind::Video && c.enabled) {
                                        v.change_codec("libx264", &catalog);
                                    }
                                    app.set_toast(tr("Codifica video impostata su libx264. Riavvio...", "Video encoding set to libx264. Restarting..."));
                                    app.start_current_job();
                                }
                                RemediationAction::SingleWaveAudio => {
                                    let mut first_audio_found = false;
                                    for c in &mut app.stream_controls {
                                        if c.kind == StreamKind::Audio {
                                            if !first_audio_found {
                                                first_audio_found = true;
                                                c.enabled = true;
                                            } else {
                                                c.enabled = false;
                                            }
                                        } else {
                                            c.enabled = false;
                                        }
                                    }
                                    app.set_toast(tr("Configurato flusso singolo per WAV. Riavvio...", "Configured single stream for WAV. Restarting..."));
                                    app.start_current_job();
                                }
                                RemediationAction::DisableHwAccel => {
                                    app.settings.hwaccel_decode = "disabled".to_string();
                                    app.set_toast(tr("Decodifica hardware disabilitata. Riavvio...", "Hardware decoding disabled. Restarting..."));
                                    app.start_current_job();
                                }
                            }
                        }
                    });
                });
            });
    }
}
