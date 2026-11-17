//! Kleine UI-Bausteine: Programmsymbol, Optionsliste, Hinweistexte.

use eframe::egui::{self, Color32, RichText};
use rmcore::model::*;
use rmcore::options::{self, Kind, OptDef};

// Farben je nach Hell/Dunkel – jeweils mit ausreichendem Kontrast zum Hintergrund
fn pick(ui: &egui::Ui, light: Color32, dark: Color32) -> Color32 {
    if ui.visuals().dark_mode { dark } else { light }
}

pub fn muted(ui: &egui::Ui) -> Color32 {
    pick(ui, Color32::from_rgb(71, 85, 105), Color32::from_rgb(165, 177, 194))
}

pub fn accent(ui: &egui::Ui) -> Color32 {
    pick(ui, Color32::from_rgb(29, 78, 216), Color32::from_rgb(125, 179, 255))
}

pub fn ok_color(ui: &egui::Ui) -> Color32 {
    pick(ui, Color32::from_rgb(21, 128, 61), Color32::from_rgb(74, 222, 128))
}

pub fn err_color(ui: &egui::Ui) -> Color32 {
    pick(ui, Color32::from_rgb(185, 28, 28), Color32::from_rgb(252, 129, 129))
}

/// Kennfarbe RDP (blau) / SSH (grün)
pub fn kind_color(ui: &egui::Ui, rdp: bool) -> Color32 {
    match rdp {
        true => pick(ui, Color32::from_rgb(37, 99, 235), Color32::from_rgb(96, 165, 250)),
        false => pick(ui, Color32::from_rgb(22, 163, 74), Color32::from_rgb(74, 222, 128)),
    }
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(muted(ui)));
}

pub fn header(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).strong().color(accent(ui)));
}

/// Darstellung – gilt nur für diesen Rechner (nicht im Tresor): Hell/Dunkel/wie das System und Schriftgröße,
/// gespeichert in `<lokaler Ordner>/darstellung.txt`
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub theme: egui::ThemePreference,
    pub zoom: f32,
}

pub const ZOOM_STEPS: [(f32, &str); 3] = [(1.0, "Normal"), (1.15, "Groß"), (1.3, "Sehr groß")];

impl Look {
    fn file() -> std::path::PathBuf {
        rmcore::paths::local_dir().join("darstellung.txt")
    }

    pub fn load() -> Look {
        let mut look = Look { theme: egui::ThemePreference::System, zoom: 1.0 };
        for line in std::fs::read_to_string(Self::file()).unwrap_or_default().lines() {
            match line.split_once('=') {
                Some(("theme", "hell")) => look.theme = egui::ThemePreference::Light,
                Some(("theme", "dunkel")) => look.theme = egui::ThemePreference::Dark,
                Some(("zoom", z)) => look.zoom = z.trim().parse::<f32>().unwrap_or(1.0).clamp(0.8, 2.0),
                _ => {}
            }
        }
        look
    }

    pub fn save(&self) {
        let theme = match self.theme {
            egui::ThemePreference::Light => "hell",
            egui::ThemePreference::Dark => "dunkel",
            egui::ThemePreference::System => "system",
        };
        let _ = std::fs::write(Self::file(), format!("theme={theme}\nzoom={}\n", self.zoom));
    }

    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_theme(self.theme);
        ctx.set_zoom_factor(self.zoom);
    }

    /// Hell/Dunkel für den Fensterrahmen
    pub fn window_theme(&self) -> egui::SystemTheme {
        match self.theme {
            egui::ThemePreference::Light => egui::SystemTheme::Light,
            egui::ThemePreference::Dark => egui::SystemTheme::Dark,
            egui::ThemePreference::System => egui::SystemTheme::SystemDefault,
        }
    }
}

/// Gut lesbare Schrift und Farben: Systemschrift (Windows: Segoe UI, KDE: Noto Sans/DejaVu Sans) statt der sehr dünnen
/// eingebauten „Ubuntu Light“ (bleibt mit den Symbolschriften als Ersatz für fehlende Zeichen), größere Texte, mehr Kontrast.
pub fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates: Vec<std::path::PathBuf> = if cfg!(windows) {
        let win = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
        vec![win.join("Fonts").join("segoeui.ttf")]
    } else {
        [
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ]
        .iter()
        .map(std::path::PathBuf::from)
        .collect()
    };
    if let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "system".into());
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace));
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
    });
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let v = &mut s.visuals;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(228);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(238);
        v.widgets.hovered.fg_stroke.color = Color32::WHITE;
        v.widgets.active.fg_stroke.color = Color32::WHITE;
        v.widgets.inactive.weak_bg_fill = Color32::from_gray(62);
        v.widgets.inactive.bg_fill = Color32::from_gray(62);
        v.panel_fill = Color32::from_gray(32);
        v.window_fill = Color32::from_gray(40);
        v.window_stroke.color = Color32::from_gray(85);
        v.extreme_bg_color = Color32::from_gray(20);
        v.faint_bg_color = Color32::from_gray(38);
    });
    ctx.style_mut_of(egui::Theme::Light, |s| {
        let v = &mut s.visuals;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(25);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(15);
        v.widgets.hovered.fg_stroke.color = Color32::BLACK;
        v.widgets.active.fg_stroke.color = Color32::BLACK;
        v.widgets.inactive.weak_bg_fill = Color32::from_gray(226);
        v.widgets.inactive.bg_fill = Color32::from_gray(226);
        v.panel_fill = Color32::from_gray(244);
        v.window_fill = Color32::WHITE;
        v.window_stroke.color = Color32::from_gray(170);
        v.faint_bg_color = Color32::from_gray(236);
    });
}

