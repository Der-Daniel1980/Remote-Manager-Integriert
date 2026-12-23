//! Aussehen und kleine UI-Bausteine: Farbschema (hell/dunkel), Schrift, Schaltflächen, Reiter, Marken, gezeichnete
//! Symbole, Optionsliste.

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke};
use rmcore::model::*;
use rmcore::options::{self, Kind, OptDef};

/// Name des Programms in Titeln und Meldungen
pub const APP_NAME: &str = "Remote Manager Integriert";
pub use rmcore::fassung::WINDOW_TITLE;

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
    /// Marken RDP / SSH / RustDesk: Schrift und Fläche
    pub rdp: (Color32, Color32),
    pub ssh: (Color32, Color32),
    pub rustdesk: (Color32, Color32),
    /// Ordnersymbol: Rücken und Vorderseite
    pub folder: (Color32, Color32),
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const LIGHT: Palette = Palette {
    bg: rgb(245, 246, 251),
    surface: rgb(255, 255, 255),
    input: rgb(255, 255, 255),
    raised: rgb(255, 255, 255),
    hover: rgb(240, 242, 249),
    active: rgb(226, 229, 241),
    row_hover: rgb(243, 244, 251),
    band: rgb(246, 247, 252),
    stripe: rgb(250, 251, 253),
    border: rgb(228, 231, 240),
    border_strong: rgb(207, 212, 225),
    text: rgb(22, 27, 45),
    muted: rgb(90, 98, 120),
    accent: rgb(79, 70, 229),
    accent_hover: rgb(67, 56, 202),
    on_accent: rgb(255, 255, 255),
    accent_text: rgb(67, 56, 202),
    select: rgb(230, 232, 255),
    ok: rgb(21, 128, 61),
    err: rgb(185, 28, 28),
    rdp: (rgb(29, 78, 216), rgb(222, 234, 255)),
    ssh: (rgb(4, 102, 74), rgb(211, 245, 230)),
    rustdesk: (rgb(154, 52, 18), rgb(255, 232, 214)),
    folder: (rgb(217, 141, 14), rgb(250, 190, 60)),
};

pub const DARK: Palette = Palette {
    bg: rgb(17, 19, 28),
    surface: rgb(24, 27, 38),
    input: rgb(17, 19, 28),
    raised: rgb(38, 42, 58),
    hover: rgb(49, 54, 74),
    active: rgb(61, 67, 91),
    row_hover: rgb(33, 37, 51),
    band: rgb(29, 32, 45),
    stripe: rgb(27, 30, 42),
    border: rgb(43, 48, 65),
    border_strong: rgb(63, 70, 93),
    text: rgb(234, 236, 244),
    muted: rgb(161, 169, 191),
    accent: rgb(94, 84, 236),
    accent_hover: rgb(79, 70, 229),
    on_accent: rgb(255, 255, 255),
    accent_text: rgb(174, 180, 255),
    select: rgb(44, 46, 90),
    ok: rgb(74, 222, 128),
    err: rgb(252, 129, 129),
    rdp: (rgb(154, 193, 255), rgb(29, 49, 90)),
    ssh: (rgb(110, 231, 183), rgb(17, 63, 51)),
    rustdesk: (rgb(253, 186, 116), rgb(80, 42, 20)),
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
    ui.add_space(12.0);
    ui.label(RichText::new(text).family(semibold()).size(15.0));
    ui.add_space(1.0);
}

/// Kleine Überschrift (Seitenleiste)
pub fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).family(semibold()).color(muted(ui)));
}

/// Beschriftung über einem Eingabefeld
pub fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).family(semibold()).color(muted(ui)));
}

/// Beschriftung mit Feld darunter, in fester Breite – für Felder nebeneinander (`ui.horizontal_top`)
pub fn labeled<R>(ui: &mut egui::Ui, label: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 4.0;
        field_label(ui, label);
        add(ui)
    })
    .inner
}

/// Einzeiliges Eingabefeld über die ganze verfügbare Breite
pub fn line_edit(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 6))
}

// ---------------- Darstellung (hell/dunkel, Schriftgröße) ----------------

#[cfg(windows)]
fn hwnd(cc: &eframe::CreationContext<'_>) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as _),
        _ => None,
    }
}

