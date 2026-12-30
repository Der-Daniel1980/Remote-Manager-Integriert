//! Dateifenster einer eingebauten RustDesk-Sitzung (eigener Prozess, siehe `rmcore::session`): links dieser PC, rechts das Gerät,
//! unten die Aufträge. Übertragen und geprüft wird in `rm_kern::viewer`; hier ist nur die Oberfläche.
//!
//! Namen und Pfade vom Gerät sind fremde Angaben: angezeigt werden sie mit `shown_name`, und hier entscheidet nie ein Pfad vom Gerät,
//! wohin auf diesem PC geschrieben wird – das ist immer der links geöffnete Ordner.

use crate::anmeldung::{Link, grouped};
use crate::dialogs::{error_line, escape_pressed, focused_field, modal};
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rm_kern::viewer::{self, Entry, EntryKind, Job, JobKind, JobState, Listing, Paths, Question, Status, shown_name};
use rmcore::session::Params;
use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub const START: [f32; 2] = [1180.0, 760.0];
pub const MIN: [f32; 2] = [820.0, 480.0];
const ROW: f32 = 26.0;
/// So lange darf das Gerät für einen Ordner brauchen, bis das Fenster etwas dazu sagt
const PATIENCE: Duration = Duration::from_secs(20);
/// So lange nach dem Erscheinen zählt eine Antwort auf „Datei ersetzen?“ noch nicht
const SETTLE: Duration = Duration::from_millis(400);

// ---------------- Rechnen ----------------

/// 1536 → „1,5 KB“
fn size_text(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if value < 1024.0 {
            break;
        }
        (value, unit) = (value / 1024.0, next);
    }
    if unit == "B" || value >= 100.0 { format!("{value:.0} {unit}") } else { format!("{value:.1} {unit}").replace('.', ",") }
}

fn time_text(seconds: u64) -> String {
    let time = i64::try_from(seconds).ok().filter(|s| *s > 0).and_then(|s| chrono::DateTime::from_timestamp(s, 0));
    time.map_or(String::new(), |t| t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Name,
    Size,
    Time,
}

/// Reihenfolge der Anzeige: Ordner immer zuerst
fn sorted(entries: &[Entry], column: Column, down: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    let names: Vec<String> = entries.iter().map(|e| e.name.to_lowercase()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (&entries[a], &entries[b]);
        let by = match column {
            Column::Name => names[a].cmp(&names[b]),
            Column::Size => x.size.cmp(&y.size).then_with(|| names[a].cmp(&names[b])),
            Column::Time => x.modified.cmp(&y.modified).then_with(|| names[a].cmp(&names[b])),
        };
        y.is_dir().cmp(&x.is_dir()).then(if down { by.reverse() } else { by })
    });
    order
}

/// Zustand eines Auftrags: (Text, Farbe wählt `bad`), Anteil für den Balken
fn job_text(j: &Job) -> (String, bool, Option<f32>) {
    let failed = |n: usize| if n == 1 { "1 Ordner ließ sich nicht anlegen".to_string() } else { format!("{n} Ordner ließen sich nicht anlegen") };
    match &j.state {
        JobState::Running if j.kind == JobKind::Delete && j.files.is_some() && j.total > 0 => {
            (format!("{} von {} Dateien gelöscht", j.done, j.total), false, Some(j.done as f32 / j.total as f32))
        }
        JobState::Running if matches!(j.kind, JobKind::Download | JobKind::Upload) && j.files.is_some() => {
            let part = if j.total == 0 { 0.0 } else { (j.done as f64 / j.total as f64).min(1.0) as f32 };
            (format!("{} von {} · {}/s", size_text(j.done), size_text(j.total), size_text(j.speed as u64)), false, Some(part))
        }
        JobState::Running => ("wird vorbereitet …".into(), false, None),
        JobState::Done if j.errors > 0 => (format!("fertig, aber {}", failed(j.errors)), true, None),
        JobState::Done if j.left_out > 0 => {
            let n = if j.left_out == 1 { "1 Eintrag fehlt".to_string() } else { format!("{} Einträge fehlen", j.left_out) };
            (format!("fertig, aber {n} (Verknüpfung, nicht lesbar oder am Gerät nicht erlaubt)"), true, None)
        }
        JobState::Done if j.kept => ("fertig, vorhandene Dateien nicht ersetzt".into(), false, None),
        JobState::Done if matches!(j.kind, JobKind::Download | JobKind::Upload) => (format!("fertig · {}", size_text(j.total)), false, None),
        JobState::Done => ("fertig".into(), false, None),
        JobState::Skipped => ("übersprungen, nichts übertragen".into(), false, None),
        JobState::Cancelled => ("abgebrochen".into(), false, None),
        JobState::Failed(e) => (e.clone(), true, None),
    }
}

fn job_title(j: &Job) -> String {
    let what = match j.kind {
        JobKind::Download => "Vom Gerät",
        JobKind::Upload => "Zum Gerät",
        JobKind::Delete => "Löschen",
        JobKind::Create => "Neuer Ordner",
        JobKind::Rename => "Umbenennen",
    };
    format!("{what}: {}", shown_name(&j.name))
}

/// „a.txt“ bzw. die ersten Namen einer längeren Auswahl
fn names_text(entries: &[Entry]) -> String {
    let mut lines: Vec<String> = entries.iter().take(8).map(|e| format!("• {}{}", shown_name(&e.name), if e.is_dir() && !e.link { " (Ordner mit allem darin)" } else { "" })).collect();
    if entries.len() > 8 {
        lines.push(format!("… und {} weitere", entries.len() - 8));
    }
    lines.join("\n")
}

