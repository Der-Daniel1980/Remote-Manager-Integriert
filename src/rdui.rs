//! Dialoge rund um RustDesk: Geräte vom Server übernehmen und abgleichen, Tresor des Remote Managers übernehmen.

use crate::dialogs::{error_line, escape_pressed, modal, NewVault, Outcome};
use crate::online::Status;
use crate::widgets::*;
use eframe::egui::{self, RichText};
use rmcore::model::*;
use rmcore::rdserver::{self, Device, Known, Listing};
use rmcore::takeover;
use rmcore::vault::Vault;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Ergebnisfach eines Hintergrundauftrags. Schließt sich der Dialog (auch durch „Sperren“), verfällt das Ergebnis mit ihm.
pub type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;

pub fn in_background<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Slot<T> {
    let slot: Slot<T> = Arc::new(Mutex::new(None));
    let (result, ctx) = (slot.clone(), ctx.clone());
    std::thread::spawn(move || {
        let r = work();
        *result.lock().unwrap() = Some(r);
        ctx.request_repaint();
    });
    slot
}

pub fn finished<T>(slot: &mut Option<Slot<T>>) -> Option<Result<T, String>> {
    let r = slot.as_ref()?.lock().unwrap().take()?;
    *slot = None;
    Some(r)
}

// ---------------- Geräte vom RustDesk-Server ----------------

/// Vorgeschlagener Ordner für übernommene Geräte
const FOLDER: &str = "RustDesk";
const ROW: f32 = 46.0;

pub struct DeviceDlg {
    running: Option<Slot<Listing>>,
    listing: Option<Listing>,
    error: String,
    /// Ergebnis der letzten Übernahme bzw. des letzten Abgleichs
    pub note: String,
    search: String,
    /// angehakte Geräte (RustDesk-IDs)
    chosen: BTreeSet<String>,
    folder: String,
    subfolders: bool,
    /// schon vorhandene ausblenden
    only_new: bool,
    /// Fehlt ein Gerät, ist nicht bekannt, ob es online ist
    pub states: HashMap<String, Status>,
}

impl DeviceDlg {
    pub fn new() -> Self {
        DeviceDlg { running: None, listing: None, error: String::new(), note: String::new(), search: String::new(), chosen: BTreeSet::new(), folder: FOLDER.into(), subfolders: true, only_new: false, states: HashMap::new() }
    }

    /// Alle geladenen Geräte
    pub fn ids(&self) -> impl Iterator<Item = String> {
        self.listing.iter().flat_map(|l| l.devices.iter().map(|d| d.id.clone()))
    }

    /// Mit vorgegebenem Ergebnis (Bildschirmfotos und Tests)
    #[cfg(test)]
    pub fn with(result: Result<Listing, String>) -> Self {
        let mut d = Self::new();
        match result {
            Ok(l) => d.listing = Some(l),
            Err(e) => d.error = e,
        }
        d
    }

