//! Sitzung ohne Fenster (`--ki-session`, siehe `rmcore::ki`): verbindet, liefert Bilder und führt aus, was das Hauptprogramm nach Prüfung
//! weiterreicht. Bildschirm, Maus, Tastatur und Zwischenablage dieses PCs bleiben unberührt: Es gibt kein Fenster, keinen Tastaturhaken, und
//! Eingaben gehen nur in die Verbindung.
//!
//! Alles läuft nacheinander in einem Thread. Schließt das Hauptprogramm die Leitung, endet der Prozess, auch mitten in einem Auftrag.

use crate::kibild;
use crate::terminal::{Screen, Shell, Size as Grid, key_text};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use eframe::egui::{self, Modifiers};
use rm_kern::viewer::{self, Entry, EntryKind, JobKind, JobState, Kind, ServerConfig, Terminal, Viewer};
use rm_rdp::keys::{self as rk, Code};
use rmcore::ki::aktion::{Aktion, Button};
use rmcore::ki::leitung::{Antwort, Ergebnis, Meldung, Order, Stand, Start, rdp_background};
use rmcore::ki::tasten::{Combo, Held, Key};
use rmcore::session;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Größe des Bildschirms einer RDP-Sitzung: passt unverkleinert in ein Bild für Claude
const RDP_SIZE: rm_rdp::Size = rm_rdp::Size { width: 1280, height: 800, scale: 100 };
const TERMINAL: Grid = Grid { rows: 40, cols: 160 };
/// Mehr Zeichen einer Ausgabe bekommt Claude nicht auf einmal
const MOST_OUTPUT: usize = 30_000;
const MOST_ENTRIES: usize = 500;

static GONE: AtomicBool = AtomicBool::new(false);

type Done<T = Ergebnis> = Result<T, String>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn report(m: &Meldung) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", m.to_line()).and_then(|()| out.flush());
}

pub fn run() {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if tx.send(zeroize::Zeroizing::new(line)).is_err() {
                break;
            }
        }
        GONE.store(true, Ordering::SeqCst);
        // Das Hauptprogramm hat die Leitung geschlossen: trennen, und wenn das hängt, trotzdem aufhören
        std::thread::sleep(Duration::from_secs(3));
        std::process::exit(0);
    });
    let Some(start) = rx.recv().ok().and_then(|l| Start::from_line(&l)) else { return };
    let mut s = match Side::open(start) {
        Ok(side) => Session { side, told: None },
        Err(e) => return report(&Meldung::Stand(Stand::Ended(e))),
    };
    s.serve(&rx);
    // Erst abmelden, dann gehen
    s.side.close();
    std::process::exit(0);
}

// ---------------- Verbindung ----------------

/// Letztes Bild der Gegenstelle, RGBA
#[derive(Default)]
struct Picture {
    size: (usize, usize),
    rgba: Vec<u8>,
    changed: Option<Instant>,
}

struct Rdp {
    session: rm_rdp::Session,
    picture: Picture,
}

struct Desk {
    viewer: Viewer,
    kind: Kind,
    exchange: PathBuf,
    picture: Picture,
    trusted: bool,
    shell: Arc<Mutex<Screen>>,
    /// letzte Ausgabe der Shell
    heard: Arc<Mutex<Instant>>,
    opened: bool,
    /// Zeile, bis zu der Claude schon gelesen hat (im Verlauf von oben gezählt)
    read: usize,
    /// Eingabezeile der Shell vor dem letzten Befehl, z. B. `PS C:\>`
    prompt: String,
    /// Antwort, wenn es eine Datei am Ziel schon gibt
    replace: bool,
}

enum Side {
    Rdp(Box<Rdp>),
    Desk(Box<Desk>),
}

impl Side {
    fn open(start: Start) -> Done<Side> {
        match start {
            Start::Rdp(p) => {
                let login = rm_rdp::Login { user: p.user.clone(), password: p.password.clone(), ..Default::default() };
                let lines = rdp_background(&p.rdp, RDP_SIZE.width, RDP_SIZE.height);
                if lines.lines().any(|l| l.trim() == "enablecredsspsupport:i:0") {
                    return Err(NO_NLA.into());
                }
                let mut session = rm_rdp::Session::new(&lines, login, &rmcore::rdpsession::certificates(), || {})?;
                if session.phase() == rm_rdp::Phase::Ready {
                    session.connect(RDP_SIZE);
                }
                Ok(Side::Rdp(Box::new(Rdp { session, picture: Picture::default() })))
            }
            Start::RustDesk { params, exchange } => {
                viewer::prepare(session::CORE_NAME)?;
                let s = &params.server;
                viewer::set_server(&ServerConfig { address: s.address.clone(), relay: s.relay.clone(), key: s.key.clone(), always_relay: s.always_relay });
                let kind = match params.kind {
                    session::Kind::Screen => Kind::Screen,
                    session::Kind::Files => Kind::Files,
                    session::Kind::Terminal => Kind::Terminal,
                };
                let viewer = Viewer::connect_background(kind, &params.id, s.always_relay, || {})?;
                let (shell, heard) = (Arc::new(Mutex::new(Screen::new(TERMINAL))), Arc::new(Mutex::new(Instant::now())));
                if kind == Kind::Terminal {
                    let (shell, heard, answer) = (shell.clone(), heard.clone(), viewer.terminal_writer());
                    viewer.set_terminal(Arc::new(move |e| {
                        *lock(&heard) = Instant::now();
                        match e {
                            Terminal::Output(bytes) => {
                                let text = Screen::output(&shell, &bytes);
                                if !text.is_empty() {
                                    answer(text);
                                }
                            }
                            e => lock(&shell).event(e),
                        }
                    }));
                }
                Ok(Side::Desk(Box::new(Desk { viewer, kind, exchange, picture: Picture::default(), trusted: false, shell, heard, opened: false, read: 0, prompt: String::new(), replace: false })))
            }
        }
    }

    fn close(&mut self) {
        match self {
            Side::Rdp(r) => r.session.close(),
            Side::Desk(d) => d.viewer.close(),
        }
    }

    fn picture(&self) -> &Picture {
        match self {
            Side::Rdp(r) => &r.picture,
            Side::Desk(d) => &d.picture,
        }
    }

