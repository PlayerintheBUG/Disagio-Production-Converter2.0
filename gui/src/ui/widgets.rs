//! Componenti grafici condivisi: card, titoli di sezione, badge, pulsanti.
//! Tutti leggono i colori dal tema attivo, così restano coerenti su ogni tema.

use eframe::egui::{self, Color32, CornerRadius, InnerResponse, Margin, RichText, Stroke};

use super::theme::{accent, on_color};

/// Verde/giallo/rosso semantici, leggibili su tutti i temi.
pub const OK: Color32 = Color32::from_rgb(80, 200, 120);
pub const WARN: Color32 = Color32::from_rgb(235, 180, 70);
pub const ERR: Color32 = Color32::from_rgb(240, 90, 90);

/// Riquadro "card": sfondo rialzato, bordo sottile, angoli arrotondati.
/// Sostituisce `ui.group` per dare una gerarchia visiva chiara alle sezioni.
pub fn card<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> InnerResponse<R> {
    let visuals = ui.visuals();
    egui::Frame::new()
        .fill(visuals.window_fill)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
}

/// Titolo di sezione: testo forte con barretta d'accento a sinistra.
pub fn section_title(ui: &mut egui::Ui, text: &str) {
    let acc = accent(ui);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(3.0, 16.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(2), acc);
        ui.label(RichText::new(text).strong().size(15.0));
    });
}

/// Titolo numerato di un passaggio ("1  Sorgente").
pub fn step_title(ui: &mut egui::Ui, n: u32, text: &str) {
    let acc = accent(ui);
    let on_acc = on_color(acc);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 11.0, acc);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            n.to_string(),
            egui::FontId::proportional(12.5),
            on_acc,
        );
        ui.label(RichText::new(text).strong().size(15.0));
    });
}

/// Testo d'aiuto secondario, piccolo e attenuato.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().weak());
}

/// Etichetta a "pillola" colorata (stato, tag).
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            38,
        ))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(color));
        })
        .response
}

/// Pulsante principale (azione di avvio): pieno con il colore d'accento.
pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let acc = accent(ui);
    let fg = on_color(acc);
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).strong().color(fg))
            .fill(acc)
            .min_size(egui::vec2(150.0, 34.0)),
    )
}

/// Pulsante di arresto: rosso tenue.
pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(Color32::from_rgb(190, 60, 60))
            .min_size(egui::vec2(120.0, 34.0)),
    )
}

/// Riga "etichetta: valore" allineata dentro una `egui::Grid`.
pub fn grid_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

/// Messaggio a riquadro colorato (avviso/errore/info) a tutta larghezza.
pub fn callout(ui: &mut egui::Ui, color: Color32, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            28,
        ))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(color));
        });
}

/// Selettore a "segmenti" (tab interne): restituisce true se è cambiato.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (opt, label) in options {
            let selected = *value == *opt;
            if ui
                .selectable_label(selected, RichText::new(*label).strong())
                .clicked()
                && !selected
            {
                *value = *opt;
                changed = true;
            }
        }
    });
    changed
}

/// `#RRGGBB` → [r, g, b] (bianco se non valido).
pub fn hex_to_rgb(hex: &str) -> [u8; 3] {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [255, 255, 255]
}