/// Darstellung – gilt nur für diesen Rechner (nicht im Tresor): Hell/Dunkel/wie das System und Schriftgröße,
/// gespeichert in `<lokaler Ordner>/darstellung.txt`
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub theme: egui::ThemePreference,
    pub zoom: f32,
}

pub const ZOOM_STEPS: [(f32, &str); 3] = [(1.0, "Normal"), (1.15, "Groß"), (1.3, "Sehr groß")];

/// Fenstergröße beim Start und kleinste Fenstergröße, in Punkten – also in Schriftgrößen gerechnet: mit größerer Schrift
/// wächst auch das kleinste Fenster, damit jeder Dialog hineinpasst (Tests `dialogs_fit_…`).
pub const START_SIZE: [f32; 2] = [1200.0, 720.0];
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

    /// Beim Erzeugen eines Fensters aufrufen: `apply` und unter Windows gleich der passende Rahmen. eframe zeigt das Fenster erst
    /// nach dem ersten Bild. Kommt Hell/Dunkel später, behält Windows manchmal die alte Leiste mit der neuen Schriftfarbe.
    pub fn apply_to_window(&self, cc: &eframe::CreationContext<'_>) {
        self.apply(&cc.egui_ctx);
        #[cfg(windows)]
        if self.theme != egui::ThemePreference::System
            && let Some(hwnd) = hwnd(cc)
        {
            use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
            let dark = i32::from(self.theme == egui::ThemePreference::Dark);
            // SAFETY: eigenes Fenster, die Angabe ist ein BOOL (4 Bytes)
            unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const dark).cast(), 4) };
        }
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
        s.text_styles.insert(TextStyle::Heading, FontId::new(20.0, semibold()));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
        let sp = &mut s.spacing;
        sp.item_spacing = egui::vec2(8.0, 7.0);
        sp.button_padding = egui::vec2(13.0, 6.0);
        sp.interact_size = egui::vec2(40.0, 32.0);
        sp.menu_margin = egui::Margin::same(8);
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
    let radius = CornerRadius::same(8);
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
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);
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
    w.hovered.bg_stroke = Stroke::new(1.0, if dark { rgb(98, 106, 134) } else { rgb(158, 166, 190) });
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

pub trait Aid {
    /// `antwort.aid("btnOk")` – Kurzform von [`set_aid`] für Aufrufketten
    fn aid(self, id: &str) -> Self;
    /// Für jedes Kennwortfeld: egui merkt sich frühere Eingaben eines Feldes, und Strg+Z holte ein abgeschicktes Kennwort zurück
    fn secret(self) -> Self;
}