    /// Neues abholen und Liegengebliebenes schicken
    fn tick(&mut self) {
        match self {
            Side::Rdp(r) => {
                r.session.tick(RDP_SIZE);
                for p in r.session.take_patches() {
                    r.picture.put(&p);
                }
                let _ = r.session.take_notes();
            }
            Side::Desk(d) => d.tick(),
        }
    }

    fn state(&mut self) -> Stand {
        match self {
            Side::Rdp(r) => r.state(),
            Side::Desk(d) => d.state(),
        }
    }

    fn answer(&mut self, a: Antwort) {
        match (self, a) {
            (Side::Rdp(r), Antwort::Login { user, password }) => {
                r.session.set_login(rm_rdp::Login { user, password, ..Default::default() });
                r.connect();
            }
            (Side::Rdp(r), Antwort::Trust { remember }) => {
                let _ = r.session.trust(remember);
                r.connect();
            }
            (Side::Desk(d), Antwort::Password(p)) => d.viewer.login(&p),
            (Side::Desk(d), Antwort::Code(c)) => d.viewer.send_code(&c),
            (Side::Desk(d), Antwort::Choose(n)) => d.viewer.choose_session(n),
            _ => {}
        }
    }
}

const NO_NLA: &str = "Diese Verbindung meldet sich ohne Netzwerkanmeldung (NLA) an. Dann stünde Claude vor dem Anmeldebildschirm des Servers und bräuchte das Kennwort. Das geht im Hintergrund nicht.";

impl Picture {
    fn put(&mut self, p: &rm_rdp::Patch) {
        if self.size != p.full {
            self.size = p.full;
            self.rgba = vec![0; p.full.0 * p.full.1 * 4];
        }
        for (row, line) in p.pixels.chunks_exact(p.area.w).enumerate() {
            let at = ((p.area.y + row) * self.size.0 + p.area.x) * 4;
            for (to, from) in self.rgba[at..at + p.area.w * 4].chunks_exact_mut(4).zip(line) {
                to.copy_from_slice(&from.to_le_bytes());
            }
        }
        self.changed = Some(Instant::now());
    }
}

impl Rdp {
    fn connect(&mut self) {
        if self.session.phase() == rm_rdp::Phase::Ready {
            self.session.connect(RDP_SIZE);
        }
    }

    fn state(&self) -> Stand {
        use rm_rdp::Phase as P;
        match self.session.phase() {
            P::Login { error } if self.session.gateway_login().is_some() => {
                Stand::Ended(format!("{}Das RD-Gateway verlangt eine eigene Anmeldung. Das geht im Hintergrund nicht.", error.map(|e| format!("{e}\n")).unwrap_or_default()))
            }
            P::Login { error } => Stand::Login { user: self.session.login().user.clone(), error: error.unwrap_or_default() },
            P::Ready | P::Connecting | P::Reconnecting(..) => Stand::Connecting,
            P::Certificate { host, fingerprint, changed, reason } => Stand::Certificate { host, fingerprint, changed, reason },
            P::NoNla => Stand::Ended(NO_NLA.into()),
            P::Running => Stand::Running,
            P::Failed(t) => Stand::Ended(t),
            P::Closed => Stand::Ended("Die Sitzung wurde beendet.".into()),
        }
    }
}

impl Desk {
    fn tick(&mut self) {
        if let Some(f) = self.viewer.take_frame() {
            self.picture.size = (f.width, f.height);
            let old = std::mem::replace(&mut self.picture.rgba, f.rgba);
            self.picture.changed = Some(Instant::now());
            self.viewer.recycle(viewer::Frame { width: 0, height: 0, rgba: old });
        }
        while let Some(q) = self.viewer.question() {
            // Auf diesem PC wird nie etwas ersetzt; am Gerät nur, wenn es verlangt war
            self.viewer.answer(&q, q.upload && self.replace, true);
        }
    }

    fn state(&mut self) -> Stand {
        use viewer::Phase as P;
        let s = self.viewer.status();
        if s.key_changed {
            return Stand::Ended("Das Gerät meldet sich mit einem anderen Schlüssel als bisher. Bitte zuerst selbst verbinden und prüfen, ob es wirklich das richtige Gerät ist.".into());
        }
        if let P::Insecure { .. } = s.phase {
            return Stand::Ended("Die Verbindung wäre nicht verschlüsselt. Im Hintergrund wird sie dann nicht aufgebaut.".into());
        }
        match s.phase {
            P::Connecting | P::WaitForImage => Stand::Connecting,
            P::Password { wrong } => Stand::Password { wrong },
            P::SecondFactor { wrong } => Stand::Code { wrong },
            P::WaitForAccept => Stand::Accept,
            P::ChooseSession => Stand::Choose(s.sessions),
            P::Running => {
                if s.encrypted != Some(true) {
                    return Stand::Ended("Die Verbindung ist nicht verschlüsselt.".into());
                }
                if !self.trusted {
                    self.trusted = true;
                    self.viewer.remember_key();
                }
                if self.kind == Kind::Terminal && !self.opened {
                    self.opened = true;
                    self.viewer.open_terminal(TERMINAL.rows, TERMINAL.cols);
                }
                if self.kind == Kind::Terminal {
                    return match lock(&self.shell).shell.clone() {
                        Shell::Starting => Stand::Connecting,
                        Shell::Running => Stand::Running,
                        Shell::Ended(code) => Stand::Ended(format!("Die Shell am Gerät wurde beendet (Rückgabewert {code}).")),
                        Shell::Failed(e) => Stand::Ended(format!("Meldung des Geräts: {e}")),
                    };
                }
                Stand::Running
            }
            P::Failed { title, text, .. } => Stand::Ended(if text.is_empty() { title } else { text }),
            P::Closed => Stand::Ended("Die Sitzung wurde beendet.".into()),
            P::Insecure { .. } => unreachable!("oben behandelt"),
        }
    }
}

// ---------------- Ablauf ----------------

struct Session {
    side: Side,
    told: Option<Stand>,
}

const ENDED: &str = "The session has ended.";

