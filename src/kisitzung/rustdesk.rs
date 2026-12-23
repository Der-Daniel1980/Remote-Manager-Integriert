//! RustDesk-Seite der Sitzung ohne Fenster (Modul `rustdesk`): Bildschirm, Terminal und Dateien

use super::*;
use crate::terminal::{Screen, Shell, Size as Grid, key_text};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use eframe::egui::{self, Modifiers};
use rm_kern::viewer::{self, Entry, EntryKind, JobKind, JobState, Kind, ServerConfig, Terminal, Viewer};
use rmcore::session;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

const TERMINAL: Grid = Grid { rows: 40, cols: 160 };
/// Mehr Zeichen einer Ausgabe bekommt Claude nicht auf einmal
const MOST_OUTPUT: usize = 30_000;
const MOST_ENTRIES: usize = 500;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Desk {
    viewer: Viewer,
    kind: Kind,
    exchange: PathBuf,
    picture: Picture,
    trusted: bool,
    /// Im Tresor steht ein Kennwort für das Gerät
    stored: bool,
    /// In dieser Sitzung ging ein Kennwort an das Gerät
    sent: bool,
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

pub fn open(params: &session::Params, exchange: PathBuf) -> Done<Box<dyn Side>> {
    viewer::prepare(session::CORE_NAME)?;
    let s = &params.server;
    viewer::set_server(&ServerConfig { address: s.address.clone(), relay: s.relay.clone(), key: s.key.clone(), always_relay: s.always_relay });
    let kind = match params.kind {
        session::Kind::Screen => Kind::Screen,
        session::Kind::Files => Kind::Files,
        session::Kind::Terminal => Kind::Terminal,
    };
    let viewer = Viewer::connect_background(kind, &params.id, s.always_relay, &params.device_key, || {})?;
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
    Ok(Box::new(Desk { viewer, kind, exchange, picture: Picture::default(), trusted: false, stored: params.stored, sent: false, shell, heard, opened: false, read: 0, prompt: String::new(), replace: false }))
}

impl Side for Desk {
    fn close(&mut self) {
        self.viewer.close();
    }

    fn picture(&self) -> &Picture {
        &self.picture
    }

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
            P::Connecting => Stand::Connecting,
            P::WaitForImage => Stand::SignedIn,
            P::Password { .. } if s.encrypted != Some(true) => Stand::Ended("Die Verbindung ist nicht verschlüsselt.".into()),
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
                    // Wie im Sitzungsfenster: Wer nie nach dem Kennwort gefragt hat, soll es nicht beim nächsten Mal ungefragt bekommen
                    if !self.stored || self.sent || self.viewer.key_known() {
                        self.viewer.remember_key();
                    }
                }
                if self.kind == Kind::Terminal && !self.opened {
                    self.opened = true;
                    self.viewer.open_terminal(TERMINAL.rows, TERMINAL.cols);
                }
                if self.kind == Kind::Terminal {
                    return match lock(&self.shell).shell.clone() {
                        Shell::Starting => Stand::SignedIn,
                        Shell::Running => Stand::Running,
                        Shell::Ended(code) => Stand::Ended(format!("Die Shell am Gerät wurde beendet (Rückgabewert {code}).")),
                        Shell::Failed(e) => Stand::Ended(format!("Meldung des Geräts: {e}")),
                    };
                }
                Stand::Running
            }
            P::Failed { text, .. } if text == viewer::NOBODY => Stand::Ended(rmcore::ki::leitung::NOBODY.into()),
            P::Failed { text, .. } if text == viewer::FORBIDDEN => Stand::Ended(rmcore::ki::leitung::FORBIDDEN.into()),
            P::Failed { title, text, .. } => Stand::Ended(if text.is_empty() { title } else { text }),
            P::Closed => Stand::Ended("Die Sitzung wurde beendet.".into()),
            P::Insecure { .. } => unreachable!("oben behandelt"),
        }
    }

    fn answer(&mut self, a: Antwort) {
        match a {
            Antwort::Password(p) => {
                self.sent = true;
                self.viewer.login(&p);
            }
            Antwort::Code(c) => self.viewer.send_code(&c),
            Antwort::Choose(n) => self.viewer.choose_session(n),
            _ => {}
        }
    }

    fn device(&self) -> Option<(String, bool)> {
        let key = self.viewer.key_fingerprints().1;
        (!key.is_empty()).then(|| (key, self.viewer.key_known()))
    }

    fn may_control(&self) -> bool {
        self.kind != Kind::Screen || self.viewer.status().may_control
    }

    fn mouse(&self, act: Act, at: (i32, i32), held: Held) {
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
        let s = self.viewer.status().display;
        // Das Bild kann kleiner sein als der Bildschirm, wenn das Gerät vergrößert anzeigt
        let (w, h) = self.picture.size;
        let scale = |v: i32, full: i32, seen: usize| if full > 0 && seen > 0 { (v as i64 * full as i64 / seen as i64) as i32 } else { v };
        self.viewer.pointer(m, s.x + scale(at.0, s.w, w), s.y + scale(at.1, s.h, h), kern_held(held));
    }

    fn write(&self, text: &str) {
        self.viewer.write(text);
    }

    fn tap(&self, c: &Combo, _: &[Code]) {
        match c.key {
            Key::Named("delete") if c.held.ctrl && c.held.alt => self.viewer.ctrl_alt_del(),
            // Buchstaben, auch große, als Zeichen: Die Gegenstelle übergeht Umschalt bei ihnen
            Key::Char(ch) if (c.held == Held { shift: c.held.shift, ..Default::default() }) && (!c.held.shift || ch.is_alphabetic()) => {
                self.viewer.write(&if c.held.shift { ch.to_uppercase().to_string() } else { ch.to_string() });
            }
            key => {
                let key = match key {
                    Key::Char(ch) => viewer::Key::Char(ch),
                    Key::Named(n) => viewer::Key::Named(n),
                };
                self.viewer.tap(key, kern_held(c.held));
            }
        }
    }

    fn displays(&self) -> (usize, usize) {
        let s = self.viewer.status();
        (s.current, s.displays.len().max(1))
    }

    fn show_display(&mut self, n: usize) {
        self.picture = Picture::default();
        self.viewer.show_display(n);
    }

    fn notice(&self) -> Option<String> {
        self.viewer.status().notice
    }

    fn desk(&mut self) -> Option<&mut Desk> {
        Some(self)
    }

    fn desk_ref(&self) -> Option<&Desk> {
        Some(self)
    }
}

