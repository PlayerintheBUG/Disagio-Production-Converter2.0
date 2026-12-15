//! Temi grafici e stile globale della GUI.
//!
//! Ogni tema è una [`Palette`] (pochi colori semantici) trasformata in
//! `egui::Visuals` da [`build`]: così tutti i temi condividono le stesse regole
//! di design (bordi sottili, accento solo dove serve, angoli arrotondati) e
//! differiscono solo nei colori. Il tema attivo è salvato in
//! `AppSettings.theme` (id esatto come da `THEMES`).

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Visuals,
};

/// Elenco dei temi disponibili: (id, nome visibile con emoji).
pub const THEMES: &[(&str, &str)] = &[
    ("studio", "🎛 Studio (predefinito)"),
    ("dark", "🌙 Dark"),
    ("light", "☀️ Light"),
    ("midnight", "🌌 Midnight Blue"),
    ("synthwave", "🌆 Synthwave"),
    ("dracula", "🧛 Dracula"),
    ("nord", "❄️ Nord"),
    ("matrix", "🟢 Matrix"),
    ("sunset", "🌅 Sunset"),
    ("ocean", "🌊 Ocean"),
    ("cyberpunk", "⚡ Cyberpunk"),
];

/// Colori semantici di un tema.
#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    /// Sfondo dei pannelli principali.
    panel: Color32,
    /// Sfondo di finestre, popup e "card".
    surface: Color32,
    /// Campi di testo, aree di log, sfondi incassati.
    sunken: Color32,
    /// Bordi sottili e separatori.
    border: Color32,
    /// Sfondo dei widget a riposo (pulsanti, combo).
    widget: Color32,
    /// Sfondo dei widget al passaggio del mouse.
    widget_hover: Color32,
    /// Colore d'accento (selezione, focus, pulsanti primari).
    accent: Color32,
    /// Testo principale.
    text: Color32,
}

/// Applica il tema con il dato id. Sconosciuto → Studio.
pub fn apply_theme(ctx: &egui::Context, theme_id: &str) {
    ctx.set_visuals(theme_visuals(theme_id));
}

/// Visuals del tema richiesto. Separato da `apply_theme` per poterlo testare:
/// THEMES e il match su stringa non sono collegati a compile-time e un id
/// senza braccio renderebbe il fallback in silenzio.
pub fn theme_visuals(theme_id: &str) -> Visuals {
    if theme_id == "dark" {
        return dark();
    }
    build(palette(theme_id))
}