// ---------------- Eine Seite ----------------

struct Pane {
    remote: bool,
    /// gezeigter Ordner
    path: String,
    /// Adressfeld
    input: String,
    /// alle, auch versteckte: Beim Umbenennen dürfen sie nicht unbemerkt ersetzt werden
    entries: Vec<Entry>,
    /// Nummern der gezeigten, sortiert
    order: Vec<usize>,
    hidden: bool,
    /// ausgewählte Namen
    selected: BTreeSet<String>,
    /// zuletzt angeklickte Zeile (Nummer in `order`)
    cursor: usize,
    /// zur Zeile `cursor` rollen
    follow: bool,
    /// So weit ist die Liste gerollt
    offset: f32,
    loading: Option<Instant>,
    /// zählt die Aufrufe, damit eine späte Antwort keine neuere ersetzt (nur dieser PC)
    asked: u64,
    sort: (Column, bool),
    error: String,
}

/// Was der Nutzer auf einer Seite ausgelöst hat
#[derive(Clone, PartialEq, Debug)]
enum Act {
    Go(String),
    Transfer,
    NewFolder,
    Rename,
    Delete,
}

impl Pane {
    fn new(remote: bool) -> Pane {
        Pane {
            remote,
            path: String::new(),
            input: String::new(),
            entries: Vec::new(),
            order: Vec::new(),
            hidden: false,
            selected: BTreeSet::new(),
            cursor: 0,
            follow: false,
            offset: 0.0,
            loading: None,
            asked: 0,
            sort: (Column::Name, false),
            error: String::new(),
        }
    }

    fn aid(&self, name: &str) -> String {
        format!("{name}{}", if self.remote { "Remote" } else { "Local" })
    }

    fn show(&mut self, listing: Result<Listing, String>) {
        self.loading = None;
        match listing {
            Ok(l) => {
                self.error.clear();
                if l.path != self.path {
                    self.selected.clear();
                    (self.cursor, self.follow) = (0, true);
                }
                (self.input, self.path, self.entries) = (l.path.clone(), l.path, l.entries);
                self.order();
            }
            Err(e) => {
                self.error = format!("Der Ordner ließ sich nicht öffnen: {}", shown_name(&e));
                self.input = self.path.clone();
            }
        }
    }

    fn order(&mut self) {
        self.order = sorted(&self.entries, self.sort.0, self.sort.1);
        self.order.retain(|i| self.hidden || !self.entries[*i].hidden);
        let names: BTreeSet<&str> = self.order.iter().map(|i| self.entries[*i].name.as_str()).collect();
        self.selected.retain(|n| names.contains(n.as_str()));
        self.cursor = self.cursor.min(self.order.len().saturating_sub(1));
    }

    fn at(&self, row: usize) -> Option<&Entry> {
        self.order.get(row).and_then(|i| self.entries.get(*i))
    }

    fn chosen(&self) -> Vec<Entry> {
        self.order.iter().map(|i| &self.entries[*i]).filter(|e| self.selected.contains(&e.name)).cloned().collect()
    }

    fn click(&mut self, row: usize, m: egui::Modifiers) {
        let Some(name) = self.at(row).map(|e| e.name.clone()) else { return };
        if m.shift {
            let (a, b) = (self.cursor.min(row), self.cursor.max(row));
            if !m.command {
                self.selected.clear();
            }
            self.selected.extend(self.order[a..=b].iter().map(|i| self.entries[*i].name.clone()));
            return;
        }
        if m.command {
            if !self.selected.remove(&name) {
                self.selected.insert(name);
            }
        } else {
            self.selected = BTreeSet::from([name]);
        }
        self.cursor = row;
    }

    /// Ordner öffnen; Dateien werden hier nie geöffnet
    fn open(&self, row: usize, paths: Paths) -> Option<Act> {
        let e = self.at(row).filter(|e| e.is_dir())?;
        Some(Act::Go(paths.join(&self.path, &e.name)))
    }

