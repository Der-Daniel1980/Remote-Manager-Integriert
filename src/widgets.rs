//! Aussehen und kleine UI-Bausteine: Farbschema (hell/dunkel), Schrift, Schaltflächen, Reiter, Marken, gezeichnete
//! Symbole, Optionsliste.

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use rmcore::model::*;
use rmcore::options::{self, Kind, OptDef};

// ---------------- Farbschema ----------------

/// Farben eines Modus. Textfarben haben auf ihren Flächen mindestens 4,5:1 Kontrast (Test `contrast`).
#[derive(Clone, Copy)]
pub struct Palette {
    /// Fenstergrund: Leisten und Ordnerbaum
    pub bg: Color32,
    /// Inhaltsfläche: Liste, Dialoge, Karten
    pub surface: Color32,
    /// Eingabefelder
    pub input: Color32,
    /// Schaltflächen in Ruhe / unter der Maus / gedrückt
    pub raised: Color32,
    pub hover: Color32,
    pub active: Color32,
    /// Zeile unter der Maus, Bänder der Ordner-Überschriften, Streifen
    pub row_hover: Color32,
    pub band: Color32,
    pub stripe: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Akzentfläche (Hauptschaltfläche) mit Schrift `on_accent`
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    /// Akzent als Schriftfarbe
    pub accent_text: Color32,
    /// Hintergrund ausgewählter Zeilen und Einträge
    pub select: Color32,
    pub ok: Color32,
    pub err: Color32,
    /// Marken RDP / SSH: Schrift und Fläche
    pub rdp: (Color32, Color32),
    pub ssh: (Color32, Color32),
    /// Ordnersymbol: Rücken und Vorderseite
    pub folder: (Color32, Color32),
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const LIGHT: Palette = Palette {
    bg: rgb(243, 244, 247),
    surface: rgb(255, 255, 255),
    input: rgb(255, 255, 255),
    raised: rgb(255, 255, 255),
    hover: rgb(238, 242, 247),
    active: rgb(226, 232, 240),
    row_hover: rgb(241, 245, 249),
    band: rgb(246, 247, 250),
    stripe: rgb(250, 251, 252),
    border: rgb(223, 227, 233),
    border_strong: rgb(203, 210, 219),
    text: rgb(17, 24, 39),
    muted: rgb(86, 96, 112),
    accent: rgb(37, 99, 235),
    accent_hover: rgb(29, 78, 216),
    on_accent: rgb(255, 255, 255),
    accent_text: rgb(29, 78, 216),
    select: rgb(219, 234, 254),
    ok: rgb(21, 128, 61),
    err: rgb(185, 28, 28),
    rdp: (rgb(30, 64, 175), rgb(219, 234, 254)),
    ssh: (rgb(22, 101, 52), rgb(220, 252, 231)),
    folder: (rgb(217, 141, 14), rgb(250, 190, 60)),
};

pub const DARK: Palette = Palette {
    bg: rgb(22, 24, 29),
    surface: rgb(30, 33, 40),
    input: rgb(20, 22, 27),
    raised: rgb(44, 48, 58),
    hover: rgb(56, 61, 74),
    active: rgb(68, 74, 90),
    row_hover: rgb(40, 44, 54),
    band: rgb(36, 39, 48),
    stripe: rgb(33, 36, 44),
    border: rgb(48, 53, 64),
    border_strong: rgb(66, 72, 87),
    text: rgb(232, 234, 238),
    muted: rgb(163, 172, 186),
    accent: rgb(37, 99, 235),
    accent_hover: rgb(59, 130, 246),
    on_accent: rgb(255, 255, 255),
    accent_text: rgb(138, 180, 255),
    select: rgb(29, 58, 102),
    ok: rgb(74, 222, 128),
    err: rgb(252, 129, 129),
    rdp: (rgb(165, 200, 255), rgb(29, 52, 92)),
    ssh: (rgb(134, 239, 172), rgb(22, 61, 40)),
    folder: (rgb(201, 138, 22), rgb(240, 184, 64)),
};

pub fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn muted(ui: &egui::Ui) -> Color32 {
    palette(ui).muted
}

pub fn accent(ui: &egui::Ui) -> Color32 {
    palette(ui).accent_text
}

pub fn ok_color(ui: &egui::Ui) -> Color32 {
    palette(ui).ok
}

pub fn err_color(ui: &egui::Ui) -> Color32 {
    palette(ui).err
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(muted(ui)));
}

