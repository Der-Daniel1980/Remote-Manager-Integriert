//! Anzeige „online“ und „zuletzt online am …“ für RustDesk-Geräte (docs/RUSTDESK.md §3.4). Gefragt wird im Hintergrund: der ID-Server, wer
//! angemeldet ist, und bei Geräten, die es nicht sind, die Geräteliste des Servers nach der letzten Meldung.

use crate::rdui::{Slot, finished, in_background};
use crate::widgets::Palette;
use chrono::{DateTime, Local};
use eframe::egui;
use rmcore::model::*;
use rmcore::rdserver;
use rmcore::session::{SessionServer, id_problem};
use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(30);
/// Älter darf eine Antwort nicht sein (z. B. nach dem Ruhezustand oder solange das Fenster minimiert war)
const VALID: Duration = Duration::from_secs(90);
/// Die Geräteliste ist größer und ändert sich für Geräte, die offline sind, kaum
const SEEN_EVERY: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Online,
    /// zuletzt gemeldet, falls bekannt
    Offline(Option<DateTime<Local>>),
}

/// „heute 14:05“, „gestern 14:05“ oder das Datum
pub fn short_time(t: DateTime<Local>) -> String {
    match (Local::now().date_naive() - t.date_naive()).num_days() {
        0 => format!("heute {}", t.format("%H:%M")),
        1 => format!("gestern {}", t.format("%H:%M")),
        _ => t.format("%d.%m.%Y").to_string(),
    }
}

impl Status {
    pub fn new(online: bool, seen: Option<DateTime<Local>>) -> Status {
        if online { Status::Online } else { Status::Offline(seen) }
    }

    /// Mit einer weiteren Angabe zur letzten Meldung; die spätere zählt
    pub fn or_seen(self, seen: Option<DateTime<Local>>) -> Status {
        if let Status::Offline(t) = self { Status::Offline(t.max(seen)) } else { self }
    }

    /// Für die Listen
    pub fn short(self) -> String {
        match self {
            Status::Online => "online".into(),
            Status::Offline(None) => "offline".into(),
            Status::Offline(Some(t)) => {
                let when = short_time(t);
                format!("zuletzt online {}{when}", if when.starts_with(|c: char| c.is_ascii_digit()) { "am " } else { "" })
            }
        }
    }

    /// Für den Detailbereich
    pub fn long(self) -> String {
        match self {
            Status::Offline(Some(t)) => format!("offline, zuletzt online am {} um {}", t.format("%d.%m.%Y"), t.format("%H:%M")),
            s => s.short(),
        }
    }

    /// Punkt: gefüllt = online, Ring = offline. `ground` trennt ihn von dem, worauf er liegt
    pub fn paint(self, painter: &egui::Painter, at: egui::Pos2, ground: egui::Color32, p: &Palette) {
        painter.circle_filled(at, 6.5, ground);
        match self {
            Status::Online => painter.circle_filled(at, 4.5, p.ok),
            Status::Offline(_) => painter.circle_stroke(at, 3.7, egui::Stroke::new(1.6, p.muted)),
        };
    }
}

pub struct Online {
    server: SessionServer,
    /// Prüfsumme von Adresse und Token der Geräteliste
    access: u64,
    states: HashMap<String, bool>,
    /// Zeitpunkt der letzten Antwort; auch als Uhrzeit, denn `Instant` steht unter Linux im Ruhezustand still
    got: Option<(Instant, DateTime<Local>)>,
    /// Geräte der letzten Anfrage: Kommt eines dazu, wird gleich wieder gefragt
    asked: BTreeSet<String>,
    running: Option<Slot<HashMap<String, bool>>>,
    due: Instant,
    /// letzte Meldung, vom Server oder hier selbst gesehen
    seen: HashMap<String, DateTime<Local>>,
    seen_running: Option<Slot<HashMap<String, DateTime<Local>>>>,
    seen_due: Instant,
}

impl Default for Online {
    fn default() -> Self {
        let now = Instant::now();
        Online { server: SessionServer::default(), access: 0, states: HashMap::new(), got: None, asked: BTreeSet::new(), running: None, due: now, seen: HashMap::new(), seen_running: None, seen_due: now }
    }
}

impl Online {
    /// Alle bekannten Geräte
    pub fn all(&self) -> HashMap<String, Status> {
        self.states.iter().map(|(id, on)| (id.clone(), Status::new(*on, self.seen.get(id).copied()))).collect()
    }