/// Fenstersymbol (gezeichnet in icon.rs – dasselbe Bild steckt in der EXE und im Linux-Startmenü)
pub fn app_icon() -> egui::IconData {
    let s = 128;
    egui::IconData { rgba: crate::icon::rgba(s), width: s, height: s }
}

/// Liste der Optionen. per_connection: zusätzlich „Standard (…)“, gespeichert werden nur Abweichungen.
pub fn options_ui(ui: &mut egui::Ui, id: &str, defs: &'static [OptDef], values: &mut Vec<Setting>, per_connection: bool, default_of: &dyn Fn(&str) -> String) {
    let mut category = "";
    for d in defs.iter().filter(|d| d.visible_here()) {
        if d.category != category {
            category = d.category;
            header(ui, category);
        }
        ui.horizontal(|ui| {
            ui.add_sized([280.0, 20.0], egui::Label::new(d.label).truncate()).on_hover_text(d.desc);
            match d.kind {
                Kind::Choice => choice(ui, id, d, values, per_connection, default_of),
                Kind::Text | Kind::MultiText => text(ui, d, values, per_connection, default_of),
            }
        });
        if d.kind != Kind::Choice {
            ui.horizontal(|ui| {
                ui.add_space(286.0);
                hint(ui, d.desc);
            });
        }
    }
}

fn choice(ui: &mut egui::Ui, id: &str, d: &'static OptDef, values: &mut Vec<Setting>, per_connection: bool, default_of: &dyn Fn(&str) -> String) {
    let current = get_setting(values, d.key).map(str::to_string);
    let label = match &current {
        Some(v) => d.label_of(v),
        None if per_connection => format!("Standard ({})", d.label_of(&default_of(d.key))),
        None => d.label_of(d.factory),
    };
    let text = if per_connection && current.is_some() { RichText::new(label).strong() } else { RichText::new(label) };
    egui::ComboBox::from_id_salt((id, d.key)).width(340.0).selected_text(text).show_ui(ui, |ui| {
        if per_connection {
            let std_label = format!("Standard ({})", d.label_of(&default_of(d.key)));
            if ui.selectable_label(current.is_none(), std_label).clicked() {
                set_setting(values, d.key, None);
            }
        }
        for (v, l) in d.values.iter().zip(d.labels.iter()) {
            if ui.selectable_label(current.as_deref() == Some(*v), *l).clicked() {
                set_setting(values, d.key, Some(v));
            }
        }
    });
}

fn text(ui: &mut egui::Ui, d: &'static OptDef, values: &mut Vec<Setting>, per_connection: bool, default_of: &dyn Fn(&str) -> String) {
    let multi = d.kind == Kind::MultiText;
    let mut own = get_setting(values, d.key).is_some();
    if per_connection && ui.checkbox(&mut own, "abweichend").changed() {
        let def = default_of(d.key);
        set_setting(values, d.key, if own { Some(&def) } else { None });
    }
    if per_connection && !own {
        let mut shown = default_of(d.key);
        let w = if multi { egui::TextEdit::multiline(&mut shown).desired_rows(3) } else { egui::TextEdit::singleline(&mut shown) };
        ui.add_enabled(false, w.desired_width(f32::INFINITY));
        return;
    }
    let mut v = get_setting(values, d.key).unwrap_or("").to_string();
    let w = if multi {
        egui::TextEdit::multiline(&mut v).desired_rows(3).font(egui::TextStyle::Monospace)
    } else {
        egui::TextEdit::singleline(&mut v)
    };
    if ui.add(w.desired_width(f32::INFINITY)).changed() {
        set_setting(values, d.key, Some(&v));
    }
}

/// Standardwert einer Option aus konkreten Standardlisten
pub fn default_from(defaults: &[Setting], kind: &str, key: &str) -> String {
    get_setting(defaults, key).map(str::to_string).unwrap_or_else(|| options::find(kind, key).map(|o| o.factory.to_string()).unwrap_or_default())
}

