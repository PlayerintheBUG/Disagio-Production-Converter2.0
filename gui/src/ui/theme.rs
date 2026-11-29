//! Temi grafici per la GUI: preset di colori egui applicabili a runtime.
//! Il tema attivo è salvato in `AppSettings.theme` (nome esatto come da `THEMES`).

use eframe::egui::{self, Color32, CornerRadius, Visuals};

/// Elenco dei temi disponibili: (id, nome visibile con emoji).
pub const THEMES: &[(&str, &str)] = &[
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

/// Applica il tema con il dato id. Sconosciuto → default scuro di egui.
pub fn apply_theme(ctx: &egui::Context, theme_id: &str) {
    ctx.set_visuals(theme_visuals(theme_id));
}

/// Visuals del tema richiesto. Separato da `apply_theme` per poterlo testare:
/// THEMES e il match su stringa non sono collegati a compile-time e un id
/// senza braccio renderebbe Dark in silenzio.
pub fn theme_visuals(theme_id: &str) -> Visuals {
    match theme_id {
        "light" => light(),
        "midnight" => midnight(),
        "synthwave" => synthwave(),
        "dracula" => dracula(),
        "nord" => nord(),
        "matrix" => matrix(),
        "sunset" => sunset(),
        "ocean" => ocean(),
        "cyberpunk" => cyberpunk(),
        _ => dark(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ogni tema in THEMES deve produrre Visuals DIVERSE dal fallback dark
    /// (tranne "dark" stesso): coglie l'errore classico di aggiungere la voce
    /// a THEMES senza il braccio nel match, che rende Dark senza errori.
    #[test]
    fn test_every_theme_differs_from_dark_fallback() {
        let fallback = format!("{:?}", dark());
        for (id, _label) in THEMES {
            if *id == "dark" {
                continue;
            }
            let visuals = format!("{:?}", theme_visuals(id));
            assert_ne!(visuals, fallback, "il tema '{}' rende identico al fallback dark: braccio mancante in theme_visuals?", id);
        }
    }
}

fn base(mut v: Visuals) -> Visuals {
    // Angoli arrotondati per finestre e menu, su tutti i temi
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(6);
    v
}

fn widgets(bg: Color32, hovered: Color32, accent: Color32) -> egui::style::Widgets {
    let mk = |b: Color32| egui::style::WidgetVisuals {
        bg_fill: b,
        weak_bg_fill: b,
        bg_stroke: egui::Stroke::new(1.0, accent),
        corner_radius: CornerRadius::same(6),
        expansion: 0.0,
        fg_stroke: egui::Stroke::new(1.0, Color32::WHITE),
    };
    egui::style::Widgets {
        noninteractive: mk(bg),
        inactive: mk(bg),
        hovered: mk(hovered),
        active: mk(accent),
        open: mk(bg),
    }
}

fn select(v: &mut Visuals, color: Color32) {
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 60);
    v.selection.stroke = egui::Stroke::new(1.0, color);
}

fn dark() -> Visuals {
    base(Visuals::dark())
}

fn light() -> Visuals {
    let mut v = Visuals::light();
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, Color32::from_rgb(30, 30, 30));
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, Color32::from_rgb(20, 20, 20));
    base(v)
}

fn midnight() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(10, 16, 34);
    v.window_fill = Color32::from_rgb(14, 22, 44);
    v.extreme_bg_color = Color32::from_rgb(6, 10, 24);
    v.faint_bg_color = Color32::from_rgb(16, 24, 48);
    v.widgets = widgets(Color32::from_rgb(24, 36, 68), Color32::from_rgb(34, 50, 92), Color32::from_rgb(90, 170, 255));
    select(&mut v, Color32::from_rgb(90, 170, 255));
    base(v)
}

fn synthwave() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(26, 12, 46);
    v.window_fill = Color32::from_rgb(32, 15, 56);
    v.extreme_bg_color = Color32::from_rgb(18, 8, 34);
    v.faint_bg_color = Color32::from_rgb(40, 18, 70);
    v.hyperlink_color = Color32::from_rgb(255, 90, 205);
    v.widgets = widgets(Color32::from_rgb(58, 26, 96), Color32::from_rgb(78, 36, 126), Color32::from_rgb(255, 90, 205));
    select(&mut v, Color32::from_rgb(255, 90, 205));
    base(v)
}