impl Aid for egui::Response {
    fn aid(self, id: &str) -> Self {
        set_aid(&self, id);
        self
    }
    fn secret(self) -> Self {
        if let Some(mut state) = egui::text_edit::TextEditState::load(&self.ctx, self.id) {
            state.clear_undoer();
            state.store(&self.ctx, self.id);
        }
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
    let font = egui::FontId::new(14.0, semibold());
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
#[cfg_attr(not(rustdesk_kern), allow(dead_code))]
pub enum Icon {
    Lock,
    Sun,
    Moon,
    Plus,
    Play,
    Pencil,
    Copy,
    Trash,
    Key,
    Sliders,
    Dots,
    Clock,
    List,
    Tray,
    Monitor,
    Terminal,
    /// zwei Bildschirme: Fernwartung über RustDesk
    Remote,
    Eye,
    Folder,
    Sort,
    Clipboard,
    /// vier Ecken nach außen: Vollbild
    Fullscreen,
    /// zwei versetzte Fenster: Vollbild beenden
    Window,
    Minimize,
    /// Kopf und Schultern: dieser PC für andere
    Person,
    /// Pfeil nach oben: übergeordneter Ordner
    Up,
    Home,
    /// Kreispfeil: neu laden
    Reload,
    Close,
}

/// Symbol (etwa 16×16) mittig um `c`
pub fn paint_icon(painter: &egui::Painter, c: egui::Pos2, icon: Icon, color: Color32) {
    let line = Stroke::new(1.6, color);
    let path = |pts: &[(f32, f32)], closed: bool| {
        let pts: Vec<egui::Pos2> = pts.iter().map(|(x, y)| c + egui::vec2(*x, *y)).collect();
        painter.add(if closed { egui::Shape::closed_line(pts, line) } else { egui::Shape::line(pts, line) });
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(c + egui::vec2(x0, y0), c + egui::vec2(x1, y1));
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
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(vec![c + egui::vec2(-3.5, -5.5), c + egui::vec2(5.5, 0.0), c + egui::vec2(-3.5, 5.5)], color, Stroke::new(1.5, color)));
        }
        Icon::Pencil => {
            path(&[(-6.0, 6.0), (-5.2, 2.6), (3.2, -5.8), (5.8, -3.2), (-2.6, 5.2)], true);
            path(&[(1.2, -3.8), (3.8, -1.2)], false);
        }
        Icon::Copy => {
            painter.rect_stroke(rect(-2.5, -2.5, 6.5, 6.5), 2, line, egui::StrokeKind::Middle);
            path(&[(-4.5, 2.5), (-6.0, 2.0), (-6.0, -6.0), (2.0, -6.0), (2.5, -4.5)], false);
        }
        Icon::Trash => {
            path(&[(-6.0, -4.0), (6.0, -4.0)], false);
            path(&[(-2.2, -4.0), (-2.2, -6.3), (2.2, -6.3), (2.2, -4.0)], false);
            path(&[(-4.6, -4.0), (-3.9, 6.4), (3.9, 6.4), (4.6, -4.0)], false);
            path(&[(-1.4, -1.2), (-1.2, 3.8)], false);
            path(&[(1.4, -1.2), (1.2, 3.8)], false);
        }
        Icon::Key => {
            painter.circle_stroke(c + egui::vec2(-3.0, 3.0), 3.4, line);
            path(&[(-0.6, 0.6), (6.2, -6.2)], false);
            path(&[(3.0, -3.0), (5.6, -0.4)], false);
        }
        Icon::Sliders => {
            for (y, x) in [(-4.5, 2.5), (0.0, -2.5), (4.5, 1.0)] {
                path(&[(-6.5, y), (6.5, y)], false);
                painter.circle_filled(c + egui::vec2(x, y), 2.3, color);
            }
        }
        Icon::Dots => {
            for x in [-5.0, 0.0, 5.0] {
                painter.circle_filled(c + egui::vec2(x, 0.0), 1.6, color);
            }
        }
        Icon::Clock => {
            painter.circle_stroke(c, 6.3, line);
            path(&[(0.0, -3.6), (0.0, 0.3), (2.6, 1.9)], false);
        }
        Icon::List => {
            for y in [-4.5, 0.0, 4.5] {
                painter.circle_filled(c + egui::vec2(-5.8, y), 1.1, color);
                path(&[(-2.8, y), (6.5, y)], false);
            }
        }
        Icon::Tray => {
            path(&[(-6.3, 1.0), (-4.3, -5.0), (4.3, -5.0), (6.3, 1.0), (6.3, 5.5), (-6.3, 5.5)], true);
            path(&[(-6.3, 1.0), (-2.5, 1.0), (-1.5, 2.8), (1.5, 2.8), (2.5, 1.0), (6.3, 1.0)], false);
        }
        Icon::Monitor => {
            painter.rect_stroke(rect(-7.0, -6.0, 7.0, 3.5), 2, line, egui::StrokeKind::Middle);
            path(&[(-3.2, 6.5), (3.2, 6.5)], false);
            path(&[(0.0, 3.5), (0.0, 6.5)], false);
        }
        Icon::Terminal => {
            path(&[(-6.0, -4.5), (-1.5, 0.0), (-6.0, 4.5)], false);
            path(&[(0.8, 4.8), (6.5, 4.8)], false);
        }
        Icon::Remote => {
            painter.rect_stroke(rect(-7.5, -6.0, 3.0, 1.0), 2, line, egui::StrokeKind::Middle);
            painter.rect_filled(rect(-1.0, -1.8, 7.8, 5.2), 2, color);
            path(&[(1.4, 7.0), (5.4, 7.0)], false);
        }
        Icon::Eye => {
            let arc = |sign: f32| -> Vec<egui::Pos2> { (0..=16).map(|i| i as f32 / 16.0).map(|t| c + egui::vec2(-7.0 + 14.0 * t, sign * 4.6 * (t * std::f32::consts::PI).sin())).collect() };
            painter.line(arc(-1.0), line);
            painter.line(arc(1.0), line);
            painter.circle_filled(c, 2.0, color);
        }
        Icon::Folder => {
            path(&[(-6.5, 5.5), (-6.5, -5.0), (-1.8, -5.0), (-0.2, -3.0), (6.5, -3.0), (6.5, 5.5)], true);
        }
        Icon::Sort => {
            path(&[(-3.5, 5.5), (-3.5, -5.0)], false);
            path(&[(-6.0, -2.6), (-3.5, -5.2), (-1.0, -2.6)], false);
            path(&[(3.5, -5.5), (3.5, 5.0)], false);
            path(&[(1.0, 2.6), (3.5, 5.2), (6.0, 2.6)], false);
        }
        Icon::Clipboard => {
            painter.rect_stroke(rect(-5.2, -5.5, 5.2, 6.8), 2, line, egui::StrokeKind::Middle);
            painter.rect_filled(rect(-2.8, -7.4, 2.8, -3.8), 1, color);
            path(&[(-2.4, 0.0), (2.4, 0.0)], false);
            path(&[(-2.4, 3.2), (2.4, 3.2)], false);
        }
        Icon::Fullscreen => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                path(&[(x * 2.4, y * 6.0), (x * 6.5, y * 6.0), (x * 6.5, y * 2.0)], false);
            }
        }
        Icon::Window => {
            painter.rect_stroke(rect(-6.5, -2.8, 3.4, 6.2), 1, line, egui::StrokeKind::Middle);
            path(&[(-2.8, -6.0), (6.5, -6.0), (6.5, 2.6)], false);
        }
        Icon::Minimize => path(&[(-5.5, 4.5), (5.5, 4.5)], false),
        Icon::Up => {
            path(&[(0.0, 6.0), (0.0, -5.5)], false);
            path(&[(-5.0, -0.8), (0.0, -5.8), (5.0, -0.8)], false);
        }
        Icon::Home => {
            path(&[(-7.0, 0.0), (0.0, -6.5), (7.0, 0.0)], false);
            path(&[(-5.0, -1.5), (-5.0, 6.0), (5.0, 6.0), (5.0, -1.5)], false);
        }
        Icon::Reload => {
            let pts: Vec<egui::Pos2> = (0..=20).map(|i| c + egui::Vec2::angled(-0.5 + i as f32 / 20.0 * 5.2) * 5.8).collect();
            let end = pts[0];
            painter.add(egui::Shape::line(pts, line));
            painter.add(egui::Shape::convex_polygon(vec![end + egui::vec2(-4.6, 0.4), end + egui::vec2(1.6, 1.0), end + egui::vec2(1.0, -5.2)], color, Stroke::NONE));
        }
        Icon::Close => {
            path(&[(-4.5, -4.5), (4.5, 4.5)], false);
            path(&[(-4.5, 4.5), (4.5, -4.5)], false);
        }
        Icon::Person => {
            painter.circle_stroke(c + egui::vec2(0.0, -3.2), 3.0, line);
            path(&[(-5.8, 6.2), (-5.2, 3.6), (-3.0, 2.3), (3.0, 2.3), (5.2, 3.6), (5.8, 6.2)], false);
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

/// Symbolknopf mit zwei Zuständen: eingeschaltet in Akzentfarbe, ausgeschaltet durchgestrichen
#[cfg(rustdesk_kern)]
pub fn icon_toggle(ui: &mut egui::Ui, icon: Icon, on: bool, tooltip: &str) -> egui::Response {
    let p = palette(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(32.0, 30.0), egui::Sense::click());
    if r.hovered() || on {
        ui.painter().rect_filled(rect, 6, if r.hovered() { p.hover } else { p.select });
    }
    let color = if !ui.is_enabled() { p.muted.gamma_multiply(0.5) } else if on { p.accent_text } else { p.muted };
    paint_icon(ui.painter(), rect.center(), icon, color);
    if !on {
        let c = rect.center();
        ui.painter().line_segment([c + egui::vec2(-7.5, 7.0), c + egui::vec2(7.5, -7.0)], Stroke::new(1.8, color));
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tooltip));
    r.on_hover_text(tooltip).on_disabled_hover_text(tooltip)
}