impl Session {
    fn serve(&mut self, rx: &Receiver<zeroize::Zeroizing<String>>) {
        while self.pump().is_ok() {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(line) => match Order::from_line(&line) {
                    Some(Order::Answer(a)) => self.side.answer(a),
                    Some(Order::Do { number, tool, args }) => {
                        let result = Aktion::parse(&tool, &args).unwrap_or_else(|| Err("Unknown tool".into())).and_then(|a| self.act(a));
                        report(&Meldung::Reply { number, result });
                    }
                    None => {}
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Einmal nachsehen und melden, was sich geändert hat. Fehler: Es ist vorbei.
    fn pump(&mut self) -> Done<()> {
        if GONE.load(Ordering::SeqCst) {
            return Err(ENDED.into());
        }
        self.side.tick();
        let state = self.side.state();
        let over = matches!(state, Stand::Ended(_));
        if self.told.as_ref() != Some(&state) {
            report(&Meldung::Stand(state.clone()));
            self.told = Some(state);
        }
        if over { Err(ENDED.into()) } else { Ok(()) }
    }

    fn sleep(&mut self, ms: u64) -> Done<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.pump()?;
            let rest = end.saturating_duration_since(Instant::now());
            if rest.is_zero() {
                return Ok(());
            }
            std::thread::sleep(rest.min(Duration::from_millis(10)));
        }
    }

    /// Bis sich `quiet` ms nichts mehr ändert, höchstens `most` ms
    fn settle(&mut self, quiet: u64, most: u64) -> Done<()> {
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(most) {
            self.sleep(20)?;
            let since = self.side.picture().changed.map_or(begin, |c| c.max(begin)).elapsed();
            if self.side.picture().changed.is_some() && since >= Duration::from_millis(quiet) {
                break;
            }
        }
        Ok(())
    }

    fn act(&mut self, a: Aktion) -> Done {
        self.pump()?;
        if self.told != Some(Stand::Running) {
            return Err("The session is not connected right now. Check session_status.".into());
        }
        if a.needs() == rmcore::ki::Recht::Control && let Side::Desk(d) = &self.side && d.kind == Kind::Screen && !d.viewer.status().may_control {
            return Err("The remote device does not allow mouse and keyboard input.".into());
        }
        match a {
            Aktion::Screenshot { region, display } => {
                if let Some(n) = display {
                    self.show_display(n)?;
                }
                self.settle(150, 3000)?;
                self.shot(region)
            }
            Aktion::Wait { seconds } => {
                self.sleep((seconds * 1000.0) as u64)?;
                self.shot(None)
            }
            Aktion::Click { at, button, count, held } => {
                let at = self.place(at)?;
                self.hold(held, true);
                self.mouse(Act::Move, at, held);
                self.sleep(60)?;
                for _ in 0..count {
                    self.mouse(Act::Down(button), at, held);
                    self.sleep(40)?;
                    self.mouse(Act::Up(button), at, held);
                    self.sleep(60)?;
                }
                self.hold(held, false);
                self.after()
            }
            Aktion::Move { at } => {
                let at = self.place(at)?;
                self.mouse(Act::Move, at, Held::default());
                self.after()
            }
            Aktion::Drag { from, to, button } => {
                let (from, to) = (self.place(from)?, self.place(to)?);
                let none = Held::default();
                self.mouse(Act::Move, from, none);
                self.sleep(80)?;
                self.mouse(Act::Down(button), from, none);
                self.sleep(120)?;
                // Unterwegs bewegen: Viele Programme erkennen das Ziehen sonst nicht
                const STEPS: i32 = 15;
                for n in 1..=STEPS {
                    self.mouse(Act::Move, (from.0 + (to.0 - from.0) * n / STEPS, from.1 + (to.1 - from.1) * n / STEPS), none);
                    self.sleep(20)?;
                }
                self.sleep(120)?;
                self.mouse(Act::Up(button), to, none);
                self.after()
            }
            Aktion::Scroll { at, x, y } => {
                let at = self.place(at)?;
                self.mouse(Act::Move, at, Held::default());
                self.sleep(60)?;
                for n in 0..x.abs().max(y.abs()) {
                    let one = |v: i32| if n < v.abs() { v.signum() } else { 0 };
                    self.mouse(Act::Wheel(one(x), one(y)), at, Held::default());
                    self.sleep(20)?;
                }
                self.after()
            }
            Aktion::Type { text, strokes } => {
                if strokes && let Side::Rdp(_) = self.side {
                    self.strokes(&text)?;
                } else {
                    self.write(&text)?;
                }
                self.after()
            }
            Aktion::Keys { keys } if self.shell().is_some() => self.shell_keys(&keys),
            Aktion::Keys { keys } => {
                let codes = keys.iter().map(|c| self.known(c)).collect::<Done<Vec<_>>>()?;
                for (combo, codes) in keys.iter().zip(codes) {
                    self.tap(combo, &codes);
                    self.sleep(60)?;
                }
                self.after()
            }
            Aktion::Run { command, seconds } => self.run(&command, seconds),
            Aktion::List { path } => self.list(&path),
            Aktion::Download { path } => self.download(&path),
            Aktion::Upload { name, to, overwrite } => self.upload(&name, &to, overwrite),
            Aktion::Transfers => Ok(Ergebnis::text(self.transfers())),
        }
    }

    // ---- Bild ----

    /// Folgebild nach einer Eingabe
    fn after(&mut self) -> Done {
        self.sleep(150)?;
        self.settle(350, 2500)?;
        self.shot(None)
    }

    fn shot(&mut self, region: Option<[i32; 4]>) -> Done {
        let p = self.side.picture();
        if p.changed.is_none() {
            return Err("There is no picture from the remote device yet. Try again in a moment.".into());
        }
        let part = match region {
            Some(r) => Some(kibild::region(r, p.size).ok_or("The region is outside the screen.")?),
            None => None,
        };
        let (kind, data, (w, h)) = kibild::pack(&p.rgba, p.size, part).ok_or("The picture could not be prepared.")?;
        let mut text = match region {
            Some([x, y, rw, rh]) => format!("Enlarged region [{x}, {y}, {rw}, {rh}]. Coordinates for click and other tools still refer to the full screenshot, not to this enlargement."),
            None => format!("Screenshot {w}x{h}. Use these pixel coordinates for click and other tools."),
        };
        if let Side::Desk(d) = &self.side {
            let s = d.viewer.status();
            if s.displays.len() > 1 {
                text += &format!(" Showing display {} of {}; screenshot(display=n) switches.", s.current + 1, s.displays.len());
            }
            if let Some(n) = s.notice {
                text += &format!(" Message shown by the connection: {:?}", rmcore::ki::plain(&n, 300));
            }
        }
        Ok(Ergebnis { text, image: Some((kind, data)) })
    }

    fn show_display(&mut self, n: usize) -> Done<()> {
        let Side::Desk(d) = &mut self.side else {
            return if n == 0 { Ok(()) } else { Err("This session has only one display.".into()) };
        };
        let s = d.viewer.status();
        if n >= s.displays.len().max(1) {
            return Err(format!("There are only {} displays.", s.displays.len().max(1)));
        }
        if n != s.current {
            d.picture = Picture::default();
            d.viewer.show_display(n);
            self.sleep(300)?;
        }
        Ok(())
    }

    /// Stelle im Bild → Bildpunkt am Gerät
    fn place(&self, at: (i32, i32)) -> Done<(i32, i32)> {
        let p = self.side.picture();
        if p.changed.is_none() {
            return Err("Take a screenshot first.".into());
        }
        let size = kibild::fit(p.size.0, p.size.1);
        kibild::to_screen(at, p.size).ok_or_else(|| format!("({}, {}) is outside the screenshot, which is {}x{}.", at.0, at.1, size.0, size.1))
    }

    // ---- Maus und Tasten ----

    fn mouse(&self, act: Act, at: (i32, i32), held: Held) {
        match &self.side {
            Side::Rdp(r) => {
                use rm_rdp::{Button as B, Mouse as M};
                let b = |b| match b {
                    Button::Left => B::Left,
                    Button::Right => B::Right,
                    Button::Middle => B::Middle,
                };
                let m = match act {
                    Act::Move => M::Move,
                    Act::Down(x) => M::Down(b(x)),
                    Act::Up(x) => M::Up(b(x)),
                    Act::Wheel(x, y) => M::Wheel { x: x * 120, y: -y * 120 },
                };
                r.session.mouse(m, at.0, at.1);
            }
            Side::Desk(d) => {
                use viewer::{Button as B, Mouse as M};
                let b = |b| match b {
                    Button::Left => B::Left,
                    Button::Right => B::Right,
                    Button::Middle => B::Middle,
                };
                let m = match act {
                    Act::Move => M::Move,
                    Act::Down(x) => M::Down(b(x)),
                    Act::Up(x) => M::Up(b(x)),
                    Act::Wheel(x, y) => M::Wheel { dx: -x, dy: -y },
                };
                let s = d.viewer.status().display;
                // Das Bild kann kleiner sein als der Bildschirm, wenn das Gerät vergrößert anzeigt
                let (w, h) = d.picture.size;
                let scale = |v: i32, full: i32, seen: usize| if full > 0 && seen > 0 { (v as i64 * full as i64 / seen as i64) as i32 } else { v };
                d.viewer.pointer(m, s.x + scale(at.0, s.w, w), s.y + scale(at.1, s.h, h), kern_held(held));
            }
        }
    }

    /// Umschalttasten während eines Klicks. RustDesk bekommt sie mit jedem Mausereignis.
    fn hold(&self, held: Held, down: bool) {
        if let Side::Rdp(r) = &self.side {
            r.session.hold(&held_codes(held), down);
        }
    }

    fn write(&mut self, text: &str) -> Done<()> {
        for (n, line) in text.replace("\r\n", "\n").split('\n').enumerate() {
            if n > 0 {
                self.named("enter");
                self.sleep(40)?;
            }
            for (n, part) in line.split('\t').enumerate() {
                if n > 0 {
                    self.named("tab");
                    self.sleep(40)?;
                }
                let chars: Vec<char> = part.chars().filter(|c| !c.is_control()).collect();
                for some in chars.chunks(40) {
                    let some: String = some.iter().collect();
                    match &self.side {
                        Side::Rdp(r) => r.session.write(&some),
                        Side::Desk(d) => d.viewer.write(&some),
                    }
                    self.sleep(30)?;
                }
            }
        }
        Ok(())
    }

    /// Als Tastendrücke: für Konsolen und weitergereichte Fenster, die Zeichen ohne Taste verwerfen
    fn strokes(&mut self, text: &str) -> Done<()> {
        let text = text.replace("\r\n", "\n");
        let codes = text.chars().map(|c| stroke(c, rk::layout()).ok_or_else(|| format!("{c:?} cannot be typed as a key press with this keyboard layout. Nothing was typed."))).collect::<Done<Vec<_>>>()?;
        let Side::Rdp(_) = &self.side else { return Err("Only for RDP sessions.".into()) };
        for c in codes {
            if let Side::Rdp(r) = &self.side {
                r.session.press(&c);
            }
            self.sleep(12)?;
        }
        Ok(())
    }

    fn named(&self, name: &'static str) {
        let combo = Combo { held: Held::default(), key: Key::Named(name) };
        if let Ok(codes) = self.known(&combo) {
            self.tap(&combo, &codes);
        }
    }

    /// Scancodes für RDP; für RustDesk leer. Fehler, bevor irgendetwas gedrückt wurde.
    fn known(&self, c: &Combo) -> Done<Vec<Code>> {
        let Side::Rdp(_) = self.side else { return Ok(vec![]) };
        let plain = c.held == Held::default();
        match scancode(c.key, rk::layout()) {
            Some(code) => Ok(held_codes(c.held).into_iter().chain([code]).collect()),
            // Ein einzelnes Zeichen geht auch ohne Taste
            None if plain => Ok(vec![]),
            None => Err(format!("This combination is not available over RDP: {:?}", c.key)),
        }
    }

    fn tap(&self, c: &Combo, codes: &[Code]) {
        match (&self.side, c.key) {
            (Side::Rdp(r), Key::Char(ch)) if codes.is_empty() => r.session.write(&ch.to_string()),
            (Side::Rdp(r), _) => r.session.press(codes),
            (Side::Desk(d), Key::Named("delete")) if c.held.ctrl && c.held.alt => d.viewer.ctrl_alt_del(),
            // Buchstaben, auch große, als Zeichen: Die Gegenstelle übergeht Umschalt bei ihnen
            (Side::Desk(d), Key::Char(ch)) if (c.held == Held { shift: c.held.shift, ..Default::default() }) && (!c.held.shift || ch.is_alphabetic()) => {
                d.viewer.write(&if c.held.shift { ch.to_uppercase().to_string() } else { ch.to_string() });
            }
            (Side::Desk(d), key) => {
                let key = match key {
                    Key::Char(ch) => viewer::Key::Char(ch),
                    Key::Named(n) => viewer::Key::Named(n),
                };
                d.viewer.tap(key, kern_held(c.held));
            }
        }
    }

    // ---- Terminal ----

    fn shell(&self) -> Option<&Desk> {
        match &self.side {
            Side::Desk(d) if d.kind == Kind::Terminal => Some(d),
            _ => None,
        }
    }

    fn shell_keys(&mut self, keys: &[Combo]) -> Done {
        let d = self.shell().ok_or("This is not a terminal session.")?;
        let mode = *lock(&d.shell).term.mode();
        let text = keys.iter().map(|c| shell_text(c, mode).ok_or_else(|| format!("This key does not exist in a terminal: {:?}", c.key))).collect::<Done<String>>()?;
        self.send_shell(text, 10.0)
    }

    fn run(&mut self, command: &str, seconds: f32) -> Done {
        let d = match &mut self.side {
            Side::Desk(d) if d.kind == Kind::Terminal => d,
            _ => return Err("This is not a terminal session.".into()),
        };
        if command.is_empty() {
            return self.send_shell(String::new(), seconds);
        }
        // Frisch gestartet: erst die Eingabezeile abwarten
        if d.prompt.is_empty() {
            let end = Instant::now() + Duration::from_secs(8);
            while Instant::now() < end {
                self.sleep(50)?;
                let d = self.shell().ok_or(ENDED)?;
                if !d.cursor_line().is_empty() && lock(&d.heard).elapsed() > Duration::from_millis(700) {
                    break;
                }
            }
        }
        let Side::Desk(d) = &mut self.side else { return Err(ENDED.into()) };
        // Läuft noch ein Befehl, ist das hier Eingabe für ihn, und die Zeile ist keine Eingabezeile der Shell
        let line = d.cursor_line();
        if d.prompt.is_empty() || d.at_prompt() {
            d.prompt = line;
        }
        let mut s = lock(&d.shell);
        s.term.grid_mut().clear_history();
        d.read = s.term.grid().cursor.point.line.0.max(0) as usize;
        drop(s);
        self.send_shell(format!("{command}\r"), seconds)
    }

    /// Schicken, warten und zurückgeben, was seit dem letzten Lesen dazugekommen ist. Fertig ist es, wenn die Eingabezeile wieder da ist;
    /// kommt lange nichts mehr, fragt der Befehl wohl etwas.
    fn send_shell(&mut self, text: String, seconds: f32) -> Done {
        const PROMPT: Duration = Duration::from_millis(500);
        const QUIET: Duration = Duration::from_secs(6);
        let begin = Instant::now();
        let sent = !text.is_empty();
        let d = self.shell().ok_or(ENDED)?;
        d.viewer.terminal_input(text);
        #[derive(PartialEq)]
        enum Why {
            Prompt,
            Quiet,
            Time,
            Over,
        }
        let why = loop {
            // Beendet der Befehl die Shell, soll seine letzte Ausgabe trotzdem ankommen
            if self.sleep(30).is_err() {
                break Why::Over;
            }
            let d = self.shell().ok_or(ENDED)?;
            let heard = *lock(&d.heard);
            let since = heard.max(begin).elapsed();
            if since >= PROMPT && (!sent || heard > begin) && d.at_prompt() {
                break Why::Prompt;
            }
            if since >= QUIET {
                break Why::Quiet;
            }
            if begin.elapsed().as_secs_f32() >= seconds {
                break Why::Time;
            }
        };
        let Side::Desk(d) = &mut self.side else { return Err(ENDED.into()) };
        let mut out = d.new_output();
        if out.trim().is_empty() {
            out = "(no output)".into();
        }
        out += match why {
            Why::Over => "\n[The shell has ended.]",
            Why::Prompt => "",
            Why::Quiet => "\n[No prompt yet and no new output: the command may still be running or waiting for input. Call run_command with an empty command to read on, or press_keys ctrl+c to stop it.]",
            Why::Time => "\n[Time is up, but the command is still running. Call run_command with an empty command to read on, or press_keys ctrl+c to stop it.]",
        };
        Ok(Ergebnis::text(out))
    }

    // ---- Dateien ----

    fn desk(&mut self) -> Done<&mut Desk> {
        match &mut self.side {
            Side::Desk(d) if d.kind == Kind::Files => Ok(d),
            _ => Err("This is not a file session.".into()),
        }
    }

    /// Ordner am Gerät lesen
    fn read_dir(&mut self, path: &str) -> Done<viewer::Listing> {
        let v = &self.desk()?.viewer;
        let _ = v.take_listing();
        v.read_remote_dir(path, true);
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            self.sleep(20)?;
            if let Some(l) = self.desk()?.viewer.take_listing() {
                return l;
            }
        }
        Err("The device did not answer. The folder may not exist or may not be readable.".into())
    }

