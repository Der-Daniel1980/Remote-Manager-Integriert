//! RDP-Sitzung auf Grundlage von IronRDP (docs/RDP.md). Die Oberfläche sieht nur [`Session`]: Zustand abfragen, geänderte
//! Bildteile abholen, Maus und Tastatur schicken. Alles Übrige läuft in eigenen Threads und meldet sich über `wake`.

mod canvas;
mod certs;
mod devices;
mod errors;
pub mod keys;
mod outbox;
mod plan;

pub use canvas::{Area, Patch};
pub use plan::{Login, split_user};

use canvas::Canvas;
use certs::{Known, Store};
use errors::Why;
use ironrdp_client::output_channel::output_channel;
use ironrdp_client::rdp::{AutoReconnectDecision, RdpClient, RdpInputEvent, RdpOutputEvent};
use ironrdp_pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};
use ironrdp_pdu::input::mouse::{MousePdu, PointerFlags};
use ironrdp_pdu::input::mouse_x::{MouseXPdu, PointerXFlags};
use outbox::Outbox;
use plan::{Plan, Unknown};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// So oft versucht IronRDP nach einem Abbruch, dieselbe Sitzung fortzusetzen
const RECONNECTS: u32 = 20;
/// So lange muss die Fenstergröße ruhen, bis der Server sie bekommt; er baut den Bildschirm jedes Mal neu auf
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u16,
    pub height: u16,
    /// Vergrößerung in Prozent
    pub scale: u32,
}

