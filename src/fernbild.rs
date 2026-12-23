//! Anzeige eines fernen Bildschirms: Bild mit Zoom und Rollbalken, Maus, Mauszeiger, Vollbild mit ausklappbarer Leiste. Gemeinsam für
//! das RustDesk- und das RDP-Fenster; was am anderen Ende hängt, steckt hinter [`Remote`].

use crate::widgets::*;
use eframe::egui::{self, Color32, RichText};
use std::time::{Duration, Instant};

/// So lange bleibt die Leiste im Vollbild offen: nach dem Umschalten bzw. nachdem der Zeiger sie verlassen hat
pub const BAR_FIRST: Duration = Duration::from_secs(3);
const BAR_AFTER: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mouse {
    Move,
    Down(Button),
    Up(Button),
    /// Rasten des Mausrads (positiv = nach oben / nach links)
    Wheel { dx: i32, dy: i32 },
}

/// Gedrückte Umschalttasten für Mausereignisse; nur RustDesk bekommt sie so
#[derive(Clone, Copy, Default)]
#[cfg_attr(not(rustdesk_kern), allow(dead_code))]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
}

/// Lage eines Bildschirms der Gegenstelle
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Die Gegenstelle: nimmt Eingaben entgegen
pub trait Remote {
    fn mouse(&mut self, event: Mouse, x: i32, y: i32, m: Modifiers);
    /// Tastatur übernehmen oder zurückgeben
    fn keyboard(&mut self, on: bool);
    fn has_keyboard(&self) -> bool;
}

/// Unter Linux immer X11, auf einem Wayland-Desktop also über XWayland: Nur so kann der Kern Tasten wie Alt+Tab übernehmen und erkennen,
/// welches Fenster vorn ist (docs/KERN.md §3). `test`: aus einem Test heraus, der nicht im Haupt-Thread läuft
pub fn event_loop(test: bool) -> Option<eframe::EventLoopBuilderHook> {
    #[cfg(target_os = "linux")]
    return Some(Box::new(move |b| {
        use winit::platform::x11::EventLoopBuilderExtX11;
        b.with_x11().with_any_thread(test);
    }));
    #[cfg(all(windows, test))]
    return test.then(|| -> eframe::EventLoopBuilderHook {
        Box::new(|b| {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            b.with_any_thread(true);
        })
    });
    #[cfg(not(any(target_os = "linux", all(windows, test))))]
    {
        let _ = test;
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    Fit,
    /// 100 = ein Bildpunkt der Gegenstelle ist ein Bildpunkt hier
    Percent(u16),
}

pub const ZOOMS: [Zoom; 8] = [Zoom::Fit, Zoom::Percent(50), Zoom::Percent(75), Zoom::Percent(100), Zoom::Percent(125), Zoom::Percent(150), Zoom::Percent(200), Zoom::Percent(300)];

impl Zoom {
    pub fn label(self) -> String {
        match self {
            Zoom::Fit => "Eingepasst".into(),
            Zoom::Percent(100) => "100 % (1:1)".into(),
            Zoom::Percent(n) => format!("{n} %"),
        }
    }
}

/// Größe des Bildes im Fenster (Punkte). Eingepasst wird nie über 1:1 hinaus vergrößert.
fn shown_size(frame: egui::Vec2, room: egui::Vec2, ppp: f32, zoom: Zoom) -> egui::Vec2 {
    let real = frame / ppp;
    match zoom {
        Zoom::Percent(n) => real * (n as f32 / 100.0),
        Zoom::Fit if real.x < 1.0 || real.y < 1.0 => real,
        Zoom::Fit => real * (room.x / real.x).min(room.y / real.y).clamp(0.02, 1.0),
    }
}

/// Stelle im Fenster → Koordinaten der Gegenstelle; außerhalb liegende Stellen (beim Ziehen) landen auf dem Rand
fn to_remote(pos: egui::Pos2, image: egui::Rect, d: Rect) -> (i32, i32) {
    let part = |v: f32, from: f32, len: f32, n: i32| ((((v - from) / len.max(1.0)) * n as f32).floor() as i32).clamp(0, (n - 1).max(0));
    (d.x + part(pos.x, image.left(), image.width(), d.w), d.y + part(pos.y, image.top(), image.height(), d.h))
}

/// Mausrad: sammelt Bruchteile (Touchpads), bis ein ganzer Schritt voll ist
#[derive(Default)]
struct Wheel(egui::Vec2);

impl Wheel {
    fn add(&mut self, unit: egui::MouseWheelUnit, delta: egui::Vec2) -> Option<(i32, i32)> {
        self.0 += match unit {
            egui::MouseWheelUnit::Line => delta,
            egui::MouseWheelUnit::Point => delta / 40.0,
            egui::MouseWheelUnit::Page => delta * 10.0,
        };
        let whole = egui::vec2(self.0.x.trunc(), self.0.y.trunc());
        self.0 -= whole;
        (whole != egui::Vec2::ZERO).then_some((whole.x as i32, whole.y as i32))
    }
}

fn button_of(b: egui::PointerButton) -> Button {
    match b {
        egui::PointerButton::Primary => Button::Left,
        egui::PointerButton::Secondary => Button::Right,
        egui::PointerButton::Middle => Button::Middle,
        egui::PointerButton::Extra1 => Button::Back,
        egui::PointerButton::Extra2 => Button::Forward,
    }
}

fn modifiers_of(m: &egui::Modifiers) -> Modifiers {
    Modifiers { alt: m.alt, ctrl: m.ctrl, shift: m.shift }
}

pub fn waiting(ui: &mut egui::Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
            ui.add(egui::Spinner::new().size(28.0));
            ui.add_space(10.0);
            ui.label(RichText::new(text).size(15.0));
        });
    });
}