    /// None = nicht bekannt
    pub fn of(&self, c: &Connection) -> Option<Status> {
        let id = clean_rustdesk_id(&c.host);
        let online = *self.states.get(&id).filter(|_| c.is_rustdesk())?;
        Some(Status::new(online, self.seen.get(&id).copied()))
    }

    /// In jedem Bild. `more`: weitere Geräte, die gerade zu sehen sind (Geräteliste des Servers)
    pub fn tick(&mut self, ctx: &egui::Context, data: Option<&VaultData>, more: impl Iterator<Item = String>) {
        // gesperrt, ausgeschaltet, kein oder ein anderer Server: nichts Altes stehen lassen; laufende Abfragen verfallen mit
        let Some(data) = data.filter(|d| d.rustdesk() && d.rustdesk_session.is_set()) else {
            if self.server != SessionServer::default() {
                *self = Online::default();
            }
            return;
        };
        if self.server != data.rustdesk_session {
            *self = Online { server: data.rustdesk_session.clone(), ..Default::default() };
        }
        // anderer Zugang zur Geräteliste: andere Zeiten, und gleich neu fragen
        let (now, access) = (Instant::now(), access(data));
        if self.access != access {
            (self.access, self.seen_due) = (access, now);
            self.seen_running = None;
            self.seen.clear();
        }
        if let Some(r) = finished(&mut self.running) {
            self.take(r.ok(), now);
        }
        // Fehlt die Zeit, steht dort nur „offline“ – dafür keine Meldung. Beim Öffnen der Geräteliste zeigt sich ein Fehler
        if let Some(Ok(list)) = finished(&mut self.seen_running) {
            for (id, t) in list {
                self.saw(id, t);
            }
        }
        if self.got.is_some_and(|(t, clock)| now.duration_since(t) > VALID || (Local::now() - clock).to_std().is_ok_and(|d| d > VALID)) {
            self.states.clear();
        }
        // Tests fragen keinen Server; minimiert sieht es niemand
        if cfg!(test) || ctx.input(|i| i.viewport().minimized == Some(true)) {
            return;
        }
        if self.running.is_none() {
            let ids = wanted(data, more);
            if !ids.is_empty() && (now >= self.due || !ids.is_subset(&self.asked)) {
                let (server, list) = (self.server.clone(), ids.iter().cloned().collect::<Vec<_>>());
                self.asked = ids;
                self.running = Some(in_background(ctx, move || rmcore::rdonline::query(&server, &list)));
            } else if !ids.is_empty() {
                ctx.request_repaint_after(self.due - now);
            }
        }
        if self.seen_running.is_none() && now >= self.seen_due && self.states.values().any(|on| !on) {
            self.seen_due = now + SEEN_EVERY;
            if let Ok(server) = rdserver::Server::of(data) {
                self.seen_running = Some(in_background(ctx, move || rdserver::last_online(&server)));
            }
        }
    }

    /// Antwort übernehmen; None = Abfrage gescheitert, dann ist nichts bekannt
    fn take(&mut self, states: Option<HashMap<String, bool>>, now: Instant) {
        self.due = now + EVERY;
        let t = Local::now();
        self.got = states.is_some().then_some((now, t));
        self.states = states.unwrap_or_default();
        let online: Vec<String> = self.states.iter().filter(|s| *s.1).map(|s| s.0.clone()).collect();
        online.into_iter().for_each(|id| self.saw(id, t));
    }

    fn saw(&mut self, id: String, t: DateTime<Local>) {
        let last = self.seen.entry(id).or_insert(t);
        *last = t.max(*last);
    }

    /// Mit vorgegebenem Stand (Bildschirmfotos und Tests)
    #[cfg(test)]
    pub fn with(data: &VaultData, states: &[(&str, bool)], hours_ago: &[(&str, i64)]) -> Online {
        let mut o = Online { server: data.rustdesk_session.clone(), access: access(data), ..Default::default() };
        o.take(Some(states.iter().map(|(id, on)| (id.to_string(), *on)).collect()), Instant::now());
        hours_ago.iter().for_each(|(id, h)| o.saw(id.to_string(), Local::now() - chrono::TimeDelta::hours(*h)));
        o
    }
}

fn access(data: &VaultData) -> u64 {
    let mut h = DefaultHasher::new();
    (&data.rustdesk_server, &data.rustdesk_token).hash(&mut h);
    h.finish()
}

