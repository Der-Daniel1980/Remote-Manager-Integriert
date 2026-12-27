//! Schaltstelle im Hauptprogramm: prüft jeden Aufruf von Claude, hält die Sitzungen und zeigt der Oberfläche, was zu fragen und was gerade los
//! ist. Erlauben und beantworten kann nur die Oberfläche ([`Hub::allow`], [`Hub::answer`]); über [`Hub::handle`], den einzigen Weg von
//! außen, ist beides nicht zu erreichen.

use super::aktion::Aktion;
use super::leitung::{Antwort, Ergebnis, FORBIDDEN, Meldung, NOBODY, Order, Stand, Start};
use super::protokoll::Protokoll;
use super::{Art, Recht, plain};
use crate::launch::DeviceKey;
use serde_json::{Value, json};
use std::any::Any;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Ohne Antwort gilt eine Frage nach dieser Zeit als abgelehnt
const ASK_TIME: Duration = Duration::from_secs(600);
/// Nach einer Ablehnung fragt dasselbe Gerät so lange nicht noch einmal
const COOL_DOWN: Duration = Duration::from_secs(120);
/// Unbenutzte Sitzungen enden
const IDLE: Duration = Duration::from_secs(30 * 60);
const KEEP_ENDED: Duration = Duration::from_secs(15 * 60);
const MOST_SESSIONS: usize = 4;
const MOST_CLIENTS: usize = 16;
/// Verlauf zum Zusehen, in Bytes
const MOST_HISTORY: usize = 100_000;
/// Längste Zeile eines Sitzungsprozesses, in Bytes. Bilder sind höchstens 1 MB groß (`MOST_BYTES` in src/kibild.rs).
const MOST_LINE: u64 = 8 * 1024 * 1024;