pub struct View {
    pub texture: Option<egui::TextureHandle>,
    /// Größe des letzten Bildes in Bildpunkten
    pub size: egui::Vec2,
    pub zoom: Zoom,
    /// Mauszeiger der Gegenstelle und seine Spitze
    pub cursor: Option<(egui::TextureHandle, egui::Vec2)>,
    /// Der Zeiger steckt schon im Bild
    pub embedded: bool,
    /// Die Gegenstelle blendet den Zeiger aus
    pub hidden: bool,
    /// Zeiger war im letzten Bild über der Fernanzeige
    pub over: bool,
    /// Tasten sollen an die Gegenstelle gehen
    pub typing: bool,
    /// Tasten nur, solange der Zeiger über dem Bild steht
    keys_follow_pointer: bool,
    /// an die Gegenstelle gemeldete gedrückte Maustasten
    held: Vec<Button>,
    wheel: Wheel,
    pub fullscreen: bool,
    /// Vollbild: die Leiste ist bis dahin eingeblendet, danach nur der Griff am oberen Rand
    pub bar_until: Instant,
}

impl View {
    pub fn new(keys_follow_pointer: bool) -> Self {
        View {
            texture: None,
            size: egui::Vec2::ZERO,
            zoom: Zoom::Fit,
            cursor: None,
            embedded: false,
            hidden: false,
            over: false,
            typing: false,
            keys_follow_pointer,
            held: Vec::new(),
            wheel: Wheel::default(),
            fullscreen: false,
            bar_until: Instant::now(),
        }
    }