/// Nur Geräte des eigenen Servers: IP-Adressen und `ID@Server` kennt er nicht
fn wanted(data: &VaultData, more: impl Iterator<Item = String>) -> BTreeSet<String> {
    data.connections.iter().filter(|c| c.is_rustdesk()).map(|c| clean_rustdesk_id(&c.host)).chain(more).filter(|id| id_problem(id).is_none()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> VaultData {
        let mut d = VaultData { rustdesk_session: SessionServer { address: "rd.example".into(), key: "KEY=".into(), ..Default::default() }, ..Default::default() };
        for host in ["123 456 789", "987654321", "192.0.2.7", "123456@anderswo.example"] {
            let mut c = Connection::new(RUSTDESK);
            c.host = host.into();
            d.connections.push(c);
        }
        d.connections.push(Connection { host: "555666777".into(), ..Connection::new(SSH) });
        d
    }

    #[test]
    fn only_devices_of_the_own_server_are_asked_for() {
        let ids = wanted(&data(), ["700100200".to_string()].into_iter());
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), ["123456789", "700100200", "987654321"]);
    }

    #[test]
    fn unknown_is_not_offline() {
        if !rmcore::fassung::RUSTDESK {
            return;
        }
        let (d, ctx) = (data(), egui::Context::default());
        let none = || std::iter::empty::<String>();
        let mut o = Online::with(&d, &[("123456789", true), ("987654321", false)], &[]);
        o.tick(&ctx, Some(&d), none());
        assert_eq!(o.of(&d.connections[0]), Some(Status::Online));
        assert_eq!(o.of(&d.connections[1]), Some(Status::Offline(None)));
        assert_eq!((o.of(&d.connections[2]), o.of(&d.connections[4])), (None, None));
        // meldet sich ab: Die Zeit ist von hier bekannt, auch ohne Geräteliste
        o.take(Some([("123456789".to_string(), false)].into()), Instant::now());
        assert!(matches!(o.of(&d.connections[0]), Some(Status::Offline(Some(_)))));
        // Abfrage gescheitert oder zu alt
        o.take(None, Instant::now());
        assert_eq!(o.of(&d.connections[0]), None);
        o = Online::with(&d, &[("123456789", true)], &[]);
        o.got = Some((Instant::now(), Local::now() - VALID - Duration::from_secs(1)));
        o.tick(&ctx, Some(&d), none());
        assert_eq!(o.of(&d.connections[0]), None);
        // anderer Zugang zur Geräteliste: nur deren Zeiten verfallen
        o = Online::with(&d, &[("123456789", false)], &[("123456789", 1)]);
        o.tick(&ctx, Some(&d), none());
        assert!(matches!(o.of(&d.connections[0]), Some(Status::Offline(Some(_)))));
        o.tick(&ctx, Some(&VaultData { rustdesk_token: "neu".into(), ..data() }), none());
        assert_eq!(o.of(&d.connections[0]), Some(Status::Offline(None)));
        // anderer Server, ausgeschaltet, gesperrt
        for change in [Some(true), Some(false), None] {
            o = Online::with(&d, &[("123456789", true)], &[("123456789", 1)]);
            let mut other = data();
            match change {
                Some(true) => other.rustdesk_session.address = "anders.example".into(),
                Some(false) => other.rustdesk_off = true,
                None => {}
            }
            o.tick(&ctx, change.map(|_| &other), none());
            assert!(o.states.is_empty() && o.seen.is_empty(), "{change:?}");
        }
    }

    #[test]
    fn texts() {
        let t = DateTime::parse_from_rfc3339("2026-05-04T10:20:30+02:00").unwrap().with_timezone(&Local);
        assert_eq!(Status::new(true, Some(t)).short(), "online");
        assert_eq!(Status::new(false, None).long(), "offline");
        assert_eq!((Status::new(false, None).or_seen(Some(t)), Status::Online.or_seen(Some(t))), (Status::new(false, Some(t)), Status::Online));
        assert_eq!(Status::new(false, Some(t)).short(), "zuletzt online am 04.05.2026");
        assert!(Status::new(false, Some(t)).long().starts_with("offline, zuletzt online am 04.05.2026 um "));
        assert!(Status::new(false, Some(Local::now())).short().starts_with("zuletzt online heute "));
        assert!(Status::new(false, Some(Local::now() - chrono::TimeDelta::days(1))).short().contains("gestern"));
    }
}
