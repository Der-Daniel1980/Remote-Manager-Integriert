//! Nur der HTTP-Zugang; Anmeldung, Abgleich und Aufzeichnung beim API-Server sind nicht enthalten
#[path = "../rustdesk/src/hbbs_http/http_client.rs"]
mod http_client;
pub use http_client::*;

/// Meldungen an den API-Server (Rechnerdaten, Befehle von dort): gibt es nicht
pub mod sync {
    use hbb_common::tokio::sync::broadcast;
    lazy_static::lazy_static! {
        static ref SIGNAL: broadcast::Sender<Vec<i32>> = broadcast::channel(1).0;
    }
    pub fn start() {}
    pub fn is_pro() -> bool {
        false
    }
    pub fn signal_receiver() -> broadcast::Receiver<Vec<i32>> {
        SIGNAL.subscribe()
    }
}
/// Aufzeichnungen hochladen: gibt es nicht
pub mod record_upload {
    pub fn is_enable() -> bool {
        false
    }
    pub fn run(_rx: std::sync::mpsc::Receiver<scrap::record::RecordState>) {}
}
