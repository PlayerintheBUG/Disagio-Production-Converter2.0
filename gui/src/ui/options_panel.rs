//! Opzioni di elaborazione aggiuntive (HDR, volume, downmix, lingue, metadati, copertina),
//! comuni al batch e al pannello principale.

use eframe::egui::{self, RichText};
use ffgui_core::i18n::{lookup, tr};
use ffgui_core::model::{HdrMode, LoudnessTarget, ProcessingOptions};
use ffgui_core::trf;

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
        trf!("⚙ Opzioni avanzate ({} attive)", "⚙ Advanced options ({} active)", active)
    } else {
        tr("⚙ Opzioni avanzate", "⚙ Advanced options").to_string()
    };
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .id_salt(format!("{}_advanced", id))
        .default_open(false)
        .show(ui, |ui| {
            if kind == OptKind::Video {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Video HDR:", "Video HDR:"));
                    for (mode, label, tip) in [
                        (HdrMode::Auto, "Auto", tr("Conserva l'HDR se l'encoder lavora a 10 bit (x265, AV1, VP9, NVENC HEVC), altrimenti converte in SDR", "Keeps HDR if the encoder works in 10-bit (x265, AV1, VP9, NVENC HEVC), otherwise converts to SDR")),
                        (HdrMode::Keep, tr("Conserva", "Keep"), tr("Mantieni sempre l'HDR quando l'encoder lo permette", "Always keeps HDR when the encoder allows it")),
                        (HdrMode::ToneMap, tr("Converti in SDR", "Convert to SDR"), tr("Tone mapping verso BT.709: colori corretti su schermi normali", "Tone mapping to BT.709: correct colors on normal screens")),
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
                    ui.label(tr("Normalizza volume:", "Normalize volume:"));
                    egui::ComboBox::from_id_salt(format!("{}_loud", id))
                        .selected_text(lookup(opts.loudness.label()))
                        .show_ui(ui, |ui| {
                            for t in [
                                LoudnessTarget::Off,
                                LoudnessTarget::Streaming,
                                LoudnessTarget::Podcast,
                                LoudnessTarget::Broadcast,
                            ] {
                                if ui.selectable_label(opts.loudness == t, lookup(t.label())).clicked() {
                                    opts.loudness = t;
                                    changed = true;
                                }
                            }
                        });
                });
                if ui
                    .checkbox(&mut opts.downmix_stereo, tr("Riduci 5.1 / 7.1 a stereo", "Mix 5.1 / 7.1 down to stereo"))
                    .on_hover_text(tr("Utile per telefoni, cuffie e TV senza impianto surround", "Useful for phones, headphones and TVs without a surround system"))
                    .changed()
                {
                    changed = true;
                }
                if opts.loudness != LoudnessTarget::Off || opts.downmix_stereo {
                    crate::ui::widgets::hint(ui, tr("Si applica solo alle tracce audio ricodificate (non a quelle copiate).", "Applies only to re-encoded audio tracks (not to copied ones)."));
                }

                // Nel pannello principale le tracce si scelgono a mano: le lingue servono al batch.
                if id != "main" {
                ui.horizontal(|ui| {
                    ui.label(tr("Lingue audio da tenere:", "Audio languages to keep:"));
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut opts.audio_languages).hint_text(tr("tutte (es. ita,eng)", "all (e.g. ita,eng)")).desired_width(140.0))
                        .changed();
                });
                if kind == OptKind::Video {
                    ui.horizontal(|ui| {
                        ui.label(tr("Lingue sottotitoli:", "Subtitle languages:"));
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut opts.subtitle_languages).hint_text(tr("tutte (es. ita)", "all (e.g. ita)")).desired_width(140.0))
                            .changed();
                    });
                }
                }
            }

            ui.add_space(4.0);
            ui.label(RichText::new(tr("Metadati", "Metadata")).strong());
            changed |= ui
                .checkbox(&mut opts.strip_metadata, tr("Elimina i metadati del sorgente (privacy: GPS, software, autore...)", "Remove source metadata (privacy: GPS, software, author...)"))
                .changed();
            if kind != OptKind::Image {
                changed |= ui.checkbox(&mut opts.title_from_filename, tr("Titolo = nome del file", "Title = file name")).changed();
                egui::Grid::new(format!("{}_tags", id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    for (label, field) in [
                        (tr("Artista", "Artist"), &mut opts.tag_artist),
                        ("Album", &mut opts.tag_album),
                        (tr("Genere", "Genre"), &mut opts.tag_genre),
                        (tr("Anno", "Year"), &mut opts.tag_year),
                        (tr("Commento", "Comment"), &mut opts.tag_comment),
                    ] {
                        ui.label(label);
                        changed |= ui
                            .add(egui::TextEdit::singleline(field).hint_text(tr("non modificare", "leave unchanged")).desired_width(200.0))
                            .changed();
                        ui.end_row();
                    }
                });
            }
            if kind == OptKind::Audio {
                ui.add_space(4.0);
                changed |= ui
                    .checkbox(&mut opts.cover_from_folder, tr("Copertina dalla cartella (cover.jpg, folder.jpg...)", "Cover art from folder (cover.jpg, folder.jpg...)"))
                    .on_hover_text(tr("Se il file non ha già una copertina, incorpora l'immagine trovata accanto al file", "If the file does not already have cover art, embeds the image found next to the file"))
                    .changed();
                ui.horizontal(|ui| {
                    ui.label(tr("Copertina da file:", "Cover art from file:"));
                    let shown = if opts.cover_image.is_empty() { tr("nessuna", "none").to_string() } else { opts.cover_image.clone() };
                    ui.label(RichText::new(shown).small());
                    if ui.small_button(tr("📁 Scegli", "📁 Choose")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter(tr("Immagine", "Image"), &["jpg", "jpeg", "png"]).pick_file() {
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
