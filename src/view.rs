//! Hauptansicht: Seitenleiste (Übersicht und Ordner), Kopfzeile mit Suche, Verbindungsliste, Detailbereich, Statuszeile.
//! Untermodul von app.rs – arbeitet direkt auf dem Zustand des Fensters.

use super::*;

/// Welcher Ausschnitt in der Liste steht (eine Suche geht immer über alles)
#[derive(Clone, Copy, PartialEq)]
pub(super) enum View {
    /// gewählter Ordner samt Unterordnern; ohne Ordner: alle
    Folder,
    /// zuletzt verwendete Verbindungen, neueste zuerst
    Recent,
    /// Verbindungen ohne Ordner
    Loose,
}

/// So viele Verbindungen zeigt „Zuletzt verwendet“
const RECENT_MAX: usize = 20;
const GROUP_HEIGHT: f32 = 32.0;
const CONN_HEIGHT: f32 = 50.0;

/// Nutzlast beim Ziehen von Verbindungen in einen Ordner: die angefasste Verbindung (es zieht die ganze Auswahl mit)
struct DragConn(String);

enum Row<'a> {
    Group { group: String, count: usize },
    Conn(&'a Connection),
}

impl Row<'_> {
    fn height(&self) -> f32 {
        match self {
            Row::Group { .. } => GROUP_HEIGHT,
            Row::Conn(_) => CONN_HEIGHT,
        }
    }
}

/// Sortierungen: (Nummer in `App::sort_col`, Beschriftung)
const SORTS: [(usize, &str); 5] = [(0, "Name"), (1, "Host"), (2, "Typ"), (3, "Anmeldung"), (4, "Zuletzt verbunden")];

/// Was in einem Menü bzw. im Detailbereich ausgelöst wurde
enum Act {
    Menu(&'static str, Option<Credential>),
    Move(String),
}

/// Ordnerpfad für die Anzeige
fn pretty_path(path: &str) -> String {
    path.replace(" / ", "  ›  ")
}

fn used(c: &Connection) -> bool {
    ts(&c.last_used) != i64::MIN
}

impl App {
    pub(super) fn filtered(&self) -> Vec<Connection> {
        let d = self.data();
        let terms: Vec<String> = self.search.split_whitespace().map(|t| t.to_lowercase()).collect();
        let searching = !terms.is_empty();
        let mut list: Vec<Connection> = d
            .visible()
            .filter(|c| {
                if !searching {
                    return match self.view {
                        View::Folder => in_folder(&normalize_folder(&c.group), &self.selected_folder),
                        View::Recent => used(c),
                        View::Loose => normalize_folder(&c.group).is_empty(),
                    };
                }
                let cred = d.resolve_credential(c);
                let hay = format!("{} {} {} {} {} {} {}", c.name, c.host, c.group, c.kind, c.notes, cred.map(|x| x.rdp_user()).unwrap_or_default(), cred.map(|x| x.name.clone()).unwrap_or_default()).to_lowercase();
                terms.iter().all(|t| hay.contains(t))
            })
            .cloned()
            .collect();
        if !searching && self.view == View::Recent {
            list.sort_by_key(|c| std::cmp::Reverse(ts(&c.last_used)));
            list.truncate(RECENT_MAX);
            return list;
        }
        let col = self.sort_col;
        list.sort_by(|a, b| {
            let key = |c: &Connection| -> String {
                match col {
                    1 => c.host_display(),
                    2 => c.kind.clone(),
                    3 => d.resolve_credential(c).map(|x| x.display_name()).unwrap_or_default(),
                    _ => c.name.clone(),
                }
                .to_lowercase()
            };
            // „Zuletzt verbunden“ als Zeitpunkt vergleichen, nicht als Text (verschiedene Zeitzonen/Schreibweisen)
            let r = if col == 4 { ts(&a.last_used).cmp(&ts(&b.last_used)) } else { key(a).cmp(&key(b)) };
            let r = r.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            if self.sort_desc { r.reverse() } else { r }
        });
        // Ordner: alphabetisch, „Ohne Ordner“ zuletzt
        list.sort_by_key(|c| (c.group.is_empty(), c.group.to_lowercase()));
        list
    }

    /// Ordner-Überschriften entfallen, wenn sie nur den Titel wiederholen würden
    fn headers(&self, list: &[Connection]) -> bool {
        let searching = !self.search.trim().is_empty();
        (searching || self.view != View::Recent) && list.iter().any(|c| normalize_folder(&c.group) != self.selected_folder || searching && !c.group.is_empty())
    }

    /// Gefilterte Liste ohne das, was in eingeklappten Ordnern steckt. Eine Suche zeigt alle Treffer.
    pub(super) fn open_rows(&self) -> Vec<Connection> {
        let mut list = self.filtered();
        if self.search.trim().is_empty() && self.headers(&list) {
            list.retain(|c| !self.closed.has(&c.group));
        }
        list
    }

    /// Ordner der Liste ein- oder ausklappen
    pub(super) fn close_groups(&mut self, groups: &[String], closed: bool) {
        let all: Vec<String> = self.data().connections.iter().map(|c| c.group.clone()).collect();
        self.closed.set(groups.iter().map(String::as_str), closed, all.iter().map(String::as_str));
    }