    /// Liste im Hintergrund holen
    pub fn load(&mut self, ctx: &egui::Context, data: &VaultData) {
        if self.running.is_some() || !configured(data) {
            return;
        }
        self.error.clear();
        self.note.clear();
        match rdserver::Server::of(data) {
            Ok(server) => self.running = Some(in_background(ctx, move || rdserver::fetch(&server))),
            Err(e) => self.error = e,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, data: &VaultData) -> Outcome {
        match finished(&mut self.running) {
            Some(Ok(l)) => {
                self.chosen.retain(|id| l.devices.iter().any(|d| &d.id == id));
                self.listing = Some(l);
            }
            Some(Err(e)) => self.error = e,
            None => {}
        }
        modal(ctx, "devices", 860.0, "Geräte vom RustDesk-Server", |ui| {
            if !configured(data) {
                return self.not_configured(ui);
            }
            let mut out = Outcome::Keep;
            let known = Known::of(data);
            let busy = self.running.is_some();
            let linked = data.connections.iter().filter(|c| c.server.is_some()).count();
            ui.horizontal(|ui| {
                // search_field zieht 40 Punkte ab
                let w = ui.available_width() - button_width(ui, "Neu laden") - 8.0 + 40.0;
                search_field(ui, &mut self.search, "Name, ID, Benutzer, Gruppe …", w).aid("txtDeviceSearch");
                if ui.add_enabled(!busy, egui::Button::new("Neu laden")).aid("btnDeviceReload").clicked() {
                    self.load(ctx, data);
                }
            });
            // feste Höhe: der Dialog soll beim Laden und Suchen nicht springen
            let extra = 60.0 * f32::from(u8::from(self.listing.as_ref().is_some_and(|l| !l.warnings.is_empty()))) + if self.error.is_empty() { 0.0 } else { 40.0 };
            let height = (ctx.content_rect().height() - 390.0 - extra).clamp(100.0, 460.0);
            let shown: Vec<usize> = match &self.listing {
                Some(l) => (0..l.devices.len()).filter(|i| l.devices[*i].matches(&self.search) && !(self.only_new && known.has(&l.devices[*i]))).collect(),
                None => Vec::new(),
            };
            let fresh: Vec<String> = self.listing.iter().flat_map(|l| shown.iter().map(|i| &l.devices[*i])).filter(|d| !known.has(d)).map(|d| d.id.clone()).collect();
            ui.horizontal(|ui| {
                let mut all = !fresh.is_empty() && fresh.iter().all(|id| self.chosen.contains(id));
                if ui.add_enabled(!fresh.is_empty(), egui::Checkbox::new(&mut all, "Alle neuen in dieser Ansicht")).aid("chkDeviceAll").changed() {
                    for id in &fresh {
                        if all {
                            self.chosen.insert(id.clone());
                        } else {
                            self.chosen.remove(id);
                        }
                    }
                }
                ui.checkbox(&mut self.only_new, "Nur neue zeigen").aid("chkDeviceNew");
                if let Some(l) = &self.listing {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let new = l.devices.iter().filter(|d| !known.has(d)).count();
                        ui.label(RichText::new(format!("{} von {} Geräten, {new} neu", shown.len(), l.devices.len())).small().color(muted(ui))).aid("lblDeviceCount");
                    });
                }
            });
            inset(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(height);
                match &self.listing {
                    Some(l) if !shown.is_empty() => {
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, shown.len(), |ui, range| {
                            for i in range {
                                let d = &l.devices[shown[i]];
                                let status = self.states.get(&d.id).map(|s| s.or_seen(d.last_online_at()));
                                device_row(ui, d, known.has(d), status, &mut self.chosen);
                            }
                        });
                    }
                    listing => {
                        ui.vertical_centered(|ui| {
                            ui.add_space(height / 2.0 - 16.0);
                            if busy {
                                ui.horizontal(|ui| {
                                    ui.add_space(ui.available_width() / 2.0 - 110.0);
                                    ui.spinner();
                                    ui.label("Geräteliste wird gelesen …");
                                });
                            } else if listing.is_some() {
                                ui.label(RichText::new("Keine passenden Geräte.").color(muted(ui)));
                            } else {
                                ui.label(RichText::new("Noch nichts geladen.").color(muted(ui)));
                            }
                        });
                    }
                }
            });
            if let Some(l) = &self.listing {
                if !l.warnings.is_empty() {
                    let text = l.warnings.join(" · ");
                    ui.add(egui::Label::new(RichText::new(format!("Unvollständig – {text}")).small().color(err_color(ui))).truncate()).on_hover_text(l.warnings.join("\n"));
                }
            }
            ui.horizontal(|ui| {
                ui.label("In Ordner");
                ui.add(egui::TextEdit::singleline(&mut self.folder).desired_width(230.0).hint_text("ohne Ordner")).aid("txtDeviceFolder");
                ui.checkbox(&mut self.subfolders, "Unterordner je Gruppe bzw. Adressbuch").aid("chkDeviceSubfolders");
            });
            error_line(ui, &self.error);
            if self.error.is_empty() && !self.note.is_empty() {
                ui.colored_label(ok_color(ui), &self.note).aid("lblDeviceNote");
            }
            footer(ui, |ui| {
                if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                // z. B. Anmeldung abgelaufen oder Adresse falsch
                if !self.error.is_empty() && ui.button("Einstellungen …").aid("btnDeviceSettings").clicked() {
                    out = Outcome::OpenRustDeskSettings;
                }
                let n = self.chosen.len();
                let label = if n == 0 { "Übernehmen".to_string() } else { format!("{n} übernehmen") };
                if primary_button_enabled(ui, n > 0 && !busy, &label).aid("btnDeviceTake").clicked() {
                    if let Some(l) = &self.listing {
                        let devices = l.devices.iter().filter(|d| self.chosen.contains(&d.id)).cloned().collect();
                        out = Outcome::TakeDevices { devices, folder: normalize_folder(&self.folder), subfolders: self.subfolders };
                    }
                    self.chosen.clear();
                }
                let ready = self.listing.is_some() && !busy && self.error.is_empty();
                let r = ui.add_enabled(ready, egui::Button::new("Vorhandene abgleichen")).aid("btnDeviceSync");
                let tip = format!("{linked} übernommene Verbindungen mit dem Stand des Servers auffrischen. Selbst geänderte Namen und Notizen, Ordner und alles andere bleiben, gelöscht wird nichts.");
                if r.on_hover_text(tip).clicked() {
                    out = Outcome::RefreshDevices(self.listing.clone().unwrap_or_default());
                }
            });
            out
        })
    }

    fn not_configured(&mut self, ui: &mut egui::Ui) -> Outcome {
        ui.label("Hier erscheinen die Geräte und Adressbücher deines RustDesk-Servers. Du kannst sie durchsuchen und als Verbindungen übernehmen.");
        ui.add_space(4.0);
        ui.label("Dafür bitte zuerst die Adresse des Servers eintragen und dich dort anmelden.");
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if ui.button("Schließen").aid("btnClose").clicked() || escape_pressed(ui.ctx()) {
                out = Outcome::Close;
            }
            if primary_button(ui, "Server einrichten …").aid("btnDeviceSettings").clicked() {
                out = Outcome::OpenRustDeskSettings;
            }
        });
        out
    }
}

