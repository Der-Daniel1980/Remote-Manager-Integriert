//! „Diesen PC freigeben“ in der Seitenleiste: Schalter, ID, Einmalkennwort und wer gerade verbunden ist. Die Arbeit macht der
//! Freigabe-Prozess (`rmcore::host`). Dazu, solange es noch da ist, die ID des installierten RustDesk.
//! Untermodul von app.rs – arbeitet direkt auf dem Zustand des Fensters.

use super::view::{NavIcon, nav_row};
use super::*;
use rmcore::host::{self, Host, Order, Peer, State};
use rmcore::session::SessionServer;

/// Eigene ID aus dem installierten RustDesk; gefragt wird im Hintergrund
#[derive(Default)]
pub(super) struct OwnId {
    id: String,
    asked: bool,
    running: Option<Receiver<Result<String, String>>>,
}

impl OwnId {
    fn ask(&mut self, ctx: &egui::Context) {
        self.asked = true;
        // Tests fragen nie das RustDesk des Rechners, auf dem sie laufen
        if cfg!(test) || self.running.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.running = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rustdesk::own_id());
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        if let Some(r) = self.running.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.running = None;
            // ohne RustDesk auf diesem PC gibt es nichts zu zeigen
            self.id = r.unwrap_or_default();
        }
    }
}

pub(super) struct Share {
    /// Ablage des Schalters (nur auf diesem PC, siehe `host::enabled_in`)
    dir: PathBuf,
    on: bool,
    /// gewünschte Stellung des Schalters, gilt ab dem nächsten Bild
    turn: Option<bool>,
    host: Option<Host>,
    /// Stand des laufenden Prozesses, sonst der letzte
    state: State,
    installed: OwnId,
}

impl Share {
    pub(super) fn new(dir: PathBuf) -> Share {
        Share { on: host::enabled_in(&dir), dir, turn: None, host: None, state: State::default(), installed: OwnId::default() }
    }

    /// Prozess starten, beenden oder nach einer Änderung am Server neu starten
    fn tick(&mut self, ctx: &egui::Context, wanted: bool, server: &SessionServer) {
        if !(self.on && wanted) {
            self.host = None;
            self.state = State::default();
            return;
        }
        let same = |a: &SessionServer| (&a.address, &a.relay, &a.key) == (&server.address, &server.relay, &server.key);
        // Tests geben diesen PC nie frei
        if !cfg!(test) && !self.host.as_ref().is_some_and(|h| same(&h.server)) {
            self.host = None;
            self.state = State::default();
            if !server.is_set() {
                return;
            }
            let ctx = ctx.clone();
            match Host::start(server, move || ctx.request_repaint()) {
                Ok(h) => self.host = Some(h),
                Err(e) => self.state = State { error: e, ended: true, ..Default::default() },
            }
        }
        if let Some(h) = &self.host {
            self.state = h.state();
        }
    }

    /// Freigabe-Prozess; er endet mit diesem Fenster
    pub(super) fn pid(&self) -> Option<u32> {
        self.host.as_ref().map(Host::pid)
    }

    #[cfg(test)]
    pub(super) fn pretend_in_use(&mut self) {
        self.on = true;
        self.state.peers.push(host::Peer { accepted: true, ..Default::default() });
    }

    /// Steuert gerade jemand diesen PC?
    pub(super) fn in_use(&self) -> bool {
        self.state.peers.iter().any(|p| p.accepted)
    }

    fn send(&mut self, order: Order) {
        if let Some(h) = &mut self.host {
            h.send(order);
        }
    }
}

/// Was im Menü ausgelöst wurde
enum Act {
    Switch,
    CopyId(String),
    CopyPassword,
    NewPassword,
    Close(i32),
    Server,
    OpenInstalled,
}