    pub(super) fn main_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let p = palette(ui);
        let mut lock = false;
        // RustDesk abgewählt (hier oder über den Abgleich) oder nicht in dieser Fassung: nichts Unsichtbares gewählt lassen, sonst träfe es „Löschen“
        if !self.data().rustdesk() {
            let shown: BTreeSet<String> = self.data().visible().map(|c| c.id.clone()).collect();
            self.selected.retain(|id| shown.contains(id));
        }
        let empty = self.data().visible().next().is_none();
        // schmales Fenster (oder große Schrift): Seitenleiste und Detailbereich etwas schmaler
        let narrow = ui.available_width() < 1040.0;
        egui::Panel::left(if narrow { "seite-schmal" } else { "seite" })
            .resizable(true)
            .default_size(if narrow { 200.0 } else { 236.0 })
            .size_range(if narrow { 180.0..=260.0 } else { 190.0..=420.0 })
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::same(10)))
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin::symmetric(16, 6))).show(ui, |ui| self.status_bar(ui));
        self.ki_panel(ui);
        egui::Panel::top("kopf").show_separator_line(false).frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 10 })).show(ui, |ui| lock = self.top_bar(ui));
        if !empty {
            egui::Panel::right("details")
                .resizable(false)
                .exact_size(if narrow { 268.0 } else { 296.0 })
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 4, right: 12, top: 0, bottom: 12 }))
                .show(ui, |ui| {
                    let h = ui.available_height();
                    egui::Frame::new().fill(p.band).stroke(egui::Stroke::new(1.0, p.border)).corner_radius(14).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                        ui.set_height(h - 30.0);
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.details(ui));
                    });
                });
        }
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(p.surface).inner_margin(egui::Margin { left: 16, right: 8, top: 0, bottom: 0 })).show(ui, |ui| {
            if empty {
                self.empty_state(ui);
            } else {
                self.list(ui);
            }
        });
        self.drag_hint(&ctx);
        lock |= self.shortcuts(&ctx);
        // erst jetzt sperren: bis hierher greift die Oberfläche dieses Bilds noch auf den Tresor zu
        if lock {
            self.lock_vault();
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (rustdesk, hidden) = (self.data().rustdesk(), self.data().connections.len());
        ui.add_space((ui.available_height() / 2.0 - 230.0).max(8.0));
        ui.vertical_centered(|ui| {
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(icon.id(), egui::vec2(72.0, 72.0))));
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Noch keine Verbindungen").heading());
            ui.label(RichText::new("Lege die erste Verbindung an oder übernimm vorhandene.").color(muted(ui)));
            if hidden > 0 {
                let why = if fassung::RUSTDESK { "einschalten unter Einstellungen, RustDesk" } else { "diese Fassung enthält kein RustDesk" };
                ui.label(RichText::new(format!("{} – {why}.", crate::dialogs::hidden_text(hidden))).small().color(muted(ui)));
            }
            ui.add_space(14.0);
            if icon_text_button(ui, Icon::Monitor, "Windows-Rechner (RDP) anlegen", true, 290.0, 40.0).clicked() {
                self.new_connection(RDP);
            }
            if icon_text_button(ui, Icon::Terminal, "Linux-Konsole (SSH) anlegen", false, 290.0, 40.0).clicked() {
                self.new_connection(SSH);
            }
            if rustdesk && icon_text_button(ui, Icon::Remote, "RustDesk-Gerät anlegen", false, 290.0, 40.0).clicked() {
                self.new_connection(RUSTDESK);
            }
            ui.add_space(8.0);
            if rustdesk && icon_text_button(ui, Icon::List, "Geräte vom RustDesk-Server …", false, 290.0, 40.0).clicked() {
                self.open_devices(&ctx);
            }
            if icon_text_button(ui, Icon::Tray, "Aus Remote Manager übernehmen …", false, 290.0, 40.0).clicked() {
                self.open_takeover();
            }
            if icon_text_button(ui, Icon::Tray, "Aus mRemoteNG importieren …", false, 290.0, 40.0).clicked() {
                self.dialogs.push(Dialog::Import(Box::new(ImportDlg::new())));
            }
        });
    }

    fn new_folder_dialog(&mut self, parent: String) {
        self.dialogs.push(Dialog::Input {
            title: "Neuer Ordner".into(),
            label: if parent.is_empty() { "Name des Ordners (Unterordner mit „/“, z. B. Firma Muster / Domaincontroller):".into() } else { format!("Neuer Unterordner in „{parent}“:") },
            value: String::new(),
            kind: InputKind::NewFolder { parent },
            error: String::new(),
        });
    }

    // ---------------- Kopfzeile ----------------

    /// Suche, „Neu“, Hell/Dunkel, Sperren; true = „Sperren“ wurde geklickt
    fn top_bar(&mut self, ui: &mut egui::Ui) -> bool {
        let mut lock = false;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 270.0).clamp(180.0, 620.0);
            self.search_box(ui, w);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, Icon::Lock, "Tresor sperren (Strg+L)").aid("btnLock").clicked() {
                    lock = true;
                }
                let dark = ui.visuals().dark_mode;
                if icon_button(ui, if dark { Icon::Sun } else { Icon::Moon }, if dark { "Helle Darstellung" } else { "Dunkle Darstellung" }).aid("btnTheme").clicked() {
                    self.look.theme = if dark { egui::ThemePreference::Light } else { egui::ThemePreference::Dark };
                    self.look.apply(ui.ctx());
                    self.look.save();
                }
                ui.add_space(4.0);
                let new = icon_text_button(ui, Icon::Plus, "Neue Verbindung", true, 0.0, 36.0).aid("btnNew");
                egui::Popup::menu(&new).show(|ui| {
                    ui.set_min_width(250.0);
                    if ui.add(egui::Button::new("Windows-Rechner (RDP)").shortcut_text("Strg+N")).aid("btnNewRdp").clicked() {
                        self.new_connection(RDP);
                        ui.close();
                    }
                    if ui.add(egui::Button::new("Linux-Konsole (SSH)").shortcut_text("Strg+Umschalt+N")).aid("btnNewSsh").clicked() {
                        self.new_connection(SSH);
                        ui.close();
                    }
                    if self.data().rustdesk() && ui.button("RustDesk-Gerät (ID)").aid("btnNewRustDesk").clicked() {
                        self.new_connection(RUSTDESK);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Ordner …").aid("btnNewFolder").clicked() {
                        self.new_folder_dialog(self.selected_folder.clone());
                        ui.close();
                    }
                });
            });
        });
        lock
    }

    fn search_box(&mut self, ui: &mut egui::Ui, width: f32) {
        let r = search_field(ui, &mut self.search, "Suchen – einfach lostippen", width).aid("txtSearch");
        if self.focus_search {
            self.focus_search = false;
            r.request_focus();
            // Schreibmarke ans Ende: beim Lostippen steht der erste Buchstabe schon da
            let mut state = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(self.search.chars().count()))));
            state.store(ui.ctx(), r.id);
            self.select_first_hit();
        }
        if r.changed() {
            self.select_first_hit();
        }
        if r.has_focus() {
            let (up, down, esc) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Escape)));
            if up || down {
                self.step_selection(if down { 1 } else { -1 }, false);
            }
            if esc {
                self.search.clear();
            }
        }
        // Verbraucht, sonst verbände dasselbe Enter als Tastenkürzel gleich noch einmal
        if r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            if self.selected.is_empty() {
                self.select_first_hit();
            }
            self.connect_selected(None);
        }
        if !self.search.is_empty() {
            let at = egui::Rect::from_center_size(egui::pos2(r.rect.right() - 17.0, r.rect.center().y), egui::vec2(24.0, 24.0));
            let x = ui.interact(at, r.id.with("leeren"), egui::Sense::click()).on_hover_text("Suche leeren (Esc)");
            let p = palette(ui);
            let line = egui::Stroke::new(1.6, if x.hovered() { p.text } else { p.muted });
            let c = at.center();
            ui.painter().line_segment([c + egui::vec2(-4.0, -4.0), c + egui::vec2(4.0, 4.0)], line);
            ui.painter().line_segment([c + egui::vec2(-4.0, 4.0), c + egui::vec2(4.0, -4.0)], line);
            x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Suche leeren"));
            if x.clicked() {
                self.search.clear();
            }
        }
    }

    /// Während der Suche ist immer der erste Treffer gewählt – Enter verbindet also mit dem, was oben steht
    fn select_first_hit(&mut self) {
        if self.search.trim().is_empty() {
            return;
        }
        self.selected.clear();
        if let Some(first) = self.filtered().first() {
            self.selected.insert(first.id.clone());
            self.anchor = Some(first.id.clone());
            self.scroll_to = Some(first.id.clone());
        }
    }

    /// Auswahl mit den Pfeiltasten verschieben; `extend`: bis dorthin erweitern (Umschalt)
    pub(super) fn step_selection(&mut self, step: isize, extend: bool) {
        let list = self.open_rows();
        if list.is_empty() {
            return;
        }
        let at = |id: &Option<String>| id.as_ref().and_then(|id| list.iter().position(|c| &c.id == id));
        let current = at(&self.cursor).filter(|i| self.selected.contains(&list[*i].id)).or_else(|| list.iter().position(|c| self.selected.contains(&c.id)));
        let next = match current {
            Some(i) => i.saturating_add_signed(step).min(list.len() - 1),
            // nichts gewählt: Pos1 und Pfeil ab zum Anfang, Ende und Pfeil auf zum Ende
            None if step == isize::MAX || step < 0 && step != isize::MIN + 1 => list.len() - 1,
            None => 0,
        };
        let id = list[next].id.clone();
        self.click(&list, &id, if extend { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE });
        self.scroll_to = Some(id);
    }

    // ---------------- Seitenleiste ----------------

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(icon.id(), egui::vec2(28.0, 28.0))));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(RichText::new("Remote Manager").family(semibold()).size(16.0)).truncate());
                ui.add(egui::Label::new(RichText::new("Integriert").small().color(muted(ui))).truncate());
            });
        });
        ui.add_space(6.0);
        egui::Panel::bottom("seite-unten").show_separator_line(false).frame(egui::Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if self.data().rustdesk() {
                let r = nav_row(ui, NavIcon::Line(Icon::Remote), 0, None, false, "RustDesk-Geräte", None).resp.aid("btnRustDeskDevices").on_hover_text("Geräteliste und Adressbücher vom RustDesk-Server");
                if r.clicked() {
                    self.open_devices(&ui.ctx().clone());
                }
                self.share_row(ui);
            }
            if rmcore::rdpsession::available() {
                self.rdp_client_row(ui);
            }
            if fassung::CLAUDE {
                self.ki_row(ui);
            }
            let r = nav_row(ui, NavIcon::Line(Icon::Key), 0, None, false, "Zugangsdaten", None).resp.aid("btnCredentials").on_hover_text("Anmeldungen und SSH-Schlüssel verwalten");
            if r.clicked() {
                let e = CredEditor::new(self.data(), None, false);
                self.dialogs.push(Dialog::Credentials(Box::new(e)));
            }
            let r = nav_row(ui, NavIcon::Line(Icon::Sliders), 0, None, false, "Einstellungen", None).resp.aid("btnDefaults").on_hover_text(if fassung::RUSTDESK { "Standard-Einstellungen für RDP und SSH, RustDesk-Server und -Client" } else { "Standard-Einstellungen für RDP und SSH" });
            if r.clicked() {
                self.open_defaults(0);
            }
            let r = nav_row(ui, NavIcon::Line(Icon::Dots), 0, None, false, "Mehr", None).resp.aid("btnMore");
            egui::Popup::menu(&r).align(egui::RectAlign::TOP_START).show(|ui| self.more_menu(ui));
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.folder_tree(ui));
        });
    }

    /// Womit alle RDP-Verbindungen geöffnet werden – dieselbe Einstellung wie unter „Einstellungen → RDP“
    fn rdp_client_row(&mut self, ui: &mut egui::Ui) {
        let name = format!("RDP mit {}", rdp_client_name(&self.data().rdp_defaults, self.rdp_system.is_some()));
        let r = nav_row(ui, NavIcon::Line(Icon::Monitor), 0, None, false, &name, None).resp.aid("btnRdpClient").on_hover_text("Womit alle RDP-Verbindungen geöffnet werden");
        if r.clicked() {
            self.rdp_system = rmcore::rdpsession::system_client();
        }
        let mut defaults = self.data().rdp_defaults.clone();
        let mut changed = false;
        egui::Popup::menu(&r).align(egui::RectAlign::TOP_START).show(|ui| {
            ui.set_min_width(270.0);
            ui.label(RichText::new("Alle RDP-Verbindungen öffnen mit").small().color(muted(ui)));
            changed = rdp_client_choice(ui, &mut defaults, self.rdp_system.as_deref());
        });
        if changed {
            let d = &mut self.vault.as_mut().unwrap().data;
            d.rdp_defaults = defaults;
            d.settings_modified = now_after(&d.settings_modified);
            self.save();
            self.status = format!("RDP wird jetzt mit {} geöffnet", rdp_client_name(&self.data().rdp_defaults, self.rdp_system.is_some()));
        }
    }

    fn go(&mut self, view: View, folder: &str) {
        self.view = view;
        self.selected_folder = folder.to_string();
        self.search.clear();
        // die Auswahl gehört zur Liste: was nicht mehr dort steht, ist auch nicht mehr gewählt
        let shown: BTreeSet<String> = self.filtered().into_iter().map(|c| c.id).collect();
        self.selected.retain(|id| shown.contains(id));
    }

    fn folder_tree(&mut self, ui: &mut egui::Ui) {
        let data = self.data();
        let folders = data.all_folders();
        let groups: Vec<String> = data.visible().map(|c| normalize_folder(&c.group)).collect();
        let count = |f: &str| groups.iter().filter(|g| in_folder(g, f)).count();
        let total = groups.len();
        let without = groups.iter().filter(|g| g.is_empty()).count();
        let recent = data.visible().filter(|c| used(c)).count().min(RECENT_MAX);
        // sichtbare Zeilen: (Pfad, Tiefe, hat Unterordner)
        fn collect(path: &str, depth: usize, folders: &[String], collapsed: &BTreeSet<String>, out: &mut Vec<(String, usize, bool)>) {
            let prefix = format!("{path} / ");
            let children: Vec<&String> = folders.iter().filter(|f| f.strip_prefix(&prefix).is_some_and(|rest| !rest.contains(" / "))).collect();
            out.push((path.to_string(), depth, !children.is_empty()));
            if !collapsed.contains(path) {
                for c in children {
                    collect(c, depth + 1, folders, collapsed, out);
                }
            }
        }
        let mut rows = Vec::new();
        for top in folders.iter().filter(|f| !f.contains(" / ")) {
            collect(top, 0, &folders, &self.collapsed, &mut rows);
        }
        let counts: Vec<usize> = rows.iter().map(|(path, _, _)| count(path)).collect();

        let mut action: Option<(&'static str, String)> = None;
        let mut dropped: Option<(String, String)> = None;
        // während einer Suche ist kein Ordner „gewählt“ – die Treffer kommen von überall
        let here = self.search.trim().is_empty();
        ui.spacing_mut().item_spacing.y = 2.0;
        let all = nav_row(ui, NavIcon::Line(Icon::List), 0, None, here && self.view == View::Folder && self.selected_folder.is_empty(), "Alle Verbindungen", Some(total)).resp.aid("treeAll");
        if all.clicked() {
            self.go(View::Folder, "");
        }
        all.context_menu(|ui| {
            if ui.button("Neuer Ordner …").clicked() {
                action = Some(("new", String::new()));
                ui.close();
            }
        });
        if nav_row(ui, NavIcon::Line(Icon::Clock), 0, None, here && self.view == View::Recent, "Zuletzt verwendet", Some(recent)).resp.aid("treeRecent").clicked() {
            self.go(View::Recent, "");
        }
        if without > 0 && !folders.is_empty() {
            let r = nav_row(ui, NavIcon::Line(Icon::Tray), 0, None, here && self.view == View::Loose, "Ohne Ordner", Some(without)).resp.aid("treeLoose");
            if r.clicked() {
                self.go(View::Loose, "");
            }
            if let Some(d) = r.dnd_release_payload::<DragConn>() {
                dropped = Some((d.0.clone(), String::new()));
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            caption(ui, "Ordner");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(ui, Icon::Plus, "Neuer Ordner").aid("btnTreeNewFolder").clicked() {
                    action = Some(("new", self.selected_folder.clone()));
                }
            });
        });
        if folders.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(8.0);
                hint(ui, "Noch keine Ordner. Mit dem Plus anlegen und Verbindungen hineinziehen.");
            });
        }
        for ((path, depth, has_children), n) in rows.iter().zip(counts) {
            let name = path.rsplit(" / ").next().unwrap_or(path);
            let open = !self.collapsed.contains(path);
            let selected = here && self.view == View::Folder && self.selected_folder == *path;
            let row = nav_row(ui, NavIcon::Folder, *depth, has_children.then_some(open), selected, name, Some(n));
            set_aid(&row.resp, &format!("treeFolder:{path}"));
            if row.toggled || (*has_children && row.resp.double_clicked()) {
                if open {
                    self.collapsed.insert(path.clone());
                } else {
                    self.collapsed.remove(path);
                }
            }
            if row.resp.clicked() {
                self.go(View::Folder, path);
            }
            if let Some(d) = row.resp.dnd_release_payload::<DragConn>() {
                dropped = Some((d.0.clone(), path.clone()));
            }
            row.resp.context_menu(|ui| {
                for (label, act) in [("Neuer Unterordner …", "new"), ("Umbenennen / verschieben …", "rename"), ("Löschen", "delete")] {
                    if ui.button(label).clicked() {
                        action = Some((act, path.clone()));
                        ui.close();
                    }
                }
            });
        }
        if let Some((id, target)) = dropped {
            self.move_selected(&id, &target);
        }
        match action {
            Some(("new", parent)) => self.new_folder_dialog(parent),
            Some(("rename", old)) => self.dialogs.push(Dialog::Input {
                title: "Ordner umbenennen / verschieben".into(),
                label: "Neuer vollständiger Pfad (Ebenen mit „/“ trennen):".into(),
                value: old.clone(),
                kind: InputKind::RenameFolder { old },
                error: String::new(),
            }),
            Some(("delete", path)) => {
                let n = groups.iter().filter(|g| in_folder(g, &path)).count();
                if n > 0 {
                    self.message("Ordner löschen", format!("Der Ordner enthält noch {n} Verbindung(en). Bitte zuerst verschieben oder löschen."));
                } else {
                    self.dialogs.push(Dialog::Confirm { text: format!("Ordner „{path}“ löschen?"), action: Action::DeleteFolder(path) });
                }
            }
            _ => {}
        }
    }

    /// Schild am Mauszeiger, solange Verbindungen gezogen werden
    fn drag_hint(&self, ctx: &egui::Context) {
        let Some(d) = egui::DragAndDrop::payload::<DragConn>(ctx) else { return };
        let Some(pos) = ctx.pointer_latest_pos() else { return };
        let text = if self.selected.len() > 1 { format!("{} Verbindungen", self.selected.len()) } else { self.data().connections.iter().find(|c| c.id == d.0).map(|c| c.name.clone()).unwrap_or_default() };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        egui::Area::new(egui::Id::unique("ziehen")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos + egui::vec2(14.0, 10.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(RichText::new(format!("{text} in einen Ordner verschieben"))));
        });
    }

    // ---------------- Liste ----------------

    fn list(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        let list = self.filtered();
        let search = self.search.trim().to_string();
        let title = if !search.is_empty() {
            format!("Treffer für „{search}“")
        } else {
            match self.view {
                View::Recent => "Zuletzt verwendet".to_string(),
                View::Loose => "Ohne Ordner".to_string(),
                View::Folder if self.selected_folder.is_empty() => "Alle Verbindungen".to_string(),
                View::Folder => pretty_path(&self.selected_folder),
            }
        };
        ui.horizontal(|ui| {
            let sortable = !list.is_empty() && !(search.is_empty() && self.view == View::Recent);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if sortable {
                    self.sort_menu(ui);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space(2.0);
                    let g = fit(ui.painter(), &title, egui::FontId::new(20.0, semibold()), p.text, ui.available_width() - 40.0);
                    ui.add(egui::Label::new(g).selectable(false)).aid("lblListTitle");
                    ui.label(RichText::new(list.len().to_string()).color(p.muted));
                });
            });
        });
        ui.add_space(2.0);
        if list.is_empty() {
            ui.add_space((ui.available_height() / 2.0 - 60.0).max(8.0));
            ui.vertical_centered(|ui| {
                if !search.is_empty() {
                    ui.label(RichText::new("Nichts gefunden").heading());
                    ui.label(RichText::new("Gesucht wird in Name, Host, Ordner, Notizen und Anmeldung.").color(p.muted));
                    ui.add_space(6.0);
                    if ui.button("Suche leeren").clicked() {
                        self.search.clear();
                    }
                } else if self.view == View::Recent {
                    ui.label(RichText::new("Noch nichts verwendet").heading());
                    ui.label(RichText::new("Hier stehen die Verbindungen, die du zuletzt geöffnet hast.").color(p.muted));
                } else {
                    ui.label(RichText::new("Dieser Ordner ist leer").heading());
                    ui.label(RichText::new("Ziehe Verbindungen aus der Liste hierher oder lege eine neue an.").color(p.muted));
                    ui.add_space(6.0);
                    if icon_text_button(ui, Icon::Plus, "Neue Verbindung hier", true, 0.0, 36.0).clicked() {
                        self.new_connection(RDP);
                    }
                }
            });
            return;
        }

        // Zeilen inkl. Ordner-Überschriften; eingeklappt bleibt nur die Überschrift
        let recent = search.is_empty() && self.view == View::Recent;
        let headers = self.headers(&list);
        let foldable = headers && search.is_empty();
        let open = self.open_rows();
        if open.len() < list.len() {
            // nichts Unsichtbares gewählt lassen, sonst träfe es „Löschen“
            self.selected.retain(|id| open.iter().any(|c| &c.id == id));
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut last: Option<&str> = None;
        for c in &list {
            if headers && last != Some(c.group.as_str()) {
                let count = list.iter().filter(|x| x.group == c.group).count();
                rows.push(Row::Group { group: c.group.clone(), count });
                last = Some(c.group.as_str());
            }
            if !(foldable && self.closed.has(&c.group)) {
                rows.push(Row::Conn(c));
            }
        }
        let mut fold: Option<(Vec<String>, bool)> = None;
        let data = self.data().clone();
        let mut clicked: Option<(String, egui::Modifiers)> = None;
        let mut connect: Option<String> = None;
        let mut act: Option<(String, Act)> = None;
        let scroll_to = self.scroll_to.take();
        let total: f32 = rows.iter().map(Row::height).sum::<f32>() + 10.0;
        egui::ScrollArea::vertical().id_salt("verbindungen").auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            let area = ui.max_rect();
            // rechts Platz für die Bildlaufleiste
            let x = egui::Rangef::new(area.left(), area.right() - 8.0);
            let mut y = 0.0;
            for row in &rows {
                let (top, h) = (y, row.height());
                y += h;
                let rect = egui::Rect::from_x_y_ranges(x, egui::Rangef::new(area.top() + top, area.top() + top + h));
                if let (Row::Conn(c), Some(id)) = (row, &scroll_to)
                    && &c.id == id
                {
                    ui.scroll_to_rect(rect.expand2(egui::vec2(0.0, 24.0)), None);
                }
                // nur zeichnen, was zu sehen ist
                if top + h < viewport.top() || top > viewport.bottom() {
                    continue;
                }
                match row {
                    Row::Group { group, count } => {
                        let is_open = foldable.then(|| !self.closed.has(group));
                        let r = group_row(ui, rect, group, *count, is_open);
                        if let Some(is_open) = is_open {
                            if r.clicked() {
                                fold = Some((vec![group.clone()], is_open));
                            }
                            r.context_menu(|ui| {
                                for (label, close) in [("Alle Ordner einklappen", true), ("Alle Ordner ausklappen", false)] {
                                    if ui.button(label).clicked() {
                                        fold = Some((list.iter().map(|c| c.group.clone()).collect(), close));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    }
                    Row::Conn(c) => {
                        let r = self.conn_row(ui, rect, c, &data, recent);
                        if r.connect {
                            connect = Some(c.id.clone());
                        } else if r.resp.clicked() && !r.resp.double_clicked() {
                            clicked = Some((c.id.clone(), r.resp.ctx.input(|i| i.modifiers)));
                        }
                        if (r.resp.secondary_clicked() || r.resp.drag_started()) && !self.selected.contains(&c.id) {
                            clicked = Some((c.id.clone(), egui::Modifiers::NONE));
                        }
                        r.resp.dnd_set_drag_payload(DragConn(c.id.clone()));
                        r.resp.context_menu(|ui| {
                            if let Some(a) = conn_menu(ui, c, &data, true) {
                                act = Some((c.id.clone(), a));
                            }
                        });
                    }
                }
            }
        });
        if let Some((id, mods)) = clicked {
            self.click(&open, &id, mods);
        }
        if let Some((groups, close)) = fold {
            self.close_groups(&groups, close);
        }
        if let Some(id) = connect {
            self.selected.clear();
            self.selected.insert(id);
            self.connect_selected(None);
        }
        if let Some((id, a)) = act {
            self.act(&id, a);
        }
    }

    fn act(&mut self, id: &str, a: Act) {
        match a {
            Act::Menu(name, cred) => self.menu(id, name, cred),
            Act::Move(target) => self.move_selected(id, &target),
        }
    }

    fn sort_menu(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        let label = SORTS.iter().find(|(c, _)| *c == self.sort_col).map(|(_, l)| *l).unwrap_or("Name");
        let g = ui.painter().layout_no_wrap(format!("{label} {}", if self.sort_desc { "⏷" } else { "⏶" }), egui::TextStyle::Small.resolve(ui.style()), p.muted);
        let (rect, r) = ui.allocate_exact_size(egui::vec2(g.size().x + 38.0, 28.0), egui::Sense::click());
        if r.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r)) {
            ui.painter().rect_filled(rect, 8, p.hover);
        }
        paint_icon(ui.painter(), egui::pos2(rect.left() + 16.0, rect.center().y), Icon::Sort, p.muted);
        ui.painter().galley(egui::pos2(rect.left() + 28.0, rect.center().y - g.size().y / 2.0), g, p.muted);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sortieren: {label}")));
        set_aid(&r, "btnSort");
        egui::Popup::menu(&r.on_hover_text("Sortierung")).show(|ui| {
            ui.set_min_width(180.0);
            for (col, name) in SORTS {
                if ui.selectable_label(self.sort_col == col, name).clicked() && self.sort_col != col {
                    self.sort_col = col;
                    // bei „Zuletzt verbunden“ interessiert das Neueste zuerst
                    self.sort_desc = col == 4;
                }
            }
            ui.separator();
            ui.selectable_value(&mut self.sort_desc, false, "Aufsteigend");
            ui.selectable_value(&mut self.sort_desc, true, "Absteigend");
        });
    }

    /// Eine Verbindung: Kachel, Name über Host, Anmeldung, zuletzt verbunden; unter der Maus der Knopf „Verbinden“
    fn conn_row(&self, ui: &mut egui::Ui, slot: egui::Rect, c: &Connection, data: &VaultData, recent: bool) -> ConnRow {
        let p = palette(ui);
        let rect = slot.shrink2(egui::vec2(0.0, 1.0));
        let id = egui::Id::unique(("verbindung", &c.id));
        let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
        let selected = self.selected.contains(&c.id);
        let dragging = egui::DragAndDrop::has_any_payload(ui.ctx());
        let over = resp.contains_pointer() && !dragging;
        if selected {
            ui.painter().rect_filled(rect, 10, p.select);
        } else if over {
            ui.painter().rect_filled(rect, 10, p.row_hover);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(rect, 10, egui::Stroke::new(1.5, p.accent_text), egui::StrokeKind::Inside);
        }
        let painter = ui.painter().clone();
        let y = rect.center().y;
        paint_kind_tile(&painter, egui::Rect::from_center_size(egui::pos2(rect.left() + 28.0, y), egui::vec2(36.0, 36.0)), &c.kind, selected, p);
        let status = self.online.of(c);
        if let Some(s) = status {
            let ground = if selected { p.select } else if over { p.row_hover } else { p.surface };
            s.paint(&painter, egui::pos2(rect.left() + 44.0, y + 16.0), ground, p);
        }

        let small = egui::FontId::new(12.5, egui::FontFamily::Proportional);
        let strong = egui::FontId::new(14.5, semibold());
        let two_lines = |x: f32, w: f32, top: (&str, egui::FontId, egui::Color32), below: (&str, egui::Color32)| {
            let a = fit(&painter, top.0, top.1, top.2, w);
            if below.0.is_empty() {
                painter.galley(egui::pos2(x, y - a.size().y / 2.0), a, top.2);
                return;
            }
            painter.galley(egui::pos2(x, y - 1.0 - a.size().y), a, top.2);
            painter.galley(egui::pos2(x, y + 1.0), fit(&painter, below.0, small.clone(), below.1, w), below.1);
        };

        // rechts: Knopf unter der Maus, sonst „zuletzt verbunden“
        let mut connect = false;
        let right = rect.right() - 12.0;
        let (short, _) = last_used(c);
        let wide = rect.width() >= 520.0;
        let mut text_end = right;
        if over {
            let b = egui::Rect::from_center_size(egui::pos2(right - 50.0, y), egui::vec2(100.0, 32.0));
            let r = ui.interact(b, id.with("los"), egui::Sense::click());
            let fill = if r.hovered() { p.accent_hover } else { p.accent };
            painter.rect_filled(b, 8, fill);
            let g = painter.layout_no_wrap("Verbinden".into(), egui::FontId::new(13.5, semibold()), p.on_accent);
            painter.galley(b.center() - g.size() / 2.0, g, p.on_accent);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Verbinden: {}", c.name)));
            // der zweite Klick eines Doppelklicks auf den Knopf öffnet keine zweite Sitzung
            connect = r.clicked() && !r.double_clicked();
            text_end = b.left() - 10.0;
        } else if wide || recent {
            let g = painter.layout_no_wrap(short, small.clone(), p.muted);
            text_end = right - g.size().x - 12.0;
            painter.galley(egui::pos2(right - g.size().x, y - g.size().y / 2.0), g, p.muted);
        }

        let x = rect.left() + 58.0;
        let cred = data.resolve_credential(c);
        let name_end = if wide { x + (right - 100.0 - x) * 0.56 } else { text_end };
        two_lines(x, name_end - x - 8.0, (&c.name, strong, p.text), (&c.host_display(), p.muted));
        if wide {
            let (top, below) = if recent && !c.group.is_empty() {
                (pretty_path(&c.group), status.map(online::Status::short).unwrap_or_default())
            } else if c.is_rustdesk() {
                let login = if data.rustdesk_password(c).is_some() { "Kennwort gespeichert" } else { "fragt nach Kennwort" }.to_string();
                match status {
                    Some(s) => (s.short(), login),
                    None => (login, String::new()),
                }
            } else if c.credential_id == CRED_NONE {
                ("fragt nach Anmeldung".to_string(), String::new())
            } else if let Some(k) = cred {
                let user = k.rdp_user();
                if k.name.is_empty() || k.name == user { (user, String::new()) } else { (k.name.clone(), user) }
            } else {
                ("ohne Anmeldung".to_string(), String::new())
            };
            let color = if below.is_empty() { p.muted } else { p.text };
            two_lines(name_end + 4.0, text_end - name_end - 8.0, (&top, egui::FontId::new(13.5, egui::FontFamily::Proportional), color), (&below, p.muted));
        }

        resp.widget_info(|| {
            let login = if data.rustdesk_password(c).is_some() { "Kennwort gespeichert".to_string() } else if c.is_rustdesk() { "nachfragen".to_string() } else if c.credential_id == CRED_NONE { "nachfragen".to_string() } else { cred.map(|x| x.display_name()).unwrap_or_else(|| "keine".into()) };
            let folder = if c.group.is_empty() { "–" } else { c.group.as_str() };
            let status = status.map(|s| format!("; Status: {}", s.short())).unwrap_or_default();
            let text = format!("Name: {}; Ordner: {folder}; Host: {}; Typ: {}; Anmeldung: {login}{status}", c.name, c.host_display(), c.kind);
            egui::WidgetInfo::labeled(egui::Role::Button, true, text)
        });
        set_item(&resp, selected);
        set_aid(&resp, &format!("connItem:{}", c.id));
        connect |= resp.double_clicked();
        ConnRow { resp, connect }
    }

    // ---------------- Detailbereich ----------------

    fn details(&mut self, ui: &mut egui::Ui) {
        let chosen: Vec<Connection> = self.data().visible().filter(|c| self.selected.contains(&c.id)).cloned().collect();
        match chosen.as_slice() {
            [] => self.details_none(ui),
            [one] => self.details_one(ui, one),
            many => self.details_many(ui, many),
        }
    }

    fn details_none(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        ui.add_space(6.0);
        ui.label(RichText::new("Nichts ausgewählt").family(semibold()).size(16.0));
        ui.label(RichText::new("Wähle links eine Verbindung – hier stehen dann alle Angaben und Aktionen.").color(p.muted));
        ui.add_space(14.0);
        field_label(ui, "So geht es am schnellsten");
        for (key, text) in [("Doppelklick", "verbindet sofort"), ("Lostippen", "sucht in allen Ordnern"), ("Enter", "verbindet mit dem gewählten Eintrag"), ("Pfeiltasten", "blättern durch die Liste"), ("Ziehen", "verschiebt in einen Ordner")] {
            ui.add_space(4.0);
            ui.label(RichText::new(key).family(semibold()).size(13.0));
            ui.label(RichText::new(text).size(13.0).color(p.muted));
        }
    }

    fn details_one(&mut self, ui: &mut egui::Ui, c: &Connection) {
        let p = palette(ui);
        let data = self.data().clone();
        let w = ui.available_width();
        let mut act: Option<Act> = None;
        ui.horizontal_top(|ui| {
            let (tile, _) = ui.allocate_exact_size(egui::vec2(46.0, 46.0), egui::Sense::hover());
            paint_kind_tile(ui.painter(), tile, &c.kind, false, p);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(&c.name).family(semibold()).size(16.0)).wrap());
                ui.label(RichText::new(if c.is_rdp() { "Windows-Rechner (RDP)" } else if c.is_rustdesk() { "RustDesk-Gerät" } else { "Konsole (SSH)" }).small().color(p.muted));
            });
        });
        ui.add_space(8.0);
        let r = icon_text_button(ui, Icon::Play, "Verbinden", true, w, 42.0).aid("btnConnect").on_hover_text("Enter oder Doppelklick in der Liste");
        if r.clicked() && !r.double_clicked() {
            act = Some(Act::Menu("connect", None));
        }
        if c.is_rustdesk() {
            // IP-Adressen und „ID@Server“ kennt nur der installierte Client
            let place = if rmcore::session::kind_for(rustdesk::Action::Files, &c.host).is_some() { "" } else { " im installierten RustDesk" };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let half = (w - 6.0) / 2.0;
                if icon_text_button(ui, Icon::Folder, "Dateien", false, half, 32.0).aid("btnFiles").on_hover_text(format!("Dateien übertragen{place}")).clicked() {
                    act = Some(Act::Menu("files", None));
                }
                if icon_text_button(ui, Icon::Terminal, "Terminal", false, half, 32.0).aid("btnTerminal").on_hover_text(format!("Eingabeaufforderung des Geräts{place} öffnen (RustDesk dort ab Version 1.4.1)")).clicked() {
                    act = Some(Act::Menu("terminal", None));
                }
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if icon_text_button(ui, Icon::Pencil, "Bearbeiten", false, w - 3.0 * 38.0, 32.0).aid("btnEdit").on_hover_text("F2").clicked() {
                act = Some(Act::Menu("edit", None));
            }
            if icon_button(ui, Icon::Copy, "Duplizieren (Strg+D)").aid("btnDuplicate").clicked() {
                act = Some(Act::Menu("dup", None));
            }
            if icon_button(ui, Icon::Trash, "Löschen (Entf)").aid("btnDelete").clicked() {
                act = Some(Act::Menu("delete", None));
            }
            let more = icon_button(ui, Icon::Dots, "Weitere Aktionen").aid("btnConnMore");
            egui::Popup::menu(&more).show(|ui| {
                if let Some(a) = conn_menu(ui, c, &data, false) {
                    act = Some(a);
                }
            });
        });
        ui.add_space(6.0);
        let (line, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, egui::Stroke::new(1.0, p.border));

        let (label, copy) = if c.is_rustdesk() { ("RustDesk-ID", "RustDesk-ID kopieren") } else { ("Host", "Host kopieren") };
        if detail(ui, label, &c.host_display(), Some(copy)) {
            act = Some(Act::Menu("copy-host", None));
        }
        if let Some(s) = self.online.of(c) {
            detail(ui, "Status", &s.long(), None);
        }
        match data.resolve_credential(c) {
            _ if data.rustdesk_password(c).is_some() => {
                if detail(ui, "Kennwort", "••••••••", Some("Kennwort kopieren (30 s, nicht im Verlauf)")) {
                    act = Some(Act::Menu("copy-pw", None));
                }
            }
            _ if c.is_rustdesk() => {
                detail(ui, "Anmeldung", "Kennwort wird beim Verbinden abgefragt, oder das Gerät bestätigt", None);
            }
            _ if c.credential_id == CRED_NONE => {
                detail(ui, "Anmeldung", "wird beim Verbinden abgefragt", None);
            }
            None => {
                detail(ui, "Anmeldung", "keine hinterlegt", None);
            }
            Some(k) => {
                let standard = if c.credential_id == CRED_DEFAULT { " (Standard)" } else { "" };
                let source = if k.is_external() { format!(" · {}", k.source_label()) } else { String::new() };
                let user = if c.is_rdp() { k.rdp_user() } else { k.user_name.clone() };
                if !k.name.is_empty() && k.name != user {
                    detail(ui, "Anmeldung", &format!("{}{standard}{source}", k.name), None);
                }
                if !user.is_empty() && detail(ui, "Benutzer", &user, Some("Benutzername kopieren")) {
                    act = Some(Act::Menu("copy-user", None));
                }
                if k.passes_password() && detail(ui, "Kennwort", "••••••••", Some("Kennwort kopieren (30 s, nicht im Verlauf)")) {
                    act = Some(Act::Menu("copy-pw", None));
                }
                if k.has_key() {
                    detail(ui, "SSH-Schlüssel", "hinterlegt", None);
                }
            }
        }
        if !c.group.is_empty() {
            detail(ui, "Ordner", &pretty_path(&c.group), None);
        }
        if c.server.is_some() {
            detail(ui, "Quelle", "RustDesk-Server", None);
        }
        let (short, long) = last_used(c);
        detail(ui, "Zuletzt verbunden", if short.is_empty() { "noch nie" } else if long.is_empty() { &short } else { &long }, None);
        if !c.notes.trim().is_empty() {
            detail(ui, "Notizen", c.notes.trim(), None);
        }
        if let Some(a) = act {
            self.act(&c.id, a);
        }
    }

    fn details_many(&mut self, ui: &mut egui::Ui, many: &[Connection]) {
        let p = palette(ui);
        let w = ui.available_width();
        let data = self.data().clone();
        let mut act: Option<Act> = None;
        ui.label(RichText::new(format!("{} Verbindungen", many.len())).family(semibold()).size(16.0));
        ui.label(RichText::new("ausgewählt").small().color(p.muted));
        ui.add_space(8.0);
        let r = icon_text_button(ui, Icon::Play, "Alle verbinden", true, w, 42.0).aid("btnConnect");
        if r.clicked() && !r.double_clicked() {
            act = Some(Act::Menu("connect", None));
        }
        let folder = icon_text_button(ui, Icon::Folder, "Verschieben nach …", false, w, 34.0);
        egui::Popup::menu(&folder).show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if let Some(t) = folder_choices(ui, &data) {
                    act = Some(Act::Move(t));
                }
            });
        });
        if icon_text_button(ui, Icon::Trash, "Löschen", false, w, 34.0).aid("btnDelete").on_hover_text("Entf").clicked() {
            act = Some(Act::Menu("delete", None));
        }
        ui.add_space(8.0);
        for c in many.iter().take(30) {
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                paint_kind_tile(ui.painter(), tile, &c.kind, false, p);
                ui.add(egui::Label::new(&c.name).truncate());
            });
        }
        if many.len() > 30 {
            hint(ui, &format!("… und {} weitere", many.len() - 30));
        }
        if let (Some(a), Some(first)) = (act, many.first()) {
            self.act(&first.id, a);
        }
    }
}

