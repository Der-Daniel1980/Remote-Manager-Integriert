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
/// Was über die gemeinsame Zwischenablage geht (kern/patches/05)
pub mod ablage {
    use crate::clipboard::ClipboardSide;
    use arboard::{ClipboardData, ClipboardFormat as Format};
    use base::message_proto::{Clipboard, ClipboardFormat};

    use std::sync::atomic::{AtomicBool, Ordering};

    static OFF: AtomicBool = AtomicBool::new(false);
    /// Für den Rest dieses Prozesses weder lesen noch schreiben noch mithören (Sitzungen im Hintergrund, kern/patches/06). Die Einstellung
    /// des Geräts bleibt, wie sie ist.
    pub fn off() {
        OFF.store(true, Ordering::SeqCst);
    }
    pub fn is_off() -> bool {
        OFF.load(Ordering::SeqCst)
    }

    const OWNER: &str = "dyn.com.rustdesk.owner";
    const EXCEL: &str = "XML Spreadsheet";
    /// Beim Freigeben dieses PCs: nur Text
    pub const HOST_FORMATS: &[Format] = &[Format::Text, Format::Special(OWNER)];
    /// So kennzeichnen Passwortverwaltungen – auch unser Hauptfenster –, was nicht in Verläufe und fremde Programme soll.
    /// Der Text steht nur dabei, damit die Abfrage gelingt: Manche Programme beantworten jede Frage nach einem Format mit ihrem Text, und
    /// eine Abfrage, bei der alle Formate scheitern, gilt als Fehler.
    #[cfg(windows)]
    pub const SECRET: &[Format] = &[Format::Text, Format::Special("ExcludeClipboardContentFromMonitorProcessing"), Format::Special("CanIncludeInClipboardHistory")];
    #[cfg(not(windows))]
    pub const SECRET: &[Format] = &[Format::Text, Format::Special("x-kde-passwordManagerHint")];

    /// `found`: was von [`SECRET`] in der Zwischenablage liegt
    pub fn secret(found: &[ClipboardData]) -> bool {
        found.iter().any(|c| match c {
            ClipboardData::Special((name, _)) if name.starts_with("Exclude") => true,
            // 0 = nein; mit 1 steht dort eine ausdrückliche Erlaubnis
            ClipboardData::Special((name, data)) if name.starts_with("CanInclude") => data.iter().all(|b| *b == 0),
            ClipboardData::Special((_, data)) => data.starts_with(b"secret"),
            _ => false,
        })
    }

    /// Darf das, was die Gegenseite schickt, in unsere Zwischenablage? Den Namen besonderer Formate bestimmt sie frei – damit ließen sich
    /// sonst auch Dateien unterschieben.
    pub fn acceptable(c: &Clipboard, side: ClipboardSide) -> bool {
        match c.format.enum_value() {
            Ok(ClipboardFormat::Text) => true,
            Ok(ClipboardFormat::Special) => side == ClipboardSide::Client && c.special_name == EXCEL,
            Ok(_) => side == ClipboardSide::Client,
            Err(_) => false,
        }
    }
}

/// Wartet auf die Entscheidung über einen anderen Geräteschlüssel als bisher (`Viewer::accept_key`)
pub async fn key_confirmed(receiver: &mut hbb_common::tokio::sync::mpsc::UnboundedReceiver<crate::client::Data>) -> bool {
    use crate::client::Data;
    while let Some(data) = receiver.recv().await {
        match data {
            Data::ContinueInsecureConnection => return true,
            Data::RejectInsecureConnection | Data::Close => return false,
            _ => {}
        }
    }
    false
}