impl App {
    pub(super) fn share_tick(&mut self, ctx: &egui::Context) {
        // Nicht schon im zweiten Durchgang desselben Bildes: Das Menü ist umgeschaltet kleiner, der Klick läge dann daneben und
        // schlösse es
        if ctx.current_pass_index() == 0 {
            if let Some(on) = self.share.turn.take() {
                match host::set_enabled_in(&self.share.dir, on) {
                    Ok(()) => self.share.on = on,
                    Err(e) => self.message("Freigabe", format!("Der Schalter ließ sich nicht speichern: {e}")),
                }
            }
        }
        // gesperrt: weiter mit dem Server, der schon läuft
        let Some(v) = &self.vault else {
            if let Some(h) = &self.share.host {
                self.share.state = h.state();
            }
            return;
        };
        self.share.tick(ctx, rmcore::session::available() && v.data.rustdesk(), &v.data.rustdesk_session);
    }

    pub(super) fn share_row(&mut self, ui: &mut egui::Ui) {
        self.share.installed.poll();
        if !self.share.installed.asked {
            self.share.installed.ask(ui.ctx());
        }
        let s = &self.share;
        let id = if s.on { &s.state.id } else { &s.installed.id };
        let name = if !id.is_empty() {
            format!("ID {}", group_digits(id))
        } else if rmcore::session::available() {
            "Diesen PC freigeben".into()
        } else {
            "Meine RustDesk-ID".into()
        };
        let connected = s.state.peers.iter().filter(|p| p.accepted).count();
        let r = nav_row(ui, NavIcon::Line(Icon::Person), 0, None, connected > 0, &name, (connected > 0).then_some(connected))
            .resp
            .aid("btnOwnId")
            .on_hover_text("ID und Einmalkennwort, mit denen sich andere über RustDesk mit diesem PC verbinden");
        if r.clicked() {
            self.share.installed.ask(ui.ctx());
        }
        let has_server = self.data().rustdesk_session.is_set();
        let mut act = None;
        egui::Popup::menu(&r).align(egui::RectAlign::TOP_START).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(300.0);
            // `vertical`: im Menü stünde mehrzeiliger Text sonst im Blocksatz
            ui.vertical(|ui| act = share_menu(ui, &self.share, has_server));
        });
        match act {
            Some(Act::Switch) => {
                self.share.turn = Some(!self.share.on);
                ui.ctx().request_repaint();
            }
            Some(Act::CopyId(id)) => {
                self.copy_plain(&id);
                self.status = "Eigene ID kopiert".into();
            }
            Some(Act::CopyPassword) => {
                let pw = Zeroizing::new(self.share.state.password.clone());
                self.copy_secret(&pw);
            }
            Some(Act::NewPassword) => self.share.send(Order::NewPassword),
            Some(Act::Close(conn)) => self.share.send(Order::Close(conn)),
            Some(Act::Server) => {
                egui::Popup::close_all(ui.ctx());
                self.open_defaults(TAB_RUSTDESK);
            }
            Some(Act::OpenInstalled) => {
                egui::Popup::close_all(ui.ctx());
                match rustdesk::open() {
                    Ok(()) => self.status = "RustDesk wird geöffnet …".into(),
                    Err(e) => self.message("RustDesk", e),
                }
            }
            None => {}
        }
    }
}

/// Große Zahl bzw. Kennwort mit Überschrift; Knöpfe rechts daneben
fn value(ui: &mut egui::Ui, label: &str, text: &str, aid: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(label).small().color(muted(ui)));
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(RichText::new(text).family(semibold()).size(20.0))).aid(aid);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons);
    });
}