struct ConnRow {
    pub(super) resp: egui::Response,
    /// Doppelklick oder Knopf „Verbinden“
    connect: bool,
}

/// Ordner-Überschrift; `open`: ausgeklappt? None = lässt sich nicht einklappen (Suche)
fn group_row(ui: &egui::Ui, rect: egui::Rect, group: &str, count: usize, open: Option<bool>) -> egui::Response {
    let p = palette(ui);
    let name = if group.is_empty() { "Ohne Ordner".to_string() } else { pretty_path(group) };
    let y = rect.bottom() - 12.0;
    let r = ui.interact(egui::Rect::from_x_y_ranges(rect.x_range(), y - 12.0..=y + 12.0), egui::Id::unique(("gruppe", group)), if open.is_some() { egui::Sense::click() } else { egui::Sense::hover() });
    let painter = ui.painter();
    let active = open.is_some() && (r.hovered() || r.has_focus());
    if active {
        painter.rect_filled(r.rect, 8, p.hover);
    }
    if r.has_focus() {
        painter.rect_stroke(r.rect, 8, egui::Stroke::new(1.5, p.accent_text), egui::StrokeKind::Inside);
    }
    let color = if active { p.text } else { p.muted };
    if let Some(open) = open {
        paint_chevron(painter, egui::pos2(rect.left() + 17.0, y), open, color);
        let state = if open { "ausgeklappt" } else { "eingeklappt" };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} ({count}), {state}")));
        set_aid(&r, &format!("listGroup:{group}"));
    }
    let n = painter.layout_no_wrap(count.to_string(), egui::FontId::new(12.0, egui::FontFamily::Proportional), p.muted);
    let x = rect.left() + if open.is_some() { 30.0 } else { 10.0 };
    let g = fit(painter, &name, egui::FontId::new(12.5, semibold()), color, rect.right() - x - n.size().x - 30.0);
    let end = x + g.size().x;
    painter.galley(egui::pos2(x, y - g.size().y / 2.0), g, color);
    painter.hline(egui::Rangef::new(end + 12.0, rect.right() - n.size().x - 22.0), y, egui::Stroke::new(1.0, p.border));
    painter.galley(egui::pos2(rect.right() - 12.0 - n.size().x, y - n.size().y / 2.0), n, p.muted);
    r
}