    fn list(&mut self, path: &str) -> Done {
        let mut l = self.read_dir(path)?;
        l.entries.sort_by_key(|e| (!e.is_dir(), e.name.to_lowercase()));
        let mut out = format!("{}\n", viewer::shown_name(&l.path));
        for e in l.entries.iter().take(MOST_ENTRIES) {
            let when = chrono::DateTime::from_timestamp(e.modified as i64, 0).filter(|_| e.modified > 0).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
            let size = if e.is_dir() { "<dir>".to_string() } else { e.size.to_string() };
            out += &format!("{size:>14}  {when:16}  {}{}\n", viewer::shown_name(&e.name), if e.link { "  (link)" } else { "" });
        }
        if l.entries.len() > MOST_ENTRIES {
            out += &format!("… and {} more entries\n", l.entries.len() - MOST_ENTRIES);
        }
        Ok(Ergebnis::text(out))
    }

    fn idle(&mut self) -> Done<()> {
        if self.desk()?.viewer.jobs().iter().any(|j| j.running()) {
            return Err(format!("Another transfer is still running.\n{}", self.transfers()));
        }
        self.desk()?.viewer.clear_finished();
        Ok(())
    }

    fn download(&mut self, path: &str) -> Done {
        self.idle()?;
        let paths = self.desk()?.viewer.peer_paths();
        let path = if paths.windows { path.trim().replace('/', "\\") } else { path.trim().to_string() };
        let dir = paths.parent(&path).ok_or("Give the full path of a file or folder.")?;
        let list = self.read_dir(&dir)?;
        let entry = list.entries.iter().find(|e| viewer::same_name(paths.windows, &paths.join(&dir, &e.name), path.trim_end_matches(['/', '\\']))).cloned().ok_or("There is no such file on the device.")?;
        let d = self.desk()?;
        let to = free_folder(&d.exchange, &entry.name)?;
        d.replace = false;
        d.viewer.download(&dir, &entry, &to.to_string_lossy())?;
        self.transfer(&format!("Saved on this PC as {}", to.join(&entry.name).display()))
    }

