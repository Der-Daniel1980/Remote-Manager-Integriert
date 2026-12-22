//! Schnittstelle von libs/clipboard aus RustDesk ohne Funktion: Dateien über die Zwischenablage gibt es noch nicht.
//! Der Aufbau von `ClipboardFile` ist der des Originals, weil er so über das Netz geht.
use hbb_common::{
    tokio::sync::{
        mpsc::{unbounded_channel, UnboundedReceiver},
        Mutex as TokioMutex,
    },
    ResultType,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "t", content = "c")]
pub enum ClipboardFile {
    NotifyCallback { r#type: String, title: String, text: String },
    MonitorReady,
    FormatList { format_list: Vec<(i32, String)> },
    FormatListResponse { msg_flags: i32 },
    FormatDataRequest { requested_format_id: i32 },
    FormatDataResponse { msg_flags: i32, format_data: Vec<u8> },
    FileContentsRequest {
        stream_id: i32,
        list_index: i32,
        dw_flags: i32,
        n_position_low: i32,
        n_position_high: i32,
        cb_requested: i32,
        have_clip_data_id: bool,
        clip_data_id: i32,
    },
    FileContentsResponse { msg_flags: i32, stream_id: i32, requested_data: Vec<u8> },
    TryEmpty,
    Files { files: Vec<(String, u64)> },
}

impl ClipboardFile {
    pub fn is_stopping_allowed(&self) -> bool {
        matches!(self, Self::MonitorReady | Self::FormatList { .. } | Self::FormatDataRequest { .. })
    }
    pub fn is_beginning_message(&self) -> bool {
        matches!(self, Self::MonitorReady | Self::FormatList { .. })
    }
}

pub trait CliprdrServiceContext: Send + Sync {
    fn empty_clipboard(&mut self, conn_id: i32) -> ResultType<bool>;
    fn server_clip_file(&mut self, conn_id: i32, msg: ClipboardFile) -> ResultType<()>;
}

/// Nie eingeschaltet: `proc` ruft die übergebene Funktion nicht auf.
pub struct ContextSend;
impl ContextSend {
    pub fn is_enabled() -> bool {
        false
    }
    pub fn set_is_stopped() {}
    pub fn make_sure_enabled() -> ResultType<()> {
        Ok(())
    }
    pub fn enable(_enabled: bool) {}
    pub fn proc<F: FnOnce(&mut Box<dyn CliprdrServiceContext>) -> ResultType<()>>(_f: F) -> ResultType<()> {
        Ok(())
    }
}

pub fn get_client_conn_id(_peer_id: &str) -> Option<i32> {
    None
}
pub fn get_rx_cliprdr_client(_peer_id: &str) -> (i32, Arc<TokioMutex<UnboundedReceiver<ClipboardFile>>>) {
    // Der Sender bleibt am Leben, sonst meldete der Empfänger sofort „geschlossen“ und die Schleife des Kerns liefe heiß
    let (tx, rx) = unbounded_channel();
    std::mem::forget(tx);
    (0, Arc::new(TokioMutex::new(rx)))
}
pub fn remove_channel_by_conn_id(_conn_id: i32) {}