/// Angabe im Detailbereich: Beschriftung, darunter der Wert, rechts auf Wunsch ein Kopierknopf; true = kopieren
fn detail(ui: &mut egui::Ui, label: &str, value: &str, copy: Option<&str>) -> bool {
    let mut clicked = false;
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        let w = ui.available_width() - if copy.is_some() { 40.0 } else { 0.0 };
        ui.allocate_ui_with_layout(egui::vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(label).small().color(muted(ui)));
            ui.add(egui::Label::new(value).wrap());
        });
        if let Some(tip) = copy {
            clicked = icon_button(ui, Icon::Copy, tip).clicked();
        }
    });
    clicked
}

/// Menü einer Verbindung; `full`: Rechtsklick in der Liste, sonst nur, was im Detailbereich keinen eigenen Knopf hat
fn conn_menu(ui: &mut egui::Ui, c: &Connection, data: &VaultData, full: bool) -> Option<Act> {
    let mut act = None;
    ui.set_min_width(210.0);
    if full && ui.add(egui::Button::new("Verbinden").shortcut_text("Enter")).clicked() {
        act = Some(Act::Menu("connect", None));
    }
    if c.is_rustdesk() && full {
        for (label, name) in [("Dateiübertragung", "files"), ("Terminal", "terminal")] {
            if ui.button(label).clicked() {
                act = Some(Act::Menu(name, None));
            }
        }
    }
    if c.is_rustdesk() && rmcore::session::available() && ui.button("Im installierten RustDesk öffnen").clicked() {
        act = Some(Act::Menu("client", None));
    }
    // RustDesk kennt keine Zugangsdaten aus dem Tresor
    let with = |ui: &mut egui::Ui, act: &mut Option<Act>| {
        let mut creds: Vec<&Credential> = data.credentials.iter().collect();
        creds.sort_by_key(|x| x.display_name().to_lowercase());
        for cr in creds {
            if ui.button(cr.display_name()).clicked() {
                *act = Some(Act::Menu("connect-as", Some(cr.clone())));
            }
        }
        ui.separator();
        if ui.button("Ohne gespeicherte Zugangsdaten").clicked() {
            *act = Some(Act::Menu("connect-as", Some(Credential::default())));
        }
    };
    if !c.is_rustdesk() {
        ui.menu_button("Verbinden mit", |ui| with(ui, &mut act));
    }
    if full {
        ui.separator();
        for (label, key, name) in [("Bearbeiten …", "F2", "edit"), ("Duplizieren", "Strg+D", "dup"), ("Löschen", "Entf", "delete")] {
            if ui.add(egui::Button::new(label).shortcut_text(key)).clicked() {
                act = Some(Act::Menu(name, None));
            }
        }
        ui.separator();
        ui.menu_button("Kopieren", |ui| {
            let all = [("Host", "copy-host"), ("Benutzername", "copy-user"), ("Kennwort (30 s, nicht im Verlauf)", "copy-pw")];
            for (label, name) in if c.is_rustdesk() { &[("RustDesk-ID", "copy-host")][..] } else { &all[..] } {
                if ui.button(*label).clicked() {
                    act = Some(Act::Menu(name, None));
                }
            }
        });
    }
    ui.menu_button("Verschieben nach", |ui| {
        if let Some(t) = folder_choices(ui, data) {
            act = Some(Act::Move(t));
        }
    });
    if c.is_rdp() && ui.button("Als .rdp-Datei speichern …").clicked() {
        act = Some(Act::Menu("export", None));
    }
    if act.is_some() {
        ui.close();
    }
    act
}

fn folder_choices(ui: &mut egui::Ui, data: &VaultData) -> Option<String> {
    let mut target = None;
    if ui.button("(ohne Ordner)").clicked() {
        target = Some(String::new());
    }
    for f in data.all_folders() {
        if ui.button(pretty_path(&f)).clicked() {
            target = Some(f);
        }
    }
    target
}

pub(super) enum NavIcon {
    Line(Icon),
    Folder,
}

/// Ergebnis einer Zeile der Seitenleiste
pub(super) struct NavRow {
    pub(super) resp: egui::Response,
    /// Pfeil zum Auf-/Zuklappen wurde angeklickt
    toggled: bool,
}

/// Zeile der Seitenleiste über die ganze Breite: Pfeil (bei Unterordnern), Symbol, Name, rechts die Anzahl
pub(super) fn nav_row(ui: &mut egui::Ui, icon: NavIcon, depth: usize, chevron: Option<bool>, selected: bool, name: &str, count: Option<usize>) -> NavRow {
    let p = palette(ui);
    let folder = matches!(icon, NavIcon::Folder);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), if folder { 30.0 } else { 34.0 }), egui::Sense::click());
    // eine gezogene Verbindung schwebt über dieser Zeile
    let target = resp.dnd_hover_payload::<DragConn>().is_some();
    if selected || target {
        ui.painter().rect_filled(rect, 8, p.select);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 8, p.hover);
    }
    if target || resp.has_focus() {
        ui.painter().rect_stroke(rect, 8, egui::Stroke::new(1.5, p.accent_text), egui::StrokeKind::Inside);
    }
    let y = rect.center().y;
    let mut x = rect.left() + if folder { 2.0 } else { 10.0 } + depth as f32 * 14.0;
    let mut toggled = false;
    if folder {
        if let Some(open) = chevron {
            let hit = egui::Rect::from_center_size(egui::pos2(x + 9.0, y), egui::vec2(18.0, 26.0));
            let r = ui.interact(hit, resp.id.with("auf-zu"), egui::Sense::click());
            paint_chevron(ui.painter(), hit.center(), open, if r.hovered() { p.text } else { p.muted });
            toggled = r.clicked();
        }
        x += 20.0;
    }
    let color = if selected { p.accent_text } else { p.text };
    match icon {
        NavIcon::Folder => paint_folder(ui.painter(), egui::Rect::from_center_size(egui::pos2(x + 8.0, y), egui::vec2(16.0, 13.0)), p),
        NavIcon::Line(i) => paint_icon(ui.painter(), egui::pos2(x + 8.0, y), i, if selected { p.accent_text } else { p.muted }),
    }
    x += 26.0;
    let mut end = rect.right() - 10.0;
    if let Some(n) = count {
        let r = ui.painter().text(egui::pos2(end, y), egui::Align2::RIGHT_CENTER, n.to_string(), egui::TextStyle::Small.resolve(ui.style()), p.muted);
        end = r.left() - 8.0;
    }
    let font = if selected { egui::FontId::new(14.0, semibold()) } else { egui::TextStyle::Body.resolve(ui.style()) };
    let g = fit(ui.painter(), name, font, color, end - x);
    ui.painter().galley(egui::pos2(x, y - g.size().y / 2.0 - 1.0), g, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, count.map(|n| format!("{name} ({n})")).unwrap_or_else(|| name.to_string())));
    set_item(&resp, selected);
    NavRow { resp, toggled }
}