    fn upload(&mut self, name: &str, to: &str, overwrite: bool) -> Done {
        self.idle()?;
        let d = self.desk()?;
        let (dir, entry) = own_file(&d.exchange, name)?;
        let paths = d.viewer.peer_paths();
        let to = if paths.windows { to.trim().replace('/', "\\") } else { to.trim().to_string() };
        // Nur in einen Ordner, den es gibt: Sonst legte ein Tippfehler einen neuen an
        let list = self.read_dir(&to)?;
        if !overwrite && list.entries.iter().any(|e| viewer::same_name(paths.windows, &e.name, &entry.name)) {
            return Err("A file or folder with this name already exists there. Ask the user before you call again with overwrite=true.".into());
        }
        let d = self.desk()?;
        d.replace = overwrite;
        d.viewer.upload(&dir.to_string_lossy(), &entry, &list.path)?;
        self.transfer(&format!("Saved on the device as {}", paths.join(&list.path, &entry.name)))
    }

    fn transfer(&mut self, done: &str) -> Done {
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            self.sleep(50)?;
            let Some(j) = self.desk()?.viewer.jobs().last().cloned() else { return Err("The transfer did not start.".into()) };
            match &j.state {
                JobState::Running if Instant::now() < end => {}
                JobState::Running => return Ok(Ergebnis::text(format!("Still running. Check with session_status.\n{}", self.transfers()))),
                JobState::Done if j.errors + j.left_out > 0 => return Ok(Ergebnis::text(format!("{done}. {} entries could not be transferred.", j.errors + j.left_out))),
                JobState::Done => return Ok(Ergebnis::text(format!("{done}."))),
                JobState::Skipped => return Err("Not transferred: the target already exists.".into()),
                JobState::Cancelled => return Err("The transfer was cancelled.".into()),
                JobState::Failed(e) => return Err(format!("The transfer failed: {e}")),
            }
        }
    }

    fn transfers(&mut self) -> String {
        let Ok(d) = self.desk() else { return String::new() };
        let line = |j: &viewer::Job| {
            let state = match &j.state {
                JobState::Running => format!("running, {} of {} bytes", j.done, j.total),
                JobState::Done => "done".into(),
                JobState::Skipped => "skipped, target exists".into(),
                JobState::Cancelled => "cancelled".into(),
                JobState::Failed(e) => format!("failed: {e}"),
            };
            format!("{} {}: {state}\n", if j.kind == JobKind::Upload { "upload" } else { "download" }, viewer::shown_name(&j.name))
        };
        let all: String = d.viewer.jobs().iter().map(line).collect();
        if all.is_empty() { "No transfers.".into() } else { all }
    }
}