/// Abschnittsüberschrift in Formularen
pub fn header(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).strong().color(accent(ui)));
    ui.add_space(1.0);
}

/// Kleine Überschrift in Großbuchstaben (Seitenleiste)
pub fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(11.0).strong().color(muted(ui)));
}

// ---------------- Darstellung (hell/dunkel, Schriftgröße) ----------------

/// Darstellung – gilt nur für diesen Rechner (nicht im Tresor): Hell/Dunkel/wie das System und Schriftgröße,
/// gespeichert in `<lokaler Ordner>/darstellung.txt`
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub theme: egui::ThemePreference,
    pub zoom: f32,
}

pub const ZOOM_STEPS: [(f32, &str); 3] = [(1.0, "Normal"), (1.15, "Groß"), (1.3, "Sehr groß")];

/// Fenstergröße beim Start und kleinste Fenstergröße, in Punkten – also in Schriftgrößen gerechnet: mit größerer Schrift
/// wächst auch das kleinste Fenster, damit jeder Dialog hineinpasst (Test `dialogs_keep_their_size_and_fit_on_screen`).
pub const START_SIZE: [f32; 2] = [1120.0, 700.0];
pub const MIN_SIZE: [f32; 2] = [900.0, 560.0];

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

/// Schrift und Aussehen einrichten: Systemschrift (Windows: Segoe UI, KDE: Noto Sans/DejaVu Sans) statt der sehr dünnen
/// eingebauten „Ubuntu Light“ (bleibt mit den Symbolschriften als Ersatz für fehlende Zeichen), dazu das Farbschema.
pub fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dirs: Vec<std::path::PathBuf> = if cfg!(windows) {
        let win = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
        vec![win.join("Fonts")]
    } else {
        ["/usr/share/fonts/truetype/noto", "/usr/share/fonts/noto", "/usr/share/fonts/google-noto", "/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/dejavu", "/usr/share/fonts/TTF"]
            .iter()
            .map(std::path::PathBuf::from)
            .collect()
    };
    let first = |names: &[&str]| dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find_map(|p| std::fs::read(p).ok());
    if let Some(bytes) = first(&["segoeui.ttf", "NotoSans-Regular.ttf", "DejaVuSans.ttf"]) {
        fonts.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "system".into());
    }
    // Halbfett für Überschriften und Hauptschaltflächen; fehlt die Schrift, gilt die normale
    let mut strong = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = first(&["seguisb.ttf", "NotoSans-SemiBold.ttf", "NotoSans-Bold.ttf", "DejaVuSans-Bold.ttf"]) {
        fonts.font_data.insert("system-halbfett".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        strong.insert(0, "system-halbfett".into());
    }
    fonts.families.insert(semibold(), strong);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(19.0, semibold()));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
        let sp = &mut s.spacing;
        sp.item_spacing = egui::vec2(8.0, 7.0);
        sp.button_padding = egui::vec2(11.0, 5.0);
        sp.interact_size = egui::vec2(40.0, 30.0);
        sp.menu_margin = egui::Margin::same(6);
        sp.window_margin = egui::Margin::same(18);
        sp.indent = 18.0;
        sp.combo_height = 320.0;
        sp.tooltip_width = 460.0;
        sp.scroll.bar_width = 9.0;
    });
    ctx.style_mut_of(egui::Theme::Dark, |s| apply_palette(&mut s.visuals, &DARK));
    ctx.style_mut_of(egui::Theme::Light, |s| apply_palette(&mut s.visuals, &LIGHT));
}