    fn ui(&mut self, ui: &mut egui::Ui, title: &str, paths: Paths, may_transfer: bool) -> Option<Act> {
        let p = palette(ui);
        let mut act = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let g = fit(ui.painter(), title, egui::FontId::new(15.0, semibold()), p.text, ui.available_width() - 5.0 * 34.0 - 12.0);
            ui.label(g);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, Icon::Reload, "Neu laden (F5)").aid(&self.aid("btnReload")).clicked() {
                    act = Some(Act::Go(self.path.clone()));
                }
                let writable = !self.path.is_empty() && !(paths.windows && self.path == "/");
                ui.add_enabled_ui(writable, |ui| {
                    if icon_button(ui, Icon::Plus, "Neuer Ordner").aid(&self.aid("btnNewFolder")).clicked() {
                        act = Some(Act::NewFolder);
                    }
                });
                if icon_button(ui, Icon::Home, "Benutzerordner").aid(&self.aid("btnHome")).clicked() {
                    act = Some(Act::Go(String::new()));
                }
                let up = paths.parent(&self.path);
                ui.add_enabled_ui(up.is_some(), |ui| {
                    if icon_button(ui, Icon::Up, "Übergeordneter Ordner (Rücktaste)").aid(&self.aid("btnUp")).clicked() {
                        act = up.map(Act::Go);
                    }
                });
            });
        });
        let r = ui.add(line_edit(&mut self.input).hint_text("Ordner")).aid(&self.aid("txtPath"));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.input.trim().is_empty() {
            act = Some(Act::Go(self.input.trim().to_string()));
        }
        error_line(ui, &self.error);
        if self.loading.is_some_and(|t| t.elapsed() > PATIENCE) {
            ui.colored_label(p.err, "Der Ordner antwortet noch nicht.");
        }
        let foot = 42.0;
        let height = (ui.available_height() - foot).max(80.0);
        let frame = egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1.0, p.border)).corner_radius(8).inner_margin(egui::Margin::same(4));
        frame.show(ui, |ui| {
            ui.set_height(height - 10.0);
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            act = self.table(ui, paths, may_transfer).or(act.take());
        });
        let n = self.selected.len();
        ui.horizontal(|ui| {
            let label = if self.remote { "⬅ Auf diesen PC holen" } else { "Zum Gerät schicken ➡" };
            if primary_button_enabled(ui, may_transfer && n > 0, label).aid(if self.remote { "btnDownload" } else { "btnUpload" }).clicked() {
                act = Some(Act::Transfer);
            }
            let text = match (self.loading.is_some(), n) {
                (true, _) => "wird gelesen …".to_string(),
                (_, 0) if self.order.len() == 1 => "1 Eintrag".into(),
                (_, 0) => format!("{} Einträge", self.order.len()),
                _ => format!("{n} ausgewählt"),
            };
            ui.label(RichText::new(text).size(12.5).color(p.muted)).aid(&self.aid("lblCount"));
        });
        act
    }

    fn table(&mut self, ui: &mut egui::Ui, paths: Paths, may_transfer: bool) -> Option<Act> {
        let p = palette(ui);
        let mut act = None;
        let w = ui.available_width();
        let (size_w, time_w) = (84.0, if w > 420.0 { 128.0 } else { 0.0 });
        let name_w = w - size_w - time_w - 12.0;
        // Kopfzeile
        let (head, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::hover());
        let mut x = head.left();
        for (column, label, width, aid) in [(Column::Name, "Name", name_w, "hdrName"), (Column::Size, "Größe", size_w, "hdrSize"), (Column::Time, "Geändert", time_w, "hdrTime")] {
            if width == 0.0 {
                continue;
            }
            let rect = egui::Rect::from_min_size(egui::pos2(x, head.top()), egui::vec2(width, 24.0));
            x += width;
            let r = ui.interact(rect, ui.scope_id().with((aid, self.remote)), egui::Sense::click());
            let mark = if self.sort.0 != column { "" } else if self.sort.1 { " ⏷" } else { " ⏶" };
            let color = if r.hovered() { p.text } else { p.muted };
            let (at, align) = if column == Column::Size { (rect.right_center() - egui::vec2(10.0, 0.0), egui::Align2::RIGHT_CENTER) } else { (rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER) };
            ui.painter().text(at, align, format!("{label}{mark}"), egui::FontId::new(12.5, semibold()), color);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            if r.aid(&self.aid(aid)).clicked() {
                self.sort = (column, self.sort.0 == column && !self.sort.1);
                self.order();
            }
        }
        ui.painter().hline(head.x_range(), head.bottom(), egui::Stroke::new(1.0, p.border));
        let mut area = egui::ScrollArea::vertical().id_salt(("liste", self.remote, &self.path)).auto_shrink([false, false]);
        if std::mem::take(&mut self.follow) {
            // nur so weit rollen, dass die Zeile zu sehen ist
            let (top, room) = (self.cursor as f32 * ROW, ui.available_height());
            if top < self.offset {
                area = area.vertical_scroll_offset(top);
            } else if top + ROW > self.offset + room {
                area = area.vertical_scroll_offset(top + ROW - room);
            }
        }
        let shown = area.show_rows(ui, ROW, self.order.len(), |ui, range| {
            for row in range {
                let Some(e) = self.at(row).cloned() else { continue };
                let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click());
                let picked = self.selected.contains(&e.name);
                if picked || r.hovered() {
                    ui.painter().rect_filled(rect, 5, if picked { p.select } else { p.row_hover });
                }
                let icon = egui::Rect::from_center_size(rect.left_center() + egui::vec2(16.0, 0.0), egui::vec2(16.0, 13.0));
                match e.kind {
                    EntryKind::File => {
                        ui.painter().rect_stroke(egui::Rect::from_center_size(icon.center(), egui::vec2(10.0, 13.0)), 2, egui::Stroke::new(1.3, p.muted), egui::StrokeKind::Middle);
                    }
                    _ => paint_folder(ui.painter(), icon, p),
                }
                let color = if e.hidden { p.muted } else { p.text };
                let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
                let name = format!("{}{}", shown_name(&e.name), if e.link { "  (Verknüpfung)" } else { "" });
                let g = fit(ui.painter(), &name, font, color, name_w - 38.0);
                ui.painter().galley(egui::pos2(rect.left() + 32.0, rect.center().y - g.size().y / 2.0), g, color);
                let small = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                if e.kind == EntryKind::File {
                    ui.painter().text(egui::pos2(rect.left() + name_w + size_w - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, size_text(e.size), small.clone(), p.muted);
                }
                if time_w > 0.0 {
                    ui.painter().text(egui::pos2(rect.left() + name_w + size_w + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, time_text(e.modified), small, p.muted);
                }
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                set_item(&r, picked);
                let r = r.aid(&self.aid("row"));
                if r.double_clicked() {
                    act = self.open(row, paths);
                } else if r.clicked() {
                    self.click(row, ui.input(|i| i.modifiers));
                } else if r.secondary_clicked() && !picked {
                    self.click(row, egui::Modifiers::NONE);
                }
                r.context_menu(|ui| {
                    if e.is_dir() && ui.button("Öffnen").clicked() {
                        act = self.open(row, paths);
                    }
                    if e.kind == EntryKind::Drive {
                        return;
                    }
                    if ui.add_enabled(may_transfer, egui::Button::new(if self.remote { "Auf diesen PC holen" } else { "Zum Gerät schicken" })).clicked() {
                        act = Some(Act::Transfer);
                    }
                    ui.separator();
                    if ui.add_enabled(self.selected.len() == 1, egui::Button::new("Umbenennen …").shortcut_text("F2")).clicked() {
                        act = Some(Act::Rename);
                    }
                    if ui.add(egui::Button::new("Löschen …").shortcut_text("Entf")).clicked() {
                        act = Some(Act::Delete);
                    }
                });
            }
        });
        self.offset = shown.state.clamped_offset().y;
        act
    }

    fn keys(&mut self, ctx: &egui::Context, paths: Paths) -> Option<Act> {
        use egui::Key;
        let (pressed, m) = ctx.input(|i| {
            let keys = [Key::Enter, Key::Backspace, Key::F5, Key::F2, Key::Delete, Key::A, Key::ArrowUp, Key::ArrowDown];
            (keys.into_iter().find(|k| i.key_pressed(*k)), i.modifiers)
        });
        match pressed? {
            Key::Enter => self.open(self.cursor, paths),
            Key::Backspace => paths.parent(&self.path).map(Act::Go),
            Key::F5 => Some(Act::Go(self.path.clone())),
            Key::F2 if self.selected.len() == 1 => Some(Act::Rename),
            Key::Delete if !self.selected.is_empty() => Some(Act::Delete),
            Key::A if m.command => {
                self.selected = self.order.iter().map(|i| self.entries[*i].name.clone()).collect();
                None
            }
            k @ (Key::ArrowUp | Key::ArrowDown) if !self.order.is_empty() => {
                let to = if k == Key::ArrowUp { self.cursor.saturating_sub(1) } else { (self.cursor + 1).min(self.order.len() - 1) };
                self.click(to, egui::Modifiers::NONE);
                self.follow = true;
                None
            }
            _ => None,
        }
    }
}