#[derive(Clone, Copy)]
enum Act {
    Move,
    Down(Button),
    Up(Button),
    /// Rasten nach rechts und nach unten
    Wheel(i32, i32),
}

fn kern_held(h: Held) -> viewer::Held {
    viewer::Held { alt: h.alt, ctrl: h.ctrl, shift: h.shift, win: h.win }
}

fn held_codes(h: Held) -> Vec<Code> {
    [(h.ctrl, rk::CTRL), (h.alt, rk::ALT), (h.shift, rk::SHIFT), (h.win, 0xE05B)].iter().filter(|(on, _)| *on).map(|(_, c)| *c).collect()
}

/// Lage der Taste auf der Tastatur. Der Server deutet sie mit der Belegung, die wir ihm bei der Anmeldung genannt haben.
fn scancode(key: Key, layout: u32) -> Option<Code> {
    let c = match key {
        Key::Named(n) => {
            return Some(match n {
                "enter" => 0x1C,
                "tab" => rk::TAB,
                "esc" => rk::ESC,
                "backspace" => 0x0E,
                "space" => 0x39,
                "delete" => rk::DEL,
                "insert" => 0xE052,
                "home" => 0xE047,
                "end" => 0xE04F,
                "pageup" => 0xE049,
                "pagedown" => 0xE051,
                "up" => 0xE048,
                "down" => 0xE050,
                "left" => 0xE04B,
                "right" => 0xE04D,
                "win" => 0xE05B,
                "menu" => 0xE05D,
                "printscreen" => 0xE037,
                "f11" => 0x57,
                "f12" => 0x58,
                f => 0x3A + f.strip_prefix('f')?.parse::<Code>().ok()?,
            });
        }
        Key::Char(c) => c,
    };
    // Ziffernblock: auf jeder Belegung dieselben Zeichen
    if let Some(code) = [('+', 0x4E), ('-', 0x4A), ('*', 0x37), ('/', 0xE035)].iter().find(|(p, _)| *p == c) {
        return Some(code.1);
    }
    if let Some(n) = "1234567890".find(c) {
        return Some(0x02 + n as Code);
    }
    const QWERTY: &str = "qwertyuiop\0\0\0\0asdfghjkl\0\0\0\0\0zxcvbnm";
    const QWERTZ: &str = "qwertzuiop\0\0\0\0asdfghjkl\0\0\0\0\0yxcvbnm";
    const AZERTY: &str = "azertyuiop\0\0\0\0qsdfghjklm\0\0\0\0wxcvbn\0";
    let rows = match (layout & 0x3FF, layout) {
        (_, 0x080C | 0x0813 | 0x040C | 0x140C | 0x180C) => AZERTY,
        // Deutsch, Tschechisch, Ungarisch, Slowakisch, Slowenisch, Kroatisch und die französische Schweiz
        (0x07 | 0x05 | 0x0E | 0x1B | 0x24 | 0x1A, _) | (_, 0x100C) => QWERTZ,
        _ => QWERTY,
    };
    (c != '\0').then(|| rows.find(c)).flatten().map(|n| 0x10 + n as Code)
}