/// Schaltfläche mit Symbol und Text; `primary` in Akzentfarbe. `width` = 0: so breit wie nötig
pub fn icon_text_button(ui: &mut egui::Ui, icon: Icon, text: &str, primary: bool, width: f32, height: f32) -> egui::Response {
    let p = palette(ui);
    let font = if primary { egui::FontId::new(14.0, semibold()) } else { egui::TextStyle::Button.resolve(ui.style()) };
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER);
    let content = 16.0 + 9.0 + galley.size().x;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(if width > 0.0 { width.max(content + 10.0) } else { content + 28.0 }, height), egui::Sense::click());
    let down = r.is_pointer_button_down_on();
    let (fill, on, stroke) = if primary {
        let c = if r.hovered() || r.has_focus() { p.accent_hover } else { p.accent };
        (c, p.on_accent, Stroke::NONE)
    } else {
        (if down { p.active } else if r.hovered() { p.hover } else { p.raised }, p.text, Stroke::new(1.0, p.border_strong))
    };
    ui.painter().rect(rect, 8, fill, stroke, egui::StrokeKind::Inside);
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 10, Stroke::new(1.5, p.accent_text), egui::StrokeKind::Outside);
    }
    let x = rect.center().x - content / 2.0;
    paint_icon(ui.painter(), egui::pos2(x + 8.0, rect.center().y), icon, on);
    // die Buchstaben sitzen in der Zeile etwas tief – um einen Punkt anheben, damit sie mit dem Symbol fluchten
    ui.painter().galley(egui::pos2(x + 25.0, rect.center().y - galley.size().y / 2.0 - 1.0), galley, on);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    r
}