/// Bedienung der Hauptansicht ohne Fenster: Ereignisse einspielen, Zustand prüfen
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};

    struct Ui {
        ctx: egui::Context,
        app: App,
        time: f64,
        dir: PathBuf,
    }

    impl Drop for Ui {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Ui {
        fn new() -> Ui {
            let dir = std::env::temp_dir().join(format!("rm-ansicht-{}", new_id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("test.rmv");
            let ctx = egui::Context::default();
            let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), path.clone(), rmcore::update::Updater::new(path.parent().unwrap(), false), Vec::new());
            let mut v = Vault::create(&path, "Nur-ein-Test-1").unwrap();
            for (name, group, kind, used) in [("Alpha", "Kunden / Nord", RDP, 3), ("Beta", "Kunden / Nord", SSH, 1), ("Gamma", "Zentrale", RDP, 0), ("Delta", "", RDP, 2)] {
                let mut c = Connection::new(kind);
                c.name = name.into();
                c.host = format!("{}.example", name.to_lowercase());
                c.group = group.into();
                if used > 0 {
                    c.last_used = format!("2026-12-0{used}T10:00:00.000000+01:00");
                }
                v.data.connections.push(c);
            }
            app.vault = Some(v);
            app.look = Look { theme: egui::ThemePreference::Light, zoom: 1.0 };
            let mut ui = Ui { ctx, app, time: 0.0, dir };
            ui.frames(4);
            ui
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.05;
            let screen = egui::Rect::from_min_size(Pos2::ZERO, START_SIZE.into());
            let input = RawInput { screen_rect: Some(screen), time: Some(self.time), events, focused: true, ..Default::default() };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| {
                app.share_tick(ui.ctx());
                app.ki_tick(ui.ctx());
                app.main_screen(ui);
                app.ki_dialog(ui.ctx());
                if matches!(app.dialogs.last(), Some(Dialog::AlreadyOpen { .. })) {
                    app.show_dialog(ui.ctx());
                }
            });
            out.textures_delta.clear();
        }

        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.frame(vec![]);
            }
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                self.frame(vec![Event::ModifiersChanged(modifiers), Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
            self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
            self.frames(2);
        }

        /// Mitte eines gezeichneten Textes
        fn find_text(&mut self, text: &str) -> Option<Pos2> {
            self.all_text(text).into_iter().next()
        }

        /// Alle Stellen, an denen er steht, das Oberste zuletzt
        fn all_text(&mut self, text: &str) -> Vec<Pos2> {
            fn search(shape: &egui::Shape, text: &str, out: &mut Vec<Pos2>) {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == text => out.push(t.visual_bounding_rect().center()),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| search(s, text, out)),
                    _ => {}
                }
            }
            self.time += 0.05;
            let input = RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, START_SIZE.into())), time: Some(self.time), focused: true, ..Default::default() };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| {
                app.share_tick(ui.ctx());
                app.ki_tick(ui.ctx());
                app.main_screen(ui);
                app.ki_dialog(ui.ctx());
                if matches!(app.dialogs.last(), Some(Dialog::AlreadyOpen { .. })) {
                    app.show_dialog(ui.ctx());
                }
            });
            out.textures_delta.clear();
            let mut all = Vec::new();
            out.shapes.iter().for_each(|s| search(&s.shape, text, &mut all));
            all
        }

        fn click_text(&mut self, text: &str) {
            let pos = self.find_text(text).unwrap_or_else(|| panic!("„{text}“ ist nicht zu sehen"));
            self.click(pos);
        }

        /// Schalter im offenen Dialog „Claude-Zugriff“ anklicken; er liegt links neben seiner Beschriftung
        fn claude_switch(&mut self) {
            let label = self.find_text("Zugriff für Claude erlauben").unwrap();
            let mut x = label.x;
            while !self.app.ki.listens() && x > label.x - 260.0 {
                x -= 8.0;
                self.click(egui::pos2(x, label.y));
            }
            assert!(self.app.ki.listens(), "Schalter an, Kanal offen");
        }

        fn text(&mut self, text: &str) {
            for ch in text.chars() {
                self.frame(vec![Event::Text(ch.to_string())]);
                self.frames(1);
            }
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }

        fn click(&mut self, pos: Pos2) {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.button(pos, true);
            self.button(pos, false);
            // Abstand, damit der nächste Klick kein Doppelklick wird
            self.time += 1.0;
            self.frames(2);
        }

        /// Mitte des Bedienelements mit dieser Id (Verbindungszeilen)
        fn row(&self, name: &str) -> Pos2 {
            let id = &self.app.data().connections.iter().find(|c| c.name == name).unwrap().id;
            self.ctx.read_response(egui::Id::unique(("verbindung", id))).expect("Zeile nicht zu sehen").rect.center() - egui::vec2(120.0, 0.0)
        }

        fn selected(&self) -> Vec<String> {
            self.app.filtered().into_iter().filter(|c| self.app.selected.contains(&c.id)).map(|c| c.name).collect()
        }

        fn shown(&self) -> Vec<String> {
            self.app.filtered().into_iter().map(|c| c.name).collect()
        }
    }

    #[test]
    fn typing_searches_and_selects_the_first_hit() {
        let mut ui = Ui::new();
        // eine alte Auswahl darf nicht heimlich gewählt bleiben – Enter würde sonst sie verbinden
        ui.click(ui.row("Gamma"));
        assert_eq!(ui.selected(), ["Gamma"]);
        ui.text("nord");
        assert_eq!(ui.app.search, "nord");
        assert_eq!(ui.shown(), ["Alpha", "Beta"]);
        assert_eq!(ui.selected(), ["Alpha"]);
        assert_eq!(ui.app.selected.len(), 1);
        ui.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Beta"]);
        ui.key(Key::Escape, Modifiers::NONE);
        assert_eq!(ui.app.search, "");
    }

    /// Auf der Hauptseite gewählt, gilt für alle RDP-Verbindungen und steht danach im Tresor
    #[test]
    fn rdp_client_is_chosen_once_for_all() {
        let mut ui = Ui::new();
        ui.app.rdp_system = Some("mstsc".into());
        ui.frames(2);
        if !rmcore::session::available() {
            return;
        }
        let before = ui.app.data().settings_modified.clone();
        ui.click_text(&format!("RDP mit {}", rmcore::rdpsession::SYSTEM_NAME));
        ui.click_text("IronRDP (eingebaut)");
        assert_eq!(get_setting(&ui.app.data().rdp_defaults, "client"), Some("builtin"));
        ui.key(Key::Escape, Modifiers::NONE);
        ui.frames(2);
        assert!(ui.find_text("RDP mit IronRDP").is_some(), "die Seitenleiste zeigt die neue Auswahl");
        assert!(ui.app.data().settings_modified != before, "sonst nimmt der Abgleich die Änderung nicht mit");
        let data = ui.app.data();
        for c in data.connections.iter().filter(|c| c.is_rdp()) {
            assert!(rmcore::rdpsession::wanted(&rmcore::options::Resolved::new(data, c)));
        }
        let saved = Vault::unlock(&ui.app.vault_path, "Nur-ein-Test-1").unwrap();
        assert_eq!(get_setting(&saved.data.rdp_defaults, "client"), Some("builtin"));
    }

    /// Freigabe: anfangs aus, der Schalter bleibt auf diesem PC, und ohne RustDesk gibt es die Zeile nicht
    #[test]
    fn sharing_this_pc() {
        use rmcore::host::{Peer, State, enabled_in};
        let mut ui = Ui::new();
        if !rmcore::session::available() {
            return;
        }
        let dir = ui.dir.clone();
        assert!(!ui.app.share.is_on() && !enabled_in(&dir));
        ui.app.share.installed_mut().set("123456789");
        ui.click_text("ID 123 456 789");
        assert!(ui.find_text("Installiertes RustDesk").is_some() && ui.find_text("Einmalkennwort").is_none());
        let toggle = |ui: &mut Ui| {
            let at = ui.find_text("Freigabe für RustDesk").unwrap();
            let row = (0..60).map(|i| at + egui::vec2(f32::from(i as u8) * 5.0, 0.0)).collect::<Vec<_>>();
            let before = ui.app.share.is_on();
            for p in row {
                ui.click(p);
                assert!(egui::Popup::is_any_open(&ui.ctx), "das Menü bleibt beim Umschalten offen");
                if ui.app.share.is_on() != before {
                    return;
                }
            }
            panic!("Schalter nicht gefunden");
        };
        toggle(&mut ui);
        assert!(enabled_in(&dir), "bleibt über das Programmende hinaus an");
        assert!(ui.find_text("Server eintragen …").is_some(), "ohne eigenen Server geht es nicht");
        assert!(ui.find_text("Installiertes RustDesk").is_none(), "nur eine ID auf einmal");
        ui.app.vault.as_mut().unwrap().data.rustdesk_session = rmcore::session::SessionServer { address: "rd.example".into(), key: "x".into(), ..Default::default() };
        ui.frames(1);
        assert!(ui.find_text("wird gestartet …").is_some());
        let state = State { id: "1234567890".into(), password: "abc23xyz".into(), online: true, ..Default::default() };
        *ui.app.share.state_mut() = state.clone();
        ui.frames(1);
        for text in ["ID 1 234 567 890", "abc23xyz", "Bereit"] {
            assert!(ui.find_text(text).is_some(), "{text}");
        }
        let peer = Peer { conn: 5, id: "987654321".into(), name: "Pult".into(), accepted: true };
        *ui.app.share.state_mut() = State { peers: vec![peer], ..state };
        ui.frames(1);
        for text in ["Pult ist verbunden", "Trennen"] {
            assert!(ui.find_text(text).is_some(), "{text}");
        }
        assert!(ui.find_text("abc23xyz").is_none(), "wer verbunden ist, soll das Kennwort nicht ablesen können");
        *ui.app.share.state_mut() = State { error: "Grund".into(), ended: true, ..Default::default() };
        ui.frames(1);
        assert!(ui.find_text("Grund").is_some() && ui.find_text("Bereit").is_none());
        toggle(&mut ui);
        assert!(!enabled_in(&dir));
        assert!(!ui.app.share.runs(), "Tests geben den Rechner nicht frei und fragen sein RustDesk nicht");
        ui.key(Key::Escape, Modifiers::NONE);
        ui.app.vault.as_mut().unwrap().data.rustdesk_off = true;
        ui.frames(2);
        assert!(ui.find_text("ID 123 456 789").is_none());
    }

    /// Claude-Desktop-App: eintragen mit Sicherung, Hinweis auf den Neustart, bei kaputter Datei nur eine Meldung
    #[test]
    fn enter_in_claude_desktop() {
        const BUTTON: &str = "In Claude-Desktop-App eintragen";
        const MISSING: &str = "· nicht eingetragen";
        let mut ui = Ui::new();
        if !fassung::CLAUDE {
            return;
        }
        let app = ui.dir.join("Roaming").join("Claude");
        let file = app.join("claude_desktop_config.json");
        let press = |ui: &mut Ui| {
            ui.app.dialogs.clear();
            ui.app.dialogs.push(Dialog::Ki(Box::default()));
            ui.frames(3);
            ui.click_text(BUTTON);
            let Some(Dialog::Message { text, .. }) = ui.app.dialogs.pop_if(|d| matches!(d, Dialog::Message { .. })) else { return None };
            ui.frames(2);
            Some(text)
        };
        assert!(press(&mut ui).unwrap().contains("nicht gefunden"));
        assert_eq!(ui.all_text("· nicht gefunden").len(), 2);

        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(&file, "{\"mcpServers\":{\"b\":{}},}").unwrap();
        assert!(press(&mut ui).unwrap().contains("kein gültiges JSON (Zeile 1, Spalte"));
        assert!(ui.find_text("· Datei nicht lesbar").is_some());

        std::fs::write(&file, "{\"mcpServers\":{\"b\":{}}}").unwrap();
        // geht zwischen Nachsehen und Klick etwas kaputt, sagt es die Meldung
        ui.app.dialogs.clear();
        ui.app.dialogs.push(Dialog::Ki(Box::default()));
        ui.frames(3);
        assert!(ui.find_text(MISSING).is_some());
        std::fs::write(&file, "{").unwrap();
        ui.click_text(BUTTON);
        assert!(matches!(ui.app.dialogs.last(), Some(Dialog::Message { text, .. }) if text.contains("nicht vorgenommen") && text.contains("kein gültiges JSON")));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");

        std::fs::write(&file, "{\"mcpServers\":{\"b\":{}}}").unwrap();
        let told = press(&mut ui).expect("Meldung");
        assert!(told.contains("starte sie neu") && told.contains("Sicherung"), "{told}");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let (vault, entry) = (ui.app.vault_path.to_str().unwrap().to_string(), &v["mcpServers"]["remote-manager"]);
        assert!(v["mcpServers"]["b"].is_object() && entry["command"].as_str().unwrap().contains("remote-manager-integriert-cli"));
        assert_eq!(entry["args"], serde_json::json!(["--vault", vault, "mcp"]));
        assert!(ui.find_text("· eingetragen").is_some(), "der Dialog dahinter zeigt es gleich");
        assert_eq!(press(&mut ui), None, "schon eingetragen");
    }

    /// Claude-Zugriff: anfangs aus, freigegeben wird je Gerät, gefragt wird im Fenster, und Enter stimmt nichts zu
    #[test]
    fn claude_asks_first() {
        use rmcore::ki::hub::Zustand;
        use serde_json::json;
        let mut ui = Ui::new();
        if !rmcore::session::available() {
            return;
        }
        let conn = |ui: &Ui, name: &str| ui.app.data().connections.iter().find(|c| c.name == name).unwrap().clone();
        let (alpha, beta) = (conn(&ui, "Alpha"), conn(&ui, "Beta"));
        assert!(!ui.app.ki.listens() && !ui.app.ki.allows(&alpha));
        const ME: &str = "0123456789abcdef";
        let hub = ui.app.ki.hub().clone();
        hub.hello(ME, "claude-code");
        assert!(hub.handle(ME, "list_connections", &json!({})).unwrap_err().contains("switched off"));
        ui.click_text("Claude-Zugriff");
        assert!(ui.find_text("Beta").is_some(), "die Liste dahinter zeigt SSH, der Dialog nicht");
        ui.claude_switch();
        assert_eq!(hub.handle(ME, "list_connections", &json!({})).unwrap().text.matches("Alpha").count(), 0, "an heißt noch nicht freigegeben");
        ui.app.dialogs.clear();
        // Freigeben wie mit dem Häkchen
        ui.app.dialogs.push(Dialog::Ki(Box::default()));
        ui.frames(2);
        ui.text("");
        let at = ui.all_text("Alpha").pop().expect("im Dialog");
        ui.click(at);
        assert!(ui.app.ki.allows(&alpha) && !ui.app.ki.allows(&beta));
        ui.click_text("Schließen");
        assert!(ui.app.dialogs.is_empty());
        let list = hub.handle(ME, "list_connections", &json!({})).unwrap().text;
        assert!(list.contains("Alpha") && !list.contains("Beta") && !list.contains("alpha.example"), "{list}");

        let ask = |id: String| {
            let hub = hub.clone();
            std::thread::spawn(move || hub.handle(ME, "open_session", &json!({"connection": id, "purpose": "Nachsehen"})))
        };
        let wait = |hub: &rmcore::ki::hub::Hub| {
            for _ in 0..200 {
                if hub.views().iter().any(|v| v.state == Zustand::Ask) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("keine Frage");
        };
        let t = ask(alpha.id.clone());
        wait(&hub);
        ui.frames(3);
        assert!(ui.find_text("Claude möchte auf „Alpha“ zugreifen").is_some() && ui.app.dialogs.is_empty());
        // zu früh geklickt und Enter: beides stimmt nicht zu
        ui.click_text("Erlauben");
        ui.key(Key::Enter, Modifiers::NONE);
        assert!(hub.views()[0].state == Zustand::Ask, "{:?}", hub.views()[0].state);
        ui.click_text("Ablehnen");
        assert!(t.join().unwrap().unwrap().text.contains("abgelehnt"));

        let gamma = conn(&ui, "Gamma");
        ui.app.ki_release(&gamma, true);
        ui.frames(2);
        let t = ask(gamma.id.clone());
        wait(&hub);
        ui.frames(2);
        std::thread::sleep(Duration::from_millis(1300));
        ui.frames(2);
        ui.click_text("Nur ansehen");
        let v = hub.views().into_iter().find(|v| v.device.name == "Gamma").unwrap();
        assert!(v.state == Zustand::Preparing && v.right == rmcore::ki::Recht::View, "{v:?}");
        // Sperren beendet alles sofort
        ui.app.lock_vault();
        assert!(t.join().unwrap().unwrap().text.contains("gesperrt"));
        assert!(hub.handle(ME, "list_connections", &json!({})).unwrap_err().contains("locked"));
    }

    /// Mehreres zusammen angefragt: eine Karte zum Anhaken, ein Kennwort, und gespeichert wird es nur mit Haken
    #[test]
    #[cfg(all(ki_kern, feature = "rustdesk"))]
    fn claude_asks_once_for_everything() {
        use rmcore::ki::hub::Zustand;
        use rmcore::ki::leitung::{Antwort, Meldung, Order, Stand, Start};
        use rmcore::ki::{Art, Recht};
        use std::io::{BufRead, BufReader, Write};
        let mut ui = Ui::new();
        if !rmcore::session::available() {
            return;
        }
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        {
            let d = &mut ui.app.vault.as_mut().unwrap().data;
            d.rustdesk_session = rmcore::session::SessionServer { address: "rd.example".into(), key: "KEY=".into(), ..Default::default() };
            d.connections.push(c.clone());
        }
        const ME: &str = "0123456789abcdef";
        let hub = ui.app.ki.hub().clone();
        hub.hello(ME, "claude-code");
        ui.click_text("Claude-Zugriff");
        ui.claude_switch();
        ui.click_text("Schließen");
        ui.app.ki_release(&c, true);
        ui.frames(2);
        for keep in [false, true] {
            let (h, id) = (hub.clone(), c.id.clone());
            let t = std::thread::spawn(move || h.handle(ME, "open_session", &serde_json::json!({"connection": id, "purpose": "Nachsehen", "modes": ["screen", "terminal", "files"]})));
            let asking = || hub.views().iter().filter(|v| v.state == Zustand::Ask).count();
            (0..400).find(|_| (asking() == 3).then_some(()).or_else(|| Some(std::thread::sleep(Duration::from_millis(5))).filter(|_| false)).is_some()).expect("Fragen");
            ui.frames(2);
            assert_eq!(ui.all_text("Claude möchte auf „Werkstatt“ zugreifen").len(), 1, "eine Karte für alles");
            std::thread::sleep(Duration::from_millis(1300));
            // Nichts ist vorab angehakt, und ohne Haken lässt sich nichts erlauben
            ui.click_text("nur vom Gerät holen");
            ui.click_text("Ausgewählte erlauben");
            assert_eq!(asking(), 3);
            ui.click_text("Bild, Maus und Tastatur");
            ui.click_text("Dateien lesen und schreiben");
            ui.click_text("nur vom Gerät holen");
            ui.click_text("Ausgewählte erlauben");
            let now = |art: Art| hub.views().into_iter().filter(|v| v.art == art).max_by_key(|v| v.id).unwrap();
            assert!(now(Art::Screen).right == Recht::Control && now(Art::Files).right == Recht::View && matches!(now(Art::Terminal).state, Zustand::Ended(_)));
            for id in [now(Art::Screen).id, now(Art::Files).id] {
                let ((input, to), (from, mut out)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
                std::thread::spawn(move || {
                    let mut say = |s: Stand| {
                        let known = s == Stand::Running;
                        writeln!(out, "{}\n{}", Meldung::Geraet { key: "00ff 12ab".into(), known }.to_line(), Meldung::Stand(s).to_line()).unwrap();
                    };
                    for l in BufReader::new(input).lines().map_while(Result::ok) {
                        match Order::from_line(&l) {
                            Some(Order::Answer(Antwort::Password(p))) => say(if p.as_str() == "geheim" { Stand::Running } else { Stand::Password { wrong: true } }),
                            Some(_) => {}
                            None => say(Stand::Password { wrong: false }),
                        }
                    }
                });
                hub.attach_pipes(id, &Start::Rdp(Default::default()), Box::new(to), Box::new(BufReader::new(from)), Box::new(()));
            }
            let until = |ui: &mut Ui, text: &str, n: usize| {
                for _ in 0..200 {
                    if ui.all_text(text).len() == n {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                panic!("„{text}“ nicht {n}-mal zu sehen");
            };
            until(&mut ui, "Kennwort des RustDesk-Geräts (Claude bekommt es nicht zu sehen):", 1);
            if keep {
                ui.click_text("Im Tresor speichern");
            }
            ui.click_text("Kennwort");
            ui.text("geheim");
            ui.key(Key::Enter, Modifiers::NONE);
            until(&mut ui, "Zusehen", 2);
            assert_eq!(t.join().unwrap().unwrap().text.matches(": ready").count(), 2);
            ui.frames(2);
            assert_eq!(ui.app.data().rustdesk_password(ui.app.data().connections.last().unwrap()), keep.then_some("geheim"));
            assert_eq!(ui.app.data().connections.last().unwrap().rustdesk_device_key(), if keep { "00ff 12ab" } else { "" }, "der Schlüssel nur zusammen mit einem Kennwort");
            hub.views().iter().for_each(|v| hub.stop(v.id));
            // sonst gälte die Ablehnung des Terminals auch für den zweiten Durchgang
            hub.forget_refusals();
        }
        // Gesperrt und wieder offen steht es in der Datei
        let path = ui.app.vault_path.clone();
        assert!(!std::fs::read(&path).unwrap().windows(6).any(|w| w == b"geheim"), "nur verschlüsselt");
    }

    /// Am Gerät eine Art ohne Kennwort angenommen: Statt der großen Frage steht nur noch da, was dort fehlt
    #[test]
    #[cfg(all(ki_kern, feature = "rustdesk"))]
    fn claude_waits_for_the_next_accept() {
        use rmcore::ki::hub::Zustand;
        use rmcore::ki::leitung::{Meldung, Order, Stand, Start};
        use rmcore::ki::{Art, Recht};
        use std::io::{BufRead, BufReader, Write};
        const QUESTION: &str = "Kennwort des RustDesk-Geräts (Claude bekommt es nicht zu sehen):";
        const INSTEAD: &str = "Stattdessen Kennwort eingeben";
        const MORE: &str = "„Werkstatt“: Am Gerät noch einmal „Annehmen“ klicken";
        let mut ui = Ui::new();
        if !rmcore::session::available() {
            return;
        }
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        {
            let d = &mut ui.app.vault.as_mut().unwrap().data;
            d.rustdesk_session = rmcore::session::SessionServer { address: "rd.example".into(), key: "KEY=".into(), ..Default::default() };
            d.connections.push(c.clone());
        }
        const ME: &str = "0123456789abcdef";
        let hub = ui.app.ki.hub().clone();
        hub.hello(ME, "claude-code");
        ui.click_text("Claude-Zugriff");
        ui.claude_switch();
        ui.click_text("Schließen");
        ui.app.ki_release(&c, true);
        ui.frames(2);
        let (h, id) = (hub.clone(), c.id.clone());
        let t = std::thread::spawn(move || h.handle(ME, "open_session", &serde_json::json!({"connection": id, "purpose": "Nachsehen", "modes": ["screen", "terminal", "files"]})));
        let wait = |what: &str, f: &dyn Fn() -> bool| {
            for _ in 0..400 {
                if f() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}");
        };
        wait("Fragen", &|| hub.views().len() == 3);
        let v = hub.views();
        hub.decide(v[0].group, &v.iter().map(|v| (v.id, Recht::Control)).collect::<Vec<_>>());
        ui.frames(2);
        let state = |art: Art| hub.views().into_iter().find(|v| v.art == art).unwrap().state;
        // Der Test spielt das Gerät und sieht, was an die Sitzung ging
        let mut lines = Vec::new();
        for x in &v {
            let ((input, to), (from, out)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
            hub.attach_pipes(x.id, &Start::Rdp(Default::default()), Box::new(to), Box::new(BufReader::new(from)), Box::new(()));
            lines.push((BufReader::new(input).lines(), out));
        }
        let mut say = |n: usize, s: Stand| writeln!(lines[n].1, "{}", Meldung::Stand(s).to_line()).unwrap();
        let password = Stand::Password { wrong: false };
        (0..3).for_each(|n| say(n, password.clone()));
        let asked = |art: Art| state(art) == Zustand::Live(password.clone());
        wait("Kennwortfrage", &|| Art::ALL.into_iter().any(asked));
        let first = Art::ALL.into_iter().position(asked).unwrap();
        ui.frames(2);
        // Beide Wege stehen von Anfang an da
        assert!(ui.all_text(QUESTION).len() == 1 && ui.find_text(INSTEAD).is_none());
        assert!(ui.find_text("Oder am Gerät im RustDesk-Fenster auf „Annehmen“ (je nach Fassung „Akzeptieren“) klicken, dann geht es ohne Kennwort.").is_some());
        assert!(ui.find_text("Jede Art wird dort einzeln angenommen. Noch offen: Bild, Terminal und Dateien").is_some());
        // Angenommen wird die gefragte: Ihre Aufforderung ist weg, und für die übrigen steht nur der Hinweis da
        say(first, Stand::Running);
        wait("angenommen", &|| state(Art::ALL[first]) == Zustand::Live(Stand::Running));
        let rest: Vec<usize> = (0..3).filter(|n| *n != first).collect();
        wait("nächste", &|| rest.iter().any(|n| asked(Art::ALL[*n])));
        ui.frames(2);
        let open = |all: &[usize]| format!("Noch nicht angenommen: {}", all.iter().map(|n| Art::ALL[*n].short()).collect::<Vec<_>>().join(" und "));
        assert!(ui.find_text(QUESTION).is_none() && ui.all_text(MORE).len() == 1 && ui.find_text(&open(&rest)).is_some() && ui.find_text(INSTEAD).is_some());
        // Noch eine: Es bleibt eine übrig
        let second = *rest.iter().find(|n| asked(Art::ALL[**n])).unwrap();
        let last = *rest.iter().find(|n| **n != second).unwrap();
        say(second, Stand::Running);
        wait("letzte", &|| asked(Art::ALL[last]));
        ui.frames(2);
        assert!(ui.find_text(QUESTION).is_none() && ui.find_text(&open(&[last])).is_some());
        // Das Kennwort bleibt möglich, das Feld hat gleich den Fokus, und Getipptes landet nicht in der Suche
        ui.click_text(INSTEAD);
        assert!(ui.find_text(QUESTION).is_some() && ui.find_text(INSTEAD).is_none());
        ui.text("geheim");
        assert_eq!(ui.app.search, "");
        ui.key(Key::Enter, Modifiers::NONE);
        let sent = lines[last].0.by_ref().map_while(Result::ok).find_map(|l| Order::from_line(&l));
        assert!(matches!(sent, Some(Order::Answer(rmcore::ki::leitung::Antwort::Password(p))) if p.as_str() == "geheim"));
        writeln!(lines[last].1, "{}", Meldung::Stand(Stand::Running).to_line()).unwrap();
        assert_eq!(t.join().unwrap().unwrap().text.matches(": ready").count(), 3);
        ui.frames(2);
        assert!(ui.find_text(QUESTION).is_none() && ui.find_text(MORE).is_none() && ui.all_text("Zusehen").len() == 3);
    }

    /// Meldet ein Sitzungsfenster den Schlüssel des Geräts, kommt er zum gespeicherten Kennwort, sonst nirgendwohin
    #[test]
    fn device_keys_belong_to_a_password() {
        use rmcore::launch::DeviceKey;
        let mut ui = Ui::new();
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        let d = &mut ui.app.vault.as_mut().unwrap().data;
        d.rustdesk_session = rmcore::session::SessionServer { address: "rd.example".into(), key: "KEY=".into(), ..Default::default() };
        d.connections.push(c.clone());
        let mut learn = |host: &str, server: &str, key: &str| {
            ui.app.learn_device_key(DeviceKey { connection: c.id.clone(), host: host.into(), server: server.into(), key: key.into() });
            ui.app.data().connections.last().unwrap().clone()
        };
        assert!(learn("123456789", "KEY=", "00ff").options.is_empty(), "nichts gespeichert, nichts zu merken");
        ui.app.vault.as_mut().unwrap().data.connections.last_mut().unwrap().set_rustdesk_password("KEY=", "geheim");
        let mut learn = |host: &str, server: &str, key: &str| {
            ui.app.learn_device_key(DeviceKey { connection: c.id.clone(), host: host.into(), server: server.into(), key: key.into() });
            ui.app.data().connections.last().unwrap().clone()
        };
        assert_eq!(learn("987654321", "KEY=", "00ff").rustdesk_device_key(), "", "inzwischen eine andere ID");
        assert_eq!(learn("123456789", "ANDERER=", "00ff").rustdesk_device_key(), "", "inzwischen ein anderer Server");
        let before = learn("123456789", "ANDERER=", "00ff").modified;
        let new = learn("123 456 789", "KEY=", "00ff");
        assert!(new.rustdesk_device_key() == "00ff" && ts(&new.modified) == ts(&before) + 1, "verliert gegen jede Bearbeitung");
        assert_eq!(learn("123456789", "KEY=", "00ff"), new, "bekannt: kein erneutes Speichern");
        assert_eq!(Vault::unlock(&ui.app.vault_path, "Nur-ein-Test-1").unwrap().data.connections.last().unwrap().rustdesk_device_key(), "00ff");
        // Gesperrt: nichts
        ui.app.vault = None;
        ui.app.learn_device_key(DeviceKey { connection: c.id.clone(), host: "123456789".into(), server: "KEY=".into(), key: "11".into() });
    }

    /// Zusehen: nur auf Klick, nur ansehen, und das Bild ist mit der Sitzung weg
    #[test]
    #[cfg(ki_kern)]
    fn watching_claude() {
        use rmcore::ki::hub::Zustand;
        use rmcore::ki::leitung::{Meldung, Order, Stand, Start};
        use std::io::{BufRead, BufReader, Write};
        use std::sync::{Arc, Mutex};
        let mut ui = Ui::new();
        const ME: &str = "0123456789abcdef";
        let hub = ui.app.ki.hub().clone();
        hub.hello(ME, "claude-code");
        let gamma = ui.app.data().connections.iter().find(|c| c.name == "Gamma").unwrap().clone();
        ui.click_text("Claude-Zugriff");
        ui.claude_switch();
        let at = ui.all_text("Gamma").pop().expect("im Dialog");
        ui.click(at);
        ui.click_text("Schließen");
        assert!(ui.app.ki.allows(&gamma) && ui.app.dialogs.is_empty());
        let orders: Arc<Mutex<Vec<String>>> = Arc::default();
        // Sitzung bis „läuft“ bringen; die Gegenseite schreibt mit, was sie bekommt, und schickt auf Wunsch ein Bild
        let start = |ui: &mut Ui| {
            let h = hub.clone();
            let id = gamma.id.clone();
            let t = std::thread::spawn(move || h.handle(ME, "open_session", &serde_json::json!({"connection": id, "purpose": "Nachsehen"})));
            let ask = || {
                std::thread::sleep(Duration::from_millis(5));
                hub.views().iter().find(|v| v.state == Zustand::Ask).map(|v| v.id)
            };
            let id = (0..400).find_map(|_| ask()).expect("Frage");
            ui.frames(2);
            std::thread::sleep(Duration::from_millis(1300));
            ui.click_text("Erlauben");
            ui.frames(2);
            let ((input, to), (from, mut out)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
            let seen = orders.clone();
            std::thread::spawn(move || {
                let mut say = |m: Meldung| writeln!(out, "{}", m.to_line()).unwrap();
                for (n, l) in BufReader::new(input).lines().map_while(Result::ok).enumerate() {
                    if n == 0 {
                        say(Meldung::Stand(Stand::Running));
                        continue;
                    }
                    if Order::watch(&l) == Some(true) {
                        say(Meldung::Bild(crate::kibild::sight(&[90, 120, 200, 255].repeat(320 * 200), (320, 200)).unwrap()));
                    }
                    seen.lock().unwrap().push(l);
                }
            });
            hub.attach_pipes(id, &Start::Rdp(Default::default()), Box::new(to), Box::new(BufReader::new(from)), Box::new(()));
            t.join().unwrap().unwrap();
            ui.frames(2);
            id
        };
        let pictures = |ui: &Ui| ui.ctx.tex_manager().read().allocated().filter(|(_, m)| m.name == "claude-zusehen").count();
        let until = |ui: &mut Ui, what: &str, f: &dyn Fn(&mut Ui) -> bool| {
            for _ in 0..200 {
                ui.frames(1);
                if f(ui) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}");
        };
        let id = start(&mut ui);
        assert!(ui.app.ki.watching() == 0 && orders.lock().unwrap().is_empty(), "öffnet sich nie von selbst");
        ui.click_text("Zusehen");
        until(&mut ui, "Bild", &|ui| pictures(ui) == 1);
        assert!(ui.app.ki.watching() == 1 && ui.all_text("Beenden").len() == 2, "Beenden auch im Fenster");
        // Klicks und Tasten im Bild erreichen die Sitzung nicht
        let stop = ui.all_text("Beenden").pop().unwrap();
        ui.click(stop + egui::vec2(-60.0, 200.0));
        ui.text("abc");
        ui.key(Key::A, Modifiers::NONE);
        assert_eq!(*orders.lock().unwrap(), [r#"{"watch":true}"#]);
        // Beendet aus dem Fenster heraus: kein Bild mehr, der Grund steht da
        let stop = ui.all_text("Beenden").pop().unwrap();
        ui.click(stop);
        ui.frames(2);
        assert!(matches!(hub.views().iter().find(|v| v.id == id).unwrap().state, Zustand::Ended(_)) && pictures(&ui) == 0);
        assert!(ui.find_text("Die Sitzung ist beendet: Der Nutzer hat die Sitzung beendet.").is_some());
        let close = ui.all_text("Schließen").pop().unwrap();
        ui.click(close);
        ui.frames(2);
        assert_eq!(ui.app.ki.watching(), 0);
        // Sperren schließt es, und es kommt danach nicht von selbst wieder
        start(&mut ui);
        ui.click_text("Zusehen");
        until(&mut ui, "Bild", &|ui| pictures(ui) == 1);
        ui.app.lock_vault();
        assert!(ui.app.ki.watching() == 0);
    }

    #[test]
    fn rdp_client_names() {
        let mut d = Vec::new();
        assert_eq!(rdp_client_name(&d, true), rmcore::rdpsession::SYSTEM_NAME);
        assert_eq!(rdp_client_name(&d, false), "IronRDP");
        set_setting(&mut d, "client", Some("builtin"));
        assert_eq!(rdp_client_name(&d, true), "IronRDP");
    }

    /// RustDesk-Verbindungen: in der Suche auch über die ID in Dreiergruppen, Detailbereich und Geräteliste ohne Absturz,
    /// Dateiübertragung nur für RustDesk
    #[test]
    #[cfg(feature = "rustdesk")]
    fn rustdesk_connections() {
        let mut ui = Ui::new();
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host, c.notes) = ("Werkstatt".into(), "123456789".into(), "Halle 2".into());
        ui.app.vault.as_mut().unwrap().data.connections.push(c);
        ui.frames(2);
        ui.text("123 456");
        assert_eq!(ui.shown(), ["Werkstatt"]);
        ui.app.search = "rustdesk".into();
        assert_eq!(ui.shown(), ["Werkstatt"]);
        ui.app.search.clear();
        ui.frames(2);
        // alle fünf gewählt: Detailbereich für mehrere
        ui.app.selected = ui.app.data().connections.iter().map(|c| c.id.clone()).collect();
        ui.frames(2);
        assert_eq!(ui.selected().len(), 5);
        // ohne eine RustDesk-Verbindung in der Auswahl startet nichts
        ui.app.selected = ui.app.data().connections.iter().filter(|c| !c.is_rustdesk()).map(|c| c.id.clone()).collect();
        ui.app.start_selected(None, rustdesk::Action::Files);
        assert!(ui.app.status.is_empty() && ui.app.dialogs.is_empty() && ui.app.pending_connect.is_empty());
        // Kopie: gehört dem Benutzer und folgt dem Server nicht
        let id = {
            let d = &mut ui.app.vault.as_mut().unwrap().data;
            let c = d.connections.iter_mut().find(|c| c.is_rustdesk()).unwrap();
            c.server = Some(ServerCopy { id: c.host.clone(), guid: "g".into(), name: c.name.clone(), notes: String::new() });
            c.id.clone()
        };
        ui.app.selected = [id].into();
        ui.frames(2);
        ui.app.duplicate_selected();
        assert!(matches!(ui.app.dialogs.last(), Some(Dialog::Connection(e)) if e.conn.server.is_none() && e.conn.is_rustdesk()));
        ui.app.dialogs.clear();
        // ohne eingerichteten Server fragt die Geräteliste nichts ab
        let ctx = ui.ctx.clone();
        ui.app.open_devices(&ctx);
        assert!(matches!(ui.app.dialogs.last(), Some(Dialog::Devices(d)) if d.note.is_empty()));
    }

    /// Ist zu einer Verbindung schon ein Fenster offen, wird vor einem weiteren gefragt
    #[test]
    fn asks_before_connecting_twice() {
        let mut ui = Ui::new();
        // Ohne eingetragenen Server endet der Start einer RustDesk-Verbindung mit einer Meldung, ohne ein Programm zu öffnen
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        let device = c.id.clone();
        ui.app.vault.as_mut().unwrap().data.connections.push(c);
        ui.frames(2);
        let asked = |ui: &Ui| matches!(ui.app.dialogs.last(), Some(Dialog::AlreadyOpen { .. }));
        ui.click(ui.row("Alpha"));
        let alpha = ui.app.selected.iter().next().unwrap().clone();
        let open = ui.app.launcher.open.clone();
        let window = open.enter(&alpha, rustdesk::Action::Control);
        ui.app.connect_selected(None);
        ui.frames(8);
        assert!(asked(&ui), "{} Dialoge, Status „{}“", ui.app.dialogs.len(), ui.app.status);
        assert_eq!(ui.app.status, "");
        assert!(ui.find_text("Zu „Alpha“ ist schon ein Fenster offen. Noch eine neue Verbindung aufbauen?").is_some());
        // Abbrechen: es bleibt nichts liegen
        ui.click_text("Abbrechen");
        assert!(ui.app.dialogs.is_empty() && ui.app.pending_connect.is_empty() && ui.app.status.is_empty());
        // das offene Fenster genügt
        ui.app.connect_selected(None);
        ui.app.handle(Outcome::AlreadyOpen { again: false });
        assert!(ui.app.dialogs.is_empty() && ui.app.pending_connect.is_empty() && ui.app.status.is_empty());
        drop(window);
        if !fassung::RUSTDESK {
            return;
        }
        ui.app.selected = [device.clone()].into();
        let screen = open.enter(&device, rustdesk::Action::Control);
        ui.app.connect_selected(None);
        ui.frames(8);
        assert!(asked(&ui) && ui.app.status.is_empty());
        ui.click_text("Neue Verbindung aufbauen");
        assert!(ui.app.status.starts_with("Starte RustDesk „Werkstatt“") && !asked(&ui), "{}", ui.app.status);
        // Dateien sind ein anderes Fenster als das Bild: dafür keine Frage
        ui.app.status.clear();
        ui.app.dialogs.clear();
        ui.app.start_selected(None, rustdesk::Action::Files);
        assert!(!ui.app.status.is_empty() && !asked(&ui));
        // Fenster zu, während die Frage steht: „Zum offenen Fenster“ verbindet dann neu
        assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(10)); open.find(&device, rustdesk::Action::Files).is_none() }));
        ui.app.dialogs.clear();
        ui.app.connect_selected(None);
        assert!(asked(&ui));
        ui.app.status.clear();
        drop(screen);
        assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(10)); open.find(&device, rustdesk::Action::Control).is_none() }));
        ui.app.handle(Outcome::AlreadyOpen { again: false });
        assert!(ui.app.status.starts_with("Starte RustDesk") && !asked(&ui));
    }

    /// Online-Anzeige in der Liste, im Detailbereich und in der Geräteliste des Servers; ohne Antwort steht dort nichts davon
    #[test]
    fn rustdesk_devices_show_whether_they_are_online() {
        if !fassung::RUSTDESK {
            return;
        }
        let mut ui = Ui::new();
        for (name, host) in [("Werkstatt", "123456789"), ("Lager", "987654321")] {
            let mut c = Connection::new(RUSTDESK);
            (c.name, c.host) = (name.into(), host.into());
            ui.app.vault.as_mut().unwrap().data.connections.push(c);
        }
        ui.frames(2);
        assert!(ui.find_text("online").is_none() && ui.find_text("offline").is_none());
        assert_eq!(ui.all_text("fragt nach Kennwort").len(), 2);
        ui.app.online = Online::with(ui.app.data(), &[("123456789", true), ("987654321", false)], &[]);
        assert_eq!((ui.all_text("online").len(), ui.all_text("offline").len(), ui.all_text("fragt nach Kennwort").len()), (1, 1, 2));
        // die Uhrzeit kann beim Test über Mitternacht springen, das Datum von vor drei Tagen nicht
        ui.app.online = Online::with(ui.app.data(), &[("123456789", true), ("987654321", false)], &[("987654321", 72)]);
        let day = (chrono::Local::now() - chrono::TimeDelta::hours(72)).format("%d.%m.%Y").to_string();
        assert!(ui.find_text(&format!("zuletzt online am {day}")).is_some());
        ui.click(ui.row("Werkstatt"));
        assert_eq!(ui.all_text("online").len(), 2, "auch im Detailbereich");
        // Geräteliste des Servers: gilt auch für noch nicht übernommene Geräte
        let device = |id: &str, last: &str| rdserver::Device { id: id.into(), last_online: last.into(), ..Default::default() };
        let listing = rdserver::Listing { devices: vec![device("123456789", ""), device("700100200", "2026-05-04T10:20:30")], complete: true, ..Default::default() };
        ui.app.online = Online::with(ui.app.data(), &[("123456789", true), ("700100200", false)], &[]);
        ui.app.dialogs.push(Dialog::Devices(Box::new(DeviceDlg::with(Ok(listing)))));
        let d = &mut ui.app.vault.as_mut().unwrap().data;
        (d.rustdesk_server, d.rustdesk_token) = ("https://rd.example".into(), "x".into());
        let ctx = ui.ctx.clone();
        ui.app.online_tick(&ctx);
        let Some(Dialog::Devices(d)) = ui.app.dialogs.last() else { panic!() };
        assert_eq!((d.ids().count(), d.states.get("123456789"), d.states.get("700100200")), (2, Some(&crate::online::Status::Online), Some(&crate::online::Status::Offline(None))));
        assert!(ui.app.online.all().len() == 2 && ui.app.data().connections.iter().filter(|c| ui.app.online.of(c).is_some()).count() == 1);
    }

    /// „RustDesk verwenden“ abgewählt: nichts davon ist zu sehen, zu starten oder versehentlich zu löschen, aber alles noch da
    #[test]
    fn rustdesk_can_be_switched_off() {
        let mut ui = Ui::new();
        let mut c = Connection::new(RUSTDESK);
        (c.name, c.host) = ("Werkstatt".into(), "123456789".into());
        let id = c.id.clone();
        let all = ui.shown().len() + 1;
        ui.app.vault.as_mut().unwrap().data.connections.push(c);
        ui.frames(2);
        assert_eq!(ui.shown().len(), if fassung::RUSTDESK { all } else { all - 1 });
        ui.app.selected = [id.clone()].into();
        // In der Fassung ohne RustDesk gilt das alles auch ohne den Schalter
        ui.app.vault.as_mut().unwrap().data.rustdesk_off = fassung::RUSTDESK;
        ui.frames(2);
        assert!(ui.app.selected.is_empty(), "Unsichtbares bleibt nicht gewählt");
        assert_eq!(ui.shown().len(), all - 1);
        ui.app.search = "123456789".into();
        assert!(ui.shown().is_empty());
        ui.app.search.clear();
        // auch wenn die Id noch irgendwo steht: es startet nichts
        ui.app.selected = [id.clone()].into();
        ui.app.connect_selected(None);
        ui.app.pending_connect.push(Pending { id: id.clone(), cred: None, action: rustdesk::Action::Control, again: false });
        ui.app.process_pending(None);
        assert!(ui.app.status.is_empty() && ui.app.dialogs.is_empty() && ui.app.pending_connect.is_empty());
        // nur noch RustDesk im Tresor: Startseite statt leerer Liste
        ui.app.vault.as_mut().unwrap().data.connections.retain(|c| c.is_rustdesk());
        ui.frames(2);
        ui.app.vault.as_mut().unwrap().data.rustdesk_off = false;
        ui.frames(2);
        assert_eq!(ui.shown().len(), usize::from(fassung::RUSTDESK));
    }

    #[test]
    fn arrow_keys_walk_through_the_list() {
        let mut ui = Ui::new();
        assert_eq!(ui.shown(), ["Alpha", "Beta", "Gamma", "Delta"]);
        ui.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Alpha"]);
        ui.key(Key::ArrowDown, Modifiers::NONE);
        ui.key(Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(ui.selected(), ["Beta", "Gamma"]);
        ui.key(Key::End, Modifiers::NONE);
        ui.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Delta"]);
        ui.key(Key::Home, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Alpha"]);
        ui.key(Key::A, Modifiers::COMMAND);
        assert_eq!(ui.selected().len(), 4);
    }

    #[test]
    fn folders_in_the_list_fold() {
        let mut ui = Ui::new();
        let open = |ui: &Ui| ui.app.open_rows().into_iter().map(|c| c.name).collect::<Vec<_>>();
        // Überschrift; derselbe Text steht auch im Detailbereich
        let nord = |ui: &Ui| ui.ctx.read_response(egui::Id::unique(("gruppe", "Kunden / Nord"))).unwrap().rect.center();
        ui.click(ui.row("Alpha"));
        let at = nord(&ui);
        ui.click(at);
        assert_eq!(open(&ui), ["Gamma", "Delta"]);
        assert!(ui.find_text("Alpha").is_none() && ui.app.selected.is_empty(), "Unsichtbares bleibt nicht gewählt");
        // Tasten überspringen Eingeklapptes
        ui.key(Key::Home, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Gamma"]);
        ui.app.selected.clear();
        ui.key(Key::End, Modifiers::NONE);
        assert_eq!(ui.selected(), ["Delta"]);
        ui.key(Key::A, Modifiers::COMMAND);
        assert_eq!(ui.selected(), ["Gamma", "Delta"]);
        // die Suche findet auch dort, danach ist wieder eingeklappt
        ui.app.search = "alpha".into();
        ui.frames(2);
        assert!(ui.find_text("alpha.example").is_some());
        ui.app.search.clear();
        ui.frames(2);
        assert_eq!(open(&ui), ["Gamma", "Delta"]);
        // im Ordner selbst gibt es keine Überschrift, also auch nichts Eingeklapptes
        ui.app.go(View::Folder, "Kunden / Nord");
        assert_eq!(open(&ui), ["Alpha", "Beta"]);
        ui.app.go(View::Recent, "");
        assert_eq!(open(&ui), ["Alpha", "Delta", "Beta"]);
        ui.app.go(View::Folder, "");
        ui.frames(2);
        // hineingeschoben: der Ordner geht auf
        let gamma = ui.app.data().connections.iter().find(|c| c.name == "Gamma").unwrap().id.clone();
        ui.app.selected.clear();
        ui.app.move_selected(&gamma, "Kunden / Nord");
        ui.frames(2);
        assert_eq!(open(&ui), ["Alpha", "Beta", "Gamma", "Delta"]);
        assert_eq!(ui.selected(), ["Gamma"]);
        // alle auf einmal, und wieder auf
        ui.app.close_groups(&["Kunden / Nord".into(), String::new()], true);
        ui.frames(2);
        assert!(open(&ui).is_empty() && ui.find_text("Ohne Ordner").is_some());
        ui.key(Key::ArrowDown, Modifiers::NONE);
        assert!(ui.app.selected.is_empty());
        let at = nord(&ui);
        ui.click(at);
        assert_eq!(open(&ui), ["Alpha", "Beta", "Gamma"]);
    }

    #[test]
    fn views_and_hidden_selection() {
        let mut ui = Ui::new();
        ui.click(ui.row("Gamma"));
        ui.app.go(View::Recent, "");
        ui.frames(2);
        assert_eq!(ui.shown(), ["Alpha", "Delta", "Beta"], "neueste zuerst, nie Verwendetes fehlt");
        assert!(ui.app.selected.is_empty(), "Unsichtbares bleibt nicht gewählt");
        ui.app.go(View::Loose, "");
        assert_eq!(ui.shown(), ["Delta"]);
        ui.app.go(View::Folder, "Kunden");
        assert_eq!(ui.shown(), ["Alpha", "Beta"]);
    }

    #[test]
    fn dragging_moves_into_a_folder() {
        let mut ui = Ui::new();
        let from = ui.row("Delta");
        // Ordner „Zentrale“ in der Seitenleiste suchen: Zeile für Zeile anklicken
        let mut to = None;
        for y in (150..420).step_by(12) {
            let pos = egui::pos2(110.0, y as f32);
            ui.click(pos);
            if ui.app.selected_folder == "Zentrale" {
                to = Some(pos);
                break;
            }
        }
        ui.app.go(View::Folder, "");
        ui.frames(2);
        let to = to.expect("Ordner nicht gefunden");
        let before = ui.app.data().connections.iter().find(|c| c.name == "Delta").unwrap().modified.clone();
        ui.frame(vec![Event::PointerMoved(from)]);
        ui.button(from, true);
        ui.frame(vec![Event::PointerMoved(from + (to - from) * 0.5)]);
        ui.frame(vec![Event::PointerMoved(to)]);
        ui.frames(1);
        ui.button(to, false);
        ui.frames(2);
        let c = ui.app.data().connections.iter().find(|c| c.name == "Delta").unwrap().clone();
        assert_eq!(c.group, "Zentrale");
        assert_ne!(c.modified, before, "Verschieben muss beim Abgleich mitwandern");
        // noch einmal in denselben Ordner: keine Änderung
        ui.app.move_selected(&c.id, "Zentrale");
        assert_eq!(ui.app.data().connections.iter().find(|x| x.id == c.id).unwrap().modified, c.modified);
    }

    /// Doppelklick auf den Text einer Zeile und der Knopf „Verbinden“ starten genau einmal. Die Zugangsdaten verweisen auf
    /// eine unbekannte Quelle: statt einer Sitzung öffnet sich je Startversuch eine Meldung.
    #[test]
    fn double_click_and_button_connect_once() {
        let mut ui = Ui::new();
        let cred = Credential { name: "Fremd".into(), user_name: "x".into(), source: "gibt-es-nicht".into(), source_id: "1".into(), ..Credential::new() };
        let data = &mut ui.app.vault.as_mut().unwrap().data;
        for c in data.connections.iter_mut() {
            c.credential_id = cred.id.clone();
        }
        data.credentials.push(cred);
        ui.frames(2);
        let row = ui.row("Alpha");
        ui.click(row);
        assert_eq!(ui.app.dialogs.len(), 0, "ein einfacher Klick wählt nur aus");
        let twice = |ui: &mut Ui, pos: Pos2| {
            ui.time += 1.0;
            ui.frame(vec![Event::PointerMoved(pos)]);
            ui.frames(1);
            for pressed in [true, false, true, false] {
                ui.button(pos, pressed);
            }
            ui.frames(2);
            std::mem::take(&mut ui.app.dialogs).len()
        };
        assert_eq!(twice(&mut ui, row), 1, "Doppelklick auf die Zeile");
        let id = ui.app.data().connections[0].id.clone();
        let rect = ui.ctx.read_response(egui::Id::unique(("verbindung", &id))).unwrap().rect;
        assert_eq!(twice(&mut ui, egui::pos2(rect.right() - 60.0, rect.center().y)), 1, "Doppelklick auf den Knopf");
        assert_eq!(ui.selected(), ["Alpha"]);
        // Enter in der Suche: Zwei Starts wären auch zwei Anmeldungen mit demselben gespeicherten Kennwort.
        // Gezählt wird, was auf den Passwortmanager wartet; eine Meldung würde den zweiten Start verdecken.
        let p = rmcore::pm::Provider::Passbolt;
        ui.app.vault.as_mut().unwrap().data.credentials.iter_mut().for_each(|c| c.source = p.source().into());
        ui.app.pm_unlocking.insert(p);
        ui.text("alpha");
        ui.key(Key::Enter, Modifiers::NONE);
        ui.frames(2);
        assert_eq!(ui.app.pm_waiting.get(&p).map(Vec::len), Some(1), "Enter in der Suche");
    }

    /// Startbildschirm ohne eigenen Tresor; gezeichnet wird das ganze Programm
    struct Start {
        ctx: egui::Context,
        app: App,
        time: f64,
        dir: PathBuf,
    }

    impl Drop for Start {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Tresor des Remote Managers 1.2.0 mit erfundenen Beispieldaten
    const OLD_VAULT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/remote-manager-1.2.0.rmv");
    const OLD_PASSWORD: &str = "Messung-Wegwerf-1";

    impl Start {
        fn new() -> Start {
            let dir = std::env::temp_dir().join(format!("rm-start-{}", new_id()));
            std::fs::create_dir_all(&dir).unwrap();
            let ctx = egui::Context::default();
            let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), dir.join("neu.rmv"), rmcore::update::Updater::new(&dir, false), Vec::new());
            app.look = Look { theme: egui::ThemePreference::Light, zoom: 1.0 };
            app.look.apply(&ctx);
            // Tests fassen den Schlüsselspeicher des Systems nicht an
            app.lock.remember = false;
            let mut s = Start { ctx, app, time: 0.0, dir };
            s.frames(START_SIZE, 4);
            s
        }

        fn frame(&mut self, size: [f32; 2], events: Vec<Event>) {
            self.time += 0.05;
            let input = RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size.into())), time: Some(self.time), events, focused: true, ..Default::default() };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::logic(app, ui.ctx(), &mut frame);
                eframe::App::ui(app, ui, &mut frame);
            });
            out.textures_delta.clear();
        }

        fn frames(&mut self, size: [f32; 2], n: usize) {
            for _ in 0..n {
                self.frame(size, vec![]);
            }
        }

        /// Master-Passwort eintippen (das Feld hat den Fokus), Enter, und das Lesen im Hintergrund abwarten
        fn password(&mut self, text: &str) {
            self.frames(START_SIZE, 3);
            self.frame(START_SIZE, vec![Event::Text(text.into())]);
            for pressed in [true, false] {
                self.frame(START_SIZE, vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
            }
            let end = Instant::now() + Duration::from_secs(60);
            while self.app.vault.is_none() && self.error().is_empty() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
                self.frames(START_SIZE, 1);
            }
        }

        fn error(&self) -> String {
            match self.app.dialogs.last() {
                Some(Dialog::Takeover(d)) => d.error.clone(),
                _ => String::new(),
            }
        }

        /// Der neue Tresor ist angelegt, gefüllt, geöffnet und gespeichert; der alte unverändert
        fn check(&self, old: &[u8]) {
            let source = Vault::read_remote_manager(OLD_VAULT.as_ref(), OLD_PASSWORD).unwrap();
            assert!(!source.connections.is_empty());
            assert_eq!(self.app.data().connections.len(), source.connections.len());
            assert!(matches!(self.app.dialogs.as_slice(), [Dialog::Message { text, .. }] if text.contains("übernommen")));
            let saved = Vault::unlock_as_is(&self.dir.join("neu.rmv"), OLD_PASSWORD).unwrap();
            assert_eq!(saved.data.connections.len(), source.connections.len());
            assert_eq!(saved.data.credentials.len(), source.credentials.len());
            assert_eq!(saved.data.default_rdp_credential_id, source.default_rdp_credential_id);
            assert!(self.app.nc.is_none() && self.app.od.is_none(), "nichts wird mit der Datei des Remote Managers abgeglichen");
            assert_eq!(std::fs::read(OLD_VAULT).unwrap(), old);
        }
    }

    /// „Jetzt aktualisieren“ startet nur neu, wenn nichts offen ist, und der Hinweis nach dem Update verschwindet wieder
    #[test]
    fn update_waits_for_the_user() {
        use rmcore::update::{Version, View};
        let version = Version::parse("99.0.0").unwrap();
        let mut s = Start::new();
        s.app.vault = Some(Vault::create(&s.dir.join("neu.rmv"), "Nur-ein-Test-1").unwrap());
        s.app.update.updater.show(View::Ready(version));
        s.frames(START_SIZE, 3);
        assert!(s.app.dialogs.is_empty(), "von selbst geschieht nichts");
        let press = |s: &Start| s.app.update.updater.fetch_now(&(std::sync::Arc::new(|| {}) as rmcore::launch::Notify));

        // ein offener Dialog könnte Eingaben enthalten
        s.app.dialogs.push(Dialog::Message { title: "Offen".into(), text: "bleibt".into() });
        press(&s);
        s.frames(START_SIZE, 3);
        assert_eq!(s.app.dialogs.len(), 1);
        s.app.dialogs.clear();
        s.frames(START_SIZE, 2);
        // hier liegt nichts Echtes bereit: Meldung statt Neustart
        assert!(matches!(s.app.dialogs.as_slice(), [Dialog::Message { title, .. }] if title == "Nicht aktualisiert"));
        s.app.dialogs.clear();

        // Gegenstelle verbunden: Es bleibt alles, wie es ist
        if fassung::RUSTDESK {
            s.app.share.pretend_in_use();
            press(&s);
            s.frames(START_SIZE, 2);
            assert!(matches!(s.app.dialogs.as_slice(), [Dialog::Message { title, text }] if title == "Noch nicht aktualisiert" && text.contains("verbunden")));
        }

        // Einstellungen: der Schalter gilt erst mit „Übernehmen“ und ist eine Änderung
        s.app.dialogs.clear();
        s.app.open_defaults(0);
        let Some(Dialog::Defaults(e)) = s.app.dialogs.last() else { panic!() };
        assert!(e.untouched() && e.auto_changed().is_none());
    }

    /// Der Knopf auf dem Startbildschirm ist auch im kleinsten Fenster erreichbar, und die Übernahme legt den Tresor an
    #[test]
    fn start_screen_takes_over() {
        let old = std::fs::read(OLD_VAULT).unwrap();
        for size in [START_SIZE, MIN_SIZE] {
            let mut s = Start::new();
            assert!(s.app.lock.mode == LockMode::Create);
            let x = size[0] / 2.0;
            s.frame(size, vec![Event::PointerMoved(egui::pos2(x, 200.0))]);
            if size == MIN_SIZE {
                s.frame(size, vec![Event::MouseWheel { source: egui::MouseWheelSource::Wheel, unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -90.0), phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE }]);
                s.frames(size, 20);
            }
            for y in (300..size[1] as i32).step_by(10) {
                let pos = egui::pos2(x, y as f32);
                s.frame(size, vec![Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    s.frame(size, vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
                }
                s.time += 1.0;
                if !s.app.dialogs.is_empty() {
                    break;
                }
            }
            assert!(matches!(s.app.dialogs.last(), Some(Dialog::Takeover(_))), "Knopf nicht gefunden ({size:?})");
            assert!(!s.app.vault_path.exists(), "vor der Übernahme wird nichts angelegt");
        }

        let mut s = Start::new();
        s.app.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::for_new_vault(Some(OLD_VAULT.into()), false))));
        s.password("falsch-falsch");
        assert!(!s.error().is_empty() && s.app.vault.is_none() && !s.app.vault_path.exists());
        s.app.dialogs.clear();
        s.app.dialogs.push(Dialog::Takeover(Box::new(TakeoverDlg::for_new_vault(Some(OLD_VAULT.into()), false))));
        s.password(OLD_PASSWORD);
        s.check(&old);
    }

    /// „Aus Nextcloud laden“ mit dem Tresor des Remote Managers: weiter mit der Übernahme statt einer Fehlermeldung
    #[test]
    fn downloaded_remote_manager_vault_is_taken_over() {
        let old = std::fs::read(OLD_VAULT).unwrap();
        let mut s = Start::new();
        s.app.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(true))));
        assert!(s.app.install_downloaded(Cloud::Nextcloud, "RemoteManager/vault.rmv", Ok(Some((old.clone(), "etag".into())))).is_none());
        assert!(matches!(s.app.dialogs.as_slice(), [Dialog::Takeover(_)]) && !s.app.vault_path.exists());
        s.password(OLD_PASSWORD);
        s.check(&old);
        // Unlesbares bleibt eine Fehlermeldung
        let mut s = Start::new();
        s.app.dialogs.push(Dialog::NcConnect(Box::new(NcConnect::new(true))));
        assert!(s.app.install_downloaded(Cloud::Nextcloud, "x.rmv", Ok(Some((b"Unsinn".to_vec(), String::new())))).is_none());
        assert!(matches!(s.app.dialogs.as_slice(), [Dialog::NcConnect(_)]) && !s.app.vault_path.exists());
    }
}