// ---------------- Fenster ----------------

/// Offene Rückfrage; der Ordner ist der beim Öffnen der Frage, nicht der, der inzwischen gezeigt wird
enum Ask {
    NewFolder { remote: bool, dir: String, name: String, error: String },
    Rename { remote: bool, dir: String, old: String, name: String, error: String },
    Delete { remote: bool, dir: String, entries: Vec<Entry> },
    /// Beim Schließen laufen noch Übertragungen
    Leave,
    Message(String),
}

/// Ergebnis einer Arbeit auf diesem PC
enum Done {
    Listing(u64, Result<Listing, String>),
    Changed(Result<(), String>),
}

pub struct FileWindow {
    link: Link,
    local: Pane,
    remote: Pane,
    hidden: bool,
    ask: Option<Ask>,
    /// Tastenkürzel gelten für die Seite, in die zuletzt geklickt wurde
    active_remote: bool,
    /// „für alle“ in der Nachfrage zum Ersetzen
    all: bool,
    /// Antwort für alle Aufträge einer Richtung (Hochladen?) bis zu dieser Nummer
    answered: Option<(bool, i32, bool)>,
    /// gezeigte Nachfrage und seit wann
    asked: Option<(Question, Instant)>,
    /// beendete Aufträge, deren Folgen schon angezeigt sind
    noted: BTreeSet<i32>,
    connected: bool,
    leaving: bool,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl FileWindow {
    pub fn new(cc: &eframe::CreationContext<'_>, params: Params) -> Self {
        let ctx = &cc.egui_ctx;
        setup_style(ctx);
        Look::load().apply_to_window(cc);
        Self::with(Link::new(ctx, params), ctx)
    }

    fn with(link: Link, ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let mut w = FileWindow {
            link,
            local: Pane::new(false),
            remote: Pane::new(true),
            hidden: false,
            ask: None,
            active_remote: false,
            all: false,
            answered: None,
            asked: None,
            noted: BTreeSet::new(),
            connected: false,
            leaving: false,
            tx,
            rx,
        };
        w.go(ctx, false, String::new());
        w
    }

    fn pane(&mut self, remote: bool) -> &mut Pane {
        if remote { &mut self.remote } else { &mut self.local }
    }

    fn paths(&self, remote: bool) -> Paths {
        match &self.link.viewer {
            Ok(v) if remote => v.peer_paths(),
            _ => Paths::local(),
        }
    }

    fn go(&mut self, ctx: &egui::Context, remote: bool, path: String) {
        let pane = self.pane(remote);
        pane.loading = Some(Instant::now());
        pane.asked += 1;
        let asked = pane.asked;
        if remote {
            if let Ok(v) = &self.link.viewer {
                v.read_remote_dir(&path, true);
            }
            return;
        }
        // Netzlaufwerke können lange brauchen
        self.work(ctx, move || Done::Listing(asked, viewer::read_local_dir(&path, true)));
    }

    fn work(&self, ctx: &egui::Context, f: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn reload(&mut self, ctx: &egui::Context, remote: bool) {
        let path = self.pane(remote).path.clone();
        self.go(ctx, remote, path);
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Listing(asked, l) if asked == self.local.asked => self.local.show(l),
                Done::Listing(..) => {}
                Done::Changed(r) => {
                    if let Err(e) = r {
                        self.ask = Some(Ask::Message(e));
                    }
                    self.reload(ctx, false);
                }
            }
        }
        let listing = self.link.viewer.as_ref().ok().and_then(|v| v.take_listing());
        // nur Antworten auf eine eigene Frage: Das Gerät soll den gezeigten Ordner nicht von sich aus wechseln
        if let Some(l) = listing.filter(|_| self.remote.loading.is_some()) {
            self.remote.show(l);
        }
    }

