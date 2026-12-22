//! Linux-Teil. Das Sitzungsfenster läuft immer über X11, unter Wayland also über XWayland (docs/KERN.md §3): Nur dort kann der Kern
//! die Tastatur übernehmen. Deshalb gilt hier alles als X11.
use hbb_common::{bail, ResultType};

pub use super::{get_active_username, is_root};

pub const PA_SAMPLE_RATE: u32 = 48000;
pub const DISPLAY_SERVER_X11: &str = "x11";
pub const DISPLAY_SERVER_WAYLAND: &str = "wayland";

/// Terminal: fest gesperrt
pub mod terminal {
    pub async fn is_allowed() -> hbb_common::ResultType<bool> {
        Ok(false)
    }
}
/// Ersatz für die Bibliothek evdev: Die Quellen brauchen daraus nur die Nummer einer Taste.
pub mod evdev {
    pub struct Key(u16);
    impl Key {
        pub const KEY_INSERT: Key = Key(110);
        pub const fn code(&self) -> u16 {
            self.0
        }
    }
}
pub fn get_display_server() -> String {
    DISPLAY_SERVER_X11.into()
}
pub fn drm_capture_enabled() -> bool {
    false
}
pub fn is_login_screen_wayland() -> bool {
    false
}
pub fn is_login_screen_wayland_cached() -> bool {
    false
}
pub fn run_as_user<I, K, V>(_arg: Vec<&str>, _user: Option<(String, String)>, _envs: I) -> ResultType<Option<std::process::Child>>
where
    I: IntoIterator<Item = (K, V)>,
{
    bail!("nicht enthalten")
}

pub fn is_x11() -> bool {
    true
}
pub fn current_is_wayland() -> bool {
    false
}
/// Aufnahmegerät: diese Seite nimmt keinen Ton auf
pub fn get_default_pa_source() -> Option<(String, String)> {
    None
}
/// Nur für Tastenkürzel des Kerns, die hier niemand einrichtet
pub fn right_alt_is_level3_shift() -> ResultType<bool> {
    Ok(true)
}

/// Ersatz für `libpulse-simple-binding` und `libpulse-binding`: Ton gibt es noch nicht, die Quellen sollen aber übersetzbar bleiben,
/// ohne dass PulseAudio zum Bauen oder Starten nötig ist.
pub mod ton {
    pub mod sample {
        pub enum Format {
            F32le,
        }
        pub struct Spec {
            pub format: Format,
            pub channels: u8,
            pub rate: u32,
        }
        impl Spec {
            pub fn is_valid(&self) -> bool {
                false
            }
        }
    }
    pub mod stream {
        pub enum Direction {
            Playback,
        }
    }
    pub struct Simple(std::convert::Infallible);
    impl Simple {
        #[allow(clippy::too_many_arguments)]
        pub fn new(_: Option<&str>, _: &str, _: stream::Direction, _: Option<&str>, _: &str, _: &sample::Spec, _: Option<()>, _: Option<()>) -> hbb_common::ResultType<Self> {
            hbb_common::bail!("Ton ist nicht enthalten")
        }
        pub fn write(&self, _data: &[u8]) -> hbb_common::ResultType<()> {
            match self.0 {}
        }
    }
}
