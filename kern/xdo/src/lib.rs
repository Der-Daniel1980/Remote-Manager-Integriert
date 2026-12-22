//! `xdo_get_input_state` (Umschalttasten, Feststell- und Num-Taste) geht ohne Zusatzpaket. Die Eingabefunktionen reicht es an libxdo weiter;
//! fehlt das, melden sie einen Fehler.
#![cfg(target_os = "linux")]
#![allow(non_camel_case_types, clippy::missing_safety_doc)]
use hbb_common::x11::xlib;
use std::ffi::{c_char, c_int, c_uint};

pub use xlib::Window;
pub type useconds_t = c_uint;
pub const CURRENTWINDOW: Window = 0;

/// Verbindung zum X-Server; der Name kommt aus der Schnittstelle
#[repr(C)]
pub struct xdo_t {
    display: *mut xlib::Display,
}

pub unsafe fn xdo_new(display: *const c_char) -> *mut xdo_t {
    let display = xlib::XOpenDisplay(display);
    if display.is_null() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(xdo_t { display }))
}

pub unsafe fn xdo_free(xdo: *mut xdo_t) {
    if !xdo.is_null() {
        xlib::XCloseDisplay(Box::from_raw(xdo).display);
    }
}

/// Bitmaske wie bei X11: 1 Umschalt, 2 Feststell, 4 Strg, 8 Alt, 16 Num, 64 Meta
pub unsafe fn xdo_get_input_state(xdo: *const xdo_t) -> c_uint {
    let display = (*xdo).display;
    let (mut root, mut child, mut n, mut mask) = (0, 0, [0; 4], 0);
    let [a, b, c, d] = &mut n;
    xlib::XQueryPointer(display, xlib::XDefaultRootWindow(display), &mut root, &mut child, a, b, c, d, &mut mask);
    mask
}

/// Eigene Verbindung von libxdo; der Aufbau ist dessen Sache
#[repr(C)]
struct Fremd([u8; 0]);

/// libxdo selbst, erst bei der ersten Eingabe geladen: Gebraucht wird es nur, wenn jemand diesen PC steuert.
struct Lib {
    lib: libloading::Library,
    xdo: *const Fremd,
}
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

fn lib() -> Option<&'static Lib> {
    static LIB: std::sync::OnceLock<Option<Lib>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let lib = ["libxdo.so.3", "libxdo.so.4", "libxdo.so"].iter().find_map(|n| libloading::Library::new(n).ok())?;
        let new = lib.get::<unsafe extern "C" fn(*const c_char) -> *const Fremd>(b"xdo_new\0").ok()?;
        let xdo = new(std::ptr::null());
        (!xdo.is_null()).then_some(Lib { lib, xdo })
    })
    .as_ref()
}

/// Kann dieser Rechner Eingaben annehmen (libxdo vorhanden)?
pub fn available() -> bool {
    lib().is_some()
}

macro_rules! weiter {
    ($($name:ident($($a:ident: $t:ty),*);)*) => { $(
        pub unsafe fn $name(_: *const xdo_t, $($a: $t),*) -> c_int {
            let Some(l) = lib() else { return 1 };
            match l.lib.get::<unsafe extern "C" fn(*const Fremd, $($t),*) -> c_int>(concat!(stringify!($name), "\0").as_bytes()) {
                Ok(f) => f(l.xdo, $($a),*),
                Err(_) => 1,
            }
        }
    )* };
}
weiter! {
    xdo_move_mouse(x: c_int, y: c_int, screen: c_int);
    xdo_move_mouse_relative(x: c_int, y: c_int);
    xdo_mouse_down(window: Window, button: c_int);
    xdo_mouse_up(window: Window, button: c_int);
    xdo_click_window(window: Window, button: c_int);
    xdo_enter_text_window(window: Window, text: *const c_char, delay: useconds_t);
    xdo_send_keysequence_window(window: Window, keys: *const c_char, delay: useconds_t);
    xdo_send_keysequence_window_down(window: Window, keys: *const c_char, delay: useconds_t);
    xdo_send_keysequence_window_up(window: Window, keys: *const c_char, delay: useconds_t);
}