    /// Ordner neu lesen, sobald ein Auftrag darin etwas geändert hat
    fn follow_jobs(&mut self, ctx: &egui::Context, jobs: &[Job]) {
        let mut changed = [false, false];
        for j in jobs.iter().filter(|j| !j.running()) {
            if self.noted.insert(j.id) {
                changed[(j.kind != JobKind::Download) as usize] = true;
            }
        }
        for remote in [false, true] {
            if changed[remote as usize] && (!remote || self.connected) {
                self.reload(ctx, remote);
            }
        }
    }

    fn act(&mut self, ctx: &egui::Context, remote: bool, act: Act) {
        let pane = self.pane(remote);
        let (dir, chosen) = (pane.path.clone(), pane.chosen());
        match act {
            Act::Go(path) => self.go(ctx, remote, path),
            Act::Transfer => self.transfer(remote, &dir, &chosen),
            Act::NewFolder => self.ask = Some(Ask::NewFolder { remote, dir, name: String::new(), error: String::new() }),
            Act::Rename => {
                if let [one] = chosen.as_slice() && one.kind != EntryKind::Drive {
                    self.ask = Some(Ask::Rename { remote, dir, old: one.name.clone(), name: one.name.clone(), error: String::new() });
                }
            }
            Act::Delete => {
                let entries: Vec<Entry> = chosen.into_iter().filter(|e| e.kind != EntryKind::Drive).collect();
                if !entries.is_empty() {
                    self.ask = Some(Ask::Delete { remote, dir, entries });
                }
            }
        }
    }

    fn transfer(&mut self, remote: bool, dir: &str, chosen: &[Entry]) {
        let Ok(v) = &self.link.viewer else { return };
        let target = if remote { &self.local.path } else { &self.remote.path };
        let failed: Vec<String> = chosen.iter().filter_map(|e| if remote { v.download(dir, e, target) } else { v.upload(dir, e, target) }.err()).collect();
        self.answered = None;
        if !failed.is_empty() {
            let more = if failed.len() > 6 { format!("\n… und {} weitere", failed.len() - 6) } else { String::new() };
            self.ask = Some(Ask::Message(format!("{}{more}", failed[..failed.len().min(6)].iter().map(|f| shown_lines(f)).collect::<Vec<_>>().join("\n"))));
        }
    }

    // ---------------- Dialoge ----------------

    fn questions(&mut self, ctx: &egui::Context, jobs: &[Job]) {
        let Ok(v) = &self.link.viewer else { return };
        while let Some(q) = v.question() {
            let Some((.., replace)) = self.answered.filter(|(upload, to, _)| q.upload == *upload && q.job <= *to) else { break };
            v.answer(&q, replace, true);
        }
        let Some(q) = v.question() else { return };
        let more = jobs.iter().filter(|j| j.running()).count() > 1 || jobs.iter().any(|j| j.id == q.job && j.files.is_some_and(|n| n > 1));
        if self.asked.as_ref().is_none_or(|(old, _)| *old != q) {
            self.asked = Some((q.clone(), Instant::now()));
        }
        // Der zweite Klick eines Doppelklicks soll nicht schon die nächste Frage beantworten
        let settled = self.asked.as_ref().is_some_and(|(_, since)| since.elapsed() > SETTLE);
        match overwrite(ctx, &q, more, &mut self.all).filter(|_| settled) {
            Some(Answer::Replace(yes)) => {
                if self.all {
                    self.answered = jobs.iter().map(|j| j.id).max().map(|id| (q.upload, id, yes));
                }
                v.answer(&q, yes, self.all);
                self.all = false;
            }
            Some(Answer::Cancel) => v.cancel_job(q.job),
            None => {}
        }
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        let Some(mut ask) = self.ask.take() else { return };
        let keep = match &mut ask {
            Ask::Message(text) => modal(ctx, "msg", 480.0, "Dateien", |ui| {
                ui.label(text.as_str()).aid("lblMessageText");
                let mut keep = true;
                footer(ui, |ui| keep = !(primary_button(ui, "OK").aid("btnOk").clicked() || escape_pressed(ctx) || ctx.input(|i| i.key_pressed(egui::Key::Enter))));
                keep
            }),
            Ask::NewFolder { remote, dir, name, error } => match name_dialog(ctx, "newfolder", "Neuer Ordner", "Name", "Anlegen", name, error) {
                Some(true) => {
                    let r = if *remote { self.link.viewer.as_ref().map_or(Ok(()), |v| v.create_remote_dir(dir, name.trim())) } else { viewer::create_local_dir(dir, name.trim()) };
                    self.changed(ctx, *remote, r, error)
                }
                answer => answer.is_none(),
            },
            Ask::Rename { remote, dir, old, name, error } => match name_dialog(ctx, "rename", "Umbenennen", "Neuer Name", "Umbenennen", name, error) {
                Some(true) if name.trim() == old => false,
                Some(true) => {
                    let windows = self.paths(true).windows;
                    let taken = *remote && self.remote.entries.iter().any(|e| e.name != *old && viewer::same_name(windows, &e.name, name.trim()));
                    let r = if taken {
                        Err(format!("„{}“ gibt es schon.", name.trim()))
                    } else if *remote {
                        self.link.viewer.as_ref().map_or(Ok(()), |v| v.rename_remote(dir, old, name.trim()))
                    } else {
                        viewer::rename_local(dir, old, name.trim())
                    };
                    self.changed(ctx, *remote, r, error)
                }
                answer => answer.is_none(),
            },
            Ask::Delete { remote, dir, entries } => match delete_dialog(ctx, *remote, &self.link.params, dir, entries) {
                Some(true) => {
                    if *remote {
                        if let Ok(v) = &self.link.viewer {
                            entries.iter().for_each(|e| v.delete_remote(dir, e));
                        }
                    } else {
                        let (dir, entries) = (dir.clone(), std::mem::take(entries));
                        self.work(ctx, move || {
                            let failed: Vec<String> = entries.iter().filter_map(|e| viewer::delete_local(&dir, e).err().map(|x| format!("{}: {x}", shown_name(&e.name)))).collect();
                            Done::Changed(if failed.is_empty() { Ok(()) } else { Err(format!("Nicht gelöscht:\n{}", failed[..failed.len().min(8)].join("\n"))) })
                        });
                    }
                    false
                }
                answer => answer.is_none(),
            },
            Ask::Leave => {
                let answer = modal(ctx, "confirm", 440.0, "Übertragung läuft noch", |ui| {
                    ui.label("Beim Schließen werden die laufenden Übertragungen abgebrochen.");
                    let mut answer = None;
                    footer(ui, |ui| {
                        if primary_button(ui, "Weiter übertragen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                            answer = Some(false);
                        }
                        if danger_button(ui, "Abbrechen und schließen").aid("btnLeave").clicked() {
                            answer = Some(true);
                        }
                    });
                    answer
                });
                self.link.closing |= answer == Some(true);
                answer.is_none()
            }
        };
        if keep && self.ask.is_none() {
            self.ask = Some(ask);
        }
    }