/// Breite einer gewöhnlichen Schaltfläche mit diesem Text (um ein Feld daneben bündig abschließen zu lassen)
pub fn button_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), egui::TextStyle::Button.resolve(ui.style()), Color32::PLACEHOLDER).size().x + 2.0 * ui.spacing().button_padding.x
}

/// Kachel mit Symbol für die Art einer Verbindung (RDP: Bildschirm, SSH: Konsole, RustDesk: zwei Bildschirme); `strong`:
/// kräftig, auf der Auswahlfarbe
pub fn paint_kind_tile(painter: &egui::Painter, rect: egui::Rect, kind: &str, strong: bool, p: &Palette) {
    let ((mut fg, mut bg), icon) = match kind {
        RDP => (p.rdp, Icon::Monitor),
        RUSTDESK => (p.rustdesk, Icon::Remote),
        _ => (p.ssh, Icon::Terminal),
    };
    if strong {
        std::mem::swap(&mut fg, &mut bg);
    }
    painter.rect_filled(rect, (rect.width() * 0.26) as u8, bg);
    paint_icon(painter, rect.center(), icon, fg);
}

/// Einzeilig gesetzter Text, bei Platzmangel mit „…“ gekürzt
pub fn fit(painter: &egui::Painter, text: &str, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    painter.layout_job(job)
}

/// Umschalter aus nebeneinanderliegenden Feldern: (Wert, Beschriftung, AutomationId); true = geändert
pub fn segmented<T: PartialEq + Clone>(ui: &mut egui::Ui, value: &mut T, items: &[(T, &str, &str)]) -> bool {
    let p = palette(ui);
    let mut changed = false;
    egui::Frame::new().fill(if ui.visuals().dark_mode { p.raised } else { p.active }).corner_radius(9).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (v, label, aid) in items {
                let selected = value == v;
                let font = if selected { egui::FontId::new(13.5, semibold()) } else { egui::FontId::new(13.5, egui::FontFamily::Proportional) };
                let galley = ui.painter().layout_no_wrap((*label).to_string(), font, Color32::PLACEHOLDER);
                let (rect, r) = ui.allocate_exact_size(egui::vec2(galley.size().x + 26.0, 27.0), egui::Sense::click());
                if selected {
                    ui.painter().rect_filled(rect, 7, if ui.visuals().dark_mode { p.active } else { p.surface });
                } else if r.hovered() {
                    ui.painter().rect_filled(rect, 7, p.hover);
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(rect, 7, Stroke::new(1.5, p.accent_text), egui::StrokeKind::Inside);
                }
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, if selected { p.accent_text } else { p.text });
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *label));
                set_item(&r, selected);
                if !aid.is_empty() {
                    set_aid(&r, aid);
                }
                if r.clicked() && !selected {
                    *value = v.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Schalter „Ein/Aus“
pub fn switch(ui: &mut egui::Ui, on: &mut bool, name: &str) -> egui::Response {
    let p = palette(ui);
    let (rect, mut r) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let t = ui.ctx().animate_bool(r.id, *on);
    let off = if ui.visuals().dark_mode { p.border_strong } else { rgb(148, 156, 178) };
    let fill = if *on { if r.hovered() { p.accent_hover } else { p.accent } } else { off };
    ui.painter().rect_filled(rect, 11, fill);
    ui.painter().circle_filled(egui::pos2(egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t), rect.center().y), 8.0, Color32::WHITE);
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 13, Stroke::new(1.5, p.accent_text), egui::StrokeKind::Outside);
    }
    let value = *on;
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, value, name));
    r
}