fn dracula() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(40, 42, 54);
    v.window_fill = Color32::from_rgb(44, 47, 60);
    v.extreme_bg_color = Color32::from_rgb(30, 31, 41);
    v.faint_bg_color = Color32::from_rgb(68, 71, 90);
    v.hyperlink_color = Color32::from_rgb(189, 147, 249);
    v.widgets = widgets(Color32::from_rgb(68, 71, 90), Color32::from_rgb(88, 92, 116), Color32::from_rgb(139, 233, 253));
    select(&mut v, Color32::from_rgb(139, 233, 253));
    base(v)
}

fn nord() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(46, 52, 64);
    v.window_fill = Color32::from_rgb(52, 58, 70);
    v.extreme_bg_color = Color32::from_rgb(36, 41, 51);
    v.faint_bg_color = Color32::from_rgb(59, 66, 82);
    v.hyperlink_color = Color32::from_rgb(136, 192, 208);
    v.widgets = widgets(Color32::from_rgb(59, 66, 82), Color32::from_rgb(76, 86, 106), Color32::from_rgb(136, 192, 208));
    select(&mut v, Color32::from_rgb(136, 192, 208));
    base(v)
}

fn matrix() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(4, 12, 4);
    v.window_fill = Color32::from_rgb(6, 16, 6);
    v.extreme_bg_color = Color32::from_rgb(2, 8, 2);
    v.faint_bg_color = Color32::from_rgb(10, 24, 10);
    v.hyperlink_color = Color32::from_rgb(0, 255, 70);
    v.widgets = widgets(Color32::from_rgb(14, 40, 14), Color32::from_rgb(20, 60, 20), Color32::from_rgb(0, 255, 70));
    select(&mut v, Color32::from_rgb(0, 255, 70));
    base(v)
}

fn sunset() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(40, 20, 30);
    v.window_fill = Color32::from_rgb(48, 24, 36);
    v.extreme_bg_color = Color32::from_rgb(30, 14, 22);
    v.faint_bg_color = Color32::from_rgb(60, 30, 42);
    v.hyperlink_color = Color32::from_rgb(255, 140, 90);
    v.widgets = widgets(Color32::from_rgb(80, 40, 52), Color32::from_rgb(104, 52, 66), Color32::from_rgb(255, 140, 90));
    select(&mut v, Color32::from_rgb(255, 140, 90));
    base(v)
}

fn ocean() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(8, 34, 44);
    v.window_fill = Color32::from_rgb(10, 40, 52);
    v.extreme_bg_color = Color32::from_rgb(5, 24, 32);
    v.faint_bg_color = Color32::from_rgb(12, 48, 60);
    v.hyperlink_color = Color32::from_rgb(0, 200, 220);
    v.widgets = widgets(Color32::from_rgb(14, 56, 70), Color32::from_rgb(18, 72, 90), Color32::from_rgb(0, 200, 220));
    select(&mut v, Color32::from_rgb(0, 200, 220));
    base(v)
}

/// Cyberpunk: notti notturne quasi nere, ciano neon per gli accenti e
/// magenta/giallo per selezione e link. Ispirato a Cyberpunk 2077.
fn cyberpunk() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(12, 10, 26);
    v.window_fill = Color32::from_rgb(18, 14, 34);
    v.extreme_bg_color = Color32::from_rgb(8, 6, 18);
    v.faint_bg_color = Color32::from_rgb(24, 18, 44);
    v.hyperlink_color = Color32::from_rgb(0, 240, 255);
    v.widgets = widgets(
        Color32::from_rgb(34, 26, 62),
        Color32::from_rgb(48, 36, 88),
        Color32::from_rgb(0, 240, 255),
    );
    select(&mut v, Color32::from_rgb(255, 42, 109));
    base(v)
}