    /// Nach Anlegen oder Umbenennen; true = Dialog mit der Fehlermeldung offen lassen
    fn changed(&mut self, ctx: &egui::Context, remote: bool, r: Result<(), String>, error: &mut String) -> bool {
        match r {
            // am Gerät meldet der Auftrag, wann es so weit ist
            Ok(()) if remote => {}
            Ok(()) => self.reload(ctx, false),
            Err(e) => {
                *error = e;
                return true;
            }
        }
        false
    }

    // ---------------- Zeichnen ----------------

    fn toolbar(&mut self, ui: &mut egui::Ui, s: &Status, running: bool) {
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_button(ui, "Trennen").aid("btnDisconnect").clicked() {
                if running { self.ask = Some(Ask::Leave) } else { self.link.closing = true }
            }
            if ui.checkbox(&mut self.hidden, "Versteckte zeigen").aid("chkHidden").changed() {
                for pane in [&mut self.local, &mut self.remote] {
                    pane.hidden = self.hidden;
                    pane.order();
                }
            }
            self.link.heading(ui, s);
        });
    }

    fn jobs_ui(&mut self, ui: &mut egui::Ui, jobs: &[Job]) {
        let p = palette(ui);
        let running = jobs.iter().filter(|j| j.running()).count();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Aufträge").family(semibold()).size(14.0));
            let text = match (running, jobs.len()) {
                (_, 0) => "Dateien auswählen und übertragen – hier steht dann, wie weit es ist.".to_string(),
                (0, _) => "alle beendet".into(),
                (n, _) => format!("{n} laufen oder warten"),
            };
            ui.label(RichText::new(text).size(12.5).color(p.muted)).aid("lblJobs");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if running < jobs.len() && ui.small_button("Fertige ausblenden").aid("btnClearJobs").clicked() && let Ok(v) = &self.link.viewer {
                    v.clear_finished();
                }
            });
        });
        egui::ScrollArea::vertical().id_salt("auftraege").auto_shrink([false, false]).show_rows(ui, 28.0, jobs.len(), |ui, range| {
            // neueste oben
            for j in range.filter_map(|i| jobs.get(jobs.len() - 1 - i)) {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
                let (text, bad, part) = job_text(j);
                let half = (rect.width() - 40.0) / 2.0;
                let g = fit(ui.painter(), &job_title(j), egui::FontId::new(13.0, egui::FontFamily::Proportional), p.text, half - 12.0);
                ui.painter().galley(egui::pos2(rect.left() + 4.0, rect.center().y - g.size().y / 2.0), g, p.text);
                let right = egui::Rect::from_min_size(egui::pos2(rect.left() + half, rect.top() + 4.0), egui::vec2(half, 20.0));
                if let Some(part) = part {
                    ui.painter().rect_filled(right, 6, p.raised);
                    ui.painter().rect_filled(egui::Rect::from_min_size(right.min, egui::vec2(right.width() * part, right.height())), 6, p.select);
                }
                let color = if bad { p.err } else if j.state == JobState::Done { p.ok } else { p.text };
                let g = fit(ui.painter(), &shown_name(&text), egui::FontId::new(12.5, egui::FontFamily::Proportional), color, right.width() - 16.0);
                ui.painter().galley(egui::pos2(right.left() + 8.0, right.center().y - g.size().y / 2.0), g, color);
                let info = ui.interact(right, ui.scope_id().with(("auftrag", j.id)), egui::Sense::hover());
                info.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{} – {text}", job_title(j))));
                info.aid("rowJob").on_hover_text(shown_name(&text));
                if j.running() {
                    let at = egui::Rect::from_center_size(egui::pos2(rect.right() - 18.0, rect.center().y), egui::vec2(32.0, 28.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(at).id_salt(j.id), |ui| {
                        if icon_button(ui, Icon::Close, "Abbrechen").aid("btnCancelJob").clicked() && let Ok(v) = &self.link.viewer {
                            v.cancel_job(j.id);
                        }
                    });
                }
            }
        });
    }

    fn panes(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Laufwerkslisten sind kein Ziel
        let target = |path: &str, paths: Paths| !path.is_empty() && !(paths.windows && path == "/");
        let (here, there) = (self.paths(false), self.paths(true));
        let both = target(&self.local.path, here) && target(&self.remote.path, there) && self.connected;
        let name = if self.link.params.name.is_empty() { grouped(&self.link.params.id) } else { self.link.params.name.clone() };
        let mut acts = Vec::new();
        ui.columns(2, |c| {
            acts.extend(self.local.ui(&mut c[0], "Dieser PC", here, both).map(|a| (false, a)));
            acts.extend(self.remote.ui(&mut c[1], &format!("Gerät: {name}"), there, both).map(|a| (true, a)));
            if let Some(pos) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
                self.active_remote = c[1].max_rect().x_range().contains(pos.x);
            }
        });
        // Solange etwas gefragt wird, gelten Tasten der Frage und nicht den Listen dahinter
        if self.ask.is_none() && ctx.memory(|m| m.focused().is_none() && m.top_modal_layer().is_none()) && !egui::Popup::is_any_open(&ctx) {
            let remote = self.active_remote;
            let paths = if remote { there } else { here };
            acts.extend(self.pane(remote).keys(&ctx, paths).map(|a| (remote, a)));
        }
        for (remote, act) in acts {
            self.act(&ctx, remote, act);
        }
    }
}

