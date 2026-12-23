//! Scheda "Strumenti": operazioni rapide che non richiedono di impostare codec e parametri.

use crate::app::FfGuiApp;
use eframe::egui::{self, Color32, RichText};
use ffgui_core::i18n::tr;
use ffgui_core::naming;
use ffgui_core::probe::ProbeResult;
use ffgui_core::queue::StepKind;
use ffgui_core::tools;
use ffgui_core::trf;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Trim,
    Merge,
    ExtractAudio,
    Gif,
    Thumbnails,
    Cover,
}

impl Tool {
    const ALL: [Tool; 6] = [Tool::Trim, Tool::Merge, Tool::ExtractAudio, Tool::Gif, Tool::Thumbnails, Tool::Cover];

    fn label(self) -> &'static str {
        match self {
            Tool::Trim => tr("✂ Taglia senza ricodificare", "✂ Cut without re-encoding"),
            Tool::Merge => tr("🔗 Unisci file", "🔗 Join files"),
            Tool::ExtractAudio => tr("🎵 Estrai audio", "🎵 Extract audio"),
            Tool::Gif => tr("🎞 Video in GIF / WebP", "🎞 Video to GIF / WebP"),
            Tool::Thumbnails => tr("🖼 Miniature e provini", "🖼 Thumbnails and sheets"),
            Tool::Cover => tr("💿 Copertina", "💿 Cover art"),
        }
    }

    fn help(self) -> &'static str {
        match self {
            Tool::Trim => tr("Taglia un pezzo del file in un istante e senza perdita di qualità. L'inizio si allinea al fotogramma chiave più vicino; con «taglio esatto» il video viene ricodificato.",
                "Cuts a piece of the file instantly and without quality loss. The start snaps to the nearest keyframe; with “Frame-accurate cut” the video is re-encoded."),
            Tool::Merge => tr("Unisce più file uno dopo l'altro. Se hanno lo stesso formato l'unione è istantanea e senza perdita; altrimenti vengono ricodificati alla risoluzione del primo.",
                "Joins multiple files one after another. If they have the same format the join is instant and lossless; otherwise they are re-encoded at the first one's resolution."),
            Tool::ExtractAudio => tr("Salva una traccia audio così com'è, senza ricodificarla (nessuna perdita).",
                "Saves an audio track as it is, without re-encoding it (no loss)."),
            Tool::Gif => tr("Crea una GIF con tavolozza ottimizzata (o una WebP animata, molto più leggera) da un pezzo del video.",
                "Creates a GIF with an optimized palette (or an animated WebP, much smaller) from a piece of the video."),
            Tool::Thumbnails => tr("Estrae miniature distribuite su tutto il video oppure un foglio provini con una griglia di fotogrammi.",
                "Extracts thumbnails spread across the whole video or a contact sheet with a grid of frames."),
            Tool::Cover => tr("Aggiunge o sostituisce la copertina di un file audio/video senza ricodificare, oppure estrae quella presente.",
                "Adds or replaces the cover art of an audio/video file without re-encoding, or extracts the existing one."),
        }
    }
}

#[derive(Default)]
pub struct ToolsState {
    pub tool: Tool,
    input: Option<PathBuf>,
    probe: Option<ProbeResult>,
    probe_error: Option<String>,
    output: Option<PathBuf>,
    /// `output` è stato scelto nella finestra «Salva come», che chiede già conferma.
    output_chosen: bool,
    start: f64,
    end: f64,
    precise: bool,
    merge_inputs: Vec<PathBuf>,
    merge_probes: Vec<ProbeResult>,
    audio_index: usize,
    gif_fps: u32,
    gif_width: u32,
    gif_webp: bool,
    thumbs_sheet: bool,
    thumbs_count: u32,
    sheet_cols: u32,
    sheet_rows: u32,
    thumb_width: u32,
    cover_image: Option<PathBuf>,
    cover_extract: bool,
}