fn apply_palette(v: &mut egui::Visuals, p: &Palette) {
    let dark = v.dark_mode;
    let radius = CornerRadius::same(6);
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.input;
    v.text_edit_bg_color = Some(p.input);
    v.faint_bg_color = p.stripe;
    v.code_bg_color = p.band;
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.err;
    v.error_fg_color = p.err;
    v.window_stroke = Stroke::new(1.0, p.border_strong);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    let shadow = |blur: u8, alpha: u8| egui::Shadow { offset: [0, (blur / 3) as i8], blur, spread: 0, color: Color32::from_black_alpha(alpha) };
    v.window_shadow = shadow(36, if dark { 150 } else { 60 });
    v.popup_shadow = shadow(18, if dark { 120 } else { 45 });
    v.selection.bg_fill = p.select;
    v.selection.stroke = Stroke::new(1.0, p.accent_text);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent_text);
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg;
    w.noninteractive.weak_bg_fill = p.bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    // hovered.bg_fill ist zugleich die Farbe der Tabellenzeile unter der Maus
    w.hovered.bg_fill = p.row_hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, if dark { rgb(96, 104, 124) } else { rgb(148, 163, 184) });
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.active;
    w.active.weak_bg_fill = p.active;
    w.active.bg_stroke = Stroke::new(1.0, p.accent_text);
    w.active.fg_stroke = Stroke::new(1.5, p.text);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.hover;
    w.open.weak_bg_fill = p.hover;
    w.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = radius;
    w.open.expansion = 0.0;
}

/// Fenstersymbol (gezeichnet in icon.rs – dasselbe Bild steckt in der EXE und im Linux-Startmenü)
pub fn app_icon() -> egui::IconData {
    let s = 128;
    egui::IconData { rgba: crate::icon::rgba(s), width: s, height: s }
}

// ---------------- Schaltflächen, Reiter, Marken ----------------

/// Feste Kennung für UI Automation (AutomationId, docs/AUTOMATION.md §3): Agenten finden ein Bedienelement daran,
/// unabhängig von Sprache, Position und Fensterhandle.
pub fn set_aid(resp: &egui::Response, id: &str) {
    resp.ctx.accesskit_node_builder(resp.id, |node| node.set_author_id(id.to_string()));
}

/// Auswählbarer Eintrag (Listenzeile, Ordner, Reiter) für UI Automation: wie ein Knopf auslösbar (Invoke); ob er
/// gewählt ist, steht in der Beschreibung. Als Umschalter oder mit Auswahlzustand gemeldet (so macht es egui), gilt ein
/// Element für AccessKit nicht als auslösbar – ein Klick per UIA (InvokePattern) findet dann nichts.
pub fn set_item(resp: &egui::Response, selected: bool) {
    resp.ctx.accesskit_node_builder(resp.id, |node| {
        node.clear_toggled();
        node.clear_selected();
        if selected {
            node.set_description("ausgewählt".to_string());
        }
    });
}

/// `antwort.aid("btnOk")` – Kurzform von [`set_aid`] für Aufrufketten
pub trait Aid {
    fn aid(self, id: &str) -> Self;
}

impl Aid for egui::Response {
    fn aid(self, id: &str) -> Self {
        set_aid(&self, id);
        self
    }
}

/// Schriftfamilie „halbfett“ (in `setup_style` eingerichtet)
pub fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("halbfett".into())
}

/// Mindestbreite kurzer Schaltflächen („Ja“, „Nein“, „OK“)
pub const SHORT_BUTTON: f32 = 76.0;

/// Schaltfläche in Standardfarbe mit Mindestbreite – für kurze Beschriftungen wie „Nein“
pub fn short_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).min_size(egui::vec2(SHORT_BUTTON, 0.0)))
}

/// Schaltfläche mit eigener Flächenfarbe, die auf Maus und Klick reagiert
fn tinted_button(ui: &mut egui::Ui, text: &str, fill: Color32, fill_hover: Color32, on: Color32, enabled: bool, min_width: f32) -> egui::Response {
    let p = palette(ui);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, color) in [(&mut w.inactive, fill), (&mut w.hovered, fill_hover), (&mut w.active, fill_hover)] {
            state.weak_bg_fill = color;
            state.bg_fill = color;
            state.bg_stroke = Stroke::new(1.0, color);
            state.fg_stroke = Stroke::new(1.0, on);
        }
        // ausgegraut auf neutraler Fläche – eine blasse Akzentfläche wäre kaum lesbar
        w.noninteractive.weak_bg_fill = p.raised;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_strong);
        ui.add_enabled(enabled, egui::Button::new(RichText::new(text).family(semibold())).min_size(egui::vec2(min_width.max(SHORT_BUTTON), 0.0)))
    })
    .inner
}