/// Stile globale (tipografia e spaziature), indipendente dal tema.
pub fn apply_style(ctx: &egui::Context) {
    ctx.style_mut(|s| {
        s.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(19.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(14.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(11.5, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.combo_height = 360.0;
        s.spacing.window_margin = egui::Margin::same(14);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.indent = 16.0;
        s.spacing.scroll = egui::style::ScrollStyle::solid();
    });
}

/// Colore del testo leggibile sopra un fondo del colore dato.
pub fn on_color(bg: Color32) -> Color32 {
    let lum = 0.2126 * bg.r() as f32 + 0.7152 * bg.g() as f32 + 0.0722 * bg.b() as f32;
    if lum > 150.0 {
        Color32::from_rgb(14, 16, 22)
    } else {
        Color32::WHITE
    }
}

/// Colore d'accento del tema attivo (letto dalle Visuals correnti).
pub fn accent(ui: &egui::Ui) -> Color32 {
    ui.visuals().selection.stroke.color
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ogni tema in THEMES deve produrre Visuals DIVERSE dal fallback
    /// (tranne il fallback stesso): coglie l'errore classico di aggiungere la
    /// voce a THEMES senza il braccio in `palette`.
    #[test]
    fn test_every_theme_differs_from_fallback() {
        let fallback = format!("{:?}", theme_visuals("__inesistente__"));
        for (id, _label) in THEMES {
            if *id == "studio" {
                continue;
            }
            let visuals = format!("{:?}", theme_visuals(id));
            assert_ne!(
                visuals, fallback,
                "il tema '{}' rende identico al fallback: braccio mancante in palette?",
                id
            );
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn palette(theme_id: &str) -> Palette {
    match theme_id {
        "light" => Palette {
            dark: false,
            panel: rgb(244, 245, 248),
            surface: rgb(255, 255, 255),
            sunken: rgb(235, 237, 242),
            border: rgb(214, 218, 226),
            widget: rgb(232, 235, 241),
            widget_hover: rgb(220, 225, 234),
            accent: rgb(56, 96, 230),
            text: rgb(28, 32, 40),
        },
        "midnight" => Palette {
            dark: true,
            panel: rgb(10, 16, 34),
            surface: rgb(16, 24, 48),
            sunken: rgb(6, 10, 24),
            border: rgb(36, 50, 86),
            widget: rgb(26, 38, 70),
            widget_hover: rgb(36, 52, 94),
            accent: rgb(90, 170, 255),
            text: rgb(222, 230, 245),
        },
        "synthwave" => Palette {
            dark: true,
            panel: rgb(26, 12, 46),
            surface: rgb(36, 17, 62),
            sunken: rgb(18, 8, 34),
            border: rgb(70, 34, 112),
            widget: rgb(56, 26, 94),
            widget_hover: rgb(76, 36, 124),
            accent: rgb(255, 90, 205),
            text: rgb(244, 228, 255),
        },
        "dracula" => Palette {
            dark: true,
            panel: rgb(40, 42, 54),
            surface: rgb(48, 51, 66),
            sunken: rgb(30, 31, 41),
            border: rgb(68, 71, 90),
            widget: rgb(62, 65, 84),
            widget_hover: rgb(82, 86, 110),
            accent: rgb(189, 147, 249),
            text: rgb(248, 248, 242),
        },
        "nord" => Palette {
            dark: true,
            panel: rgb(46, 52, 64),
            surface: rgb(54, 61, 75),
            sunken: rgb(36, 41, 51),
            border: rgb(67, 76, 94),
            widget: rgb(59, 66, 82),
            widget_hover: rgb(76, 86, 106),
            accent: rgb(136, 192, 208),
            text: rgb(236, 239, 244),
        },
        "matrix" => Palette {
            dark: true,
            panel: rgb(4, 12, 4),
            surface: rgb(8, 20, 8),
            sunken: rgb(2, 8, 2),
            border: rgb(18, 52, 18),
            widget: rgb(14, 36, 14),
            widget_hover: rgb(20, 56, 20),
            accent: rgb(0, 230, 70),
            text: rgb(190, 255, 200),
        },
        "sunset" => Palette {
            dark: true,
            panel: rgb(40, 20, 30),
            surface: rgb(52, 26, 38),
            sunken: rgb(30, 14, 22),
            border: rgb(88, 44, 58),
            widget: rgb(74, 37, 50),
            widget_hover: rgb(100, 50, 64),
            accent: rgb(255, 140, 90),
            text: rgb(255, 236, 226),
        },
        "ocean" => Palette {
            dark: true,
            panel: rgb(8, 34, 44),
            surface: rgb(11, 44, 56),
            sunken: rgb(5, 24, 32),
            border: rgb(20, 70, 86),
            widget: rgb(14, 56, 70),
            widget_hover: rgb(18, 74, 92),
            accent: rgb(0, 200, 220),
            text: rgb(220, 244, 248),
        },
        "cyberpunk" => Palette {
            dark: true,
            panel: rgb(12, 10, 26),
            surface: rgb(20, 16, 38),
            sunken: rgb(8, 6, 18),
            border: rgb(52, 40, 92),
            widget: rgb(34, 26, 62),
            widget_hover: rgb(48, 36, 88),
            accent: rgb(0, 240, 255),
            text: rgb(236, 232, 255),
        },
        // "studio" e qualsiasi id sconosciuto: grafite neutro + accento indaco.
        _ => Palette {
            dark: true,
            panel: rgb(22, 24, 29),
            surface: rgb(30, 33, 40),
            sunken: rgb(16, 18, 22),
            border: rgb(48, 52, 62),
            widget: rgb(42, 46, 56),
            widget_hover: rgb(54, 59, 72),
            accent: rgb(110, 140, 255),
            text: rgb(226, 230, 238),
        },
    }
}

/// Mescola due colori (t = 0 → a, t = 1 → b).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn build(p: Palette) -> Visuals {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let radius = CornerRadius::same(7);

    v.panel_fill = p.panel;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = p.surface;
    v.code_bg_color = p.sunken;
    v.hyperlink_color = p.accent;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 110 } else { 40 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 90 } else { 30 }),
    };
    v.striped = true;

    let w = |bg: Color32, stroke: Stroke, fg: Color32| egui::style::WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: stroke,
        corner_radius: radius,
        expansion: 0.0,
        fg_stroke: Stroke::new(1.0, fg),
    };
    v.widgets = egui::style::Widgets {
        // Etichette, separatori, cornici: bordo sottile e testo normale.
        noninteractive: w(p.surface, Stroke::new(1.0, p.border), p.text),
        // Pulsanti a riposo: fondo pieno senza bordo vistoso.
        inactive: w(
            p.widget,
            Stroke::new(1.0, mix(p.widget, p.border, 0.6)),
            p.text,
        ),
        // Hover: fondo più chiaro + bordo d'accento.
        hovered: w(
            p.widget_hover,
            Stroke::new(1.0, mix(p.border, p.accent, 0.7)),
            p.text,
        ),
        // Premuto: fondo tinto d'accento. NB: il colore del testo "strong"
        // di egui è `active.fg_stroke`: deve restare il testo principale.
        active: w(mix(p.widget_hover, p.accent, 0.35), Stroke::new(1.0, p.accent), p.text),
        open: w(p.widget_hover, Stroke::new(1.0, p.border), p.text),
    };
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);

    v.selection.bg_fill = Color32::from_rgba_unmultiplied(
        p.accent.r(),
        p.accent.g(),
        p.accent.b(),
        if p.dark { 48 } else { 40 },
    );
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v
}

/// Il dark originale di egui, con solo gli angoli del design comune.
fn dark() -> Visuals {
    let mut v = Visuals::dark();
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v
}