/// Suchfeld mit Lupe
pub fn search_field(ui: &mut egui::Ui, text: &mut String, hint_text: &str, width: f32) -> egui::Response {
    let color = muted(ui);
    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint_text).desired_width(width - 40.0).margin(egui::Margin { left: 34, right: 10, top: 8, bottom: 8 }));
    let icon = egui::Rect::from_center_size(egui::pos2(r.rect.left() + 18.0, r.rect.center().y), egui::vec2(14.0, 14.0));
    paint_search(ui.painter(), icon, color);
    r
}

/// Umrandete Karte auf der Inhaltsfläche
pub fn card(ui: &egui::Ui) -> egui::Frame {
    let p = palette(ui);
    egui::Frame::new().fill(p.surface).stroke(Stroke::new(1.0, p.border)).corner_radius(16).inner_margin(egui::Margin::same(28))
}

/// Rahmen um einen Bereich (Liste in einem Dialog)
pub fn inset(ui: &egui::Ui) -> egui::Frame {
    let p = palette(ui);
    egui::Frame::new().fill(p.band).stroke(Stroke::new(1.0, p.border)).corner_radius(8).inner_margin(egui::Margin::same(6))
}

/// Auswählbare Zeile über die ganze Breite (Listen in Dialogen)
pub fn list_row(ui: &mut egui::Ui, selected: bool, text: &str, sub: &str) -> egui::Response {
    let p = palette(ui);
    let h = if sub.is_empty() { 32.0 } else { 46.0 };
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
        painter.text(rect.left_top() + egui::vec2(10.0, 5.0), egui::Align2::LEFT_TOP, text, egui::FontId::new(14.0, semibold()), p.text);
        painter.text(rect.left_bottom() + egui::vec2(10.0, -5.0), egui::Align2::LEFT_BOTTOM, sub, egui::TextStyle::Small.resolve(ui.style()), p.muted);
    }
    // für UI Automation mit der zweiten Zeile (z. B. Benutzer) im Namen
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, if sub.is_empty() { text.to_string() } else { format!("{text} ({sub})") }));
    set_item(&r, selected);
    r
}

// ---------------- RDP öffnen mit ----------------

/// Auswahl mstsc/FreeRDP oder IronRDP; `system`: siehe [`rmcore::rdpsession::system_client`]. true = geändert
pub fn rdp_client_choice(ui: &mut egui::Ui, defaults: &mut Vec<Setting>, system: Option<&str>) -> bool {
    let Some(d) = options::find(RDP, options::RDP_CLIENT) else { return false };
    let now = get_setting(defaults, d.key).unwrap_or(d.factory).to_string();
    let mut changed = false;
    for ((value, label), aid) in d.values.iter().zip(d.labels).zip(["optRdpSystem", "optRdpBuiltin"]) {
        let text = if *value == "system" && system.is_none() { format!("{label} – hier nicht verfügbar") } else { label.to_string() };
        if ui.radio(now == *value, text).aid(aid).clicked() && now != *value {
            set_setting(defaults, d.key, Some(value));
            changed = true;
        }
    }
    if system.is_none() && now != "builtin" {
        hint(ui, "Auf diesem Rechner läuft RDP deshalb automatisch mit IronRDP.");
    }
    changed
}