/// Text mit Zeilenumbrüchen, aber ohne versteckte Zeichen
fn shown_lines(text: &str) -> String {
    text.lines().map(shown_name).collect::<Vec<_>>().join("\n")
}

/// Some(true) = ausführen, Some(false) = abbrechen
fn name_dialog(ctx: &egui::Context, id: &str, title: &str, label: &str, button: &str, name: &mut String, error: &str) -> Option<bool> {
    modal(ctx, id, 420.0, title, |ui| {
        let w = ui.available_width();
        let mut answer = None;
        labeled(ui, label, w, |ui| {
            let r = focused_field(ui, line_edit(name)).aid("txtName");
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.trim().is_empty() {
                answer = Some(true);
            }
        });
        error_line(ui, error);
        footer(ui, |ui| {
            if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                answer = Some(false);
            }
            if primary_button_enabled(ui, !name.trim().is_empty(), button).aid("btnOk").clicked() {
                answer = Some(true);
            }
        });
        answer
    })
}

fn delete_dialog(ctx: &egui::Context, remote: bool, params: &Params, dir: &str, entries: &[Entry]) -> Option<bool> {
    let place = if !remote { "auf diesem PC".to_string() } else if params.name.is_empty() { format!("am Gerät {}", grouped(&params.id)) } else { format!("am Gerät „{}“", params.name) };
    modal(ctx, "delete", 480.0, if entries.len() == 1 { "Eintrag löschen?" } else { "Einträge löschen?" }, |ui| {
        ui.label(format!("Wird {place} endgültig gelöscht, nicht in den Papierkorb verschoben:")).aid("lblDeletePlace");
        ui.label(RichText::new(shown_name(dir)).size(12.5).color(muted(ui)));
        ui.add_space(4.0);
        ui.label(names_text(entries)).aid("lblDeleteNames");
        let mut answer = None;
        footer(ui, |ui| {
            if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                answer = Some(false);
            }
            if danger_button(ui, "Löschen").aid("btnConfirmDelete").clicked() {
                answer = Some(true);
            }
        });
        answer
    })
}

#[derive(Debug, PartialEq)]
enum Answer {
    Replace(bool),
    Cancel,
}

fn overwrite(ctx: &egui::Context, q: &Question, more: bool, all: &mut bool) -> Option<Answer> {
    modal(ctx, "overwrite", 500.0, if q.complete { "Datei ersetzen?" } else { "Unfertige Übertragung ersetzen?" }, |ui| {
        ui.label(match (q.upload, q.complete) {
            (true, _) => "Am Gerät gibt es diese Datei schon:",
            (false, true) => "Auf diesem PC gibt es diese Datei schon:",
            (false, false) => "Diese Datei gibt es hier noch nicht, aber Reste einer abgebrochenen Übertragung:",
        });
        ui.add(egui::Label::new(RichText::new(shown_name(&q.path)).family(semibold())).wrap()).aid("lblOverwritePath");
        if q.identical {
            hint(ui, "Größe und Änderungszeit sind gleich.");
        }
        if !q.remains.is_empty() {
            hint(ui, &format!("Beim Ersetzen wird auch gelöscht: {}", q.remains.iter().map(|p| shown_name(p.rsplit(['/', '\\']).next().unwrap_or(p))).collect::<Vec<_>>().join(", ")));
        }
        if more {
            ui.checkbox(all, if q.upload { "Für alles so verfahren, was jetzt zum Gerät geschickt wird" } else { "Für alles so verfahren, was jetzt vom Gerät geholt wird" }).aid("chkOverwriteAll");
        }
        let mut answer = None;
        footer(ui, |ui| {
            if ui.button("Auftrag abbrechen").aid("btnCancelJob").clicked() {
                answer = Some(Answer::Cancel);
            }
            if primary_button(ui, if q.complete { "Behalten" } else { "Überspringen" }).aid("btnSkip").clicked() || escape_pressed(ctx) {
                answer = Some(Answer::Replace(false));
            }
            if ui.button("Ersetzen").aid("btnReplace").clicked() {
                answer = Some(Answer::Replace(true));
            }
        });
        answer
    })
}

