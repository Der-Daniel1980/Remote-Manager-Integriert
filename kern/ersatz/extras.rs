//! Kleine Lücken der annehmenden Seite: Teile von RustDesk, die dort angesprochen werden, hier aber nichts tun.

/// Gerätesuche im eigenen Netz
pub mod lan {
    pub fn start_listening() -> hbb_common::ResultType<()> {
        Ok(())
    }
}
/// Selbstaktualisierung
pub mod updater {
    pub fn start_auto_update() {}
}
/// Zeiger der Gegenseite auf diesen Bildschirm malen
pub mod whiteboard {
    #[derive(Debug, Clone)]
    pub enum CustomEvent {
        Cursor(Cursor),
        Clear,
        Exit,
    }
    #[derive(Debug, Clone)]
    pub struct Cursor {
        pub x: f32,
        pub y: f32,
        pub argb: u32,
        pub btns: i32,
        pub text: String,
    }
    pub fn get_key_cursor(conn: i32) -> String {
        conn.to_string()
    }
    pub fn register_whiteboard(_k: String) {}
    pub fn unregister_whiteboard(_k: String) {}
    pub fn update_whiteboard(_k: String, _e: CustomEvent) {}
    pub fn is_supported() -> bool {
        false
    }
}
pub mod ui_cm_interface {
    pub fn check_file_count_limit(_count: usize) -> Result<(), String> {
        Err("Dateiübertragung ist nicht enthalten".into())
    }
}
/// Künstliche Bildschirme (Treiber)
#[cfg(windows)]
pub mod virtual_display_manager {
    use hbb_common::{bail, ResultType};
    pub fn is_amyuni_idd() -> bool {
        false
    }
    pub fn is_virtual_display_supported() -> bool {
        false
    }
    pub fn get_platform_additions() -> serde_json::Map<String, serde_json::Value> {
        Default::default()
    }
    pub fn plug_in_headless() -> ResultType<()> {
        bail!("nicht enthalten")
    }
    pub fn plug_in_monitor(_index: u32, _modes: Vec<()>) -> ResultType<()> {
        bail!("nicht enthalten")
    }
    pub fn plug_out_monitor(_index: i32, _all: bool, _one: bool) -> ResultType<()> {
        bail!("nicht enthalten")
    }
    pub fn reset_all() -> ResultType<()> {
        Ok(())
    }
    pub mod rustdesk_idd {
        pub fn is_virtual_display(_name: &str) -> bool {
            false
        }
        pub fn change_resolution_if_is_virtual_display(_name: &str, _w: u32, _h: u32) -> Option<bool> {
            None
        }
    }
    pub mod amyuni_idd {
        pub fn is_my_display(_name: &str) -> bool {
            false
        }
    }
}
