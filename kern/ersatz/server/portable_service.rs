//! Ersatz für `portable_service.rs`: Im Original läuft daneben ein Hilfsprozess mit Systemrechten, der auch Administrator-Abfragen
//! bedienen kann. Den gibt es hier nicht; alles geht direkt an die eigenen Funktionen.
pub mod client {
    use crate::input_service;
    use base::message_proto::{KeyEvent, MouseEvent, PointerDeviceEvent};
    use hbb_common::{bail, ResultType};
    use scrap::{Capturer, TraitCapturer};

    pub enum StartPara {
        Direct,
        Logon(String, String),
    }
    pub(crate) fn start_portable_service(_para: StartPara) -> ResultType<()> {
        bail!("Administratorrechte sind auf dieser Seite nicht vorgesehen")
    }
    pub fn running() -> bool {
        false
    }
    pub fn create_capturer(_current: usize, display: scrap::Display, _running: bool) -> ResultType<Box<dyn TraitCapturer>> {
        Ok(Box::new(Capturer::new(display)?))
    }
    pub fn handle_mouse(evt: &MouseEvent, conn: i32, username: String, argb: u32, simulate: bool, show_cursor: bool) {
        input_service::handle_mouse_(evt, conn, username, argb, simulate, show_cursor);
    }
    pub fn handle_pointer(evt: &PointerDeviceEvent, conn: i32) {
        input_service::handle_pointer_(evt, conn);
    }
    pub fn handle_key(evt: &KeyEvent) {
        input_service::handle_key_(evt);
    }
}