/// Was es nur hier gibt: Terminal und Dateien
impl Session {
    /// Err: gehört nicht hierher
    pub(super) fn desk_act(&mut self, a: Aktion) -> Result<Done, Aktion> {
        Ok(match a {
            Aktion::Keys { keys } if self.shell().is_some() => self.shell_keys(&keys),
            Aktion::Run { command, seconds } => self.run(&command, seconds),
            Aktion::List { path } => self.list(&path),
            Aktion::Download { path } => self.download(&path),
            Aktion::Upload { name, to, overwrite } => self.upload(&name, &to, overwrite),
            Aktion::Transfers => Ok(Ergebnis::text(self.transfers())),
            a => return Err(a),
        })
    }

    // ---- Terminal ----

    fn shell(&self) -> Option<&Desk> {
        self.side.desk_ref().filter(|d| d.kind == Kind::Terminal)
    }

    fn shell_keys(&mut self, keys: &[Combo]) -> Done {
        let d = self.shell().ok_or("This is not a terminal session.")?;
        let mode = *lock(&d.shell).term.mode();
        let text = keys.iter().map(|c| shell_text(c, mode).ok_or_else(|| format!("This key does not exist in a terminal: {:?}", c.key))).collect::<Done<String>>()?;
        self.send_shell(text, 10.0)
    }

    fn run(&mut self, command: &str, seconds: f32) -> Done {
        let d = self.shell().ok_or("This is not a terminal session.")?;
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
        let d = self.side.desk().ok_or(ENDED)?;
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
        let d = self.side.desk().ok_or(ENDED)?;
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
        self.side.desk().filter(|d| d.kind == Kind::Files).ok_or_else(|| "This is not a file session.".into())
    }

    /// Ordner am Gerät lesen. Die Antworten tragen keine Nummer: Was zu einem anderen Ordner gehört, etwa die verspätete Antwort auf eine
    /// frühere Frage, wird übergangen. Sonst landete ein Hochladen im falschen Ordner.
    fn read_dir(&mut self, path: &str) -> Done<viewer::Listing> {
        let v = &self.desk()?.viewer;
        let windows = v.peer_paths().windows;
        let _ = v.take_listing();
        v.read_remote_dir(path, true);
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            self.sleep(20)?;
            match self.desk()?.viewer.take_listing() {
                Some(Ok(l)) if !path.is_empty() && !same_folder(windows, path, &l.path) => {}
                Some(l) => return l,
                None => {}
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
        // Vor jedem Zugriff auf diesem PC: Unter Windows führte ein Name wie „\\\\server\\x“ sonst zu einem fremden Rechner
        if let Some(p) = viewer::name_problem(&entry.name) {
            return Err(format!("This name cannot be used on this PC: {p}"));
        }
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

fn kern_held(h: Held) -> viewer::Held {
    viewer::Held { alt: h.alt, ctrl: h.ctrl, shift: h.shift, win: h.win }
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

/// Meinen beide Angaben denselben Ordner am Gerät?
fn same_folder(windows: bool, a: &str, b: &str) -> bool {
    let plain = |p: &str| if windows { p.replace('/', "\\").trim_end_matches('\\').to_string() } else { p.trim_end_matches('/').to_string() };
    viewer::same_name(windows, &plain(a), &plain(b))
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
    fn keys_for_the_shell() {
        let t = |keys: &str| shell_text(&rmcore::ki::tasten::parse(keys).unwrap()[0], TermMode::empty());
        assert_eq!((t("ctrl+c").as_deref(), t("up").as_deref(), t("enter").as_deref(), t("q").as_deref()), (Some("\x03"), Some("\x1b[A"), Some("\r"), Some("q")));
        assert_eq!((t("esc").as_deref(), t("space").as_deref(), t("pageup").as_deref(), t("delete").as_deref()), (Some("\x1b"), Some(" "), Some("\x1b[5~"), Some("\x1b[3~")));
        assert!(t("win+r").is_none());
    }

    #[test]
    fn listings_belong_to_their_folder() {
        for (w, a, b) in [(true, "C:/Users/", "c:\\users"), (true, "C:", "C:\\"), (false, "/srv/", "/srv"), (false, "/", "/")] {
            assert!(same_folder(w, a, b), "{a} {b}");
        }
        for (w, a, b) in [(true, "C:\\a", "C:\\b"), (false, "/Srv", "/srv"), (false, "/a", "/a/b")] {
            assert!(!same_folder(w, a, b), "{a} {b}");
        }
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
