//! Sitzung ohne Fenster (`--ki-session`, siehe `rmcore::ki`): verbindet, liefert Bilder und führt aus, was das Hauptprogramm nach Prüfung
//! weiterreicht. Bildschirm, Maus, Tastatur und Zwischenablage dieses PCs bleiben unberührt: Es gibt kein Fenster, keinen Tastaturhaken, und
//! Eingaben gehen nur in die Verbindung.
//!
//! Alles läuft nacheinander in einem Thread. Schließt das Hauptprogramm die Leitung, endet der Prozess, auch mitten in einem Auftrag.

use crate::kibild;
use rmcore::ki::aktion::{Aktion, Button, MAX_STROKES};
use rmcore::ki::leitung::{Antwort, Ergebnis, Meldung, Order, Stand, Start, rdp_background};
use rmcore::ki::tasten::{Combo, Held, Key};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

#[cfg(rdp_kern)]
mod rdp;
#[cfg(rustdesk_kern)]
mod rustdesk;

/// Lage einer Taste auf der Tastatur (nur RDP)
type Code = u16;
/// Tasten für ein Zeichen: nacheinander gedrückt, jeweils samt Umschalttasten
type Strokes = Vec<Vec<Code>>;

static GONE: AtomicBool = AtomicBool::new(false);
/// Ungerade: Der Nutzer sieht zu. Jedes Ein- und Ausschalten zählt weiter, damit auch schnelles Zu und Auf ein frisches Bild bringt.
static WATCH: AtomicU64 = AtomicU64::new(0);

type Done<T = Ergebnis> = Result<T, String>;

fn report(m: &Meldung) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", m.to_line()).and_then(|()| out.flush());
}