impl eframe::App for FileWindow {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        let s = self.link.status();
        let ready = self.link.ready(&ctx, &s);
        self.receive(&ctx);
        if ready && !self.connected {
            let path = self.remote.path.clone();
            self.go(&ctx, true, path);
        } else if !ready {
            self.remote.loading = None;
        }
        if !ready && matches!(self.ask, Some(Ask::NewFolder { remote: true, .. } | Ask::Rename { remote: true, .. } | Ask::Delete { remote: true, .. })) {
            // Die Frage galt der alten Verbindung; danach könnte sich ein anderes Gerät melden
            self.ask = None;
        }
        self.connected = ready;
        let jobs = self.link.viewer.as_ref().map_or(Vec::new(), |v| v.jobs());
        self.follow_jobs(&ctx, &jobs);
        let running = jobs.iter().any(Job::running);
        if ctx.input(|i| i.viewport().close_requested()) && running && !self.leaving && !self.link.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask = Some(Ask::Leave);
        }
        egui::Panel::top("leiste").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(12, 7))).show(ui, |ui| self.toolbar(ui, &s, running));
        egui::Panel::bottom("auftraege")
            .default_size(170.0)
            .size_range(90.0..=420.0)
            .resizable(true)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ui, |ui| self.jobs_ui(ui, &jobs));
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.bg).inner_margin(12)).show(ui, |ui| if ready { self.panes(ui) } else { self.link.wait(ui, &s) });
        if !self.link.closing {
            self.link.dialogs(&ctx, &s);
            if ready && self.ask.is_none() {
                self.questions(&ctx, &jobs);
            }
            self.dialog(&ctx);
        }
        if self.link.closing {
            self.leaving = true;
            self.link.close();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ready {
            ctx.request_repaint_after(Duration::from_millis(1000));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Drop schließt die Verbindung
        self.link.viewer = Err(String::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind, size: u64) -> Entry {
        Entry { name: name.into(), kind, link: false, hidden: false, size, modified: size }
    }

    fn pane() -> Pane {
        let mut p = Pane::new(false);
        p.show(Ok(Listing { path: "/tmp".into(), entries: vec![entry("b", EntryKind::File, 1), entry("Z", EntryKind::Dir, 0), entry("a", EntryKind::File, 2), entry("c", EntryKind::File, 3)] }));
        p
    }

    fn names(p: &Pane) -> Vec<&str> {
        p.order.iter().map(|i| p.entries[*i].name.as_str()).collect()
    }

    #[test]
    fn folders_come_first() {
        let mut p = pane();
        assert_eq!(names(&p), ["Z", "a", "b", "c"]);
        p.sort = (Column::Size, true);
        p.order();
        assert_eq!(names(&p), ["Z", "c", "a", "b"]);
    }

    #[test]
    fn selection_like_in_a_file_manager() {
        let mut p = pane();
        let chosen = |p: &Pane| p.chosen().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        p.click(1, egui::Modifiers::NONE);
        p.click(3, egui::Modifiers::SHIFT);
        assert_eq!(chosen(&p), ["a", "b", "c"]);
        p.click(2, egui::Modifiers::COMMAND);
        assert_eq!(chosen(&p), ["a", "c"]);
        // Nach dem Neuladen bleibt nur ausgewählt, was es noch gibt
        p.show(Ok(Listing { path: "/tmp".into(), entries: vec![entry("c", EntryKind::File, 3)] }));
        assert_eq!(chosen(&p), ["c"]);
        p.show(Ok(Listing { path: "/".into(), entries: vec![entry("c", EntryKind::File, 3)] }));
        assert!(chosen(&p).is_empty(), "gleicher Name in einem anderen Ordner ist eine andere Datei");
        assert_eq!(p.open(0, Paths { windows: false }), None, "Dateien werden nicht geöffnet");
    }

    #[test]
    fn a_folder_that_fails_leaves_the_old_one() {
        let mut p = pane();
        p.input = "/root".into();
        p.show(Err("Permission denied".into()));
        assert_eq!((p.path.as_str(), p.input.as_str(), p.entries.len()), ("/tmp", "/tmp", 4));
        assert!(p.error.contains("Permission denied"));
    }

    #[test]
    fn numbers_are_readable() {
        for (n, wanted) in [(0, "0 B"), (1023, "1023 B"), (1536, "1,5 KB"), (250 * 1024 * 1024, "250 MB"), (u64::MAX, "16777216 TB")] {
            assert_eq!(size_text(n), wanted);
        }
        assert_eq!(time_text(0), "");
        assert_eq!(time_text(u64::MAX), "", "das Gerät kann jede Zahl nennen");
    }

    #[test]
    fn delete_question_names_what_goes() {
        let mut list: Vec<Entry> = (0..10).map(|i| entry(&format!("d{i}"), EntryKind::File, 0)).collect();
        list[0] = entry("gpj.\u{202e}exe", EntryKind::Dir, 0);
        let text = names_text(&list);
        assert!(text.contains("Ordner mit allem darin") && text.ends_with("… und 2 weitere") && !text.contains('\u{202e}'), "{text}");
    }
}