/// Tasten, die zusammen dieses Zeichen ergeben. Außer Deutsch wird die amerikanische Belegung angenommen, sofern sie eingestellt ist.
fn stroke(c: char, layout: u32) -> Option<Vec<Code>> {
    // je Taste: Scancode, ohne, mit Umschalt, mit AltGr
    const DE: &str = "02 1!  03 2\"² 04 3§³ 05 4$  06 5%  07 6&  08 7/{ 09 8([ 0A 9)] 0B 0=} 0C ß?\\ 1A üÜ  1B +*~ 27 öÖ  28 äÄ  2B #'  56 <>| 33 ,;  34 .:  35 -_  10 qQ@ 12 eE€ 32 mMµ";
    const US: &str = "02 1!  03 2@  04 3#  05 4$  06 5%  07 6^  08 7&  09 8*  0A 9(  0B 0)  0C -_  0D =+  1A [{  1B ]}  27 ;:  28 '\"  29 `~  2B \\|  33 ,<  34 .>  35 /?";
    match c {
        '\n' => return Some(vec![0x1C]),
        '\t' => return Some(vec![rk::TAB]),
        ' ' => return Some(vec![0x39]),
        _ => {}
    }
    let table = match layout {
        0x407 | 0xC07 => DE,
        0x409 => US,
        _ => return None,
    };
    let chars: Vec<char> = table.chars().collect();
    for key in chars.chunks(7) {
        if let Some(n) = key[3..].iter().take(3).position(|k| *k == c && c != ' ') {
            let code = Code::from_str_radix(&key[..2].iter().collect::<String>(), 16).ok()?;
            return Some([&[][..], &[rk::SHIFT], &[rk::ALTGR]][n].iter().copied().chain([code]).collect());
        }
    }
    let low = c.to_ascii_lowercase();
    let code = low.is_ascii_lowercase().then(|| scancode(Key::Char(low), layout)).flatten()?;
    Some(if c == low { vec![code] } else { vec![rk::SHIFT, code] })
}

/// Taste im Terminal als Steuerzeichen
fn shell_text(c: &Combo, mode: TermMode) -> Option<String> {
    let m = Modifiers { alt: c.held.alt, ctrl: c.held.ctrl, shift: c.held.shift, mac_cmd: false, command: c.held.ctrl };
    if c.held.win {
        return None;
    }
    match c.key {
        Key::Char(ch) if !m.ctrl => Some(format!("{}{ch}", if m.alt { "\x1b" } else { "" })),
        Key::Char(ch) => key_text(egui::Key::from_name(&ch.to_uppercase().to_string())?, m, mode),
        Key::Named("space") if !m.ctrl => Some(" ".into()),
        Key::Named(n) => {
            let name = match n {
                "esc" => "Escape",
                "pageup" => "PageUp",
                "pagedown" => "PageDown",
                n => &format!("{}{}", n[..1].to_uppercase(), &n[1..]),
            };
            key_text(egui::Key::from_name(name)?, m, mode)
        }
    }
}

impl Desk {
    /// Zeile, in der die Schreibmarke steht
    fn cursor_line(&self) -> String {
        let s = lock(&self.shell);
        let at = s.term.grid().cursor.point;
        s.term.bounds_to_string(Point::new(at.line, Column(0)), at).trim_end().to_string()
    }

    /// Wartet die Shell wieder auf einen Befehl? Der Ordner in der Eingabezeile kann sich geändert haben, ihr letztes Zeichen selten.
    fn at_prompt(&self) -> bool {
        let line = self.cursor_line();
        match self.prompt.chars().last() {
            Some(c) if "$#>%❯".contains(c) => line.ends_with(c),
            Some(_) => line == self.prompt,
            None => line.ends_with(['$', '#', '>', '%', '❯']),
        }
    }

    /// Ausgabe seit dem letzten Lesen, ohne Farben und Steuerzeichen
    fn new_output(&mut self) -> String {
        let s = lock(&self.shell);
        let (past, cursor) = (s.term.history_size(), s.term.grid().cursor.point.line.0.max(0));
        let last = Point::new(Line(cursor), Column(s.term.columns() - 1));
        // Programme mit eigenem Bildschirm (less, vim) und ein geleertes Fenster: zeigen, was dort steht
        let from = if s.term.mode().contains(TermMode::ALT_SCREEN) || self.read > past + cursor as usize { 0 } else { self.read as i32 - past as i32 };
        let from = from.max(-(past as i32));
        let end = if s.term.mode().contains(TermMode::ALT_SCREEN) { Point::new(Line(s.term.screen_lines() as i32 - 1), last.column) } else { last };
        let text = s.term.bounds_to_string(Point::new(Line(from), Column(0)), end);
        self.read = past + cursor as usize;
        drop(s);
        let text: String = text.lines().map(|l| format!("{}\n", viewer::shown_name(l.replace('\t', " ").trim_end()))).collect();
        let count = text.chars().count();
        if count <= MOST_OUTPUT {
            return text.trim_end().to_string();
        }
        format!("[{} characters left out]\n{}", count - MOST_OUTPUT, text.chars().skip(count - MOST_OUTPUT).collect::<String>().trim_end())
    }
}