impl Size {
    /// Bildpunkte des Fensters → was das Protokoll erlaubt: gerade Breite, 200 bis 8192
    pub fn fit(width: f32, height: f32, pixels_per_point: f32) -> Size {
        let side = |v: f32| v.clamp(200.0, 8192.0) as u16;
        Size { width: side(width) & !1, height: side(height), scale: ((pixels_per_point * 100.0).round() as u32).clamp(100, 500) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Anmeldedaten fehlen oder waren falsch
    Login { error: Option<String> },
    /// wartet auf [`Session::connect`]
    Ready,
    Connecting,
    Certificate { host: String, fingerprint: String, changed: bool, reason: String },
    /// Der Server kann keine Anmeldung auf Netzwerkebene; [`Session::without_nla`] macht ohne weiter
    NoNla,
    Running,
    /// Verbindung unterbrochen, Versuch n von m
    Reconnecting(u32, u32),
    Failed(String),
    /// vom Benutzer oder Server ordentlich beendet
    Closed,
}

impl Phase {
    pub fn ended(&self) -> bool {
        matches!(self, Phase::Failed(_) | Phase::Closed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cursor {
    Default,
    Hidden,
    /// RGBA, vormultipliziert
    Image { width: usize, height: usize, hot: (usize, usize), rgba: Arc<Vec<u8>> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse {
    Move,
    Down(Button),
    Up(Button),
    /// 120 = eine Raste; positiv = nach oben bzw. rechts
    Wheel { x: i32, y: i32 },
}

struct State {
    phase: Phase,
    canvas: Canvas,
    cursor: Cursor,
    /// wird bei jedem neuen Mauszeiger hochgezählt
    cursor_number: u64,
    /// nur Ereignisse des laufenden Verbindungsversuchs zählen
    generation: u64,
    fullscreen_key: bool,
    /// Zertifikat, das beim laufenden Versuch abgelehnt wurde
    refused: Option<Phase>,
    /// Trennungsgrund des Servers
    info: Option<u32>,
    notes: Vec<String>,
    /// Zahl und Fläche der Bildänderungen, zum Messen
    updates: (u64, u64),
}

struct Shared {
    state: Mutex<State>,
    outbox: Mutex<Outbox>,
    wake: Wake,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    /// Ändert den Zustand, wenn der Verbindungsversuch noch der laufende ist
    fn with(&self, generation: u64, f: impl FnOnce(&mut State)) {
        let mut s = lock(&self.state);
        if s.generation == generation {
            f(&mut s);
            drop(s);
            (self.wake)();
        }
    }
}

pub struct Session {
    shared: Arc<Shared>,
    plan: Plan,
    login: Login,
    certs: Arc<Store>,
    /// für diese Sitzung angenommen, ohne es zu merken
    trusted: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    devices: devices::Devices,
    #[cfg(windows)]
    clipboard: Option<ironrdp_cliprdr_native::WinClipboard>,
    keys: Option<keys::Keys>,
    /// Größe, mit der der Server zuletzt arbeiten sollte
    size: Option<Size>,
    wanted: Option<(Size, Instant)>,
}

/// Rechnername ohne Port und Klammern
fn host_only(host: &str) -> &str {
    if let Some(v6) = host.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6);
    }
    match host.split_once(':') {
        Some((name, port)) if !port.contains(':') => name,
        _ => host,
    }
}

impl Session {
    /// `rdp`: die `.rdp`-Zeilen der Verbindung; `certs`: Datei mit den gemerkten Zertifikaten
    pub fn new(rdp: &str, mut login: Login, certs: &Path, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let plan = Plan::parse(rdp)?;
        if login.user.trim().is_empty() {
            login.user = plan.user.clone();
        }
        let state = State {
            phase: Phase::Ready,
            canvas: Canvas::default(),
            cursor: Cursor::Default,
            cursor_number: 0,
            generation: 0,
            fullscreen_key: false,
            refused: None,
            info: None,
            notes: vec![],
            updates: (0, 0),
        };
        let mut s = Session {
            shared: Arc::new(Shared { state: Mutex::new(state), outbox: Default::default(), wake: Arc::new(wake) }),
            plan,
            login,
            certs: Arc::new(Store::new(certs)),
            trusted: Default::default(),
            thread: None,
            devices: Default::default(),
            #[cfg(windows)]
            clipboard: None,
            keys: None,
            size: None,
            wanted: None,
        };
        s.ready(None);
        Ok(s)
    }

    /// Reichen die Anmeldedaten? Sonst fragen.
    fn ready(&mut self, error: Option<String>) {
        let l = &self.login;
        let server = !self.plan.nla || (!l.user.trim().is_empty() && !l.password.is_empty());
        let gateway = match (&self.plan.gateway, self.plan.gateway_login) {
            (None, _) => true,
            (Some(_), true) => !l.gateway_user.trim().is_empty() && !l.gateway_password.is_empty(),
            (Some(_), false) => !l.user.trim().is_empty() && !l.password.is_empty(),
        };
        let phase = if error.is_none() && server && gateway { Phase::Ready } else { Phase::Login { error } };
        lock(&self.shared.state).phase = phase;
    }

    pub fn host(&self) -> &str {
        &self.plan.host
    }
    pub fn login(&self) -> &Login {
        &self.login
    }
    /// Name des Gateways, wenn es eine eigene Anmeldung verlangt
    pub fn gateway_login(&self) -> Option<&str> {
        self.plan.gateway.as_deref().filter(|_| self.plan.gateway_login)
    }
    pub fn starts_fullscreen(&self) -> bool {
        self.plan.fullscreen
    }
    /// Gehören Alt+Tab, Windows-Taste usw. dem Server?
    pub fn combos_remote(&self, fullscreen: bool) -> bool {
        self.plan.hook == 1 || (self.plan.hook == 2 && fullscreen)
    }
    pub fn phase(&self) -> Phase {
        lock(&self.shared.state).phase.clone()
    }
    /// Hinweise, die einmal gezeigt werden sollen
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.shared.state).notes)
    }
    pub fn screen(&self) -> (usize, usize) {
        lock(&self.shared.state).canvas.size()
    }
    pub fn take_patches(&self) -> Vec<Patch> {
        lock(&self.shared.state).canvas.take()
    }
    /// Das ganze Bild noch einmal liefern
    pub fn redraw(&self) {
        lock(&self.shared.state).canvas.redraw();
    }
    /// (Zahl der Änderungen, geänderte Bildpunkte) seit Beginn
    pub fn updates(&self) -> (u64, u64) {
        lock(&self.shared.state).updates
    }
    /// Neuer Mauszeiger, wenn er sich seit `seen` geändert hat
    pub fn cursor(&self, seen: &mut u64) -> Option<Cursor> {
        let s = lock(&self.shared.state);
        (s.cursor_number != *seen).then(|| {
            *seen = s.cursor_number;
            s.cursor.clone()
        })
    }
    /// Strg+Alt+Pause wurde gedrückt
    pub fn take_fullscreen_key(&self) -> bool {
        std::mem::take(&mut lock(&self.shared.state).fullscreen_key)
    }

    pub fn set_login(&mut self, login: Login) {
        self.login = login;
        self.ready(None);
    }

    /// Das gezeigte Zertifikat annehmen; danach ist die Sitzung wieder bereit zum Verbinden
    pub fn trust(&mut self, remember: bool) -> Result<(), String> {
        let Phase::Certificate { host, fingerprint, .. } = self.phase() else { return Ok(()) };
        lock(&self.trusted).push(format!("{host} {fingerprint}"));
        self.ready(None);
        if remember {
            self.certs.remember(&host, &fingerprint).map_err(|e| format!("Das Zertifikat konnte nicht gemerkt werden: {e}"))?;
        }
        Ok(())
    }

    /// Ohne Anmeldung auf Netzwerkebene weiter: das Kennwort bleibt hier, angemeldet wird auf dem Bildschirm des Servers
    pub fn without_nla(&mut self) {
        self.plan.nla = false;
        self.ready(None);
    }

    /// Noch einmal verbinden, nach einem Fehler oder dem Ende
    pub fn again(&mut self) {
        self.stop();
        self.ready(None);
    }

    /// Verbinden. Muss auf dem Thread der Oberfläche laufen: die Windows-Zwischenablage hängt an ihm.
    pub fn connect(&mut self, size: Size) {
        self.stop();
        let size = match self.plan.fixed {
            Some((width, height)) => Size { width: width & !1, height, scale: size.scale },
            None => size,
        };
        let generation = {
            let mut s = lock(&self.shared.state);
            (s.phase, s.refused, s.info) = (Phase::Connecting, None, None);
            s.generation
        };
        if let Err(e) = self.start(size, generation) {
            lock(&self.shared.state).phase = Phase::Failed(e);
        }
        (self.size, self.wanted) = (Some(size), None);
    }

    fn start(&mut self, size: Size, generation: u64) -> Result<(), String> {
        let config = self.plan.config(&self.login, size, keys::layout(), self.certificate_check(generation))?;
        let (events, mut incoming) = output_channel(64);
        let shared = self.shared.clone();
        let info = self.shared.clone();
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut client = RdpClient::new(config, events)
            .with_desktop_updates()
            .with_auto_reconnect(if self.plan.reconnect { RECONNECTS } else { 0 })
            .with_server_error_info_handler(Box::new(move |e| info.with(generation, |s| s.info = Some(e.as_u32()))));
        let wants = self.plan.wants();
        #[cfg(windows)]
        if wants.clipboard {
            match windows_clipboard(&client) {
                Ok(c) => {
                    client = client.with_cliprdr_backend_factory(c.backend_factory());
                    self.clipboard = Some(c);
                }
                Err(e) => lock(&self.shared.state).notes.push(format!("Die gemeinsame Zwischenablage steht nicht zur Verfügung: {e}")),
            }
        }
        let (client, devices, notes) = devices::attach(client, &wants);
        self.devices = devices;
        lock(&self.shared.state).notes.extend(notes);
        lock(&self.shared.outbox).open(client.input_sender());
        let nla = self.plan.nla;
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        self.thread = Some(std::thread::spawn(move || {
            let forward = runtime.spawn(async move {
                while let Some(e) = incoming.recv().await {
                    shared.event(generation, e, nla);
                }
                // der Kern hat ohne Meldung aufgehört
                shared.with(generation, |s| {
                    if !matches!(s.phase, Phase::Failed(_) | Phase::Closed | Phase::Login { .. } | Phase::Certificate { .. } | Phase::NoNla) {
                        s.phase = Phase::Closed;
                    }
                });
            });
            runtime.block_on(client.run());
            let _ = runtime.block_on(forward);
            runtime.shutdown_timeout(Duration::from_millis(500));
        }));
        Ok(())
    }

    /// Wird nur gefragt, wenn das Betriebssystem das Zertifikat nicht für gültig hält. Die Antwort muss sofort kommen:
    /// abgelehnt wird erst einmal, und nach dem Ja des Benutzers wird neu verbunden.
    fn certificate_check(&self, generation: u64) -> Arc<dyn Fn(&[u8], &str, &str) -> bool + Send + Sync> {
        let (shared, certs, trusted, unknown) = (self.shared.clone(), self.certs.clone(), self.trusted.clone(), self.plan.unknown);
        let gateway = self.plan.gateway.clone();
        Arc::new(move |der, host, reason| {
            // „Nicht prüfen“ gilt dem Zielrechner. Das Gateway bekommt Kennwörter, oft über das Internet
            let to_gateway = gateway.as_deref().is_some_and(|g| host_only(g).eq_ignore_ascii_case(host_only(host)));
            if unknown == Unknown::Accept && !to_gateway {
                return true;
            }
            let fingerprint = certs::fingerprint(der);
            let known = certs.check(host, &fingerprint);
            if known == Known::Same || lock(&trusted).contains(&format!("{host} {fingerprint}")) {
                return true;
            }
            let changed = known == Known::Changed;
            let phase = match unknown {
                Unknown::Refuse => Phase::Failed(format!("Das Zertifikat von {host} ist nicht gültig, und die Verbindung ist so eingestellt, dass sie dann nicht aufgebaut wird.\n\n({reason})")),
                _ => Phase::Certificate { host: host.into(), fingerprint, changed, reason: reason.into() },
            };
            shared.with(generation, |s| s.refused = Some(phase));
            false
        })
    }

    fn stop(&mut self) {
        if let Some(k) = &mut self.keys {
            k.set(false, false);
        }
        let sender = lock(&self.shared.outbox).sender().cloned();
        if let Some(tx) = sender {
            tx.request_close();
        }
        lock(&self.shared.outbox).close();
        {
            let mut s = lock(&self.shared.state);
            s.generation += 1;
            (s.canvas, s.cursor) = (Canvas::default(), Cursor::Default);
            s.cursor_number += 1;
        }
        self.devices = Default::default();
        #[cfg(windows)]
        {
            self.clipboard = None;
        }
        self.thread = None;
        self.size = None;
    }

    /// Trennen; die Sitzung läuft auf dem Server weiter
    pub fn close(&mut self) {
        let thread = self.thread.take();
        self.stop();
        lock(&self.shared.state).phase = Phase::Closed;
        // dem Server noch Gelegenheit geben, das Ende zu erfahren
        let end = Instant::now() + Duration::from_secs(1);
        while thread.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// In jedem Bild aufrufen: schickt Liegengebliebenes und meldet eine neue Fenstergröße, sobald sie ruht. `Some(d)`: nach
    /// dieser Zeit noch einmal nachsehen.
    pub fn tick(&mut self, size: Size) -> Option<Duration> {
        let waiting = lock(&self.shared.outbox).flush().then_some(Duration::from_millis(10));
        if !self.plan.dynamic || self.phase() != Phase::Running || self.size == Some(size) {
            self.wanted = None;
            return waiting;
        }
        let since = match self.wanted {
            Some((w, t)) if w == size => t,
            _ => Instant::now(),
        };
        self.wanted = Some((size, since));
        if let Some(rest) = SETTLE.checked_sub(since.elapsed()).filter(|r| !r.is_zero()) {
            return Some(waiting.unwrap_or(rest).min(rest));
        }
        let event = RdpInputEvent::Resize { width: size.width, height: size.height, scale_factor: size.scale, physical_size: None };
        if lock(&self.shared.outbox).sender().is_some_and(|tx| tx.try_send(event).is_ok()) {
            (self.size, self.wanted) = (Some(size), None);
            return waiting;
        }
        Some(Duration::from_millis(50))
    }

    /// `x`, `y` in Bildpunkten der Sitzung
    pub fn mouse(&self, event: Mouse, x: i32, y: i32) {
        let (w, h) = self.screen();
        if w == 0 || h == 0 {
            return;
        }
        let at = (x.clamp(0, w as i32 - 1) as u16, y.clamp(0, h as i32 - 1) as u16);
        lock(&self.shared.outbox).send(mouse(event, at));
    }

    /// Tastatur für dieses Fenster einrichten (`window`: HWND bzw. X11-Nummer)
    pub fn keyboard_for(&mut self, window: u64) {
        let shared = self.shared.clone();
        self.keys = Some(keys::Keys::new(
            window,
            Arc::new(move |events| {
                if events.contains(&keys::Event::Fullscreen) {
                    lock(&shared.state).fullscreen_key = true;
                    (shared.wake)();
                }
                lock(&shared.outbox).send(events.iter().copied().flat_map(key));
            }),
        ));
    }

    /// Tastatur übernehmen; `combos`: auch Alt+Tab, Windows-Taste und Strg+Esc
    pub fn keyboard(&mut self, on: bool, combos: bool) {
        let on = on && self.phase() == Phase::Running;
        if let Some(k) = &mut self.keys {
            k.set(on, combos);
        }
    }
    pub fn has_keyboard(&self) -> bool {
        self.keys.as_ref().is_some_and(keys::Keys::active)
    }

    /// Text schreiben, unabhängig von der Tastaturbelegung. Steuerzeichen besser mit [`Self::press`].
    pub fn write(&self, text: &str) {
        let events = text.encode_utf16().flat_map(|c| [keys::Event::Unicode(c, true), keys::Event::Unicode(c, false)]);
        lock(&self.shared.outbox).send(events.flat_map(key));
    }

    /// Feststelltaste am Server aus: Ist sie dort noch an, kämen getippte Buchstaben vertauscht an
    pub fn caps_off(&self) {
        lock(&self.shared.outbox).send(key(keys::Event::Locks(false, true, false)));
    }

    /// Tasten drücken und halten oder wieder loslassen, z. B. Strg während eines Klicks
    pub fn hold(&self, codes: &[keys::Code], down: bool) {
        let events = codes.iter().map(|c| if down { keys::Event::Down(*c) } else { keys::Event::Up(*c) });
        lock(&self.shared.outbox).send(events.flat_map(key));
    }

    /// Tasten nacheinander drücken und in umgekehrter Folge loslassen
    pub fn press(&self, codes: &[keys::Code]) {
        let down = codes.iter().map(|c| keys::Event::Down(*c));
        let up = codes.iter().rev().map(|c| keys::Event::Up(*c));
        lock(&self.shared.outbox).send(down.chain(up).flat_map(key));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn event(&self, generation: u64, event: RdpOutputEvent, nla: bool) {
        match event {
            RdpOutputEvent::DesktopUpdate(u) => {
                let (w, h, r) = (u.width().get().into(), u.height().get().into(), u.region());
                let area = Area { x: r.left.into(), y: r.top.into(), w: usize::from(r.right - r.left) + 1, h: usize::from(r.bottom - r.top) + 1 };
                self.paint(generation, (w, h), area, u.buffer());
            }
            RdpOutputEvent::Image { buffer, width, height } => {
                let (w, h) = (width.get().into(), height.get().into());
                self.paint(generation, (w, h), Area { x: 0, y: 0, w, h }, &buffer);
            }
            RdpOutputEvent::DesktopSize(d) => self.with(generation, |s| s.canvas.resize(d.width.into(), d.height.into())),
            RdpOutputEvent::Connected | RdpOutputEvent::AutoReconnected => self.with(generation, |s| s.phase = Phase::Running),
            RdpOutputEvent::PointerDefault => self.pointer(generation, Cursor::Default),
            RdpOutputEvent::PointerHidden => self.pointer(generation, Cursor::Hidden),
            RdpOutputEvent::PointerBitmap(p) => {
                let (width, height) = (usize::from(p.width), usize::from(p.height));
                let whole = width > 0 && height > 0 && p.bitmap_data.len() == width * height * 4;
                let cursor = Cursor::Image { width, height, hot: (p.hotspot_x.into(), p.hotspot_y.into()), rgba: Arc::new(p.bitmap_data.clone()) };
                self.pointer(generation, if whole { cursor } else { Cursor::Hidden });
            }
            RdpOutputEvent::AutoReconnecting { attempt, maximum_attempts, response, .. } => {
                self.with(generation, |s| s.phase = Phase::Reconnecting(attempt, maximum_attempts));
                let _ = response.send(AutoReconnectDecision::Continue);
            }
            RdpOutputEvent::ConnectionFailure(e) => {
                let why = errors::connect(&e, nla);
                self.with(generation, |s| {
                    let said = s.info.and_then(errors::ended);
                    s.phase = match (s.refused.take(), said, why) {
                        (Some(refused), ..) => refused,
                        (_, Some(text), _) => Phase::Failed(text),
                        (.., Why::Login(t)) => Phase::Login { error: Some(t) },
                        (.., Why::NoNla) => Phase::NoNla,
                        (.., Why::Text(t)) => Phase::Failed(t),
                    }
                });
            }
            RdpOutputEvent::Terminated(result) => self.with(generation, |s| {
                s.phase = match (s.info, result) {
                    (Some(code), _) => errors::ended(code).map_or(Phase::Closed, Phase::Failed),
                    (None, Ok(_)) => Phase::Closed,
                    (None, Err(e)) => Phase::Failed(format!("Die Verbindung ist abgebrochen.\n\n({})", errors::chain(&e))),
                }
            }),
            _ => {}
        }
    }

    fn pointer(&self, generation: u64, cursor: Cursor) {
        self.with(generation, |s| {
            s.cursor = cursor;
            s.cursor_number += 1;
        });
    }

    fn paint(&self, generation: u64, (w, h): (usize, usize), area: Area, pixels: &[u32]) {
        let mut s = lock(&self.state);
        if s.generation != generation {
            return;
        }
        // liegt schon etwas an, ist die Oberfläche bereits geweckt
        let asleep = !s.canvas.is_dirty();
        s.canvas.resize(w, h);
        s.canvas.put(area, pixels);
        s.updates = (s.updates.0 + 1, s.updates.1 + pixels.len() as u64);
        drop(s);
        if asleep {
            (self.wake)();
        }
    }
}

#[cfg(windows)]
fn windows_clipboard(client: &RdpClient) -> Result<ironrdp_cliprdr_native::WinClipboard, String> {
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy};
    #[derive(Clone, Debug)]
    struct Proxy(ironrdp_client::rdp::RdpInputSender);
    impl ClipboardMessageProxy for Proxy {
        fn send_clipboard_message(&self, message: ClipboardMessage) {
            let _ = self.0.send_clipboard(message);
        }
    }
    // für kopierte Dateien; bleibt bis zum Ende des Prozesses, mehrfaches Aufrufen schadet nicht
    unsafe { windows_sys::Win32::System::Ole::OleInitialize(std::ptr::null()) };
    ironrdp_cliprdr_native::WinClipboard::with_file_transfer(Proxy(client.input_sender()), true).map_err(|e| e.to_string())
}

fn mouse(event: Mouse, (x_position, y_position): (u16, u16)) -> Vec<FastPathInputEvent> {
    let plain = |flags, units| FastPathInputEvent::MouseEvent(MousePdu { flags, number_of_wheel_rotation_units: units, x_position, y_position });
    let extra = |flags| FastPathInputEvent::MouseEventEx(MouseXPdu { flags, x_position, y_position });
    let button = |b, down: PointerFlags, xdown: PointerXFlags| match b {
        Button::Left => plain(PointerFlags::LEFT_BUTTON | down, 0),
        Button::Right => plain(PointerFlags::RIGHT_BUTTON | down, 0),
        Button::Middle => plain(PointerFlags::MIDDLE_BUTTON_OR_WHEEL | down, 0),
        Button::Back => extra(PointerXFlags::BUTTON1 | xdown),
        Button::Forward => extra(PointerXFlags::BUTTON2 | xdown),
    };
    match event {
        Mouse::Move => vec![plain(PointerFlags::MOVE, 0)],
        Mouse::Down(b) => vec![button(b, PointerFlags::DOWN, PointerXFlags::DOWN)],
        Mouse::Up(b) => vec![button(b, PointerFlags::empty(), PointerXFlags::empty())],
        Mouse::Wheel { x, y } => {
            // mehr als zwei Rasten passen nicht in eine Meldung
            let steps = |flags: PointerFlags, mut v: i32| {
                let mut out = vec![];
                while v != 0 && out.len() < 16 {
                    let part = v.clamp(-240, 240);
                    out.push(plain(flags, part as i16));
                    v -= part;
                }
                out
            };
            let mut all = steps(PointerFlags::VERTICAL_WHEEL, y);
            all.extend(steps(PointerFlags::HORIZONTAL_WHEEL, x));
            all
        }
    }
}

fn key(event: keys::Event) -> Vec<FastPathInputEvent> {
    use FastPathInputEvent::KeyboardEvent as Key;
    let up = |down: bool| if down { KeyboardFlags::empty() } else { KeyboardFlags::RELEASE };
    let one = |code: keys::Code, down: bool| {
        let extended = if code & 0xFF00 == 0xE000 { KeyboardFlags::EXTENDED } else { KeyboardFlags::empty() };
        vec![Key(extended | up(down), code as u8)]
    };
    match event {
        // Pause hat kein Loslassen: die Tastatur schickt alles beim Drücken
        keys::Event::Down(keys::PAUSE) => {
            let e1 = KeyboardFlags::EXTENDED1;
            vec![Key(e1, 0x1D), Key(up(true), 0x45), Key(e1 | up(false), 0x1D), Key(up(false), 0x45)]
        }
        keys::Event::Up(keys::PAUSE) | keys::Event::Fullscreen => vec![],
        keys::Event::Down(c) => one(c, true),
        keys::Event::Up(c) => one(c, false),
        keys::Event::Unicode(c, down) => vec![FastPathInputEvent::UnicodeKeyboardEvent(up(down), c)],
        keys::Event::Locks(scroll, num, caps) => {
            let mut f = SynchronizeFlags::empty();
            f.set(SynchronizeFlags::SCROLL_LOCK, scroll);
            f.set(SynchronizeFlags::NUM_LOCK, num);
            f.set(SynchronizeFlags::CAPS_LOCK, caps);
            vec![FastPathInputEvent::SyncEvent(f)]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(Size::fit(1281.0, 721.0, 1.25), Size { width: 1280, height: 721, scale: 125 });
        assert_eq!(Size::fit(10.0, 99999.0, 0.5), Size { width: 200, height: 8192, scale: 100 });
    }

    #[test]
    fn keys_on_the_wire() {
        use FastPathInputEvent::KeyboardEvent as K;
        assert_eq!(key(keys::Event::Down(0x1E)), [K(KeyboardFlags::empty(), 0x1E)]);
        assert_eq!(key(keys::Event::Up(keys::DEL)), [K(KeyboardFlags::EXTENDED | KeyboardFlags::RELEASE, 0x53)]);
        assert_eq!(key(keys::Event::Down(keys::PAUSE)).len(), 4);
        assert!(key(keys::Event::Up(keys::PAUSE)).is_empty());
    }

    #[test]
    fn wheel_is_split() {
        let e = mouse(Mouse::Wheel { x: 0, y: -600 }, (1, 2));
        let units: Vec<i16> = e.iter().map(|e| if let FastPathInputEvent::MouseEvent(m) = e { m.number_of_wheel_rotation_units } else { 0 }).collect();
        assert_eq!(units, [-240, -240, -120]);
    }

    #[test]
    fn the_gateway_is_always_checked() {
        let dir = std::env::temp_dir().join("rm-rdp-gateway-unbenutzt");
        let rdp = "full address:s:srv\nauthentication level:i:0\ngatewayhostname:s:GW.example:443\ngatewayusagemethod:i:1\n";
        let s = Session::new(rdp, Login::default(), &dir, || {}).unwrap();
        let check = s.certificate_check(0);
        assert!(check(b"x", "srv", "selbst ausgestellt"), "so eingestellt");
        assert!(!check(b"x", "gw.example", "selbst ausgestellt") && !check(b"x", "gw.example:443", ""));
        assert_eq!([host_only("[fe80::1]:443"), host_only("fe80::1"), host_only("a:1"), host_only("a")], ["fe80::1", "fe80::1", "a", "a"]);
    }

    #[test]
    fn missing_login_is_asked_for() {
        let dir = std::env::temp_dir().join("rm-rdp-unbenutzt");
        let rdp = "full address:s:srv\nusername:s:adm\n";
        let phase = |rdp: &str, l: Login| Session::new(rdp, l, &dir, || {}).unwrap().phase();
        assert_eq!(phase(rdp, Login::default()), Phase::Login { error: None });
        let full = Login { user: "adm".into(), password: "x".to_string().into(), ..Default::default() };
        assert_eq!(phase(rdp, full.clone()), Phase::Ready);
        assert_eq!(phase(&format!("{rdp}enablecredsspsupport:i:0"), Login::default()), Phase::Ready, "Anmeldung auf dem Server");
        let gw = format!("{rdp}gatewayhostname:s:gw\ngatewayusagemethod:i:1\n");
        assert_eq!(phase(&gw, full.clone()), Phase::Ready);
        assert_eq!(phase(&format!("{gw}promptcredentialonce:i:0"), full), Phase::Login { error: None });
    }
}