pub fn configured(data: &VaultData) -> bool {
    !data.rustdesk_server.is_empty() && !data.rustdesk_token.is_empty()
}

/// Zeile der Geräteliste: Häkchen, Name über ID, Rechner und Benutzer, Gruppe, online oder zuletzt gesehen
fn device_row(ui: &mut egui::Ui, d: &Device, known: bool, status: Option<Status>, chosen: &mut BTreeSet<String>) {
    let p = palette(ui);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW - ui.spacing().item_spacing.y), egui::Sense::click());
    let picked = chosen.contains(&d.id);
    if picked && !known {
        ui.painter().rect_filled(rect, 8, p.select);
    } else if r.hovered() && !known {
        ui.painter().rect_filled(rect, 8, p.hover);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 8, egui::Stroke::new(1.5, p.accent_text), egui::StrokeKind::Inside);
    }
    let painter = ui.painter().clone();
    let y = rect.center().y;
    let small = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let check = egui::Rect::from_center_size(egui::pos2(rect.left() + 18.0, y), egui::vec2(17.0, 17.0));
    let tick = |color| {
        let c = check.center();
        painter.line(vec![c + egui::vec2(-4.0, 0.0), c + egui::vec2(-1.2, 3.0), c + egui::vec2(4.2, -3.4)], egui::Stroke::new(1.8, color));
    };
    if known {
        // schon vorhanden: nichts anzuhaken
        tick(p.muted);
    } else {
        painter.rect(check, 4, if picked { p.accent } else { p.input }, egui::Stroke::new(1.0, if picked { p.accent } else { p.border_strong }), egui::StrokeKind::Inside);
        if picked {
            tick(p.on_accent);
        }
    }
    let two = |x: f32, w: f32, top: &str, font: egui::FontId, below: &str| {
        let g = fit(&painter, top, font, p.text, w);
        painter.galley(egui::pos2(x, y - g.size().y), g, p.text);
        painter.galley(egui::pos2(x, y + 1.0), fit(&painter, below, small.clone(), p.muted, w), p.muted);
    };
    let (x, w) = (rect.left() + 38.0, rect.width() - 48.0);
    let normal = egui::FontId::new(13.5, egui::FontFamily::Proportional);
    let id = group_digits(&d.id);
    two(x, w * 0.34 - 8.0, d.name(), egui::FontId::new(14.0, semibold()), &id);
    let host = if d.host_name.eq_ignore_ascii_case(d.name()) { "" } else { &d.host_name };
    let who = [host, &d.user].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    two(x + w * 0.34, w * 0.25 - 8.0, if who.is_empty() { "–" } else { &who }, normal.clone(), &d.os);
    two(x + w * 0.59, w * 0.15 - 8.0, if d.folder().is_empty() { "–" } else { d.folder() }, normal, &d.tags.join(", "));
    let seen = d.last_online_display();
    let state = status.map(Status::short).unwrap_or_else(|| seen.clone());
    let lines: Vec<_> = [(state.as_str(), if status == Some(Status::Online) { p.text } else { p.muted }), (if known { "vorhanden" } else { "" }, p.muted)].into_iter().filter(|l| !l.0.is_empty()).collect();
    let mut top = y - 8.5 * lines.len() as f32;
    for (text, color) in lines {
        let g = fit(&painter, text, small.clone(), color, w * 0.26 - 16.0);
        let left = rect.right() - 10.0 - g.size().x;
        if let Some(s) = status.filter(|_| text == state) {
            s.paint(&painter, egui::pos2(left - 10.0, top + 8.5), egui::Color32::TRANSPARENT, p);
        }
        painter.galley(egui::pos2(left, top + 8.5 - g.size().y / 2.0), g, color);
        top += 17.0;
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !known, format!("Name: {}; RustDesk-ID: {id}; Gruppe: {}{}{}", d.name(), d.folder(), if known { "; vorhanden" } else { "" }, status.map(|s| format!("; Status: {}", s.short())).unwrap_or_default())));
    set_item(&r, picked && !known);
    set_aid(&r, &format!("deviceItem:{}", d.id));
    if known {
        chosen.remove(&d.id);
    } else if r.clicked() && !chosen.remove(&d.id) {
        chosen.insert(d.id.clone());
    }
    let mut tip = vec![format!("RustDesk-ID: {id}")];
    for (label, value) in [("Rechnername", &d.host_name), ("Benutzer", &d.user), ("System", &d.os), ("Gruppe", &d.group), ("Adressbücher", &d.books.join(", ")), ("Zuletzt online", &seen), ("Notiz", &d.notes)] {
        if !value.is_empty() {
            tip.push(format!("{label}: {value}"));
        }
    }
    r.on_hover_text(tip.join("\n"));
}