impl ToolsState {
    fn ensure_defaults(&mut self) {
        if self.gif_fps == 0 {
            self.gif_fps = 12;
            self.gif_width = 480;
            self.thumbs_count = 8;
            self.sheet_cols = 4;
            self.sheet_rows = 4;
            self.thumb_width = 320;
        }
    }

    fn duration(&self) -> f64 {
        self.probe.as_ref().and_then(|p| p.duration_s).unwrap_or(0.0)
    }
}

fn with_suffix(input: &Path, suffix: &str, ext: &str) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "output".into());
    input.with_file_name(format!("{}{}.{}", stem, suffix, ext))
}

/// Dove si salverà davvero: un nome proposto dal programma non copre mai un file che c'è
/// già (il secondo taglio dello stesso video cancellerebbe il primo).
fn final_output(st: &ToolsState, pending: &[PathBuf]) -> Option<PathBuf> {
    let wanted = st.output.as_ref()?;
    let queued = |p: &Path| pending.iter().any(|q| q == p);
    Some(if st.output_chosen && !queued(wanted) {
        wanted.clone()
    } else {
        naming::free_path(wanted, |p| naming::exists(p) || queued(p))
    })
}

fn suggest_output(st: &mut ToolsState) {
    st.output_chosen = false;
    let Some(input) = st.input.clone() else {
        return;
    };
    let ext = input.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_lowercase();
    st.output = Some(match st.tool {
        Tool::Trim => with_suffix(&input, tr("_taglio", "_cut"), &ext),
        Tool::Merge => with_suffix(&input, tr("_unito", "_joined"), &ext),
        Tool::ExtractAudio => {
            let codec = st
                .probe
                .as_ref()
                .and_then(|p| p.audio_streams().get(st.audio_index).and_then(|a| a.codec_name.clone()))
                .unwrap_or_default();
            with_suffix(&input, "_audio", tools::audio_ext_for_codec(&codec))
        }
        Tool::Gif => with_suffix(&input, "", if st.gif_webp { "webp" } else { "gif" }),
        Tool::Thumbnails => {
            if st.thumbs_sheet {
                with_suffix(&input, tr("_provini", "_sheet"), "jpg")
            } else {
                with_suffix(&input, tr("_miniatura_%03d", "_thumb_%03d"), "jpg")
            }
        }
        Tool::Cover => {
            if st.cover_extract {
                with_suffix(&input, tr("_copertina", "_cover"), "jpg")
            } else {
                with_suffix(&input, tr("_copertina", "_cover"), &ext)
            }
        }
    });
}

fn load_input(app: &mut FfGuiApp, path: PathBuf) {
    let ffprobe = app.ffprobe_bin();
    let st = &mut app.tools;
    match ffgui_core::probe::probe_file_with_program(&ffprobe, &path) {
        Ok(p) => {
            st.end = p.duration_s.unwrap_or(0.0);
            st.start = 0.0;
            st.probe = Some(p);
            st.probe_error = None;
        }
        Err(e) => {
            st.probe = None;
            st.probe_error = Some(e.to_string());
        }
    }
    st.input = Some(path);
    st.audio_index = 0;
    suggest_output(st);
}

fn path_row(ui: &mut egui::Ui, label: &str, path: &Option<PathBuf>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).strong());
        let txt = path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| tr("nessun file", "no file").to_string());
        ui.label(RichText::new(txt).monospace().small());
        clicked = ui.button(tr("📁 Scegli", "📁 Choose")).clicked();
    });
    clicked
}

fn enqueue(app: &mut FfGuiApp, desc: String, args: Vec<String>, duration: Option<f64>) {
    app.queue.push(desc.clone(), StepKind::FfmpegArgs { args, duration_s: duration });
    app.start_queue();
    app.show_log_panel = true;
    app.set_toast(trf!("Avviato: {}", "Started: {}", desc));
}