/// Hauptschaltfläche eines Dialogs bzw. der Werkzeugleiste
pub fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    tinted_button(ui, text, p.accent, p.accent_hover, p.on_accent, true, 0.0)
}

pub fn primary_button_enabled(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    let p = palette(ui);
    tinted_button(ui, text, p.accent, p.accent_hover, p.on_accent, enabled, 0.0)
}

/// Hauptschaltfläche mit Mindestbreite (Sperrbildschirm, leere Liste)
pub fn primary_button_wide(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    let p = palette(ui);
    tinted_button(ui, text, p.accent, p.accent_hover, p.on_accent, true, width)
}

/// Schaltfläche für Löschen und andere nicht umkehrbare Schritte
pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let (fill, hover) = if dark { (rgb(185, 28, 28), rgb(220, 38, 38)) } else { (rgb(185, 28, 28), rgb(153, 27, 27)) };
    tinted_button(ui, text, fill, hover, Color32::WHITE, true, 0.0)
}

/// Reiterleiste: gewählter Reiter in Akzentfarbe mit Unterstrich, darunter eine durchgehende Linie
pub fn tabs(ui: &mut egui::Ui, current: &mut u8, labels: &[&str]) {
    let p = palette(ui);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let resp = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, label) in labels.iter().enumerate() {
            let selected = *current == i as u8;
            let galley = ui.painter().layout_no_wrap((*label).to_string(), font.clone(), p.text);
            let (rect, r) = ui.allocate_exact_size(egui::vec2(galley.size().x + 24.0, 32.0), egui::Sense::click());
            let color = if selected { p.accent_text } else if r.hovered() { p.text } else { p.muted };
            if r.hovered() && !selected {
                ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 3.0)), 6, p.row_hover);
            }
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), color);
            if selected {
                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.bottom() - 2.0), egui::pos2(rect.right() - 6.0, rect.bottom())), 1, p.accent);
            }
            if r.clicked() {
                *current = i as u8;
            }
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *label));
            set_item(&r, selected);
            set_aid(&r, &format!("tab:{label}"));
        }
    });
    let y = resp.response.rect.bottom();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, p.border));
    ui.add_space(4.0);
}

/// Kleine farbige Marke (z. B. RDP / SSH)
pub fn badge(ui: &mut egui::Ui, text: &str, colors: (Color32, Color32)) -> egui::Response {
    let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, colors.0);
    let (rect, r) = ui.allocate_exact_size(galley.size() + egui::vec2(14.0, 5.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 9, colors.1);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, colors.0);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    r
}

pub fn kind_badge(ui: &mut egui::Ui, rdp: bool) -> egui::Response {
    let p = palette(ui);
    badge(ui, if rdp { "RDP" } else { "SSH" }, if rdp { p.rdp } else { p.ssh })
}

/// Fußzeile eines Dialogs: Trennlinie, dann Schaltflächen rechtsbündig in der angegebenen Reihenfolge
pub fn footer(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    // feste Zeilenhöhe: ein Layout über die ganze Resthöhe ließe den Dialog mit jedem Bild wachsen
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), add);
}

// ---------------- Gezeichnete Symbole ----------------

/// Ordner (16×13) mittig in `rect`
pub fn paint_folder(painter: &egui::Painter, rect: egui::Rect, p: &Palette) {
    let o = rect.center() - egui::vec2(8.0, 6.5);
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(o + egui::vec2(x0, y0), o + egui::vec2(x1, y1));
    painter.rect_filled(r(0.0, 0.0, 7.0, 4.0), 2, p.folder.0);
    painter.rect_filled(r(0.0, 2.0, 16.0, 13.0), 2, p.folder.0);
    painter.rect_filled(r(0.0, 4.5, 16.0, 13.0), 2, p.folder.1);
}