// ---------------- Tresor des Remote Managers übernehmen ----------------

pub struct TakeoverDlg {
    path: String,
    /// schon aus Nextcloud oder OneDrive geladen: (Herkunft zur Anzeige, Dateitext) – dann statt `path`
    loaded: Option<(String, String)>,
    password: Zeroizing<String>,
    settings: bool,
    /// Startbildschirm: Es gibt noch keinen eigenen Tresor; er wird mit dem Master-Passwort des alten angelegt.
    /// Der Wert ist „automatisch entsperren“.
    create: Option<bool>,
    running: Option<Slot<VaultData>>,
    pub error: String,
}

impl TakeoverDlg {
    /// `settings`: Standard-Einstellungen vorab ankreuzen (sinnvoll, solange der eigene Tresor leer ist)
    pub fn new(settings: bool, path: Option<PathBuf>) -> Self {
        TakeoverDlg { path: path.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(), loaded: None, password: Zeroizing::new(String::with_capacity(256)), settings, create: None, running: None, error: String::new() }
    }

    /// Startbildschirm: neuen Tresor anlegen und gleich füllen
    pub fn for_new_vault(path: Option<PathBuf>, remember: bool) -> Self {
        TakeoverDlg { create: Some(remember), ..Self::new(true, path) }
    }