pub fn render(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    app.tools.ensure_defaults();
    ui.horizontal_top(|ui| {
        // Elenco strumenti
        ui.vertical(|ui| {
            ui.set_width(230.0);
            crate::ui::widgets::section_title(ui, tr("Strumenti rapidi", "Quick tools"));
            ui.add_space(6.0);
            for t in Tool::ALL {
                let sel = app.tools.tool == t;
                if crate::ui::widgets::list_item(ui, sel, t.label(), 220.0).clicked() && !sel
                {
                    app.tools.tool = t;
                    suggest_output(&mut app.tools);
                }
            }
        });
        ui.separator();
        ui.vertical(|ui| {
            egui::ScrollArea::vertical().id_salt("tools_scroll").show(ui, |ui| {
                crate::ui::widgets::card(ui, |ui| {
                    let tool = app.tools.tool;
                    ui.label(RichText::new(tool.label()).strong().size(18.0));
                    crate::ui::widgets::hint(ui, tool.help());
                    ui.add_space(8.0);
                    match tool {
                        Tool::Merge => render_merge(ui, app),
                        _ => render_single(ui, app),
                    }
                });
            });
        });
    });
}

fn render_single(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let tool = app.tools.tool;
    if path_row(ui, "File:", &app.tools.input.clone()) {
        if let Some(p) = rfd::FileDialog::new().pick_file() {
            load_input(app, p);
        }
    }
    if let Some(e) = &app.tools.probe_error {
        ui.colored_label(Color32::from_rgb(255, 140, 120), trf!("File non leggibile: {}", "Unreadable file: {}", e));
        return;
    }
    let Some(probe) = app.tools.probe.clone() else {
        return;
    };
    let input = app.tools.input.clone().unwrap();
    let dur = app.tools.duration();
    let pending: Vec<PathBuf> = app.pending_outputs().map(Path::to_path_buf).collect();
    let st = &mut app.tools;
    let mut changed_out = false;

    match tool {
        Tool::Trim => {
            ui.horizontal(|ui| {
                ui.label(tr("Inizio:", "Start:"));
                ui.add(egui::DragValue::new(&mut st.start).range(0.0..=dur).speed(0.1).suffix(" s"));
                ui.label(tr("Fine:", "End:"));
                ui.add(egui::DragValue::new(&mut st.end).range(0.0..=dur).speed(0.1).suffix(" s"));
                ui.label(RichText::new(trf!("(durata file {:.1} s)", "(file duration {:.1} s)", dur)).small().weak());
            });
            ui.checkbox(&mut st.precise, tr("Taglio esatto al fotogramma (ricodifica il video, più lento)", "Frame-accurate cut (re-encodes the video, slower)"));
        }
        Tool::ExtractAudio => {
            let tracks = probe.audio_streams();
            if tracks.is_empty() {
                ui.colored_label(Color32::YELLOW, tr("Il file non ha tracce audio.", "The file has no audio tracks."));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Traccia:", "Track:"));
                for (i, a) in tracks.iter().enumerate() {
                    let txt = format!(
                        "#{} {} {}ch {}",
                        i + 1,
                        a.codec_name.clone().unwrap_or_default(),
                        a.channels.unwrap_or(0),
                        a.language.clone().unwrap_or_default()
                    );
                    if ui.selectable_label(st.audio_index == i, txt).clicked() {
                        st.audio_index = i;
                        changed_out = true;
                    }
                }
            });
        }
        Tool::Gif => {
            ui.horizontal(|ui| {
                ui.label(tr("Inizio:", "Start:"));
                ui.add(egui::DragValue::new(&mut st.start).range(0.0..=dur).speed(0.1).suffix(" s"));
                ui.label(tr("Durata:", "Duration:"));
                let mut len = (st.end - st.start).clamp(0.5, 60.0);
                if ui.add(egui::DragValue::new(&mut len).range(0.5..=60.0).speed(0.1).suffix(" s")).changed() {
                    st.end = st.start + len;
                }
            });
            ui.horizontal(|ui| {
                ui.label(tr("Fotogrammi al secondo:", "Frames per second:"));
                ui.add(egui::Slider::new(&mut st.gif_fps, 5..=30));
                ui.label(tr("Larghezza:", "Width:"));
                ui.add(egui::Slider::new(&mut st.gif_width, 160..=1280).suffix(" px"));
            });
            if ui.checkbox(&mut st.gif_webp, tr("WebP animata invece di GIF (file 3-5 volte più piccolo)", "Animated WebP instead of GIF (file 3-5 times smaller)")).changed() {
                changed_out = true;
            }
            if st.end - st.start > 15.0 {
                crate::ui::widgets::hint(ui, tr("Le GIF lunghe diventano molto pesanti: meglio restare sotto i 10-15 secondi.", "Long GIFs get very large: better to stay under 10-15 seconds."));
            }
        }
        Tool::Thumbnails => {
            ui.horizontal(|ui| {
                if ui.radio(!st.thumbs_sheet, tr("Miniature separate", "Separate thumbnails")).clicked() {
                    st.thumbs_sheet = false;
                    changed_out = true;
                }
                if ui.radio(st.thumbs_sheet, tr("Foglio provini (una griglia)", "Contact sheet (one grid)")).clicked() {
                    st.thumbs_sheet = true;
                    changed_out = true;
                }
            });
            ui.horizontal(|ui| {
                if st.thumbs_sheet {
                    ui.label(tr("Colonne:", "Columns:"));
                    ui.add(egui::Slider::new(&mut st.sheet_cols, 2..=8));
                    ui.label(tr("Righe:", "Rows:"));
                    ui.add(egui::Slider::new(&mut st.sheet_rows, 2..=8));
                } else {
                    ui.label(tr("Quante:", "How many:"));
                    ui.add(egui::Slider::new(&mut st.thumbs_count, 1..=50));
                }
                ui.label(tr("Larghezza:", "Width:"));
                ui.add(egui::Slider::new(&mut st.thumb_width, 120..=1920).suffix(" px"));
            });
        }
        Tool::Cover => {
            let has_cover = probe.streams.iter().any(|s| s.kind == ffgui_core::model::StreamKind::CoverArt);
            ui.horizontal(|ui| {
                if ui.radio(!st.cover_extract, tr("Aggiungi / sostituisci", "Add / replace")).clicked() {
                    st.cover_extract = false;
                    changed_out = true;
                }
                if ui.add_enabled(has_cover, egui::RadioButton::new(st.cover_extract, tr("Estrai quella presente", "Extract the existing one"))).clicked() {
                    st.cover_extract = true;
                    changed_out = true;
                }
                if !has_cover {
                    ui.label(RichText::new(tr("(il file non ha copertina)", "(the file has no cover art)")).small().weak());
                }
            });
            if !st.cover_extract {
                let cov = st.cover_image.clone();
                if path_row(ui, tr("Immagine:", "Image:"), &cov) {
                    if let Some(p) = rfd::FileDialog::new().add_filter(tr("Immagine", "Image"), &["jpg", "jpeg", "png"]).pick_file() {
                        st.cover_image = Some(p);
                    }
                }
            }
        }
        Tool::Merge => {}
    }
    if changed_out {
        suggest_output(st);
    }

    ui.add_space(6.0);
    if path_row(ui, tr("Salva come:", "Save as:"), &final_output(st, &pending)) {
        let mut dlg = rfd::FileDialog::new();
        if let Some(o) = &st.output {
            if let Some(d) = o.parent() {
                dlg = dlg.set_directory(d);
            }
            if let Some(n) = o.file_name() {
                dlg = dlg.set_file_name(n.to_string_lossy());
            }
        }
        if let Some(p) = dlg.save_file() {
            st.output = Some(p);
            st.output_chosen = true;
        }
    }
    let Some(output) = final_output(st, &pending) else {
        return;
    };
    ui.add_space(8.0);
    let (args, desc, dur_s): (Option<Vec<String>>, String, Option<f64>) = match tool {
        Tool::Trim => (
            (st.end > st.start).then(|| tools::trim_args(&input, &output, st.start, st.end, st.precise)),
            trf!("Taglio {:.1}-{:.1} s", "Cut {:.1}-{:.1} s", st.start, st.end),
            Some(st.end - st.start),
        ),
        Tool::ExtractAudio => (Some(tools::extract_audio_args(&input, &output, st.audio_index)), tr("Estrai audio", "Extract audio").into(), Some(dur)),
        Tool::Gif => (
            Some(tools::gif_args(&input, &output, st.start, (st.end - st.start).clamp(0.5, 60.0), st.gif_fps, st.gif_width)),
            if st.gif_webp { tr("WebP animata", "Animated WebP").into() } else { "GIF".into() },
            Some((st.end - st.start).clamp(0.5, 60.0)),
        ),
        Tool::Thumbnails => (
            Some(if st.thumbs_sheet {
                tools::contact_sheet_args(&input, &output, st.sheet_cols, st.sheet_rows, dur, st.thumb_width)
            } else {
                tools::thumbnails_args(&input, &output, st.thumbs_count, dur, st.thumb_width)
            }),
            if st.thumbs_sheet { tr("Foglio provini", "Contact sheet").into() } else { tr("Miniature", "Thumbnails").into() },
            Some(dur),
        ),
        Tool::Cover => {
            if st.cover_extract {
                (tools::extract_cover_args(&input, &output, &probe), tr("Estrai copertina", "Extract cover art").into(), None)
            } else {
                (
                    st.cover_image.as_ref().map(|c| tools::set_cover_args(&input, c, &output, &probe)),
                    tr("Aggiungi copertina", "Add cover art").into(),
                    Some(dur),
                )
            }
        }
        Tool::Merge => (None, String::new(), None),
    };
    let same_file = output == input;
    if same_file {
        ui.colored_label(Color32::YELLOW, tr("Il file di uscita deve essere diverso da quello di partenza.", "The output file must be different from the source file."));
    }
    let ok = args.is_some() && !same_file;
    if ui
        .add_enabled(ok, egui::Button::new(RichText::new(tr("▶ Esegui", "▶ Run")).strong()).min_size(egui::vec2(140.0, 32.0)))
        .clicked()
    {
        let name = input.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        enqueue(app, format!("{}: {}", desc, name), args.unwrap(), dur_s);
        app.tools.output_chosen = false;
    }
}

