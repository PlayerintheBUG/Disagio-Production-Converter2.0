//! Opzioni di elaborazione aggiuntive (HDR, volume, downmix, lingue, metadati, copertina),
//! comuni al batch e al pannello principale.

use eframe::egui::{self, RichText};
use ffgui_core::model::{HdrMode, LoudnessTarget, ProcessingOptions};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OptKind {
    Video,
    Audio,
    Image,
}

/// Disegna le opzioni in una sezione richiudibile. Ritorna `true` se qualcosa è cambiato.
pub fn render(ui: &mut egui::Ui, opts: &mut ProcessingOptions, kind: OptKind, id: &str) -> bool {
    let mut changed = false;
    let active = count_active(opts, kind);
    let title = if active > 0 {
        format!("⚙ Opzioni avanzate ({} attive)", active)
    } else {
        "⚙ Opzioni avanzate".to_string()
    };
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .id_salt(format!("{}_advanced", id))
        .default_open(false)
        .show(ui, |ui| {
            if kind == OptKind::Video {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Video HDR:");
                    for (mode, label, tip) in [
                        (HdrMode::Auto, "Auto", "Conserva l'HDR se l'encoder lavora a 10 bit (x265, AV1, VP9, NVENC HEVC), altrimenti converte in SDR"),
                        (HdrMode::Keep, "Conserva", "Mantieni sempre l'HDR quando l'encoder lo permette"),
                        (HdrMode::ToneMap, "Converti in SDR", "Tone mapping verso BT.709: colori corretti su schermi normali"),
                    ] {
                        if ui.selectable_label(opts.hdr_mode == mode, label).on_hover_text(tip).clicked() {
                            opts.hdr_mode = mode;
                            changed = true;
                        }
                    }
                });
            }

            if kind != OptKind::Image {
                ui.horizontal(|ui| {
                    ui.label("Normalizza volume:");
                    egui::ComboBox::from_id_salt(format!("{}_loud", id))
                        .selected_text(opts.loudness.label())
                        .show_ui(ui, |ui| {
                            for t in [
                                LoudnessTarget::Off,
                                LoudnessTarget::Streaming,
                                LoudnessTarget::Podcast,
                                LoudnessTarget::Broadcast,
                            ] {
                                if ui.selectable_label(opts.loudness == t, t.label()).clicked() {
                                    opts.loudness = t;
                                    changed = true;
                                }
                            }
                        });
                });
                if ui
                    .checkbox(&mut opts.downmix_stereo, "Riduci 5.1 / 7.1 a stereo")
                    .on_hover_text("Utile per telefoni, cuffie e TV senza impianto surround")
                    .changed()
                {
                    changed = true;
                }
                if opts.loudness != LoudnessTarget::Off || opts.downmix_stereo {
                    crate::ui::widgets::hint(ui, "Si applica solo alle tracce audio ricodificate (non a quelle copiate).");
                }

                // Nel pannello principale le tracce si scelgono a mano: le lingue servono al batch.
                if id != "main" {
                ui.horizontal(|ui| {
                    ui.label("Lingue audio da tenere:");
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut opts.audio_languages).hint_text("tutte (es. ita,eng)").desired_width(140.0))
                        .changed();
                });
                if kind == OptKind::Video {
                    ui.horizontal(|ui| {
                        ui.label("Lingue sottotitoli:");
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut opts.subtitle_languages).hint_text("tutte (es. ita)").desired_width(140.0))
                            .changed();
                    });
                }
                }
            }

            ui.add_space(4.0);
            ui.label(RichText::new("Metadati").strong());
            changed |= ui
                .checkbox(&mut opts.strip_metadata, "Elimina i metadati del sorgente (privacy: GPS, software, autore...)")
                .changed();
            if kind != OptKind::Image {
                changed |= ui.checkbox(&mut opts.title_from_filename, "Titolo = nome del file").changed();
                egui::Grid::new(format!("{}_tags", id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    for (label, field) in [
                        ("Artista", &mut opts.tag_artist),
                        ("Album", &mut opts.tag_album),
                        ("Genere", &mut opts.tag_genre),
                        ("Anno", &mut opts.tag_year),
                        ("Commento", &mut opts.tag_comment),
                    ] {
                        ui.label(label);
                        changed |= ui
                            .add(egui::TextEdit::singleline(field).hint_text("non modificare").desired_width(200.0))
                            .changed();
                        ui.end_row();
                    }
                });
            }
            if kind == OptKind::Audio {
                ui.add_space(4.0);
                changed |= ui
                    .checkbox(&mut opts.cover_from_folder, "Copertina dalla cartella (cover.jpg, folder.jpg...)")
                    .on_hover_text("Se il file non ha già una copertina, incorpora l'immagine trovata accanto al file")
                    .changed();
                ui.horizontal(|ui| {
                    ui.label("Copertina da file:");
                    let shown = if opts.cover_image.is_empty() { "nessuna".to_string() } else { opts.cover_image.clone() };
                    ui.label(RichText::new(shown).small());
                    if ui.small_button("📁 Scegli").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("Immagine", &["jpg", "jpeg", "png"]).pick_file() {
                            opts.cover_image = p.to_string_lossy().to_string();
                            changed = true;
                        }
                    }
                    if !opts.cover_image.is_empty() && ui.small_button("✖").clicked() {
                        opts.cover_image.clear();
                        changed = true;
                    }
                });
            }
        });
    changed
}

fn count_active(o: &ProcessingOptions, kind: OptKind) -> usize {
    let mut n = 0;
    if kind == OptKind::Video && o.hdr_mode != HdrMode::Auto {
        n += 1;
    }
    if kind != OptKind::Image {
        n += (o.loudness != LoudnessTarget::Off) as usize
            + o.downmix_stereo as usize
            + (!o.audio_languages.trim().is_empty()) as usize
            + o.title_from_filename as usize
            + [&o.tag_artist, &o.tag_album, &o.tag_genre, &o.tag_year, &o.tag_comment]
                .iter()
                .filter(|t| !t.trim().is_empty())
                .count();
    }
    if kind == OptKind::Video {
        n += (!o.subtitle_languages.trim().is_empty()) as usize;
    }
    if kind == OptKind::Audio {
        n += o.cover_from_folder as usize + (!o.cover_image.is_empty()) as usize;
    }
    n + o.strip_metadata as usize
}