    /// Startbildschirm: Die aus Nextcloud oder OneDrive geladene Datei ist ein Tresor des Remote Managers
    pub fn downloaded(place: String, text: String, remember: bool) -> Self {
        TakeoverDlg { loaded: Some((place, text)), ..Self::for_new_vault(None, remember) }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let mut out = Outcome::Keep;
        match finished(&mut self.running) {
            Some(Ok(source)) => {
                let create = self.create.map(|remember| NewVault { password: self.password.clone(), remember });
                out = Outcome::TakeOver { source: Box::new(source), settings: self.settings, create };
            }
            Some(Err(e)) => self.error = e,
            None => {}
        }
        let busy = self.running.is_some();
        modal(ctx, "takeover", 600.0, "Aus Remote Manager übernehmen", |ui| {
            hint(ui, if self.create.is_some() {
                "Legt hier einen neuen Tresor an und füllt ihn mit Verbindungen, Zugangsdaten, Ordnern und Einstellungen des bisherigen Remote Managers. Dessen Datei wird nur gelesen; beide Programme führen danach getrennte Tresore."
            } else {
                "Übernimmt Verbindungen, Zugangsdaten und Ordner aus dem Tresor einer der früheren Fassungen des Remote Managers. Deren Datei wird nur gelesen; die Programme führen danach getrennte Tresore."
            });
            ui.add_space(4.0);
            let w = ui.available_width();
            let mut enter = false;
            ui.add_enabled_ui(!busy, |ui| {
                labeled(ui, "Tresor des Remote Managers", w, |ui| {
                    if let Some((place, _)) = &self.loaded {
                        ui.add(egui::Label::new(place.as_str()).truncate()).aid("lblTakeoverSource");
                        return;
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let button = button_width(ui, "Wählen …");
                        ui.add(line_edit(&mut self.path).desired_width(w - 8.0 - button).hint_text("vault.rmv")).aid("txtTakeoverPath");
                        if ui.button("Wählen …").clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_title("Tresor des Remote Managers").add_filter("Tresor", &["rmv"]).pick_file() {
                                self.path = p.to_string_lossy().to_string();
                            }
                        }
                    });
                    // beide anderen Fassungen auf diesem Rechner: auswählen statt suchen
                    let found = takeover::found_files();
                    if found.len() > 1 {
                        ui.horizontal(|ui| {
                            for (name, file) in found {
                                let file = file.to_string_lossy().to_string();
                                if ui.selectable_label(self.path == file, name).clicked() {
                                    self.path = file;
                                }
                            }
                        });
                    }
                });
                labeled(ui, "Master-Passwort dieses Tresors", w, |ui| {
                    let r = ui.add(line_edit(&mut self.password).password(true)).secret().aid("txtTakeoverPassword");
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if self.create.is_some() && !busy && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                });
                if let Some(remember) = &mut self.create {
                    hint(ui, "Der neue Tresor bekommt dasselbe Master-Passwort. Ändern lässt es sich später im Menü „Mehr“.");
                    ui.checkbox(remember, if cfg!(windows) { "Auf diesem PC automatisch entsperren" } else { "Automatisch entsperren (KWallet / Secret Service)" }).aid("chkTakeoverRemember");
                } else {
                    ui.checkbox(&mut self.settings, "Auch die Standard-Einstellungen übernehmen (ersetzt die hiesigen)").aid("chkTakeoverSettings");
                }
            });
            error_line(ui, &self.error);
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Tresor wird gelesen …");
                });
            }
            footer(ui, |ui| {
                if ui.button("Abbrechen").aid("btnCancel").clicked() || escape_pressed(ctx) {
                    out = Outcome::Close;
                }
                if primary_button_enabled(ui, !busy, "Übernehmen").aid("btnTakeover").clicked() || (enter && !busy) {
                    self.start(ctx);
                }
            });
        });
        out
    }

    fn start(&mut self, ctx: &egui::Context) {
        let path = PathBuf::from(self.path.trim().trim_matches('"'));
        if self.loaded.is_none() && !path.is_file() {
            self.error = "Bitte die Tresordatei wählen (üblich ist vault.rmv im Datenordner des Remote Managers).".into();
            return;
        }
        if self.password.is_empty() {
            self.error = "Bitte das Master-Passwort des Remote Managers eingeben.".into();
            return;
        }
        self.error.clear();
        let password = self.password.clone();
        let loaded = self.loaded.as_ref().map(|(_, text)| text.clone());
        self.running = Some(in_background(ctx, move || {
            match loaded {
                Some(text) => Vault::read_remote_manager_text(&text, &password),
                None => Vault::read_remote_manager(&path, &password),
            }
            .map_err(|e| e.to_string())
        }));
    }
}
