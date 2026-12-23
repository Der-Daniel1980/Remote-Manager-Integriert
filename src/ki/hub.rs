//! Schaltstelle im Hauptprogramm: prüft jeden Aufruf von Claude, hält die Sitzungen und zeigt der Oberfläche, was zu fragen und was gerade los
//! ist. Erlauben und beantworten kann nur die Oberfläche ([`Hub::allow`], [`Hub::answer`]); über [`Hub::handle`], den einzigen Weg von
//! außen, ist beides nicht zu erreichen.

use super::aktion::Aktion;
use super::leitung::{Antwort, Ergebnis, Meldung, Order, Stand, Start};
use super::protokoll::Protokoll;
use super::{Art, Recht, plain};
use serde_json::{Value, json};
use std::any::Any;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
    pub client: String,
    pub device: Geraet,
    pub art: Art,
    pub purpose: String,
    pub right: Recht,
    pub state: Zustand,
    pub last: String,
    /// Seit wann dieser Zustand gilt
    pub since: Instant,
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
    next: u64,
    refused: HashMap<String, Instant>,
}

pub struct Hub {
    inner: Mutex<Inner>,
    changed: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
    log: Protokoll,
}

type Reply = Result<Ergebnis, String>;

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
            } else if !devices.iter().any(|d| (&d.id, &d.host) == (&s.view.device.id, &s.view.device.host)) {
                self.end(s, "Das Gerät ist für Claude nicht mehr freigegeben.");
            }
        }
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
        if let Some(s) = self.lock().sessions.iter_mut().find(|s| s.view.id == id && s.open()) {
            f(self, s);
        }
        self.tell();
    }

    pub fn allow(&self, id: u64, right: Recht) {
        self.with(id, |h, s| {
            if s.view.state == Zustand::Ask {
                if h.log.write(&s.view.device.name, if right == Recht::Control { "Erlaubt: ansehen und bedienen" } else { "Erlaubt: nur ansehen" }).is_err() {
                    return h.end(s, NO_LOG);
                }
                s.view.right = right;
                s.state(Zustand::Allowed);
            }
        });
    }

    pub fn deny(&self, id: u64) {
        let mut i = self.lock();
        let Inner { sessions, refused, .. } = &mut *i;
        if let Some(s) = sessions.iter_mut().find(|s| s.view.id == id && s.open()) {
            refused.insert(s.view.device.id.clone(), Instant::now());
            self.end(s, "Der Nutzer hat abgelehnt.");
        }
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

    pub fn answer(&self, id: u64, answer: Antwort) {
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
    pub fn attach_pipes(self: &Arc<Self>, id: u64, start: &Start, mut line: Box<dyn Write + Send>, output: Box<dyn BufRead + Send>, process: Box<dyn Any + Send>) {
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
            for line in output.lines().map_while(Result::ok) {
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
            hub.with(id, |h, s| h.end(s, "Die Sitzung ist unerwartet beendet worden."));
        });
    }

    fn take(&self, s: &mut Sitzung, m: Meldung) {
        match m {
            Meldung::Stand(Stand::Ended(reason)) => self.end_private(s, &reason),
            Meldung::Stand(stand) => {
                if stand == Stand::Running && s.view.last.is_empty() && self.log.write(&s.view.device.name, "Verbunden").is_err() {
                    return self.end(s, NO_LOG);
                }
                s.state(Zustand::Live(stand));
            }
            Meldung::Reply { number, result } if s.waiting == Some(number) => s.reply = Some(result),
            Meldung::Reply { .. } | Meldung::Bild(_) => {}
        }
    }

    /// `reason`: fester Text, den auch Claude und das Protokoll bekommen
    fn end(&self, s: &mut Sitzung, reason: &'static str) {
        (s.line, s.process, s.watched) = (None, None, false);
        s.shown = String::new();
        s.state(Zustand::Ended(reason.to_string()));
        self.note(&s.view.device.name, &format!("Beendet: {reason}"));
    }

    fn end_private(&self, s: &mut Sitzung, reason: &str) {
        s.private = true;
        self.end(s, "Verbindung nicht zustande gekommen oder getrennt.");
        s.view.state = Zustand::Ended(reason.to_string());
    }

    fn expire(&self, i: &mut Inner) {
        for s in i.sessions.iter_mut().filter(|s| s.open()) {
            let asking = matches!(s.view.state, Zustand::Ask | Zustand::Preparing) || matches!(&s.view.state, Zustand::Live(l) if l.asks());
            if asking && s.view.since.elapsed() > ASK_TIME {
                self.end(s, "Es kam keine Antwort.");
            } else if s.used.elapsed() > IDLE && s.waiting.is_none() {
                self.end(s, "Die Sitzung war lange unbenutzt.");
            }
        }
        i.sessions.retain(|s| s.open() || s.view.since.elapsed() < KEEP_ENDED);
        i.refused.retain(|_, at| at.elapsed() < COOL_DOWN);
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
                if s.open() {
                    self.end(s, "Claude hat die Sitzung geschlossen.");
                }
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
        let art = match args["mode"].as_str() {
            None => Art::Screen,
            Some(m) => Art::ALL.into_iter().find(|a| a.name() == m).ok_or("mode must be screen, terminal or files")?,
        };
        if device.rdp && art != Art::Screen {
            return Err("RDP connections only offer mode screen. Use the terminal or the file manager inside the remote desktop.".into());
        }
        let purpose = plain(args["purpose"].as_str().unwrap_or_default(), 300);
        if purpose.is_empty() {
            return Err("Give a purpose: one sentence in the user's language about what you want to do there. The user sees it when asked for permission.".into());
        }
        if let Some(s) = i.sessions.iter().find(|s| s.open() && s.client == client && s.view.device.id == device.id && s.view.art == art) {
            return Ok(Ergebnis::text(format!("There already is a session.\n{}", s.text())));
        }
        if i.sessions.iter().any(|s| s.view.state == Zustand::Ask) {
            return Err("The user is already being asked about another session. Wait for that answer first.".into());
        }
        if i.sessions.iter().filter(|s| s.open()).count() >= MOST_SESSIONS {
            return Err(format!("At most {MOST_SESSIONS} sessions at a time. Close one first."));
        }
        if i.refused.contains_key(&device.id) {
            return Err("The user has just declined this. Talk to the user before asking again.".into());
        }
        let name = i.clients.get(client).cloned().unwrap_or_default();
        self.log.write(&device.name, &format!("Anfrage von {name}: {} – {purpose}", art.label())).map_err(|_| "The activity log cannot be written, so no session is opened. Tell the user.")?;
        i.next += 1;
        let (id, now) = (i.next, Instant::now());
        let view = Ansicht { id, client: name, device, art, purpose, right: Recht::View, state: Zustand::Ask, last: String::new(), since: now };
        i.sessions.push(Sitzung { view, client: client.into(), used: now, line: None, process: None, next: 0, waiting: None, reply: None, private: false, watched: false, shown: String::new(), shown_number: 0 });
        drop(i);
        self.tell();
        self.wait_ready(client, id, Duration::from_secs(25))
    }

    fn status(&self, i: MutexGuard<'_, Inner>, client: &str, args: &Value) -> Reply {
        if args["session"].is_null() {
            let all: Vec<String> = i.sessions.iter().filter(|s| s.client == client).map(Sitzung::text).collect();
            return Ok(Ergebnis::text(if all.is_empty() { "No sessions.".into() } else { all.join("\n") }));
        }
        let id = number(args)?;
        drop(i);
        let wait = args["wait_seconds"].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0).clamp(0.0, 50.0);
        let r = self.wait_ready(client, id, Duration::from_secs_f64(wait))?;
        // Dateiübertragungen laufen weiter; ihr Stand gehört dazu
        let files = self.lock().sessions.iter().any(|s| s.view.id == id && s.view.art == Art::Files && s.running() && s.waiting.is_none());
        if !files {
            return Ok(r);
        }
        let t = self.act(self.lock(), client, "transfers", args, Aktion::Transfers)?;
        Ok(Ergebnis::text(format!("{}\n{}", r.text, t.text)))
    }

    /// Warten, bis die Sitzung läuft oder beendet ist
    fn wait_ready(&self, client: &str, id: u64, time: Duration) -> Reply {
        let end = Instant::now() + time;
        let mut i = self.lock();
        loop {
            self.expire(&mut i);
            let s = i.sessions.iter().find(|s| s.view.id == id && s.client == client).ok_or(NO_SESSION)?;
            let left = end.saturating_duration_since(Instant::now());
            if s.running() || !s.open() || left.is_zero() {
                return Ok(Ergebnis::text(s.text()));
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
                    Aktion::Run { command, .. } if !command.is_empty() => s.tell(&format!("› {}", plain(command, 2000))),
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

impl Sitzung {
    fn open(&self) -> bool {
        !matches!(self.view.state, Zustand::Ended(_))
    }

    fn running(&self) -> bool {
        self.view.state == Zustand::Live(Stand::Running)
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
                Stand::Connecting => "connecting".into(),
                Stand::Password { .. } | Stand::Login { .. } => format!("the user has to enter the password in the Remote Manager window. {ASKED} Never ask the user for the password in the chat."),
                Stand::Code { .. } => format!("the user has to enter a security code in the Remote Manager window. {ASKED} Never ask for the code in the chat."),
                Stand::Choose(_) => format!("the user has to choose a Windows session in the Remote Manager window. {ASKED}"),
                Stand::Certificate { .. } => format!("the user has to check the server certificate in the Remote Manager window. {ASKED}"),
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
        Geraet { id: id.into(), name: format!("Gerät {id}"), folder: "Test".into(), rdp, host: "geheim.example".into(), user: "FIRMA\\test".into() }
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
        h.set(true, true, vec![device("a", true), device("b", false)]);
        let asked = open(&h, json!({"connection": "Gerät A", "purpose": "Dienst\u{202e} neu starten"}));
        // gefunden wird nur, was genau so heißt (Groß und klein egal)
        until("Frage", || h.views().len() == 1);
        let v = h.views().remove(0);
        assert!(v.state == Zustand::Ask && v.purpose == "Dienst neu starten" && v.client == "claude-code" && h.take_allowed().is_empty());
        assert!(h.handle(ME, "screenshot", &json!({"session": v.id})).unwrap_err().contains("permission"));
        assert!(h.handle(ME, "open_session", &json!({"connection": "b", "purpose": "x"})).unwrap_err().contains("already being asked"));
        h.allow(v.id, Recht::View);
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
        h.allow(v.id, Recht::Control);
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
        for how in 0..5 {
            let (h, log) = hub("ende");
            h.hello(ME, "claude-code");
            let all = vec![device("a", false)];
            h.set(true, true, all.clone());
            let asked = open(&h, json!({"connection": "a", "purpose": "x", "mode": "terminal"}));
            until("Frage", || h.views().len() == 1);
            let id = h.views()[0].id;
            h.allow(id, Recht::Control);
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
        h.deny(h.views()[0].id);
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
        h.allow(id, Recht::View);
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
}