fn render_merge(ui: &mut egui::Ui, app: &mut FfGuiApp) {
    let ffprobe = app.ffprobe_bin();
    let pending: Vec<PathBuf> = app.pending_outputs().map(Path::to_path_buf).collect();
    let st = &mut app.tools;
    ui.horizontal(|ui| {
        if ui.button(tr("➕ Aggiungi file", "➕ Add files")).clicked() {
            if let Some(files) = rfd::FileDialog::new().pick_files() {
                for f in files {
                    if let Ok(p) = ffgui_core::probe::probe_file_with_program(&ffprobe, &f) {
                        st.merge_inputs.push(f);
                        st.merge_probes.push(p);
                    }
                }
                if st.input.is_none() || !st.merge_inputs.contains(st.input.as_ref().unwrap()) {
                    st.input = st.merge_inputs.first().cloned();
                    suggest_output(st);
                }
            }
        }
        if !st.merge_inputs.is_empty() && ui.button(tr("Svuota", "Clear")).clicked() {
            st.merge_inputs.clear();
            st.merge_probes.clear();
        }
    });
    let mut action: Option<(usize, i32)> = None;
    for (i, f) in st.merge_inputs.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{}.", i + 1));
            let d = st.merge_probes[i].duration_s.unwrap_or(0.0);
            ui.label(RichText::new(format!("{}  ({:.1} s)", f.file_name().unwrap_or_default().to_string_lossy(), d)).monospace());
            if ui.small_button("⏶").clicked() && i > 0 {
                action = Some((i, -1));
            }
            if ui.small_button("⏷").clicked() {
                action = Some((i, 1));
            }
            if ui.small_button("✖").clicked() {
                action = Some((i, 0));
            }
        });
    }
    if let Some((i, dir)) = action {
        match dir {
            0 => {
                st.merge_inputs.remove(i);
                st.merge_probes.remove(i);
            }
            d => {
                let j = (i as i32 + d) as usize;
                if j < st.merge_inputs.len() {
                    st.merge_inputs.swap(i, j);
                    st.merge_probes.swap(i, j);
                }
            }
        }
    }
    if st.merge_inputs.len() < 2 {
        crate::ui::widgets::hint(ui, tr("Aggiungi almeno due file, nell'ordine in cui vanno uniti.", "Add at least two files, in the order they should be joined."));
        return;
    }
    let copy = tools::can_concat_copy(&st.merge_probes);
    if copy {
        ui.colored_label(Color32::from_rgb(140, 230, 160), tr("✔ Stesso formato: unione istantanea senza perdita", "✔ Same format: instant lossless join"));
    } else {
        ui.colored_label(Color32::YELLOW, tr("Formati diversi: i file verranno ricodificati (H.264/AAC) alla risoluzione del primo", "Different formats: the files will be re-encoded (H.264/AAC) at the first one's resolution"));
    }
    if path_row(ui, tr("Salva come:", "Save as:"), &final_output(st, &pending)) {
        if let Some(p) = rfd::FileDialog::new().save_file() {
            st.output = Some(p);
            st.output_chosen = true;
        }
    }
    let Some(output) = final_output(st, &pending) else {
        return;
    };
    let total: f64 = st.merge_probes.iter().filter_map(|p| p.duration_s).sum();
    if ui.add(egui::Button::new(RichText::new(tr("▶ Unisci", "▶ Join")).strong()).min_size(egui::vec2(140.0, 32.0))).clicked() {
        let args = if copy {
            // Un elenco per ogni unione: con uno solo la seconda in coda cambierebbe la prima.
            let list = ffgui_core::temp_files::new_path("concat_", "txt");
            let _ = std::fs::create_dir_all(ffgui_core::storage::Storage::cache_dir());
            if let Err(e) = std::fs::write(&list, tools::concat_list(&st.merge_inputs)) {
                app.set_toast(trf!("Impossibile scrivere l'elenco: {}", "Cannot write the list: {}", e));
                return;
            }
            tools::concat_copy_args(&list, &output)
        } else {
            let first = &st.merge_probes[0];
            let v = first.video_streams().first().copied();
            let has_video = st.merge_probes.iter().all(|p| !p.video_streams().is_empty());
            let with_audio = st.merge_probes.iter().all(|p| !p.audio_streams().is_empty());
            let fps = v.and_then(|v| v.fps).unwrap_or(25.0);
            tools::concat_reencode_args(
                &st.merge_inputs,
                &output,
                v.and_then(|v| v.width).unwrap_or(1280),
                v.and_then(|v| v.height).unwrap_or(720),
                fps,
                has_video,
                with_audio,
            )
        };
        let n = st.merge_inputs.len();
        enqueue(app, trf!("Unione di {} file", "Join {} files", n), args, Some(total));
        app.tools.output_chosen = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_cuts_do_not_erase_each_other() {
        let dir = std::env::temp_dir().join(format!("ffgui_tools_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = ToolsState { input: Some(dir.join("film.mkv")), ..Default::default() };
        suggest_output(&mut st);
        assert_eq!(final_output(&st, &[]), Some(dir.join("film_taglio.mkv")));
        // il primo taglio è ancora in coda, poi è sul disco
        assert_eq!(final_output(&st, &[dir.join("film_taglio.mkv")]), Some(dir.join("film_taglio (2).mkv")));
        std::fs::write(dir.join("film_taglio.mkv"), b"x").unwrap();
        assert_eq!(final_output(&st, &[]), Some(dir.join("film_taglio (2).mkv")));
        // scelto a mano: la finestra ha già chiesto se sostituire
        st.output_chosen = true;
        assert_eq!(final_output(&st, &[]), Some(dir.join("film_taglio.mkv")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