/// Womit RDP auf diesem Rechner gerade geöffnet wird, z. B. „mstsc“
pub fn rdp_client_name(defaults: &[Setting], system: bool) -> &'static str {
    if !system || get_setting(defaults, options::RDP_CLIENT) == Some("builtin") { "IronRDP" } else { rmcore::rdpsession::SYSTEM_NAME }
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
    // reine Ein/Aus-Optionen als Schalter (nur wo es kein drittes „Standard“ gibt)
    let value_of = |label: &str| d.values.iter().zip(d.labels.iter()).find(|(_, l)| **l == label).map(|(v, _)| *v);
    if let (false, 2, Some(on_value), Some(off_value)) = (per_connection, d.values.len(), value_of("Ein"), value_of("Aus")) {
        let mut on = current.as_deref().unwrap_or(d.factory) == on_value;
        if switch(ui, &mut on, d.label).changed() {
            set_setting(values, d.key, Some(if on { on_value } else { off_value }));
        }
        return;
    }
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
                ("Schrift auf Akzentfläche unter der Maus", p.on_accent, p.accent_hover),
                ("Nebentext auf Auswahl", p.muted, p.select),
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
                ("Marke RustDesk", p.rustdesk.0, p.rustdesk.1),
            ];
            for (what, fg, bg) in pairs {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{name}: {what} hat nur {c:.2}:1");
            }
        }
    }
}

/// Titelleiste beim Start: öffnet ein Fenster im Gegenteil der Windows-Einstellung und liest seine Farbe vom Bildschirm.
/// `RM_TITEL=alt` lässt die Vorgabe vor dem Anzeigen weg, `RM_TITEL_WARTEN=<ms>` verzögert den Start.
///  cargo test --bin remote-manager-integriert title_bar_live -- --ignored --nocapture
#[cfg(all(test, windows))]
mod title_bar {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, RECT};

    struct Probe {
        look: Look,
        hwnd: HWND,
        refreshed: bool,
        shown: Option<Instant>,
        seen: Vec<(u128, u32)>,
        done: std::sync::Arc<std::sync::Mutex<Vec<(u128, u32)>>>,
    }

    /// Helligkeit (0–255) der Leiste zwischen Titel und Knöpfen
    fn brightness(hwnd: HWND) -> u32 {
        use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        // SAFETY: nur lesende Aufrufe für das eigene Fenster
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            let dc = GetDC(std::ptr::null_mut());
            let c = GetPixel(dc, (r.left + r.right) / 2, r.top + 12);
            ReleaseDC(std::ptr::null_mut(), dc);
            ((c & 255) + (c >> 8 & 255) + (c >> 16 & 255)) / 3
        }
    }

    impl eframe::App for Probe {
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            let ctx = ui.ctx().clone();
            if !self.refreshed && ctx.input(|i| i.viewport().focused == Some(true)) {
                self.refreshed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(self.look.window_theme()));
            }
            let t = self.shown.get_or_insert_with(Instant::now).elapsed().as_millis();
            self.seen.push((t, brightness(self.hwnd)));
            if t > 1500 && self.done.lock().unwrap().is_empty() {
                *self.done.lock().unwrap() = self.seen.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    #[test]
    #[ignore = "öffnet kurz ein Fenster"]
    fn title_bar_live() {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let look = Look { theme: if var("RM_TITEL_HELL").is_empty() { egui::ThemePreference::Dark } else { egui::ThemePreference::Light }, zoom: 1.0 };
        let seen = std::sync::Arc::<std::sync::Mutex<Vec<(u128, u32)>>>::default();
        let done = seen.clone();
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_title("Titelleiste – Test").with_inner_size([900.0, 300.0]).with_always_on_top(),
            event_loop_builder: Some(Box::new(|b| {
                b.with_any_thread(true);
            })),
            ..Default::default()
        };
        let (old, wait) = (var("RM_TITEL") == "alt", var("RM_TITEL_WARTEN").parse().unwrap_or(0));
        eframe::run_native(
            "titelleiste",
            options,
            Box::new(move |cc| {
                if old { look.apply(&cc.egui_ctx) } else { look.apply_to_window(cc) }
                std::thread::sleep(Duration::from_millis(wait));
                Ok(Box::new(Probe { look, hwnd: hwnd(cc).unwrap(), refreshed: false, shown: None, seen: Vec::new(), done }))
            }),
        )
        .unwrap();
        let seen = seen.lock().unwrap();
        println!("Helligkeit nach ms: {:?}", seen.iter().step_by(3).collect::<Vec<_>>());
        let end = seen.last().unwrap().1;
        assert_eq!(end < 128, look.theme == egui::ThemePreference::Dark, "Titelleiste passt nicht zum Fenster: {end}");
    }
}