    /// Vorher [`Self::leave`] aufrufen
    pub fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        self.bar_until = Instant::now() + BAR_FIRST;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    /// Vollbild: die Leiste liegt über dem Bild und verschwindet nach kurzer Zeit. Zurück holt sie ein Klick auf den Griff in der
    /// Mitte des oberen Rands – nicht schon der Zeiger am Rand, denn dort liegen bei der Gegenstelle Titelzeilen und Reiter.
    /// `stay`: gerade läuft keine Sitzung, die Leiste bleibt stehen.
    pub fn floating_bar(&mut self, ctx: &egui::Context, p: &'static Palette, stay: bool, content: impl FnOnce(&mut Self, &mut egui::Ui)) {
        let screen = ctx.content_rect();
        let now = Instant::now();
        if egui::Popup::is_any_open(ctx) {
            self.bar_until = self.bar_until.max(now + BAR_AFTER);
        }
        if stay || now < self.bar_until {
            let width = (screen.width() - 32.0).min(1000.0);
            let bar = egui::Area::new(egui::Id::unique("vollbild-leiste"))
                .order(egui::Order::Middle)
                .fixed_pos(egui::pos2(screen.center().x - width / 2.0, screen.top()))
                .show(ctx, |ui| {
                    let round = egui::CornerRadius { sw: 10, se: 10, ..Default::default() };
                    egui::Frame::new().fill(p.surface).stroke(egui::Stroke::new(1.0, p.border_strong)).corner_radius(round).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        content(self, ui);
                    });
                });
            if ctx.input(|i| i.pointer.latest_pos()).is_some_and(|at| bar.response.rect.expand(8.0).contains(at)) {
                self.bar_until = self.bar_until.max(now + BAR_AFTER);
            }
            ctx.request_repaint_after(self.bar_until.saturating_duration_since(now).max(Duration::from_millis(20)));
            return;
        }
        egui::Area::new(egui::Id::unique("vollbild-griff"))
            .order(egui::Order::Middle)
            // beim Ziehen über den Griff hinweg gehört der Zeiger weiter der Gegenstelle
            .interactable(self.held.is_empty())
            .fixed_pos(egui::pos2(screen.center().x - 32.0, screen.top()))
            .show(ctx, |ui| {
                let (rect, r) = ui.allocate_exact_size(egui::vec2(64.0, 14.0), if self.held.is_empty() { egui::Sense::click() } else { egui::Sense::empty() });
                let round = egui::CornerRadius { sw: 7, se: 7, ..Default::default() };
                ui.painter().rect(rect, round, p.surface.gamma_multiply(if r.hovered() { 1.0 } else { 0.75 }), egui::Stroke::new(1.0, p.border_strong), egui::StrokeKind::Inside);
                let c = rect.center();
                ui.painter().line(vec![c + egui::vec2(-6.0, -2.0), c + egui::vec2(0.0, 2.5), c + egui::vec2(6.0, -2.0)], egui::Stroke::new(1.8, p.text));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Leiste zeigen"));
                if r.on_hover_text("Leiste zeigen").aid("btnShowBar").clicked() {
                    self.bar_until = now + BAR_AFTER;
                    ctx.request_repaint();
                }
            });
    }

    /// Bild und Eingabe
    pub fn screen(&mut self, ui: &mut egui::Ui, remote: &mut dyn Remote, display: Rect, may_control: bool) {
        let ctx = ui.ctx().clone();
        let Some(texture) = self.texture.as_ref().map(|t| t.id()) else {
            self.leave(remote);
            return;
        };
        let ppp = ctx.pixels_per_point();
        let size = shown_size(self.size, ui.available_size(), ppp, self.zoom);
        // feste Balken ohne Schatten an den Rändern: das Bild bleibt unverändert
        ui.spacing_mut().scroll = egui::style::ScrollStyle { fade: egui::style::ScrollFadeStyle { strength: 0.0, ..Default::default() }, ..egui::style::ScrollStyle::solid() };
        let area = egui::ScrollArea::both()
            .auto_shrink(false)
            // das Mausrad gehört der Gegenstelle, verschoben wird mit den Balken
            .scroll_source(egui::containers::scroll_area::ScrollSource { mouse_wheel: false, ..Default::default() })
            .show(ui, |ui| {
                let room = ui.available_size().max(size);
                let (outer, whole) = ui.allocate_exact_size(room, egui::Sense::hover());
                let at = outer.center() - size / 2.0;
                // auf ganze Bildpunkte legen, sonst wird 1:1 unscharf
                let at = egui::pos2((at.x * ppp).round() / ppp, (at.y * ppp).round() / ppp);
                let image = egui::Rect::from_min_size(at, size);
                let r = ui.interact(image, egui::Id::unique("fernbild"), egui::Sense::click_and_drag());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Bildschirm der Gegenstelle"));
                ui.painter().image(texture, image, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                (image, r.contains_pointer(), whole.contains_pointer())
            });
        let (image, inside, around) = area.inner;
        let visible = image.intersect(area.inner_rect);
        self.input(&ctx, remote, display, (image, visible), inside && may_control, around && may_control);
    }

    fn input(&mut self, ctx: &egui::Context, v: &mut dyn Remote, d: Rect, (image, visible): (egui::Rect, egui::Rect), inside: bool, around: bool) {
        // Unter X11 meldet sich das Fenster als nicht mehr vorn, sobald der Kern die Tastatur übernimmt. Dann gilt, was dessen Wächter sieht.
        let focused = ctx.input(|i| i.viewport().focused == Some(true)) || (cfg!(target_os = "linux") && v.has_keyboard());
        let over = inside && focused;
        self.over = over;
        // Der Tastaturhaken gilt für den ganzen Rechner: nur an, solange unser Fenster vorn ist. RustDesk verlangt zusätzlich den
        // Zeiger über dem Bild; RDP nur, dass er nicht auf unserer Leiste steht.
        let outside = ctx.input(|i| i.pointer.latest_pos()).is_none();
        self.typing = if self.keys_follow_pointer { over } else { focused && (around || outside) };
        v.keyboard(self.typing);
        let (events, latest) = ctx.input(|i| (i.events.clone(), i.pointer.latest_pos()));
        for e in &events {
            match e {
                egui::Event::PointerMoved(pos) if over && (visible.contains(*pos) || !self.held.is_empty()) => {
                    let (x, y) = to_remote(*pos, image, d);
                    v.mouse(Mouse::Move, x, y, Modifiers::default());
                }
                egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                    let b = button_of(*button);
                    let (x, y) = to_remote(*pos, image, d);
                    if *pressed && over && visible.contains(*pos) {
                        self.held.push(b);
                        v.mouse(Mouse::Down(b), x, y, modifiers_of(modifiers));
                    } else if !*pressed && self.held.contains(&b) {
                        self.held.retain(|h| *h != b);
                        v.mouse(Mouse::Up(b), x, y, modifiers_of(modifiers));
                    }
                }
                egui::Event::MouseWheel { unit, delta, modifiers, .. } if over => {
                    if let Some((dx, dy)) = self.wheel.add(*unit, *delta) {
                        v.mouse(Mouse::Wheel { dx, dy }, 0, 0, modifiers_of(modifiers));
                    }
                }
                _ => {}
            }
        }
        // Zeiger der Gegenstelle an unserer Stelle zeigen – ohne die Verzögerung der Leitung
        if over && self.hidden && latest.is_some_and(|p| visible.contains(p)) {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else if over && !self.embedded {
            if let (Some((t, hot)), Some(pos)) = (&self.cursor, latest.filter(|p| visible.contains(*p))) {
                ctx.set_cursor_icon(egui::CursorIcon::None);
                let ppp = ctx.pixels_per_point();
                let rect = egui::Rect::from_min_size(pos - *hot / ppp, t.size_vec2() / ppp);
                let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("fernzeiger"));
                ctx.layer_painter(layer).with_clip_rect(visible).image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
    }

    /// Eingabe loslassen: Tastatur zurück an diesen Rechner, gehaltene Maustasten bei der Gegenstelle lösen
    pub fn leave(&mut self, remote: &mut dyn Remote) {
        (self.over, self.typing) = (false, false);
        remote.keyboard(false);
        for b in self.held.drain(..) {
            remote.mouse(Mouse::Up(b), 0, 0, Modifiers::default());
        }
    }
}

/// Zeichen als Tastendrücke; „^“ = Enter, „~x“ = Strg+x. Unter Linux übernimmt das xdotool, nur auf einem eigenen Testbildschirm
/// mit deutscher Belegung.
#[cfg(all(test, target_os = "linux"))]
pub fn type_text(text: &str) {
    let tool = |args: &[&str]| assert!(std::process::Command::new("xdotool").args(args).status().unwrap().success());
    let mut rest = text;
    while !rest.is_empty() {
        let plain = rest.find(['^', '~', '@', '€', '|']).unwrap_or(rest.len());
        if plain > 0 {
            tool(&["type", "--delay", "20", "--", &rest[..plain]]);
            rest = &rest[plain..];
        } else if let Some(more) = rest.strip_prefix('^') {
            tool(&["key", "Return"]);
            rest = more;
        } else if let Some((c, code)) = [('@', "24"), ('€', "26"), ('|', "94")].into_iter().find(|(c, _)| rest.starts_with(*c)) {
            // xdotool nähme eine AltGr-Taste, die es auf keiner Tastatur gibt; hier die echten Tasten
            tool(&["keydown", "108", "key", code, "keyup", "108"]);
            rest = &rest[c.len_utf8()..];
        } else {
            let c = rest[1..].chars().next().unwrap();
            tool(&["key", &format!("ctrl+{c}")]);
            rest = &rest[1 + c.len_utf8()..];
        }
    }
}

/// Zeichen als Tastendrücke; „^“ = Enter, „~x“ = Strg+x
#[cfg(all(test, windows))]
pub fn type_text(text: &str) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let press = |vk: u16, up: bool| unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        if pid != std::process::id() && !up {
            return;
        }
        // wie eine echte Tastatur: AltGr ist die erweiterte Alt-Taste
        let extended = if vk == VK_RMENU { KEYEVENTF_EXTENDEDKEY } else { 0 };
        let ki = KEYBDINPUT { wVk: vk, wScan: MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 } | extended, time: 0, dwExtraInfo: 0 };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        SendInput(1, &input, size_of::<INPUT>() as i32);
        std::thread::sleep(Duration::from_millis(12));
    };
    let mut ctrl = false;
    for c in text.chars() {
        if c == '~' {
            ctrl = true;
            continue;
        }
        let code = if c == '^' { VK_RETURN as i16 } else { unsafe { VkKeyScanW(c as u16) } };
        let (vk, shift, altgr) = ((code & 0xff) as u16, code & 0x100 != 0, code & 0x600 == 0x600);
        let mods: Vec<u16> = [(shift, VK_SHIFT), (altgr, VK_RMENU), (std::mem::take(&mut ctrl), VK_CONTROL)].into_iter().filter(|m| m.0).map(|m| m.1).collect();
        mods.iter().for_each(|m| press(*m, false));
        press(vk, false);
        press(vk, true);
        mods.iter().rev().for_each(|m| press(*m, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_size() {
        let v = egui::vec2;
        // 150 % Skalierung: 1920 Bildpunkte sind 1280 Punkte breit
        assert_eq!(shown_size(v(1920.0, 1080.0), v(5000.0, 5000.0), 1.5, Zoom::Percent(100)), v(1280.0, 720.0));
        assert_eq!(shown_size(v(1920.0, 1080.0), v(640.0, 5000.0), 1.5, Zoom::Fit), v(640.0, 360.0));
        // kleiner Bildschirm wird nicht aufgeblasen
        assert_eq!(shown_size(v(800.0, 600.0), v(1600.0, 1200.0), 1.0, Zoom::Fit), v(800.0, 600.0));
        assert_eq!(shown_size(v(1920.0, 1080.0), v(640.0, 100.0), 1.0, Zoom::Percent(100)), v(1920.0, 1080.0));
        assert_eq!(shown_size(v(1920.0, 1080.0), v(640.0, 100.0), 1.5, Zoom::Percent(150)), v(1920.0, 1080.0));
        assert_eq!(shown_size(v(1920.0, 1080.0), v(640.0, 100.0), 1.0, Zoom::Percent(50)), v(960.0, 540.0));
    }

    #[test]
    fn pointer_is_mapped() {
        let image = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(640.0, 400.0));
        let d = Rect { x: 1920, y: -100, w: 1280, h: 800 };
        assert_eq!(to_remote(egui::pos2(100.0, 50.0), image, d), (1920, -100));
        assert_eq!(to_remote(egui::pos2(420.0, 250.0), image, d), (1920 + 640, 300));
        // außerhalb (Ziehen): am Rand bleiben
        assert_eq!(to_remote(egui::pos2(0.0, 9999.0), image, d), (1920, 699));
        assert_eq!(to_remote(egui::pos2(9999.0, 0.0), image, d), (1920 + 1279, -100));
    }

    #[test]
    fn wheel_collects_fractions() {
        let mut w = Wheel::default();
        assert_eq!(w.add(egui::MouseWheelUnit::Line, egui::vec2(0.0, -1.0)), Some((0, -1)));
        assert_eq!(w.add(egui::MouseWheelUnit::Point, egui::vec2(0.0, 20.0)), None);
        assert_eq!(w.add(egui::MouseWheelUnit::Point, egui::vec2(0.0, 20.0)), Some((0, 1)));
    }
}