pub fn run() {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if let Some(on) = Order::watch(&line) {
                let _ = WATCH.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| ((n % 2 == 1) != on).then_some(n + 1));
                continue;
            }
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
    let mut s = match open(start) {
        Ok(side) => Session { side, told: None, device: None, sight: Sight::default() },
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

/// Die Gegenstelle einer Sitzung; jedes Modul bringt seine mit
trait Side {
    fn close(&mut self);
    fn picture(&self) -> &Picture;
    /// Neues abholen und Liegengebliebenes schicken
    fn tick(&mut self);
    fn state(&mut self) -> Stand;
    fn answer(&mut self, a: Antwort);
    /// Nimmt die Gegenstelle Maus und Tastatur an?
    fn may_control(&self) -> bool {
        true
    }
    fn mouse(&self, act: Act, at: (i32, i32), held: Held);
    /// Umschalttasten während eines Klicks, wo sie nicht mit jedem Mausereignis mitgehen
    fn hold(&self, _: Held, _: bool) {}
    fn write(&self, text: &str);
    /// Text als Tastendrücke, je Zeichen: Windows PowerShell und Konsolen virtueller Maschinen verwerfen Zeichen ohne Taste (docs/CLAUDE-ZUGRIFF.md
    /// §3). Innen None: Dieses Zeichen hat keine. Außen None: gibt es hier nicht
    fn strokes(&self, _: &str) -> Option<Vec<Option<Strokes>>> {
        None
    }
    fn press(&self, _: &[Code]) {}
    /// Tasten zu einer Kombination, wo sie einzeln gedrückt werden. Fehler, bevor irgendetwas gedrückt wurde.
    fn known(&self, _: &Combo) -> Done<Vec<Code>> {
        Ok(vec![])
    }
    fn tap(&self, c: &Combo, codes: &[Code]);
    /// gezeigter Bildschirm und wie viele es gibt
    fn displays(&self) -> (usize, usize) {
        (0, 1)
    }
    fn show_display(&mut self, _: usize) {}
    fn notice(&self) -> Option<String> {
        None
    }
    /// Schlüssel des Geräts, und ob es damit schon bekannt ist (nur RustDesk)
    fn device(&self) -> Option<(String, bool)> {
        None
    }
    #[cfg(rustdesk_kern)]
    fn desk(&mut self) -> Option<&mut rustdesk::Desk> {
        None
    }
    #[cfg(rustdesk_kern)]
    fn desk_ref(&self) -> Option<&rustdesk::Desk> {
        None
    }
}

fn open(start: Start) -> Done<Box<dyn Side>> {
    match start {
        #[cfg(rdp_kern)]
        Start::Rdp(p) => rdp::open(&p),
        #[cfg(rustdesk_kern)]
        Start::RustDesk { params, exchange } => rustdesk::open(&params, exchange),
        #[cfg(not(all(rdp_kern, rustdesk_kern)))]
        _ => Err("Diese Verbindungsart enthält diese Fassung nicht.".into()),
    }
}

// ---------------- Ablauf ----------------

struct Session {
    side: Box<dyn Side>,
    told: Option<Stand>,
    /// zuletzt gemeldet
    device: Option<(String, bool)>,
    sight: Sight,
}

/// Bilder für den Nutzer, der zusieht. Gepackt wird nebenher, damit Tippen und Ziehen ihren Takt behalten; solange eines in Arbeit ist, kommt
/// kein weiteres dazu.
#[derive(Default)]
struct Sight {
    /// für welchen Stand von [`WATCH`]
    turn: u64,
    /// [`Picture::changed`] des zuletzt geschickten Bildes
    seen: Option<Instant>,
    sent: Option<Instant>,
    busy: Arc<AtomicBool>,
    to: Option<Sender<(Vec<u8>, (usize, usize))>>,
}

const SIGHT_EVERY: Duration = Duration::from_millis(350);

impl Sight {
    fn show(&mut self, p: &Picture) {
        let turn = WATCH.load(Ordering::SeqCst);
        if turn % 2 == 0 {
            // Thread und letztes Bild freigeben
            self.to = None;
            return;
        }
        if turn != self.turn {
            (self.turn, self.seen, self.sent) = (turn, None, None);
        }
        if p.changed.is_none() || p.changed == self.seen || self.sent.is_some_and(|s| s.elapsed() < SIGHT_EVERY) || self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        (self.seen, self.sent) = (p.changed, Some(Instant::now()));
        let busy = self.busy.clone();
        let to = self.to.get_or_insert_with(|| {
            let (to, from) = channel::<(Vec<u8>, (usize, usize))>();
            std::thread::spawn(move || {
                for (rgba, size) in from {
                    if let Some(data) = kibild::sight(&rgba, size).filter(|_| WATCH.load(Ordering::SeqCst) % 2 == 1) {
                        report(&Meldung::Bild(data));
                    }
                    busy.store(false, Ordering::SeqCst);
                }
            });
            to
        });
        let _ = to.send((p.rgba.clone(), p.size));
    }
}

const ENDED: &str = "The session has ended.";

impl Session {
    fn serve(&mut self, rx: &Receiver<zeroize::Zeroizing<String>>) {
        while self.pump().is_ok() {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(line) => match Order::from_line(&line) {
                    Some(Order::Answer(a)) => {
                        if matches!(a, Antwort::Password(_)) {
                            // Danach auch dieselbe Frage noch einmal melden: Das Hauptprogramm wartet darauf, ob es richtig war
                            self.told = None;
                        }
                        self.side.answer(a);
                    }
                    Some(Order::Do { number, tool, args }) => {
                        let result = Aktion::parse(&tool, &args).unwrap_or_else(|| Err("Unknown tool".into())).and_then(|a| self.act(a));
                        report(&Meldung::Reply { number, result });
                    }
                    // schon beim Lesen erledigt
                    Some(Order::Watch(_)) | None => {}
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
        // Zuerst: Davon hängt ab, ob das Hauptprogramm auf die Frage nach dem Kennwort das gespeicherte schickt
        let device = self.side.device();
        if self.device != device {
            if let Some((key, known)) = device.clone() {
                report(&Meldung::Geraet { key, known });
            }
            self.device = device;
        }
        if self.told.as_ref() != Some(&state) {
            report(&Meldung::Stand(state.clone()));
            self.told = Some(state);
        }
        if self.told == Some(Stand::Running) {
            self.sight.show(self.side.picture());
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
        if a.needs() == rmcore::ki::Recht::Control && !self.side.may_control() {
            return Err("The remote device does not allow mouse and keyboard input.".into());
        }
        #[cfg(rustdesk_kern)]
        let a = match self.desk_act(a) {
            Ok(done) => return done,
            Err(a) => a,
        };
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
                self.side.hold(held, true);
                self.side.mouse(Act::Move, at, held);
                self.sleep(60)?;
                for _ in 0..count {
                    self.side.mouse(Act::Down(button), at, held);
                    self.sleep(40)?;
                    self.side.mouse(Act::Up(button), at, held);
                    self.sleep(60)?;
                }
                self.side.hold(held, false);
                self.after()
            }
            Aktion::Move { at } => {
                let at = self.place(at)?;
                self.side.mouse(Act::Move, at, Held::default());
                self.after()
            }
            Aktion::Drag { from, to, button } => {
                let (from, to) = (self.place(from)?, self.place(to)?);
                let none = Held::default();
                self.side.mouse(Act::Move, from, none);
                self.sleep(80)?;
                self.side.mouse(Act::Down(button), from, none);
                self.sleep(120)?;
                // Unterwegs bewegen: Viele Programme erkennen das Ziehen sonst nicht
                const STEPS: i32 = 15;
                for n in 1..=STEPS {
                    self.side.mouse(Act::Move, (from.0 + (to.0 - from.0) * n / STEPS, from.1 + (to.1 - from.1) * n / STEPS), none);
                    self.sleep(20)?;
                }
                self.sleep(120)?;
                self.side.mouse(Act::Up(button), to, none);
                self.after()
            }
            Aktion::Scroll { at, x, y } => {
                let at = self.place(at)?;
                self.side.mouse(Act::Move, at, Held::default());
                self.sleep(60)?;
                for n in 0..x.abs().max(y.abs()) {
                    let one = |v: i32| if n < v.abs() { v.signum() } else { 0 };
                    self.side.mouse(Act::Wheel(one(x), one(y)), at, Held::default());
                    self.sleep(20)?;
                }
                self.after()
            }
            Aktion::Type { text, strokes } => {
                let text = text.replace("\r\n", "\n");
                let codes = if strokes == Some(false) { None } else { self.side.strokes(&text) };
                let left = match codes {
                    Some(codes) => {
                        if let (Some(true), Some(n)) = (strokes, codes.iter().position(Option::is_none)) {
                            return Err(format!("{:?} cannot be typed as a key press with this keyboard layout. Nothing was typed.", text.chars().nth(n).unwrap_or_default()));
                        }
                        self.strike(&text, codes)?
                    }
                    None => {
                        self.write(&text)?;
                        0
                    }
                };
                let mut done = self.after()?;
                if left > 0 {
                    done.text += &format!(" Note: {left} characters have no key on this keyboard layout and were sent as Unicode characters. Console windows with Windows PowerShell ignore those, so check that they arrived.");
                }
                Ok(done)
            }
            Aktion::Keys { keys } => {
                let codes = keys.iter().map(|c| self.side.known(c)).collect::<Done<Vec<_>>>()?;
                for (combo, codes) in keys.iter().zip(codes) {
                    self.side.tap(combo, &codes);
                    self.sleep(60)?;
                }
                self.after()
            }
            Aktion::Run { .. } | Aktion::List { .. } | Aktion::Download { .. } | Aktion::Upload { .. } | Aktion::Transfers => Err("This session shows a screen only.".into()),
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
        let (current, count) = self.side.displays();
        if count > 1 {
            text += &format!(" Showing display {} of {count}; screenshot(display=n) switches.", current + 1);
        }
        if let Some(n) = self.side.notice() {
            text += &format!(" Message shown by the connection: {:?}", rmcore::ki::plain(&n, 300));
        }
        Ok(Ergebnis { text, image: Some((kind, data)) })
    }

    fn show_display(&mut self, n: usize) -> Done<()> {
        let (current, count) = self.side.displays();
        if n >= count {
            return Err(if count == 1 { "This session has only one display.".into() } else { format!("There are only {count} displays.") });
        }
        if n != current {
            self.side.show_display(n);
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

    /// Zeichen für Zeichen mit den Tasten, die es dafür gibt; zurück kommt, wie viele keine hatten
    fn strike(&mut self, text: &str, codes: Vec<Option<Strokes>>) -> Done<usize> {
        // Langes schneller, damit es vor Ablauf der Frist fertig ist
        let long = codes.len() > MAX_STROKES;
        let mut left = 0;
        for (n, (c, codes)) in text.chars().zip(codes).enumerate() {
            match codes {
                Some(codes) => codes.iter().for_each(|one| self.side.press(one)),
                None if c.is_control() => continue,
                None => {
                    self.side.write(&c.to_string());
                    left += 1;
                }
            }
            match c {
                '\n' | '\t' => self.sleep(40)?,
                _ if !long => self.sleep(12)?,
                _ if n % 4 == 3 => self.sleep(15)?,
                _ => {}
            }
        }
        Ok(left)
    }

    fn write(&mut self, text: &str) -> Done<()> {
        for (n, line) in text.split('\n').enumerate() {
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
                    self.side.write(&some);
                    self.sleep(30)?;
                }
            }
        }
        Ok(())
    }

    fn named(&self, name: &'static str) {
        let combo = Combo { held: Held::default(), key: Key::Named(name) };
        if let Ok(codes) = self.side.known(&combo) {
            self.side.tap(&combo, &codes);
        }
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