/// Pfeil zum Auf-/Zuklappen
pub fn paint_chevron(painter: &egui::Painter, center: egui::Pos2, open: bool, color: Color32) {
    let s = 3.5;
    let pts = if open {
        vec![center + egui::vec2(-s, -s / 2.0), center + egui::vec2(0.0, s / 2.0), center + egui::vec2(s, -s / 2.0)]
    } else {
        vec![center + egui::vec2(-s / 2.0, -s), center + egui::vec2(s / 2.0, 0.0), center + egui::vec2(-s / 2.0, s)]
    };
    painter.line(pts, Stroke::new(1.6, color));
}

/// Lupe (14×14) mittig in `rect`
pub fn paint_search(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center() + egui::vec2(-1.5, -1.5);
    painter.circle_stroke(c, 4.6, Stroke::new(1.6, color));
    painter.line_segment([c + egui::vec2(3.4, 3.4), c + egui::vec2(7.0, 7.0)], Stroke::new(1.8, color));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Lock,
    Sun,
    Moon,
    Plus,
}

/// Symbol (etwa 16×16) mittig um `c`
pub fn paint_icon(painter: &egui::Painter, c: egui::Pos2, icon: Icon, color: Color32) {
    let line = Stroke::new(1.6, color);
    match icon {
        Icon::Lock => {
            // Bügel, darüber der Kasten
            painter.rect_stroke(egui::Rect::from_min_max(c + egui::vec2(-3.5, -7.0), c + egui::vec2(3.5, 2.0)), 4, line, egui::StrokeKind::Middle);
            painter.rect_filled(egui::Rect::from_min_max(c + egui::vec2(-5.5, -1.5), c + egui::vec2(5.5, 6.5)), 2, color);
        }
        Icon::Sun => {
            painter.circle_filled(c, 3.4, color);
            for i in 0..8 {
                let d = egui::Vec2::angled(i as f32 * std::f32::consts::TAU / 8.0);
                painter.line_segment([c + d * 5.4, c + d * 7.4], line);
            }
        }
        Icon::Moon => {
            // Sichel: äußerer Bogen und der nach innen versetzte Bogen
            let arc = |center: egui::Pos2, r: f32, from: f32, to: f32| -> Vec<egui::Pos2> { (0..=20).map(|i| center + egui::Vec2::angled(from + (to - from) * i as f32 / 20.0) * r).collect() };
            let mut pts = arc(c, 6.5, 0.9, 5.2);
            pts.extend(arc(c + egui::vec2(3.4, -2.6), 5.6, 4.35, 1.75));
            painter.add(egui::Shape::closed_line(pts, line));
        }
        Icon::Plus => {
            painter.line_segment([c + egui::vec2(-5.0, 0.0), c + egui::vec2(5.0, 0.0)], line);
            painter.line_segment([c + egui::vec2(0.0, -5.0), c + egui::vec2(0.0, 5.0)], line);
        }
    }
}

/// Symbolknopf ohne Rahmen (Werkzeugleiste, Ordnerbaum)
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    let p = palette(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(32.0, 30.0), egui::Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect, 6, if r.is_pointer_button_down_on() { p.active } else { p.hover });
    }
    paint_icon(ui.painter(), rect.center(), icon, if r.hovered() { p.text } else { p.muted });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    r.on_hover_text(tooltip)
}

/// Suchfeld mit Lupe
pub fn search_field(ui: &mut egui::Ui, text: &mut String, hint_text: &str, width: f32) -> egui::Response {
    let color = muted(ui);
    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint_text).desired_width(width - 40.0).margin(egui::Margin { left: 30, right: 8, top: 5, bottom: 5 }));
    let icon = egui::Rect::from_center_size(egui::pos2(r.rect.left() + 16.0, r.rect.center().y), egui::vec2(14.0, 14.0));
    paint_search(ui.painter(), icon, color);
    r
}

/// Umrandete Karte auf der Inhaltsfläche
pub fn card(ui: &egui::Ui) -> egui::Frame {
    let p = palette(ui);
    egui::Frame::new().fill(p.surface).stroke(Stroke::new(1.0, p.border)).corner_radius(10).inner_margin(egui::Margin::same(22))
}