/// Freigegebene Verbindung
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Geraet {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub rdp: bool,
    /// Adresse und Benutzer sieht nur der Nutzer, nicht Claude
    pub host: String,
    pub user: String,
    /// Schlüssel des eigenen RustDesk-Servers: Dieselbe ID kann auf einem anderen Server ein anderes Gerät sein
    pub server: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Zustand {
    /// Der Nutzer ist gefragt
    Ask,
    /// Erlaubt, die Oberfläche soll die Anmeldung holen
    Allowed,
    Preparing,
    Live(Stand),
    Ended(String),
}

/// Sitzung, wie die Oberfläche sie zeigt
#[derive(Clone, Debug)]
pub struct Ansicht {
    pub id: u64,
    /// Gemeinsam angefragte Sitzungen haben dieselbe Nummer: Sie werden zusammen erlaubt, und ein Kennwort gilt für alle
    pub group: u64,
    pub client: String,
    pub device: Geraet,
    pub art: Art,
    pub purpose: String,
    pub right: Recht,
    pub state: Zustand,
    pub last: String,
    /// Seit wann dieser Zustand gilt
    pub since: Instant,
    /// Hinweis zur Frage nach dem Kennwort
    pub note: &'static str,
    /// Was von der gemeinsamen Anfrage noch nicht angemeldet ist. Jede Art ist am Gerät eine eigene Verbindung und wird dort einzeln angenommen.
    pub missing: Vec<Art>,
    /// Eine Art hat am Gerät schon jemand ohne Kennwort angenommen: Dann ist vermutlich nur das zweite „Annehmen“ übersehen worden
    pub clicked: bool,
    /// Schlüssel des RustDesk-Geräts (Fingerabdruck), sobald bekannt
    pub device_key: String,
}

/// Was der Nutzer beim Zusehen zu sehen bekommt ([`Hub::glance`]); die Nummer ändert sich mit jedem neuen Stand
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blick {
    /// Noch immer der Stand, den der Aufrufer schon hat
    Same,
    /// Nichts (mehr) zu zeigen
    Nothing,
    /// Bildschirm: JPEG in Base64
    Picture(u64, String),
    /// Terminal und Dateien: was Claude verlangt und bekommen hat
    History(u64, String),
}

/// Gemeinsam angefragte Sitzungen und ihr RustDesk-Kennwort. Es versucht immer nur eine zugleich: RustDesk sperrt nach mehreren Fehlversuchen, und
/// drei Sitzungen auf einmal wären schon drei. Es steht hier nur, bis alle angemeldet sind.
#[derive(Default)]
struct Gruppe {
    id: u64,
    password: Option<Zeroizing<String>>,
    /// aus dem Tresor, nicht eingegeben
    stored: bool,
    /// nach der ersten Anmeldung im Tresor speichern
    keep: bool,
    /// Sitzung, die es gerade versucht
    trying: Option<u64>,
    /// Das Gerät hat es schon einmal angenommen
    good: bool,
    /// Es gab schon eines aus dem Tresor; ein zweites Mal wird es nicht versucht
    offered: bool,
    /// Siehe [`Ansicht::clicked`]. Gibt der Nutzer danach doch ein Kennwort ein, gilt wieder die gewöhnliche Frage.
    clicked: bool,
}

impl Gruppe {
    fn forget(&mut self) {
        (self.password, self.stored, self.keep, self.trying, self.good) = (None, false, false, None, false);
    }
}

const STORED_WRONG: &str = "Das im Tresor gespeicherte Kennwort stimmt nicht.";
pub const UNKNOWN: &str = "Dieses Gerät ist hier noch nicht bekannt. Das gespeicherte Kennwort wurde deshalb nicht geschickt.";
const ONLY_ONCE: &str = "Das Gerät nimmt das Kennwort kein zweites Mal an. Einmalkennwörter gelten nur für eine Verbindung: Bitte das neue eingeben, das dort jetzt steht.";

/// Angenommenes Kennwort, das der Nutzer gespeichert haben möchte
pub struct Merken {
    pub device: String,
    pub host: String,
    pub server: String,
    pub password: Zeroizing<String>,
}

struct Sitzung {
    view: Ansicht,
    client: String,
    used: Instant,
    line: Option<Box<dyn Write + Send>>,
    /// Hält den Prozess; fällt der Wert weg, endet er
    process: Option<Box<dyn Any + Send>>,
    next: u64,
    /// Laufender Auftrag und seine Antwort
    waiting: Option<u64>,
    reply: Option<Result<Ergebnis, String>>,
    /// Das Gerät fragt nach dem Kennwort; `true`: das letzte war falsch. Gezeigt wird die Frage nur bei einer Sitzung der Gruppe.
    asked: Option<bool>,
    /// Am Kennwort vorbei
    signed_in: bool,
    /// Am Gerät musste jemand zustimmen: Das Kennwort hat es dann nicht geprüft
    accepted: bool,
    /// Ein Kennwort ist unterwegs, das Gerät hat es noch nicht abgelehnt
    sent: bool,
    /// Gerade ohne Kennwort angemeldet; [`Inner::passwords`] übernimmt es für die Gruppe
    clicked: bool,
    /// Der Schlüssel des Geräts stammt aus einer früheren Anmeldung
    known: bool,
    /// ... und wurde an die Oberfläche weitergegeben ([`Hub::take_device_keys`])
    told: bool,
    /// Der Grund für das Ende kann Namen und Adressen aus dem Tresor oder Meldungen anderer Programme enthalten: nur für das Fenster
    private: bool,
    /// Sieht der Nutzer zu? Nur dann kommen Bilder.
    watched: bool,
    /// Letztes Bild für ihn bzw. Verlauf, beides nur im Speicher und nur, solange die Sitzung läuft
    shown: String,
    shown_number: u64,
}

#[derive(Default)]
struct Inner {
    on: bool,
    unlocked: bool,
    devices: Vec<Geraet>,
    /// Kennung → Name
    clients: HashMap<String, String>,
    sessions: Vec<Sitzung>,
    groups: Vec<Gruppe>,
    keep: Vec<Merken>,
    next: u64,
    /// Gerät und Art, `None`: alle Arten
    refused: HashMap<(String, Option<Art>), Instant>,
}

impl Inner {
    /// Kennwörter verteilen, nach jeder Änderung an einer Sitzung
    fn passwords(&mut self) {
        let Inner { sessions, groups, keep, .. } = self;
        // Beendet aus einem Grund, der nichts über das Kennwort sagt: Die übrigen dürfen es noch versuchen
        let unrelated: Vec<u64> = sessions.iter().filter(|s| matches!(&s.view.state, Zustand::Ended(r) if r == NOBODY || r == FORBIDDEN)).map(|s| s.view.id).collect();
        groups.retain_mut(|g| {
            let mut all: Vec<&mut Sitzung> = sessions.iter_mut().filter(|s| s.view.group == g.id && s.open()).collect();
            let mut note = "";
            if let Some(t) = g.trying {
                match all.iter().find(|s| s.view.id == t).map(|s| (s.signed_in, s.asked, s.accepted)) {
                    // Ungeprüft: weder speichern noch für richtig halten
                    Some((true, _, true)) => g.trying = None,
                    Some((true, ..)) => {
                        (g.trying, g.good) = (None, true);
                        let device = &all[0].view.device;
                        if let Some(p) = g.password.clone().filter(|_| std::mem::take(&mut g.keep)) {
                            keep.push(Merken { device: device.id.clone(), host: device.host.clone(), server: device.server.clone(), password: p });
                        }
                    }
                    Some((false, None, _)) => {}
                    // Falsch, oder die Sitzung endete dabei, etwa nach zu vielen Fehlversuchen: nicht mit der nächsten weiterprobieren
                    Some((false, Some(_), _)) => {
                        note = match (g.good, g.stored) {
                            (true, _) => ONLY_ONCE,
                            (_, true) => STORED_WRONG,
                            _ => "",
                        };
                        g.forget();
                    }
                    None if unrelated.contains(&t) => g.trying = None,
                    None => g.forget(),
                }
            }
            if all.iter().all(|s| s.signed_in) {
                return false;
            }
            let missing: Vec<Art> = all.iter().filter(|s| !s.signed_in).map(|s| s.view.art).collect();
            for s in &mut all {
                g.clicked |= std::mem::take(&mut s.clicked);
            }
            for s in &mut all {
                (s.view.missing, s.view.clicked) = (missing.clone(), g.clicked);
            }
            // Das gespeicherte bekommt nur das Gerät, zu dem es gehört
            if g.stored && g.trying.is_none() && all.iter().find(|s| s.asked.is_some()).is_some_and(|s| !s.known) {
                note = UNKNOWN;
                g.forget();
            }
            if let Some(p) = &g.password {
                if let Some(s) = all.iter_mut().find(|s| s.asked.is_some()).filter(|_| g.trying.is_none()) {
                    s.password(p);
                    g.trying = Some(s.view.id);
                }
            } else if !all.iter().any(|s| s.asks_password()) {
                // zuerst die, bei der es gerade falsch war
                let next = all.iter().position(|s| s.asked == Some(true)).or_else(|| all.iter().position(|s| s.asked.is_some()));
                if let Some(n) = next {
                    let wrong = all[n].asked == Some(true);
                    all[n].view.note = note;
                    all[n].state(Zustand::Live(Stand::Password { wrong }));
                    // Die anderen warten nur auf das richtige
                    all.iter_mut().filter(|s| s.asked.is_some()).for_each(|s| s.asked = Some(false));
                }
            }
            true
        });
    }
}

pub struct Hub {
    inner: Mutex<Inner>,
    changed: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
    log: Protokoll,
}

type Reply = Result<Ergebnis, String>;

const WRONG_QUESTION: &str = "Die Sitzung hat etwas gefragt, was es bei dieser Verbindung nicht gibt.";
const NO_LOG: &str = "Das Protokoll lässt sich nicht schreiben.";

const OFF: &str = "Access for Claude is switched off in Remote Manager. Only the user can switch it on there (entry \"Claude-Zugriff\" in the side bar).";
const LOCKED: &str = "The vault in Remote Manager is locked. Ask the user to unlock it.";
const NO_SESSION: &str = "There is no such session. Use session_status to see your sessions or open_session to open one.";

impl Hub {
    /// `wake` weckt die Oberfläche
    pub fn new(log: Protokoll, wake: impl Fn() + Send + Sync + 'static) -> Arc<Hub> {
        Arc::new(Hub { inner: Mutex::default(), changed: Condvar::new(), wake: Box::new(wake), log })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self) {
        self.changed.notify_all();
        (self.wake)();
    }

    fn note(&self, device: &str, text: &str) {
        let _ = self.log.write(device, text);
    }

    pub fn log_path(&self) -> &Path {
        self.log.path()
    }

    // ---------------- Oberfläche ----------------

    /// Schalter, Tresor und Freigaben, wie sie jetzt gelten. Was nicht mehr erlaubt ist, endet sofort.
    pub fn set(&self, on: bool, unlocked: bool, devices: Vec<Geraet>) {
        let mut i = self.lock();
        if (i.on, i.unlocked) == (on, unlocked) && i.devices == devices {
            return;
        }
        (i.on, i.unlocked, i.devices) = (on, unlocked, devices);
        let reason = if !on { "Der Zugriff für Claude wurde ausgeschaltet." } else { "Der Tresor wurde gesperrt." };
        let Inner { sessions, devices, .. } = &mut *i;
        for s in sessions.iter_mut().filter(|s| s.open()) {
            if !(on && unlocked) {
                self.end(s, reason);
            } else if !devices.iter().any(|d| (&d.id, &d.host, &d.server) == (&s.view.device.id, &s.view.device.host, &s.view.device.server)) {
                self.end(s, "Das Gerät ist für Claude nicht mehr freigegeben, oder der eingestellte Server wurde geändert.");
            }
        }
        if !(on && unlocked) {
            i.keep.clear();
        }
        i.passwords();
        drop(i);
        self.changed.notify_all();
    }

    pub fn views(&self) -> Vec<Ansicht> {
        let mut i = self.lock();
        self.expire(&mut i);
        i.sessions.iter().map(|s| s.view.clone()).collect()
    }

    /// Mit wie vielen Claude-Programmen besteht Verbindung?
    pub fn clients(&self) -> usize {
        self.lock().clients.len()
    }

    fn with(&self, id: u64, f: impl FnOnce(&Self, &mut Sitzung)) {
        let mut i = self.lock();
        if let Some(s) = i.sessions.iter_mut().find(|s| s.view.id == id && s.open()) {
            f(self, s);
        }
        i.passwords();
        drop(i);
        self.tell();
    }

    /// Antwort auf eine Anfrage: diese Sitzungen der Gruppe sind erlaubt, alle anderen abgelehnt
    pub fn decide(&self, group: u64, allowed: &[(u64, Recht)]) {
        let mut i = self.lock();
        let Inner { sessions, refused, .. } = &mut *i;
        let mut asked: Vec<&mut Sitzung> = sessions.iter_mut().filter(|s| s.view.group == group && s.view.state == Zustand::Ask).collect();
        let right = |s: &Sitzung| allowed.iter().find(|(id, _)| *id == s.view.id).map(|(_, r)| *r);
        let any = asked.iter().any(|s| right(s).is_some());
        for s in &mut asked {
            let art = s.view.art;
            match right(s) {
                Some(r) => {
                    let less = match art {
                        _ if r == Recht::Control => "",
                        Art::Files => " (nur vom Gerät holen)",
                        _ => " (nur ansehen)",
                    };
                    if self.log.write(&s.view.device.name, &format!("Erlaubt: {}{less}", art.label())).is_err() {
                        self.end(s, NO_LOG);
                        continue;
                    }
                    s.view.right = r;
                    s.state(Zustand::Allowed);
                }
                None => {
                    // Ganz abgelehnt gilt für das Gerät, sonst nur für das, was nicht angehakt war
                    refused.insert((s.view.device.id.clone(), any.then_some(art)), Instant::now());
                    self.end(s, "Der Nutzer hat abgelehnt.");
                }
            }
        }
        i.passwords();
        drop(i);
        self.tell();
    }

    /// Erlaubte Sitzungen, für die die Oberfläche jetzt die Anmeldung zusammenstellen soll (jede nur einmal)
    pub fn take_allowed(&self) -> Vec<Ansicht> {
        let mut i = self.lock();
        let all = i.sessions.iter_mut().filter(|s| s.view.state == Zustand::Allowed);
        all.map(|s| {
            s.state(Zustand::Preparing);
            s.view.clone()
        })
        .collect()
    }

    /// Im Tresor gespeichertes Kennwort für die Gruppe dieser Sitzung, vor [`Hub::attach`]
    pub fn offer(&self, id: u64, password: Zeroizing<String>) {
        let mut i = self.lock();
        let Some(group) = i.sessions.iter().find(|s| s.view.id == id && s.open()).map(|s| s.view.group) else { return };
        if let Some(g) = i.groups.iter_mut().find(|g| g.id == group && !g.offered && g.password.is_none()) {
            (g.offered, g.stored, g.password) = (true, true, Some(password));
        }
    }

    /// Kennwort, das der Nutzer gerade eingegeben hat; `keep`: im Tresor speichern, sobald das Gerät es angenommen hat ([`Hub::take_keep`])
    pub fn password(&self, id: u64, password: Zeroizing<String>, keep: bool) {
        let mut i = self.lock();
        let Some(s) = i.sessions.iter_mut().find(|s| s.view.id == id && s.asks_password()) else { return };
        s.password(&password);
        let group = s.view.group;
        if let Some(g) = i.groups.iter_mut().find(|g| g.id == group) {
            g.forget();
            (g.password, g.keep, g.trying, g.clicked) = (Some(password), keep, Some(id), false);
        }
        drop(i);
        self.tell();
    }

    /// Nur für Tests der Oberfläche
    #[doc(hidden)]
    pub fn forget_refusals(&self) {
        self.lock().refused.clear();
    }

    pub fn take_keep(&self) -> Vec<Merken> {
        std::mem::take(&mut self.lock().keep)
    }

    /// Geräte, an denen die Anmeldung geklappt hat, jedes einmal je Sitzung
    pub fn take_device_keys(&self) -> Vec<DeviceKey> {
        let mut i = self.lock();
        let new = i.sessions.iter_mut().filter(|s| s.signed_in && s.known && !s.told);
        new.map(|s| {
            s.told = true;
            let d = &s.view.device;
            DeviceKey { connection: d.id.clone(), host: d.host.clone(), server: d.server.clone(), key: s.view.device_key.clone() }
        })
        .collect()
    }

    pub fn answer(&self, id: u64, answer: Antwort) {
        if let Antwort::Password(p) = answer {
            return self.password(id, p, false);
        }
        self.with(id, |h, s| {
            if matches!(&s.view.state, Zustand::Live(l) if l.asks()) {
                if let Antwort::Trust { .. } = answer {
                    h.note(&s.view.device.name, "Zertifikat vom Nutzer bestätigt");
                }
                s.send(&Order::Answer(answer));
                s.state(Zustand::Live(Stand::Connecting));
            }
        });
    }

    pub fn stop(&self, id: u64) {
        self.with(id, |h, s| h.end(s, "Der Nutzer hat die Sitzung beendet."));
    }

    /// Zusehen beginnen oder aufhören. Ändert an der Sitzung nichts, auch nicht ihre Frist; Claude erfährt davon nichts.
    pub fn watch(&self, id: u64, on: bool) {
        self.with(id, |_, s| {
            if s.view.art == Art::Screen && s.watched != on {
                s.watched = on;
                s.shown.clear();
                s.send(&Order::Watch(on));
            }
        });
    }

    /// Was gerade zu sehen ist. `seen`: Nummer des Standes, den der Aufrufer schon hat, sonst 0
    pub fn glance(&self, id: u64, seen: u64) -> Blick {
        let i = self.lock();
        match i.sessions.iter().find(|s| s.view.id == id) {
            Some(s) if !s.running() || s.shown.is_empty() => Blick::Nothing,
            Some(s) if s.shown_number == seen => Blick::Same,
            Some(s) if s.view.art == Art::Screen => Blick::Picture(s.shown_number, s.shown.clone()),
            Some(s) => Blick::History(s.shown_number, s.shown.clone()),
            None => Blick::Nothing,
        }
    }

    /// `reason` sieht nur der Nutzer
    pub fn fail(&self, id: u64, reason: &str) {
        self.with(id, |h, s| h.end_private(s, reason));
    }

    /// Wartet diese Sitzung noch auf ihre Anmeldung?
    pub fn preparing(&self, id: u64) -> bool {
        self.lock().sessions.iter().any(|s| s.view.id == id && s.view.state == Zustand::Preparing)
    }

    /// Beendete Sitzung nicht mehr zeigen
    pub fn dismiss(&self, id: u64) {
        self.lock().sessions.retain(|s| s.view.id != id || s.open());
    }

    /// Sitzungsprozess starten
    pub fn attach(self: &Arc<Self>, id: u64, start: &Start) {
        self.attach_with(id, start, &crate::paths::sibling_exe("remote-manager-integriert"));
    }

    pub fn attach_with(self: &Arc<Self>, id: u64, start: &Start, exe: &Path) {
        // Inzwischen beendet: Die Anmeldung verlässt dieses Programm gar nicht erst
        if !self.preparing(id) {
            return;
        }
        let child = Command::new(exe).arg(super::SWITCH).env_remove("SSLKEYLOGFILE").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        match child {
            Ok(mut c) => {
                let (input, output) = (c.stdin.take().expect("umgeleitet"), c.stdout.take().expect("umgeleitet"));
                self.attach_pipes(id, start, Box::new(input), Box::new(BufReader::new(output)), Box::new(Prozess(Some(c))));
            }
            Err(e) => self.fail(id, &format!("Die Sitzung konnte nicht gestartet werden: {e}")),
        }
    }

    /// Sitzung über eine vorhandene Leitung; `process` wird mit dem Ende der Sitzung fallen gelassen
    pub fn attach_pipes(self: &Arc<Self>, id: u64, start: &Start, mut line: Box<dyn Write + Send>, mut output: Box<dyn BufRead + Send>, process: Box<dyn Any + Send>) {
        let sent = line.write_all(start.to_line().as_bytes()).and_then(|()| line.write_all(b"\n")).and_then(|()| line.flush());
        if let Err(e) = sent {
            return self.fail(id, &format!("Die Sitzung konnte nicht gestartet werden: {e}"));
        }
        let mut parts = Some((line, process));
        self.with(id, |_, s| {
            if s.view.state == Zustand::Preparing {
                let (line, process) = parts.take().expect("nur einmal");
                (s.line, s.process) = (Some(line), Some(process));
                s.state(Zustand::Live(Stand::Connecting));
            }
        });
        // Fristen gelten auch, wenn das Fenster ruht und niemand sonst nachsieht
        let hub = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(10));
                let Some(h) = hub.upgrade() else { return };
                if !h.views().iter().any(|v| v.id == id && !matches!(v.state, Zustand::Ended(_))) {
                    return h.tell();
                }
            }
        });
        let hub = self.clone();
        std::thread::spawn(move || {
            // Der Prozess verarbeitet Daten eines fremden Geräts: Ihm wird nicht mehr geglaubt als nötig
            let mut reason = "Die Sitzung ist unerwartet beendet worden.";
            let mut line = String::new();
            loop {
                line.clear();
                match Read::take(&mut output, MOST_LINE).read_line(&mut line) {
                    Ok(n) if n as u64 == MOST_LINE && !line.ends_with('\n') => {
                        reason = "Die Sitzung hat zu viel auf einmal geschickt.";
                        break;
                    }
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
                match Meldung::from_line(&line) {
                    // Holt sich das Fenster selbst ab, die Hauptansicht muss dafür nicht neu gezeichnet werden
                    Some(Meldung::Bild(data)) => {
                        if let Some(s) = hub.lock().sessions.iter_mut().find(|s| s.view.id == id && s.watched && s.open()) {
                            s.show(data);
                        }
                    }
                    Some(m) => hub.with(id, |h, s| h.take(s, m)),
                    None => {}
                }
            }
            hub.with(id, |h, s| h.end(s, reason));
        });
    }

    fn take(&self, s: &mut Sitzung, m: Meldung) {
        match m {
            Meldung::Stand(Stand::Ended(reason)) if reason == NOBODY || reason == FORBIDDEN => self.end(s, if reason == NOBODY { NOBODY } else { FORBIDDEN }),
            Meldung::Stand(Stand::Ended(reason)) => self.end_private(s, &reason),
            // Jede Art Verbindung hat ihre eigenen Fragen. Eine fremde wollte dem Nutzer nur ein Kennwort entlocken, das hier nicht hingehört.
            Meldung::Stand(Stand::Login { .. } | Stand::Certificate { .. }) if !s.view.device.rdp => self.end(s, WRONG_QUESTION),
            Meldung::Stand(Stand::Password { .. } | Stand::Code { .. } | Stand::Choose(_)) if s.view.device.rdp => self.end(s, WRONG_QUESTION),
            // Ob und wo gefragt wird, entscheidet die Gruppe
            Meldung::Stand(Stand::Password { .. }) if s.signed_in => self.end(s, "Das Gerät verlangt das Kennwort erneut."),
            Meldung::Stand(Stand::Password { wrong }) => (s.asked, s.accepted, s.sent) = (Some(wrong), false, false),
            Meldung::Stand(stand) => {
                s.asked = None;
                s.accepted |= stand == Stand::Accept;
                if !s.signed_in && matches!(stand, Stand::SignedIn | Stand::Running | Stand::Code { .. } | Stand::Choose(_)) {
                    (s.signed_in, s.clicked) = (true, s.accepted || !s.sent);
                }
                if stand == Stand::Running && s.view.last.is_empty() && self.log.write(&s.view.device.name, "Verbunden").is_err() {
                    return self.end(s, NO_LOG);
                }
                s.state(Zustand::Live(stand));
            }
            Meldung::Reply { number, result } if s.waiting == Some(number) => s.reply = Some(result),
            Meldung::Geraet { key, known } if !s.view.device.rdp => (s.view.device_key, s.known) = (key, known),
            Meldung::Reply { .. } | Meldung::Bild(_) | Meldung::Geraet { .. } => {}
        }
    }

    /// `reason`: fester Text, den auch Claude und das Protokoll bekommen
    fn end(&self, s: &mut Sitzung, reason: &'static str) {
        (s.line, s.process, s.watched, s.asked) = (None, None, false, None);
        s.shown = String::new();
        s.state(Zustand::Ended(reason.to_string()));
        self.note(&s.view.device.name, &format!("Beendet ({}): {reason}", s.view.art.label()));
    }

    fn end_private(&self, s: &mut Sitzung, reason: &str) {
        s.private = true;
        self.end(s, "Verbindung nicht zustande gekommen oder getrennt.");
        s.view.state = Zustand::Ended(reason.to_string());
    }

    fn expire(&self, i: &mut Inner) {
        // Bleibt die Frage nach dem Kennwort liegen, enden alle, die darauf warten; sonst käme sie für jede noch einmal
        let late: Vec<u64> = i.sessions.iter().filter(|s| s.asks_password() && s.view.since.elapsed() > ASK_TIME).map(|s| s.view.group).collect();
        for s in i.sessions.iter_mut().filter(|s| s.open()) {
            let asking = matches!(s.view.state, Zustand::Ask | Zustand::Preparing) || matches!(&s.view.state, Zustand::Live(l) if l.asks());
            if asking && s.view.since.elapsed() > ASK_TIME || s.asked.is_some() && late.contains(&s.view.group) {
                self.end(s, "Es kam keine Antwort.");
            } else if s.used.elapsed() > IDLE && s.waiting.is_none() {
                self.end(s, "Die Sitzung war lange unbenutzt.");
            }
        }
        i.sessions.retain(|s| s.open() || s.view.since.elapsed() < KEEP_ENDED);
        i.refused.retain(|_, at| at.elapsed() < COOL_DOWN);
        i.passwords();
    }

    // ---------------- Aufrufe von Claude ----------------

    /// Ein Claude-Programm meldet sich an. Seine Sitzungen enden mit ihm ([`Hub::gone`]).
    pub fn hello(&self, key: &str, name: &str) -> bool {
        let mut i = self.lock();
        if !(16..=64).contains(&key.len()) || i.clients.contains_key(key) || i.clients.len() >= MOST_CLIENTS {
            return false;
        }
        let name = plain(name, 40);
        i.clients.insert(key.into(), if name.is_empty() { "Claude".into() } else { name });
        drop(i);
        self.tell();
        true
    }

    pub fn gone(&self, key: &str) {
        let mut i = self.lock();
        i.clients.remove(key);
        for s in i.sessions.iter_mut().filter(|s| s.open() && s.client == key) {
            self.end(s, "Claude hat sich abgemeldet.");
        }
        i.passwords();
        drop(i);
        self.tell();
    }

    pub fn handle(&self, client: &str, tool: &str, args: &Value) -> Reply {
        let mut i = self.lock();
        self.expire(&mut i);
        self.gate(&i, client)?;
        match tool {
            "list_connections" => Ok(Ergebnis::text(list(&i.devices))),
            "open_session" => self.open(i, client, args),
            "session_status" => self.status(i, client, args),
            "close_session" => {
                let s = find(&mut i, client, args)?;
                let (id, group, asking) = (s.view.id, s.view.group, s.view.state == Zustand::Ask);
                // Während der Nutzer gefragt wird, endet die ganze Anfrage: Sonst wechselte unter seiner Maus, was er gerade erlaubt
                for s in i.sessions.iter_mut().filter(|s| s.open() && (s.view.id == id || asking && s.view.group == group && s.view.state == Zustand::Ask)) {
                    self.end(s, "Claude hat die Sitzung geschlossen.");
                }
                i.passwords();
                drop(i);
                self.tell();
                Ok(Ergebnis::text("Closed."))
            }
            _ => match Aktion::parse(tool, args) {
                Some(a) => self.act(i, client, tool, args, a?),
                None => Err("Unknown tool.".into()),
            },
        }
    }

    fn gate(&self, i: &Inner, client: &str) -> Result<(), String> {
        if !i.on {
            Err(OFF.into())
        } else if !i.unlocked {
            Err(LOCKED.into())
        } else if !i.clients.contains_key(client) {
            Err("Not connected to Remote Manager.".into())
        } else {
            Ok(())
        }
    }

    fn open(&self, mut i: MutexGuard<'_, Inner>, client: &str, args: &Value) -> Reply {
        let wanted = args["connection"].as_str().unwrap_or_default().trim();
        let mut fits = i.devices.iter().filter(|d| d.id == wanted || d.name.eq_ignore_ascii_case(wanted));
        // Dieselbe Antwort, ob es die Verbindung gibt oder nicht
        let device = fits.next().cloned().ok_or("This connection is not released for Claude, or it does not exist. list_connections shows the released ones; only the user can release more, in Remote Manager under \"Claude-Zugriff\".")?;
        if fits.next().is_some() {
            return Err("Several released connections have this name. Use the id from list_connections.".into());
        }
        let arts = modes(args)?;
        if device.rdp && arts != [Art::Screen] {
            return Err("RDP connections only offer mode screen. Use the terminal or the file manager inside the remote desktop.".into());
        }
        let purpose = plain(args["purpose"].as_str().unwrap_or_default(), 300);
        if purpose.is_empty() {
            return Err("Give a purpose: one sentence in the user's language about what you want to do there. The user sees it when asked for permission.".into());
        }
        // Was schon läuft, wird nicht noch einmal gefragt
        let have = |i: &Inner, art: Art| i.sessions.iter().find(|s| s.open() && s.client == client && s.view.device.id == device.id && s.view.art == art).map(|s| (s.view.id, s.text()));
        let there: Vec<(u64, String)> = arts.iter().filter_map(|a| have(&i, *a)).collect();
        let arts: Vec<Art> = arts.into_iter().filter(|a| have(&i, *a).is_none()).collect();
        if arts.is_empty() {
            return Ok(Ergebnis::text(format!("There already is a session.\n{}", there.into_iter().map(|t| t.1).collect::<Vec<_>>().join("\n"))));
        }
        if i.sessions.iter().any(|s| s.view.state == Zustand::Ask) {
            return Err("The user is already being asked about another session. Wait for that answer first.".into());
        }
        if i.sessions.iter().filter(|s| s.open()).count() + arts.len() > MOST_SESSIONS {
            return Err(format!("At most {MOST_SESSIONS} sessions at a time. Close one first."));
        }
        if [None].into_iter().chain(arts.iter().copied().map(Some)).any(|a| i.refused.contains_key(&(device.id.clone(), a))) {
            return Err("The user has just declined this. Talk to the user before asking again.".into());
        }
        let name = i.clients.get(client).cloned().unwrap_or_default();
        self.log.write(&device.name, &format!("Anfrage von {name}: {} – {purpose}", arts.iter().map(|a| a.label()).collect::<Vec<_>>().join(" + "))).map_err(|_| "The activity log cannot be written, so no session is opened. Tell the user.")?;
        let (group, now) = (i.next + 1, Instant::now());
        i.groups.push(Gruppe { id: group, ..Default::default() });
        let mut ids: Vec<u64> = there.into_iter().map(|t| t.0).collect();
        for art in arts {
            i.next += 1;
            let id = i.next;
            ids.push(id);
            let view = Ansicht { id, group, client: name.clone(), device: device.clone(), art, purpose: purpose.clone(), right: Recht::View, state: Zustand::Ask, last: String::new(), since: now, note: "", missing: vec![], clicked: false, device_key: String::new() };
            i.sessions.push(Sitzung {
                view,
                client: client.into(),
                used: now,
                line: None,
                process: None,
                next: 0,
                waiting: None,
                reply: None,
                asked: None,
                signed_in: false,
                accepted: false,
                sent: false,
                clicked: false,
                known: false,
                told: false,
                private: false,
                watched: false,
                shown: String::new(),
                shown_number: 0,
            });
        }
        drop(i);
        self.tell();
        self.wait_ready(client, &ids, Duration::from_secs(25))
    }

    fn status(&self, i: MutexGuard<'_, Inner>, client: &str, args: &Value) -> Reply {
        let wait = Duration::from_secs_f64(args["wait_seconds"].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0).clamp(0.0, 50.0));
        if args["session"].is_null() {
            let all: Vec<u64> = i.sessions.iter().filter(|s| s.client == client).map(|s| s.view.id).collect();
            drop(i);
            return if all.is_empty() { Ok(Ergebnis::text("No sessions.")) } else { self.wait_ready(client, &all, wait) };
        }
        let id = number(args)?;
        drop(i);
        let r = self.wait_ready(client, &[id], wait)?;
        // Dateiübertragungen laufen weiter; ihr Stand gehört dazu
        let files = self.lock().sessions.iter().any(|s| s.view.id == id && s.view.art == Art::Files && s.running() && s.waiting.is_none());
        if !files {
            return Ok(r);
        }
        let t = self.act(self.lock(), client, "transfers", args, Aktion::Transfers)?;
        Ok(Ergebnis::text(format!("{}\n{}", r.text, t.text)))
    }

    /// Warten, bis alle diese Sitzungen laufen oder beendet sind
    fn wait_ready(&self, client: &str, ids: &[u64], time: Duration) -> Reply {
        let end = Instant::now() + time;
        let mut i = self.lock();
        loop {
            self.expire(&mut i);
            let all: Vec<&Sitzung> = i.sessions.iter().filter(|s| ids.contains(&s.view.id) && s.client == client).collect();
            if all.is_empty() {
                return Err(NO_SESSION.into());
            }
            let left = end.saturating_duration_since(Instant::now());
            if all.iter().all(|s| s.running() || !s.open()) || left.is_zero() {
                return Ok(Ergebnis::text(all.iter().map(|s| s.text()).collect::<Vec<_>>().join("\n")));
            }
            i = self.changed.wait_timeout(i, left.min(Duration::from_secs(5))).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn act(&self, mut i: MutexGuard<'_, Inner>, client: &str, tool: &str, args: &Value, a: Aktion) -> Reply {
        let id = number(args)?;
        // Aufträge einer Sitzung laufen nacheinander
        let queue = Instant::now() + Duration::from_secs(60);
        let number = loop {
            let s = find(&mut i, client, args)?;
            if !s.running() {
                return Err(s.text());
            }
            if !a.fits(s.view.art) {
                return Err(format!("This does not work in a session with mode {}.", s.view.art.name()));
            }
            if a.needs() > s.view.right {
                return Err("The user only allowed viewing in this session. Ask the user if you need to do more; then close the session and open a new one.".into());
            }
            if s.waiting.is_none() {
                let text = a.describe();
                // Ohne Protokoll geschieht nichts
                self.log.write(&s.view.device.name, &text).map_err(|_| "The activity log cannot be written, so nothing was done. Tell the user.")?;
                match &a {
                    Aktion::Run { command, .. } if !command.is_empty() => s.tell(&format!("› {}", shown(command))),
                    _ => s.tell(&format!("› {text}")),
                }
                s.view.last = text;
                s.next += 1;
                (s.waiting, s.reply, s.used) = (Some(s.next), None, Instant::now());
                s.send(&Order::Do { number: s.next, tool: tool.into(), args: args.clone() });
                break s.next;
            }
            if Instant::now() >= queue {
                return Err("The session is still busy with another call.".into());
            }
            i = self.changed.wait_timeout(i, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
        };
        (self.wake)();
        let end = Instant::now() + a.patience();
        loop {
            // Beendet und schon aufgeräumt: `find` meldet es
            let s = i.sessions.iter_mut().find(|s| s.view.id == id && s.client == client).ok_or(NO_SESSION)?;
            if s.waiting != Some(number) {
                return Err("The call was interrupted.".into());
            }
            let left = end.saturating_duration_since(Instant::now());
            if s.reply.is_some() || !s.open() || left.is_zero() {
                (s.waiting, s.used) = (None, Instant::now());
                let r = s.reply.take().unwrap_or_else(|| Err(if s.open() { "The remote device did not answer in time.".into() } else { s.text() }));
                s.tell(match &r {
                    Ok(e) => &e.text,
                    Err(e) => e,
                });
                drop(i);
                self.changed.notify_all();
                return r;
            }
            i = self.changed.wait_timeout(i, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Gewünschte Arten, jede einmal. `mode` gab es bis 0.11 allein.
fn modes(args: &Value) -> Result<Vec<Art>, String> {
    let names: Vec<&Value> = match &args["modes"] {
        Value::Array(all) => all.iter().collect(),
        Value::Null => vec![&args["mode"]],
        one => vec![one],
    };
    let mut out = Vec::new();
    for n in names {
        let art = if n.is_null() { Some(Art::Screen) } else { Art::ALL.into_iter().find(|a| n.as_str() == Some(a.name())) };
        let art = art.ok_or("modes must be a list of screen, terminal and files")?;
        if !out.contains(&art) {
            out.push(art);
        }
    }
    if out.is_empty() { Err("modes must name at least one of screen, terminal and files.".into()) } else { Ok(out) }
}

fn number(args: &Value) -> Result<u64, String> {
    let v = &args["session"];
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).ok_or_else(|| "Missing session: the number from open_session.".to_string())
}

fn find<'a>(i: &'a mut Inner, client: &str, args: &Value) -> Result<&'a mut Sitzung, String> {
    let id = number(args)?;
    // Sitzungen anderer Programme gibt es für dieses nicht
    i.sessions.iter_mut().find(|s| s.view.id == id && s.client == client).ok_or_else(|| NO_SESSION.to_string())
}

fn list(devices: &[Geraet]) -> String {
    if devices.is_empty() {
        return "The user has not released any connection for Claude yet. This is done in Remote Manager under \"Claude-Zugriff\".".into();
    }
    let all: Vec<Value> = devices
        .iter()
        .map(|d| json!({ "id": d.id, "name": d.name, "folder": d.folder, "type": if d.rdp { "rdp" } else { "rustdesk" }, "modes": if d.rdp { json!(["screen"]) } else { json!(["screen", "terminal", "files"]) } }))
        .collect();
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

/// Befehl für den Verlauf: Was nicht zu sehen wäre, ist erkennbar, ebenso, dass etwas fehlt
fn shown(command: &str) -> String {
    const MOST: usize = 2000;
    let mut out: String = command.chars().take(MOST).map(|c| if crate::host::hidden(c) { '\u{fffd}' } else { c }).collect();
    let all = command.chars().count();
    if all > MOST {
        out += &format!(" … (gekürzt, zusammen {all} Zeichen)");
    }
    out
}

impl Sitzung {
    fn open(&self) -> bool {
        !matches!(self.view.state, Zustand::Ended(_))
    }

    fn running(&self) -> bool {
        self.view.state == Zustand::Live(Stand::Running)
    }

    /// Fragt diese Sitzung den Nutzer gerade nach dem Kennwort?
    fn asks_password(&self) -> bool {
        matches!(self.view.state, Zustand::Live(Stand::Password { .. }))
    }

    fn password(&mut self, p: &Zeroizing<String>) {
        self.send(&Order::Answer(Antwort::Password(p.clone())));
        (self.asked, self.sent, self.view.note) = (None, true, "");
        self.state(Zustand::Live(Stand::Connecting));
    }

    fn state(&mut self, z: Zustand) {
        if self.view.state != z {
            (self.view.state, self.view.since, self.used) = (z, Instant::now(), Instant::now());
        }
    }

    fn show(&mut self, what: String) {
        (self.shown, self.shown_number) = (what, self.shown_number + 1);
    }

    /// Verlauf von Terminal und Dateien fortschreiben; das Älteste fällt heraus
    fn tell(&mut self, text: &str) {
        if self.view.art == Art::Screen || !self.open() {
            return;
        }
        let mut all = std::mem::take(&mut self.shown);
        all.extend(text.trim_end().chars().filter(|c| *c == '\n' || !crate::host::hidden(*c)));
        all.push('\n');
        if all.len() > MOST_HISTORY {
            let from = all.ceil_char_boundary(all.len() - MOST_HISTORY);
            let line = all[from..].find('\n').map_or(from, |n| from + n + 1);
            all.drain(..line);
        }
        self.show(all);
    }

    /// Ist der Prozess weg, meldet das der Lesethread
    fn send(&mut self, o: &Order) {
        if let Some(l) = &mut self.line {
            let _ = l.write_all(o.to_line().as_bytes()).and_then(|()| l.write_all(b"\n")).and_then(|()| l.flush());
        }
    }

    /// Stand für Claude. Was der Nutzer gefragt wird, steht hier nur der Art nach.
    fn text(&self) -> String {
        const ASKED: &str = "Tell the user; you cannot do this yourself. Then call session_status with wait_seconds.";
        let v = &self.view;
        let state = match &v.state {
            Zustand::Ask => format!("waiting for the user's permission in the Remote Manager window. {ASKED}"),
            Zustand::Allowed | Zustand::Preparing => "permitted, signing in".into(),
            Zustand::Live(l) => match l {
                // Gefragt wird bei einer anderen Sitzung der Gruppe
                Stand::Connecting if self.asked.is_some() => "waiting for the password in the Remote Manager window, or for Accept at the remote device".into(),
                Stand::Connecting => "connecting".into(),
                Stand::SignedIn => "signed in, waiting for the device".into(),
                Stand::Password { .. } => format!("{} {ASKED} Never ask the user for the password in the chat.", accept_or_password(v)),
                Stand::Login { .. } => format!("the user has to enter the password in the Remote Manager window. {ASKED} Never ask the user for the password in the chat."),
                Stand::Code { .. } => format!("the user has to enter a security code in the Remote Manager window. {ASKED} Never ask for the code in the chat."),
                Stand::Choose(_) => format!("the user has to choose a Windows session in the Remote Manager window. {ASKED}"),
                Stand::Certificate { .. } => format!("the user has to check the server certificate in the Remote Manager window. {ASKED}"),
                Stand::Accept if v.missing.len() > 1 => "somebody at the remote device has to click Accept, once for each mode".into(),
                Stand::Accept => "somebody at the remote device has to accept the connection".into(),
                Stand::Running if v.right == Recht::View => "ready, viewing only".into(),
                Stand::Running => "ready".into(),
                Stand::Ended(_) => "ended".into(),
            },
            Zustand::Ended(_) if self.private => "ended: the connection failed or was closed. Remote Manager shows the user the reason; ask them if you need it.".into(),
            Zustand::Ended(t) => format!("ended: {t}"),
        };
        format!("Session {} ({}, {}): {state}", v.id, v.device.name, v.art.name())
    }
}

/// Wie es bei einem RustDesk-Gerät weitergeht, für Claude: Kennwort im Fenster oder „Annehmen“ am Gerät
fn accept_or_password(v: &Ansicht) -> String {
    let names = v.missing.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ");
    if v.clicked {
        return format!("another mode was accepted at the remote device without a password, but each mode is a connection of its own there. Somebody at the device has to click Accept in its RustDesk window again, once for each of: {names}. Or the user enters the password in the Remote Manager window.");
    }
    let each = if v.missing.len() > 1 { format!(" Each mode is a connection of its own there, so Accept has to be clicked once for each of: {names}.") } else { String::new() };
    format!("the user has to enter the password in the Remote Manager window, or somebody at the remote device has to click Accept in its RustDesk window.{each}")
}

/// Sitzungsprozess: Mit dem Schließen der Leitung meldet er sich ab und geht. Wer hängt, wird beendet.
struct Prozess(Option<Child>);

impl Drop for Prozess {
    fn drop(&mut self) {
        let Some(mut c) = self.0.take() else { return };
        std::thread::spawn(move || {
            for _ in 0..50 {
                if !matches!(c.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = c.kill();
            let _ = c.wait();
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rdpsession::Params;

    const ME: &str = "0123456789abcdef";

    pub(crate) fn device(id: &str, rdp: bool) -> Geraet {
        Geraet { id: id.into(), name: format!("Gerät {id}"), folder: "Test".into(), rdp, host: "geheim.example".into(), user: "FIRMA\\test".into(), server: "KEY=".into() }
    }

    pub(crate) fn hub(name: &str) -> (Arc<Hub>, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("rm-hub-{name}-{}.txt", crate::model::new_id()));
        (Hub::new(Protokoll::new(path.clone()), || {}), path)
    }

    /// Sitzungsprozess, der jeden Auftrag mit seinem Namen beantwortet
    fn fake(h: &Arc<Hub>, id: u64) {
        let (input, to) = std::io::pipe().unwrap();
        let (from, mut out) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(input).lines().map_while(Result::ok);
            assert!(Start::from_line(&lines.next().unwrap()).is_some());
            let mut say = |m: Meldung| writeln!(out, "{}", m.to_line()).unwrap();
            say(Meldung::Geraet { key: "00ff".into(), known: true });
            say(Meldung::Stand(Stand::Password { wrong: false }));
            for l in lines {
                match Order::from_line(&l).unwrap() {
                    Order::Answer(Antwort::Password(p)) => say(Meldung::Stand(if p.as_str() == "richtig" { Stand::Running } else { Stand::Password { wrong: true } })),
                    Order::Watch(on) => (0..2).filter(|_| on).for_each(|n| say(Meldung::Bild(format!("Bild{n}")))),
                    Order::Do { tool, .. } if tool == "wait" => return,
                    Order::Do { number, tool, .. } => say(Meldung::Reply { number, result: Ok(Ergebnis::text(format!("getan: {tool}"))) }),
                    _ => {}
                }
            }
        });
        let start = Start::Rdp(Params { rdp: "full address:s:a\n".into(), ..Default::default() });
        h.attach_pipes(id, &start, Box::new(to), Box::new(BufReader::new(from)), Box::new(()));
    }

    fn allow(h: &Arc<Hub>, id: u64, right: Recht) {
        let group = h.views().iter().find(|v| v.id == id).unwrap().group;
        h.decide(group, &[(id, right)]);
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..400 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{what}");
    }

    fn open(h: &Arc<Hub>, args: Value) -> std::thread::JoinHandle<Reply> {
        let h = h.clone();
        std::thread::spawn(move || h.handle(ME, "open_session", &args))
    }

    #[test]
    fn nothing_without_the_user() {
        let (h, log) = hub("zu");
        let err = |tool: &str, v: Value| h.handle(ME, tool, &v).unwrap_err();
        assert!(h.hello(ME, "claude\n-code") && !h.hello(ME, "zweimal") && !h.hello("kurz", "a"));
        assert_eq!(err("list_connections", json!({})), OFF);
        h.set(true, false, vec![device("a", true)]);
        assert_eq!(err("list_connections", json!({})), LOCKED);
        h.set(true, true, vec![device("a", true), device("b", false)]);
        assert!(h.handle("fremdfremdfremdfremd", "list_connections", &json!({})).is_err());
        let list = h.handle(ME, "list_connections", &json!({})).unwrap().text;
        assert!(list.contains("Gerät a") && !list.contains("geheim.example") && !list.contains("FIRMA"), "{list}");
        // nicht freigegeben, falsche Art, ohne Zweck
        assert!(err("open_session", json!({"connection": "c", "purpose": "x"})).contains("not released"));
        assert!(err("open_session", json!({"connection": "a", "purpose": "x", "mode": "terminal"})).contains("only offer"));
        assert!(err("open_session", json!({"connection": "a"})).contains("purpose"));
        // Erlauben, Antworten und Freigeben sind keine Werkzeuge
        for tool in ["allow", "answer", "deny", "set", "release", "transfer"] {
            assert_eq!(err(tool, json!({"session": 1})), "Unknown tool.");
        }
        assert!(h.views().is_empty());
        std::fs::remove_file(log).ok();
    }

    #[test]
    fn a_session_from_request_to_end() {
        let (h, log) = hub("ablauf");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false), device("b", false)]);
        let asked = open(&h, json!({"connection": "Gerät A", "purpose": "Dienst\u{202e} neu starten"}));
        // gefunden wird nur, was genau so heißt (Groß und klein egal)
        until("Frage", || h.views().len() == 1);
        let v = h.views().remove(0);
        assert!(v.state == Zustand::Ask && v.purpose == "Dienst neu starten" && v.client == "claude-code" && h.take_allowed().is_empty());
        assert!(h.handle(ME, "screenshot", &json!({"session": v.id})).unwrap_err().contains("permission"));
        assert!(h.handle(ME, "open_session", &json!({"connection": "b", "purpose": "x"})).unwrap_err().contains("already being asked"));
        allow(&h, v.id, Recht::View);
        assert_eq!(h.take_allowed().len(), 1);
        assert!(h.take_allowed().is_empty(), "nur einmal starten");
        fake(&h, v.id);
        let is = |s: Stand| h.views()[0].state == Zustand::Live(s);
        until("Kennwortfrage", || is(Stand::Password { wrong: false }));
        h.answer(v.id, Antwort::Password("falsch".to_string().into()));
        until("falsches Kennwort", || is(Stand::Password { wrong: true }));
        h.answer(v.id, Antwort::Password("richtig".to_string().into()));
        let text = asked.join().unwrap().unwrap().text;
        assert!(text.contains("ready, viewing only"), "{text}");
        // Ansehen ja, bedienen nein
        assert_eq!(h.handle(ME, "screenshot", &json!({"session": v.id})).unwrap().text, "getan: screenshot");
        assert!(h.handle(ME, "click", &json!({"session": v.id, "x": 1, "y": 1})).unwrap_err().contains("only allowed viewing"));
        assert!(h.handle(ME, "run_command", &json!({"session": v.id, "command": "a"})).unwrap_err().contains("mode screen"));
        // Zusehen: Bilder nur, solange der Nutzer es will; Claude kann es nicht auslösen
        assert_eq!(h.glance(v.id, 0), Blick::Nothing);
        assert_eq!(h.handle(ME, "watch", &json!({"session": v.id, "on": true})).unwrap_err(), "Unknown tool.");
        let used = h.lock().sessions[0].used;
        h.watch(v.id, true);
        until("Bild", || matches!(h.glance(v.id, 0), Blick::Picture(2, d) if d == "Bild1"));
        assert_eq!((h.glance(v.id, 2), h.glance(99, 0)), (Blick::Same, Blick::Nothing));
        assert_eq!(h.lock().sessions[0].used, used, "Zusehen hält eine unbenutzte Sitzung nicht offen");
        h.watch(v.id, false);
        assert!(h.glance(v.id, 0) == Blick::Nothing && h.views()[0].state == Zustand::Live(Stand::Running), "Fenster zu, Sitzung läuft weiter");
        h.watch(v.id, true);
        until("wieder ein Bild", || matches!(h.glance(v.id, 0), Blick::Picture(4, _)));
        // Eine zweite Zustimmung gibt es nicht nachträglich
        allow(&h, v.id, Recht::Control);
        assert_eq!(h.views()[0].right, Recht::View);
        // fremde Programme kommen nicht heran
        h.hello("fremdfremdfremdfremd", "x");
        assert_eq!(h.handle("fremdfremdfremdfremd", "screenshot", &json!({"session": v.id})).unwrap_err(), NO_SESSION);
        assert_eq!(h.handle("fremdfremdfremdfremd", "session_status", &json!({})).unwrap().text, "No sessions.");
        // Prozess weg, während ein Auftrag läuft
        assert!(h.handle(ME, "wait", &json!({"session": v.id})).unwrap_err().contains("ended"));
        assert_eq!(h.glance(v.id, 0), Blick::Nothing, "kein Bild nach dem Ende");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("Dienst neu starten") && text.contains("nur ansehen") && text.contains("Bildschirmfoto") && !text.contains("richtig"), "{text}");
        std::fs::remove_file(log).unwrap();
    }

    #[test]
    fn the_user_ends_it_at_once() {
        for how in 0..6 {
            let (h, log) = hub("ende");
            h.hello(ME, "claude-code");
            let all = vec![device("a", false)];
            h.set(true, true, all.clone());
            let asked = open(&h, json!({"connection": "a", "purpose": "x", "mode": "terminal"}));
            until("Frage", || h.views().len() == 1);
            let id = h.views()[0].id;
            allow(&h, id, Recht::Control);
            h.take_allowed();
            fake(&h, id);
            until("Kennwortfrage", || h.views()[0].state == Zustand::Live(Stand::Password { wrong: false }));
            h.answer(id, Antwort::Password("richtig".to_string().into()));
            asked.join().unwrap().unwrap();
            assert_eq!(h.handle(ME, "run_command", &json!({"session": id, "command": "dir"})).unwrap().text, "getan: run_command");
            // Verlauf auch von vor dem Zusehen
            h.watch(id, true);
            assert_eq!(h.glance(id, 0), Blick::History(2, "› dir\ngetan: run_command\n".into()));
            h.handle(ME, "run_command", &json!({"session": id, "command": "x".repeat(9000)})).unwrap();
            for _ in 0..80 {
                h.handle(ME, "run_command", &json!({"session": id, "command": "y".repeat(1999)})).unwrap();
            }
            assert!(matches!(h.glance(id, 0), Blick::History(_, t) if t.len() <= MOST_HISTORY && t.starts_with(['›', 'g']) && t.ends_with("getan: run_command\n") && !t.contains('x')));
            match how {
                0 => h.stop(id),
                1 => h.set(true, false, all),
                2 => h.set(false, true, all),
                3 => h.set(true, true, vec![Geraet { host: "anderer.example".into(), ..device("a", false) }]),
                4 => h.set(true, true, vec![Geraet { server: "ANDERER=".into(), ..device("a", false) }]),
                _ => h.gone(ME),
            }
            assert!(matches!(h.views()[0].state, Zustand::Ended(_)), "{how}");
            assert!(h.handle(ME, "run_command", &json!({"session": id, "command": "dir"})).is_err());
            assert!(h.lock().sessions[0].line.is_none(), "die Leitung ist zu");
            assert!(h.glance(id, 0) == Blick::Nothing && h.lock().sessions[0].shown.is_empty(), "kein Verlauf nach dem Ende");
            h.dismiss(id);
            assert!(h.views().is_empty());
            std::fs::remove_file(log).unwrap();
        }
    }

    #[test]
    fn a_refusal_holds() {
        let (h, log) = hub("nein");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false)]);
        let asked = open(&h, json!({"connection": "a", "purpose": "x"}));
        until("Frage", || h.views().len() == 1);
        h.decide(h.views()[0].group, &[]);
        assert!(asked.join().unwrap().unwrap().text.contains("abgelehnt"));
        // auch nicht für eine andere Art von Sitzung
        for mode in ["screen", "terminal"] {
            assert!(h.handle(ME, "open_session", &json!({"connection": "a", "purpose": "x", "mode": mode})).unwrap_err().contains("declined"));
        }
        // Ohne Protokoll keine Sitzung
        let h = Hub::new(Protokoll::new(std::env::temp_dir().join("gibt es nicht/x.txt")), || {});
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", true)]);
        assert!(h.handle(ME, "open_session", &json!({"connection": "a", "purpose": "x"})).unwrap_err().contains("activity log"));
        std::fs::remove_file(log).unwrap();
    }

    /// Warum es nicht ging, erfährt der Nutzer. Claude und das Protokoll bekommen nur, dass es nicht ging.
    #[test]
    fn reasons_stay_in_the_window() {
        let (h, log) = hub("grund");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", true)]);
        let asked = open(&h, json!({"connection": "a", "purpose": "x"}));
        until("Frage", || h.views().len() == 1);
        let id = h.views()[0].id;
        allow(&h, id, Recht::View);
        assert!(h.take_allowed().len() == 1 && h.preparing(id));
        h.fail(id, "Eintrag „Admin (geheim)“ auf srv.example fehlt");
        assert_eq!(h.views()[0].state, Zustand::Ended("Eintrag „Admin (geheim)“ auf srv.example fehlt".into()));
        let told = asked.join().unwrap().unwrap().text;
        assert!(told.contains("ended") && !told.contains("geheim") && !told.contains("srv.example"), "{told}");
        // Danach startet kein Prozess mehr; der falsche Pfad fiele sonst als neuer Grund auf
        assert!(!h.preparing(id));
        h.attach_with(id, &Start::Rdp(Params::default()), Path::new("gibt es nicht"));
        assert!(matches!(&h.views()[0].state, Zustand::Ended(t) if t.contains("fehlt")));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("Beendet") && !text.contains("geheim") && !text.contains("srv.example"), "{text}");
        std::fs::remove_file(log).unwrap();
    }

    /// Alles zusammen: eine Frage, ein Kennwort, und was nicht angehakt ist, ist abgelehnt
    #[test]
    fn one_question_and_one_password() {
        let (h, log) = hub("zusammen");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false), device("b", true)]);
        let err = |v: Value| h.handle(ME, "open_session", &v).unwrap_err();
        assert!(err(json!({"connection": "b", "purpose": "x", "modes": ["screen", "files"]})).contains("only offer"));
        for modes in [json!([]), json!(["alles"]), json!([null, 1])] {
            assert!(err(json!({"connection": "a", "purpose": "x", "modes": modes})).contains("modes must"));
        }
        let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["screen", "terminal", "files", "screen"]}));
        until("Fragen", || h.views().len() == 3);
        let v = h.views();
        let id = |art: Art| v.iter().find(|v| v.art == art).unwrap().id;
        let (screen, terminal, files) = (id(Art::Screen), id(Art::Terminal), id(Art::Files));
        assert!(v.iter().all(|x| x.group == v[0].group && x.state == Zustand::Ask));
        h.decide(v[0].group, &[(screen, Recht::Control), (files, Recht::View)]);
        let state = |id: u64| h.views().into_iter().find(|v| v.id == id).unwrap();
        assert!(matches!(state(terminal).state, Zustand::Ended(_)) && state(screen).right == Recht::Control && state(files).right == Recht::View);
        // nur das Abgelehnte ist gesperrt
        assert!(err(json!({"connection": "a", "purpose": "x", "modes": ["terminal", "files"]})).contains("declined"));
        assert!(h.handle(ME, "open_session", &json!({"connection": "a", "purpose": "x", "modes": ["files"]})).unwrap().text.contains("already is"));
        h.take_allowed();
        // Gefragt wird nur bei einer, die andere wartet mit
        fake(&h, screen);
        fake(&h, files);
        let asking = || h.views().iter().filter(|v| matches!(v.state, Zustand::Live(Stand::Password { .. }))).map(|v| v.id).collect::<Vec<_>>();
        until("beide fragen", || h.lock().sessions.iter().filter(|s| s.asked.is_some()).count() == 2);
        assert_eq!(asking().len(), 1);
        let first = asking()[0];
        h.password(first, "falsch".to_string().into(), true);
        until("falsch", || state(first).state == Zustand::Live(Stand::Password { wrong: true }));
        assert!(asking() == [first] && h.lock().groups[0].password.is_none(), "die zweite probiert ein falsches nicht auch noch");
        h.password(first, "richtig".to_string().into(), true);
        let text = asked.join().unwrap().unwrap().text;
        assert!(text.lines().count() == 3 && text.matches(": ready").count() == 2, "{text}");
        assert!(h.lock().groups.is_empty(), "danach steht es nirgends mehr");
        let keep = h.take_keep();
        assert!(keep.len() == 1 && keep[0].device == "a" && keep[0].password.as_str() == "richtig" && h.take_keep().is_empty());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("nur vom Gerät holen") && !text.contains("richtig") && !text.contains("falsch"), "{text}");
        std::fs::remove_file(log).unwrap();
    }

    /// Das Kennwort aus dem Tresor geht einmal hinaus; passt es nicht, wird gefragt
    #[test]
    fn stored_password_is_tried_once() {
        for stored in ["richtig", "alt"] {
            let (h, log) = hub("tresor");
            h.hello(ME, "claude-code");
            h.set(true, true, vec![device("a", false)]);
            let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["terminal", "files"]}));
            until("Fragen", || h.views().len() == 2);
            let v = h.views();
            h.decide(v[0].group, &[(v[0].id, Recht::Control), (v[1].id, Recht::Control)]);
            for x in h.take_allowed() {
                h.offer(x.id, stored.to_string().into());
                fake(&h, x.id);
            }
            if stored == "alt" {
                let first = || h.views().into_iter().find(|v| v.state == Zustand::Live(Stand::Password { wrong: true }));
                until("nachfragen", || first().is_some());
                let v = first().unwrap();
                assert_eq!(v.note, STORED_WRONG);
                h.offer(v.id, stored.to_string().into());
                assert!(h.lock().groups[0].password.is_none(), "nicht noch einmal anbieten");
                h.password(v.id, "richtig".to_string().into(), false);
            }
            let text = asked.join().unwrap().unwrap().text;
            assert_eq!(text.matches(": ready").count(), 2, "{text}");
            assert!(h.lock().groups.is_empty() && h.take_keep().is_empty());
            std::fs::remove_file(log).unwrap();
        }
    }

    /// Eine Sitzung, die nur aus `say` besteht
    fn one(h: &Arc<Hub>, rdp: bool, stored: Option<&str>) -> (u64, std::thread::JoinHandle<Reply>) {
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", rdp)]);
        let asked = open(h, json!({"connection": "a", "purpose": "x"}));
        until("Frage", || h.views().len() == 1);
        let id = h.views()[0].id;
        allow(h, id, Recht::Control);
        h.take_allowed();
        if let Some(p) = stored {
            h.offer(id, p.to_string().into());
        }
        (id, asked)
    }

    fn say(h: &Arc<Hub>, id: u64, m: Meldung) {
        h.with(id, |h, s| h.take(s, m));
    }

    /// Das Kennwort aus dem Tresor bekommt nur ein bekanntes Gerät; den Schlüssel erfährt die Oberfläche erst nach der Anmeldung
    #[test]
    fn stored_password_needs_a_known_device() {
        for known in [None, Some(false), Some(true)] {
            let (h, log) = hub("fremd");
            let (id, asked) = one(&h, false, Some("geheim"));
            if let Some(known) = known {
                say(&h, id, Meldung::Geraet { key: "00ff".into(), known });
            }
            say(&h, id, Meldung::Stand(Stand::Password { wrong: false }));
            let v = h.views().remove(0);
            if known == Some(true) {
                assert!(v.state == Zustand::Live(Stand::Connecting) && h.lock().groups[0].trying == Some(id));
            } else {
                assert!(v.state == Zustand::Live(Stand::Password { wrong: false }) && v.note == UNKNOWN && h.lock().groups[0].password.is_none());
                assert_eq!(v.device_key, if known.is_some() { "00ff" } else { "" });
                h.password(id, "geheim".to_string().into(), false);
            }
            assert!(h.take_device_keys().is_empty(), "noch nicht angemeldet");
            say(&h, id, Meldung::Geraet { key: "00ff".into(), known: true });
            say(&h, id, Meldung::Stand(Stand::Running));
            let keys = h.take_device_keys();
            assert!(keys.len() == 1 && keys[0].key == "00ff" && keys[0].connection == "a" && keys[0].server == "KEY=" && h.take_device_keys().is_empty());
            asked.join().unwrap().unwrap();
            std::fs::remove_file(log).unwrap();
        }
    }

    /// Hat am Gerät jemand zugestimmt, sagt die Anmeldung nichts über das Kennwort
    #[test]
    fn only_a_checked_password_is_kept() {
        for clicked in [false, true] {
            let (h, log) = hub("klick");
            let (id, asked) = one(&h, false, None);
            // Vorher schon auf jemanden gewartet: sagt nichts über das Kennwort danach
            say(&h, id, Meldung::Stand(Stand::Accept));
            say(&h, id, Meldung::Stand(Stand::Password { wrong: false }));
            h.password(id, "vertippt".to_string().into(), true);
            if clicked {
                say(&h, id, Meldung::Stand(Stand::Accept));
            }
            say(&h, id, Meldung::Stand(Stand::Running));
            assert_eq!(h.take_keep().len(), usize::from(!clicked));
            assert!(h.lock().groups.is_empty());
            asked.join().unwrap().unwrap();
            std::fs::remove_file(log).unwrap();
        }
    }

    /// Ohne Kennwort: Jede Art wird am Gerät einzeln angenommen. Ihre Frage verschwindet damit sofort, und für den Rest fehlt nur ein weiteres „Annehmen“.
    #[test]
    fn accepting_one_mode_leaves_a_hint_for_the_others() {
        let (h, log) = hub("annehmen");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false)]);
        let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["screen", "terminal", "files"]}));
        until("Fragen", || h.views().len() == 3);
        let v = h.views();
        h.decide(v[0].group, &v.iter().map(|x| (x.id, Recht::Control)).collect::<Vec<_>>());
        h.take_allowed();
        let ids: Vec<u64> = v.iter().map(|x| x.id).collect();
        let password = |wrong| Stand::Password { wrong };
        let told = |id: u64| h.handle(ME, "session_status", &json!({"session": id})).unwrap().text;
        let view = |n: usize| h.views().remove(n);
        for id in &ids {
            say(&h, *id, Meldung::Stand(Stand::Connecting));
            say(&h, *id, Meldung::Stand(password(false)));
        }
        assert!(view(0).state == Zustand::Live(password(false)) && !view(0).clicked && view(0).missing == Art::ALL);
        let text = told(ids[0]);
        assert!(text.contains("enter the password") && text.contains("click Accept") && text.contains("once for each of: screen, terminal, files"), "{text}");
        assert!(told(ids[1]).contains("or for Accept"), "auch die, bei der die Frage nicht steht");
        // Angenommen wird eine, bei der sie nicht steht
        say(&h, ids[1], Meldung::Stand(Stand::SignedIn));
        assert!(view(1).state == Zustand::Live(Stand::SignedIn) && view(0).state == Zustand::Live(password(false)));
        assert!(view(0).clicked && view(0).missing == [Art::Screen, Art::Files]);
        let text = told(ids[0]);
        assert!(text.contains("accepted at the remote device") && text.contains("once for each of: screen, files"), "{text}");
        // ... dann die, bei der sie steht: Nur noch eine fehlt, und nichts wurde dabei von selbst geschickt
        say(&h, ids[0], Meldung::Stand(Stand::Running));
        assert!(view(0).state == Zustand::Live(Stand::Running) && view(2).state == Zustand::Live(password(false)) && view(2).clicked && view(2).missing == [Art::Files]);
        assert!(h.lock().groups[0].password.is_none() && !h.lock().sessions[2].signed_in);
        // Doch ein Kennwort, aber ein falsches: wieder die gewöhnliche Frage
        h.password(ids[2], "falsch".to_string().into(), true);
        say(&h, ids[2], Meldung::Stand(password(true)));
        assert!(view(2).state == Zustand::Live(password(true)) && !view(2).clicked);
        // und danach angenommen: kein geprüftes Kennwort, also nichts zu speichern
        say(&h, ids[2], Meldung::Stand(Stand::Running));
        assert!(h.take_keep().is_empty() && h.lock().groups.is_empty());
        assert_eq!(told(ids[1]).matches("signed in").count(), 1);
        h.set(false, true, vec![]);
        asked.join().unwrap().unwrap();
        std::fs::remove_file(log).unwrap();
    }

    /// Mit Kennwort angemeldet heißt nicht angenommen: Nach einem Einmalkennwort wird gewöhnlich weitergefragt
    #[test]
    fn a_password_is_not_a_click() {
        let (h, log) = hub("einmal");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false)]);
        let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["screen", "terminal"]}));
        until("Fragen", || h.views().len() == 2);
        let v = h.views();
        h.decide(v[0].group, &[(v[0].id, Recht::Control), (v[1].id, Recht::Control)]);
        h.take_allowed();
        v.iter().for_each(|x| say(&h, x.id, Meldung::Stand(Stand::Password { wrong: false })));
        h.password(v[0].id, "einmal".to_string().into(), false);
        say(&h, v[0].id, Meldung::Stand(Stand::Connecting));
        say(&h, v[0].id, Meldung::Stand(Stand::Running));
        assert_eq!(h.lock().groups[0].trying, Some(v[1].id), "die zweite bekommt es von selbst");
        say(&h, v[1].id, Meldung::Stand(Stand::Password { wrong: true }));
        let second = h.views().remove(1);
        assert!(second.state == Zustand::Live(Stand::Password { wrong: true }) && second.note == ONLY_ONCE && !second.clicked);
        h.set(false, true, vec![]);
        asked.join().unwrap().unwrap();
        std::fs::remove_file(log).unwrap();
    }

    /// Ein übernommener Sitzungsprozess kann weder nach fremden Kennwörtern fragen noch den Speicher füllen
    #[test]
    fn sessions_are_kept_in_bounds() {
        let login = || Stand::Login { user: "u".into(), error: String::new() };
        let certificate = || Stand::Certificate { host: "h".into(), fingerprint: "00".into(), changed: false, reason: String::new() };
        for (rdp, stand, fits) in [
            (false, login(), false),
            (false, certificate(), false),
            (true, login(), true),
            (true, certificate(), true),
            (true, Stand::Password { wrong: false }, false),
            (true, Stand::Code { wrong: false }, false),
            (false, Stand::Code { wrong: false }, true),
        ] {
            let (h, log) = hub("frage");
            let (id, asked) = one(&h, rdp, None);
            say(&h, id, Meldung::Stand(stand.clone()));
            assert_eq!(h.views()[0].state, if fits { Zustand::Live(stand) } else { Zustand::Ended(WRONG_QUESTION.into()) });
            h.stop(id);
            asked.join().unwrap().unwrap();
            std::fs::remove_file(log).unwrap();
        }
        // Zeile ohne Ende
        let (h, log) = hub("lang");
        let (id, asked) = one(&h, true, None);
        let endless = BufReader::new(std::io::repeat(b'x'));
        h.attach_pipes(id, &Start::Rdp(Params::default()), Box::new(std::io::sink()), Box::new(endless), Box::new(()));
        until("zu lang", || matches!(&h.views()[0].state, Zustand::Ended(t) if t.contains("zu viel")));
        asked.join().unwrap().unwrap();
        std::fs::remove_file(log).unwrap();
    }

    #[test]
    fn history_hides_nothing() {
        assert_eq!(shown("dir  /b"), "dir  /b");
        assert_eq!(shown("echo a\u{202e}b\u{200b}"), "echo a\u{fffd}b\u{fffd}");
        let long = shown(&"x".repeat(2001));
        assert!(long.starts_with(&"x".repeat(2000)) && long.ends_with("… (gekürzt, zusammen 2001 Zeichen)"));
    }

    /// Schließt Claude während der Frage einen Teil davon, ist die ganze Anfrage weg
    #[test]
    fn a_question_does_not_change() {
        let (h, log) = hub("wechsel");
        h.hello(ME, "claude-code");
        h.set(true, true, vec![device("a", false)]);
        let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["screen", "terminal"]}));
        until("Fragen", || h.views().len() == 2);
        h.handle(ME, "close_session", &json!({"session": h.views()[0].id})).unwrap();
        assert!(h.views().iter().all(|v| matches!(v.state, Zustand::Ended(_))));
        asked.join().unwrap().unwrap();
        std::fs::remove_file(log).unwrap();
    }

    /// Lehnt das Gerät nur das Terminal ab, versucht es die nächste Sitzung mit demselben Kennwort. Angemeldet zählt schon vor dem ersten Bild.
    #[test]
    fn password_survives_an_unrelated_end() {
        for reason in [NOBODY, FORBIDDEN, "Zu viele falsche Kennwörter."] {
            let (h, log) = hub("anders");
            h.hello(ME, "claude-code");
            h.set(true, true, vec![device("a", false)]);
            let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["terminal", "screen", "files"]}));
            until("Fragen", || h.views().len() == 3);
            let v = h.views();
            h.decide(v[0].group, &v.iter().map(|x| (x.id, Recht::Control)).collect::<Vec<_>>());
            h.take_allowed();
            h.offer(v[0].id, "richtig".to_string().into());
            let say = |id: u64, s: Stand| h.with(id, |h, x| h.take(x, Meldung::Stand(s)));
            v.iter().for_each(|x| h.with(x.id, |h, x| h.take(x, Meldung::Geraet { key: "00ff".into(), known: true })));
            v.iter().for_each(|x| say(x.id, Stand::Password { wrong: false }));
            assert_eq!(h.lock().groups[0].trying, Some(v[0].id));
            say(v[0].id, Stand::Ended(reason.into()));
            if reason == NOBODY || reason == FORBIDDEN {
                assert_eq!(h.lock().groups[0].trying, Some(v[1].id));
                say(v[1].id, Stand::SignedIn);
                assert_eq!(h.lock().groups[0].trying, Some(v[2].id));
                say(v[2].id, Stand::SignedIn);
                assert!(h.lock().groups.is_empty());
                say(v[1].id, Stand::Password { wrong: false });
                assert!(matches!(h.views()[1].state, Zustand::Ended(_)), "fragt nicht ohne Gruppe weiter");
            } else {
                assert!(h.lock().groups[0].password.is_none() && h.views()[1].state == Zustand::Live(Stand::Password { wrong: false }));
            }
            h.set(false, true, vec![]);
            asked.join().unwrap().unwrap();
            std::fs::remove_file(log).unwrap();
        }
    }

    /// Endet die Sitzung beim Versuch oder wird gesperrt, ist das Kennwort weg
    #[test]
    fn password_goes_with_the_session() {
        for lock in [false, true] {
            let (h, log) = hub("weg");
            h.hello(ME, "claude-code");
            h.set(true, true, vec![device("a", false)]);
            let asked = open(&h, json!({"connection": "a", "purpose": "x", "modes": ["screen", "files"]}));
            until("Fragen", || h.views().len() == 2);
            let v = h.views();
            h.decide(v[0].group, &[(v[0].id, Recht::Control), (v[1].id, Recht::Control)]);
            h.take_allowed();
            fake(&h, v[0].id);
            until("Kennwort", || h.views()[0].state == Zustand::Live(Stand::Password { wrong: false }));
            {
                let mut i = h.lock();
                i.groups[0].password = Some("geheim".to_string().into());
                i.groups[0].trying = Some(v[0].id);
            }
            if lock { h.set(true, false, vec![]) } else { h.stop(v[0].id) }
            assert!(h.lock().groups.iter().all(|g| g.password.is_none()));
            assert_eq!(h.lock().groups.is_empty(), lock);
            h.stop(v[1].id);
            assert!(h.lock().groups.is_empty());
            asked.join().unwrap().unwrap();
            std::fs::remove_file(log).unwrap();
        }
    }
}
