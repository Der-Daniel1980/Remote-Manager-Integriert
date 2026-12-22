//! Bildkodierung und Bildschirmaufnahme (Windows, X11) aus RustDesk (libs/scrap). Kamera und Aufnahme unter Wayland fehlen.
#[macro_use]
extern crate cfg_if;
#[cfg(dxgi)]
extern crate winapi;
pub use common::*;
pub use hbb_common::libc;

#[path = "../../rustdesk/libs/scrap/src/common/mod.rs"]
mod common;

#[cfg(dxgi)]
#[path = "../../rustdesk/libs/scrap/src/dxgi/mod.rs"]
pub mod dxgi;

#[cfg(x11)]
#[path = "../../rustdesk/libs/scrap/src/x11/mod.rs"]
pub mod x11;

/// Aufgenommen wird nur über X11
#[cfg(x11)]
pub fn is_x11() -> bool {
    true
}

/// Ersatz für `wayland/`: nur die Namen, die die Quellen ansprechen. Es gibt nie einen Bildschirm zum Aufnehmen.
#[cfg(x11)]
pub mod wayland {
    pub mod capturable {
        pub enum PixelProvider<'a> {
            RGB(usize, usize, &'a [u8]),
            RGB0(usize, usize, &'a [u8]),
            BGR0(usize, usize, &'a [u8]),
            NONE,
        }
        pub trait Recorder {
            fn capture(&mut self, timeout_ms: u64) -> Result<PixelProvider<'_>, String>;
        }
    }
    pub mod pipewire {
        #[derive(Clone, Copy)]
        pub struct PwStreamInfo;
        impl PwStreamInfo {
            pub fn get_size(&self) -> (usize, usize) {
                (0, 0)
            }
        }
        pub struct RdpSessionInfo {
            pub conn: (),
            pub session: (),
            pub streams: Vec<PwStreamInfo>,
            pub resolution: std::sync::Mutex<Option<(usize, usize)>>,
        }
        lazy_static::lazy_static! {
            pub static ref RDP_SESSION_INFO: std::sync::Mutex<Option<RdpSessionInfo>> = Default::default();
        }
        pub struct PipeWireCapturable {
            pub physical_size: (usize, usize),
            pub logical_size: (usize, usize),
            pub position: (i32, i32),
            pub primary: bool,
        }
        impl PipeWireCapturable {
            pub fn recorder(&self, _cursor: bool) -> Result<Box<dyn super::capturable::Recorder>, String> {
                Err("Wayland ist nicht enthalten".into())
            }
        }
        pub fn get_capturables() -> Result<Vec<PipeWireCapturable>, String> {
            Err("Wayland ist nicht enthalten".into())
        }
    }
    pub mod display {
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct DisplayRect {
            pub name: String,
            pub x: i32,
            pub y: i32,
            pub w: i32,
            pub h: i32,
            pub transform: i32,
        }
        #[derive(Default)]
        pub struct Displays {
            pub primary: usize,
            pub displays: Vec<DisplayRect>,
        }
        pub fn get_displays() -> std::sync::Arc<Displays> {
            Default::default()
        }
        pub fn remap_to_live_layout(x: i32, y: i32, _baseline: &[DisplayRect], _live: &[DisplayRect]) -> (i32, i32) {
            (x, y)
        }
        pub fn get_layout_for_uinput_live() -> Option<((i32, i32, i32, i32), Vec<DisplayRect>)> {
            None
        }
        pub fn clear_wayland_displays_cache() {}
    }
}