/// Ordner für eine Datei vom Gerät, in dem es diesen Namen noch nicht gibt
fn free_folder(exchange: &Path, name: &str) -> Done<PathBuf> {
    let fail = |e: std::io::Error| format!("The exchange folder cannot be used: {e}");
    std::fs::create_dir_all(exchange).map_err(fail)?;
    let taken = |dir: &Path| ["", ".download", ".digest"].iter().any(|end| std::fs::symlink_metadata(dir.join(format!("{name}{end}"))).is_ok());
    if !taken(exchange) {
        return Ok(exchange.to_path_buf());
    }
    let dir = exchange.join(chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string());
    std::fs::create_dir(&dir).map_err(fail)?;
    Ok(dir)
}

/// Datei oder Ordner innerhalb des Austauschordners. Etwas anderes auf diesem PC ist für Claude hier nicht erreichbar.
fn own_file(exchange: &Path, name: &str) -> Done<(PathBuf, Entry)> {
    let outside = || format!("Only files inside the exchange folder can be sent: {}", exchange.display());
    let rel = Path::new(name);
    if name.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(outside());
    }
    let missing = |_| format!("There is no such file in the exchange folder {}", exchange.display());
    let root = exchange.canonicalize().map_err(missing)?;
    let full = root.join(rel).canonicalize().map_err(missing)?;
    // Verknüpfungen könnten hinausführen
    if full == root || !full.starts_with(&root) || full != root.join(rel) && !cfg!(windows) {
        return Err(outside());
    }
    let dir = exchange.join(rel).parent().map(Path::to_path_buf).ok_or_else(outside)?;
    let list = viewer::read_local_dir(&dir.to_string_lossy(), true)?;
    let file = full.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let entry = list.entries.into_iter().find(|e| e.name == file && !e.link && e.kind != EntryKind::Drive).ok_or_else(outside)?;
    Ok((dir, entry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_for_rdp() {
        let c = |c| Key::Char(c);
        assert_eq!((scancode(c('z'), 0x407), scancode(c('y'), 0x407), scancode(c('z'), 0x409)), (Some(0x15), Some(0x2C), Some(0x2C)));
        assert_eq!((scancode(c('a'), 0x40C), scancode(c('a'), 0x409), scancode(c('m'), 0x40C)), (Some(0x10), Some(0x1E), Some(0x27)));
        assert_eq!((scancode(c('s'), 0x407), scancode(c('l'), 0x407), scancode(c('m'), 0x407), scancode(c('p'), 0x407)), (Some(0x1F), Some(0x26), Some(0x32), Some(0x19)));
        assert_eq!((scancode(c('1'), 0x407), scancode(c('0'), 0x407), scancode(c('+'), 0x407)), (Some(2), Some(0x0B), Some(0x4E)));
        assert_eq!((scancode(c('ß'), 0x407), scancode(c('\0'), 0x407)), (None, None));
        for name in rmcore::ki::tasten::NAMES {
            assert!(scancode(Key::Named(name), 0x407).is_some(), "{name}");
        }
        assert_eq!((stroke('@', 0x407), stroke('@', 0x409)), (Some(vec![rk::ALTGR, 0x10]), Some(vec![rk::SHIFT, 0x03])));
        assert_eq!((stroke('Z', 0x407), stroke('\\', 0x407), stroke('ß', 0x407), stroke('Ü', 0x407)), (Some(vec![rk::SHIFT, 0x15]), Some(vec![rk::ALTGR, 0x0C]), Some(vec![0x0C]), Some(vec![rk::SHIFT, 0x1A])));
        assert_eq!((stroke('ß', 0x409), stroke('a', 0x40C), stroke('-', 0x407), stroke('-', 0x409)), (None, None, Some(vec![0x35]), Some(vec![0x0C])));
        // Was auf einer Tastatur mit deutscher und amerikanischer Belegung steht
        for layout in [0x407, 0x409] {
            for c in ('!'..='~').filter(|c| layout == 0x409 || !"^`".contains(*c)) {
                assert!(stroke(c, layout).is_some(), "{c} {layout:x}");
            }
        }
        assert_eq!((scancode(Key::Named("f1"), 0), scancode(Key::Named("f10"), 0)), (Some(0x3B), Some(0x44)));
        assert_eq!(held_codes(Held { ctrl: true, win: true, ..Default::default() }), [rk::CTRL, 0xE05B]);
    }

    #[test]
    fn keys_for_the_shell() {
        let t = |keys: &str| shell_text(&rmcore::ki::tasten::parse(keys).unwrap()[0], TermMode::empty());
        assert_eq!((t("ctrl+c").as_deref(), t("up").as_deref(), t("enter").as_deref(), t("q").as_deref()), (Some("\x03"), Some("\x1b[A"), Some("\r"), Some("q")));
        assert_eq!((t("esc").as_deref(), t("space").as_deref(), t("pageup").as_deref(), t("delete").as_deref()), (Some("\x1b"), Some(" "), Some("\x1b[5~"), Some("\x1b[3~")));
        assert!(t("win+r").is_none());
    }

    #[test]
    fn only_files_from_the_exchange_folder() {
        let root = std::env::temp_dir().join(format!("rm-ki-tausch-{}", std::process::id()));
        let dir = root.join("austausch");
        std::fs::create_dir_all(dir.join("u")).unwrap();
        std::fs::write(root.join("geheim.txt"), "x").unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        std::fs::write(dir.join("u/b.txt"), "x").unwrap();
        assert_eq!(own_file(&dir, "a.txt").unwrap().1.name, "a.txt");
        assert_eq!(own_file(&dir, "u/b.txt").unwrap(), (dir.join("u"), own_file(&dir.join("u"), "b.txt").unwrap().1));
        let abs = root.join("geheim.txt");
        for bad in ["", ".", "..", "../geheim.txt", "u/../../geheim.txt", "nicht da", abs.to_str().unwrap()] {
            assert!(own_file(&dir, bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&abs, dir.join("link.txt")).unwrap();
            std::os::unix::fs::symlink(&root, dir.join("ordner")).unwrap();
            assert!(own_file(&dir, "link.txt").is_err() && own_file(&dir, "ordner/geheim.txt").is_err());
        }
        // Vorhandenes wird nie ersetzt
        assert_eq!(free_folder(&dir, "neu.txt").unwrap(), dir);
        let other = free_folder(&dir, "a.txt").unwrap();
        assert!(other != dir && other.starts_with(&dir) && other.is_dir());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