/// Rahmen um einen Bereich (Liste in einem Dialog)
pub fn inset(ui: &egui::Ui) -> egui::Frame {
    let p = palette(ui);
    egui::Frame::new().fill(p.band).stroke(Stroke::new(1.0, p.border)).corner_radius(8).inner_margin(egui::Margin::same(6))
}

/// Auswählbare Zeile über die ganze Breite (Listen in Dialogen)
pub fn list_row(ui: &mut egui::Ui, selected: bool, text: &str, sub: &str) -> egui::Response {
    let p = palette(ui);
    let h = if sub.is_empty() { 28.0 } else { 42.0 };
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 6, p.select);
    } else if r.hovered() {
        ui.painter().rect_filled(rect, 6, p.row_hover);
    }
    let painter = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(8.0, 0.0)));
    let body = egui::TextStyle::Body.resolve(ui.style());
    if sub.is_empty() {
        painter.text(rect.left_center() + egui::vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, text, body, p.text);
    } else {
        painter.text(rect.left_top() + egui::vec2(10.0, 5.0), egui::Align2::LEFT_TOP, text, body, p.text);
        painter.text(rect.left_bottom() + egui::vec2(10.0, -5.0), egui::Align2::LEFT_BOTTOM, sub, egui::TextStyle::Small.resolve(ui.style()), p.muted);
    }
    // für UI Automation mit der zweiten Zeile (z. B. Benutzer) im Namen
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if sub.is_empty() { text.to_string() } else { format!("{text} ({sub})") }));
    set_item(&r, selected);
    r
}

// ---------------- Optionsliste ----------------

/// Liste der Optionen. per_connection: zusätzlich „Standard (…)“, gespeichert werden nur Abweichungen.
pub fn options_ui(ui: &mut egui::Ui, id: &str, defs: &'static [OptDef], values: &mut Vec<Setting>, per_connection: bool, default_of: &dyn Fn(&str) -> String) {
    let mut category = "";
    for d in defs.iter().filter(|d| d.visible_here()) {
        if d.category != category {
            category = d.category;
            header(ui, category);
        }
        ui.horizontal(|ui| {
            // linksbündig in fester Breite (add_sized würde den Text mittig setzen)
            ui.allocate_ui_with_layout(egui::vec2(280.0, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(280.0);
                ui.add(egui::Label::new(d.label).truncate()).on_hover_text(d.desc);
            });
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Kontrast nach WCAG 2 (1 … 21)
    fn contrast(a: Color32, b: Color32) -> f32 {
        fn lum(c: Color32) -> f32 {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        }
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn contrast_of_text_colors() {
        for (name, p) in [("hell", &LIGHT), ("dunkel", &DARK)] {
            let pairs = [
                ("Text auf Fläche", p.text, p.surface),
                ("Text auf Grund", p.text, p.bg),
                ("Text auf Auswahl", p.text, p.select),
                ("Text auf Schaltfläche", p.text, p.raised),
                ("Text auf Schaltfläche unter der Maus", p.text, p.hover),
                ("Nebentext auf Fläche", p.muted, p.surface),
                ("Nebentext auf Grund", p.muted, p.bg),
                ("Nebentext auf Band", p.muted, p.band),
                ("Nebentext auf Zeile unter der Maus", p.muted, p.row_hover),
                ("Akzentschrift auf Fläche", p.accent_text, p.surface),
                ("Akzentschrift auf Grund", p.accent_text, p.bg),
                ("Akzentschrift auf Band", p.accent_text, p.band),
                ("Akzentschrift auf Auswahl", p.accent_text, p.select),
                ("Schrift auf Akzentfläche", p.on_accent, p.accent),
                ("Erfolg auf Fläche", p.ok, p.surface),
                ("Fehler auf Fläche", p.err, p.surface),
                ("Fehler auf Band", p.err, p.band),
                ("Marke RDP", p.rdp.0, p.rdp.1),
                ("Marke SSH", p.ssh.0, p.ssh.1),
            ];
            for (what, fg, bg) in pairs {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{name}: {what} hat nur {c:.2}:1");
            }
        }
    }
}