fn share_menu(ui: &mut egui::Ui, share: &Share, has_server: bool) -> Option<Act> {
    let mut act = None;
    let s = &share.state;
    if rmcore::session::available() {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Freigabe für RustDesk").family(semibold()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = share.on;
                if switch(ui, &mut on, "Diesen PC freigeben").aid("swShare").changed() {
                    act = Some(Act::Switch);
                }
            });
        });
        if !share.on {
            hint(ui, "Eingeschaltet können sich andere mit RustDesk auf diesen PC schalten: mit dem Einmalkennwort oder nachdem du die Anfrage angenommen hast. Dafür muss hier kein RustDesk installiert sein.");
        } else if !has_server {
            ui.colored_label(err_color(ui), "Dafür fehlt noch der eigene RustDesk-Server (ID-Server und Schlüssel).").aid("lblShareState");
            if ui.button("Server eintragen …").aid("btnShareServer").clicked() {
                act = Some(Act::Server);
            }
        } else if s.ended {
            ui.colored_label(err_color(ui), &s.error).aid("lblShareState");
            hint(ui, "Zum erneuten Versuch aus- und wieder einschalten.");
        } else if s.id.is_empty() {
            ui.label("wird gestartet …").aid("lblShareState");
        } else {
            running(ui, s, &mut act);
        }
    }
    let other = &share.installed.id;
    if !share.on && !other.is_empty() {
        if rmcore::session::available() {
            ui.separator();
        }
        value(ui, "Installiertes RustDesk", &group_digits(other), "lblOwnId", |ui| {
            if icon_button(ui, Icon::Copy, "ID kopieren").aid("btnOwnIdCopy").clicked() {
                act = Some(Act::CopyId(other.clone()));
            }
        });
        if ui.button("Einmalkennwort in RustDesk ansehen").aid("btnOwnIdOpen").clicked() {
            act = Some(Act::OpenInstalled);
        }
    }
    act
}

fn running(ui: &mut egui::Ui, s: &State, act: &mut Option<Act>) {
    value(ui, "Meine ID", &group_digits(&s.id), "lblShareId", |ui| {
        if icon_button(ui, Icon::Copy, "ID kopieren").aid("btnShareIdCopy").clicked() {
            *act = Some(Act::CopyId(s.id.clone()));
        }
    });
    // Wer verbunden ist, sieht den Bildschirm mit und könnte das nächste Kennwort ablesen
    let watched = s.peers.iter().any(|p| p.accepted);
    let shown = if watched { "verborgen, solange jemand verbunden ist" } else { s.password.as_str() };
    value(ui, "Einmalkennwort", shown, "lblSharePassword", |ui| {
        if watched {
            return;
        }
        if icon_button(ui, Icon::Copy, "Kennwort kopieren").aid("btnSharePasswordCopy").clicked() {
            *act = Some(Act::CopyPassword);
        }
        if ui.button("Neu").aid("btnSharePasswordNew").on_hover_text("Neues Einmalkennwort; das alte gilt dann nicht mehr").clicked() {
            *act = Some(Act::NewPassword);
        }
    });
    if s.online {
        ui.colored_label(ok_color(ui), "Bereit").aid("lblShareState");
    } else {
        ui.colored_label(err_color(ui), "Keine Verbindung zum RustDesk-Server").aid("lblShareState");
    }
    for p in &s.peers {
        peer_row(ui, p, act);
    }
    hint(ui, "Nach jeder Verbindung gibt es ein neues Kennwort. Erreichbar nur, solange der Remote Manager läuft. Anmeldebildschirm und Administrator-Abfragen sieht die Gegenseite nicht.");
}

fn peer_row(ui: &mut egui::Ui, p: &Peer, act: &mut Option<Act>) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(if p.accepted { "Trennen" } else { "Ablehnen" }).clicked() {
                *act = Some(Act::Close(p.conn));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let text = if p.accepted { format!("{} ist verbunden", p.title()) } else { format!("{} fragt an", p.title()) };
                ui.add(egui::Label::new(text).truncate());
            });
        });
    });
}

#[cfg(test)]
impl Share {
    pub(super) fn installed_mut(&mut self) -> &mut OwnId {
        &mut self.installed
    }
    pub(super) fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }
    pub(super) fn is_on(&self) -> bool {
        self.on
    }
    pub(super) fn runs(&self) -> bool {
        self.host.is_some() || self.installed.running.is_some()
    }
}

#[cfg(test)]
impl OwnId {
    pub(super) fn set(&mut self, id: &str) {
        self.id = id.into();
    }
}
