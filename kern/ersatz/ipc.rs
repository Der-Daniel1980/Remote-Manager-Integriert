//! Ersatz für `ipc.rs`. Im Original spricht RustDesk hierüber mit seinem Dienst und seinen anderen Fenstern. Hier gibt es keine: Jede
//! Abfrage wird aus der eigenen Konfiguration beantwortet, und es wird nie eine Verbindung zu einem anderen Prozess aufgebaut.
//! Die annehmende Seite meldet ihre Verbindungen über den Namen „_cm“; das bleibt im Prozess und landet in `host.rs`.
use crate::privacy_mode::PrivacyModeState;
use crate::trusted_devices::authority;
use bytes::{Bytes, BytesMut};
pub use clipboard::ClipboardFile;
use hbb_common::{
    bail,
    config::{Config, Config2},
    timeout,
    tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender},
    ResultType,
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum SwitchSidesUuidAction {
    Check,
    Consume,
}

// Aufbau wie in src/ipc.rs von RustDesk
#[derive(Debug, Clone)]
pub enum FS {
    ReadEmptyDirs {
        dir: String,
        include_hidden: bool,
    },
    ReadDir {
        dir: String,
        include_hidden: bool,
    },
    RemoveDir {
        path: String,
        id: i32,
        recursive: bool,
    },
    RemoveFile {
        path: String,
        id: i32,
        file_num: i32,
    },
    CreateDir {
        path: String,
        id: i32,
    },
    NewWrite {
        path: String,
        id: i32,
        file_num: i32,
        files: Vec<(String, u64)>,
        overwrite_detection: bool,
        total_size: u64,
        conn_id: i32,
    },
    CancelWrite {
        id: i32,
    },
    WriteBlock {
        id: i32,
        file_num: i32,
        data: Bytes,
        compressed: bool,
    },
    WriteDone {
        id: i32,
        file_num: i32,
    },
    WriteError {
        id: i32,
        file_num: i32,
        err: String,
    },
    WriteOffset {
        id: i32,
        file_num: i32,
        offset_blk: u32,
    },
    CheckDigest {
        id: i32,
        file_num: i32,
        file_size: u64,
        last_modified: u64,
        is_upload: bool,
        is_resume: bool,
    },
    SendConfirm(Vec<u8>),
    Rename {
        id: i32,
        path: String,
        new_name: String,
    },
    // CM-side file reading operations (Windows only)
    // These enable Connection Manager to read files and stream them back to Connection
    ReadFile {
        path: String,
        id: i32,
        file_num: i32,
        include_hidden: bool,
        conn_id: i32,
        overwrite_detection: bool,
    },
    CancelRead {
        id: i32,
        conn_id: i32,
    },
    SendConfirmForRead {
        id: i32,
        file_num: i32,
        skip: bool,
        offset_blk: u32,
        conn_id: i32,
    },
    ReadAllFiles {
        path: String,
        id: i32,
        include_hidden: bool,
        conn_id: i32,
    },
}

#[derive(Debug, Clone)]
pub enum DataPortableService {
    RequestStart,
    CmShowElevation(bool),
}

#[derive(Debug, Clone)]
pub struct ClipboardNonFile {
    pub compress: bool,
    pub content: Bytes,
    pub content_len: usize,
    pub next_raw: bool,
    pub width: i32,
    pub height: i32,
    pub format: i32,
    pub special_name: String,
}

/// Auswahl aus `Data` in src/ipc.rs: nur, was die übernommenen Quellen ansprechen
#[derive(Debug, Clone)]
pub enum Data {
    Login {
        id: i32,
        is_file_transfer: bool,
        is_view_camera: bool,
        is_terminal: bool,
        peer_id: String,
        name: String,
        avatar: String,
        authorized: bool,
        port_forward: String,
        keyboard: bool,
        clipboard: bool,
        audio: bool,
        file: bool,
        file_transfer_enabled: bool,
        restart: bool,
        recording: bool,
        block_input: bool,
        privacy_mode: bool,
        from_switch: bool,
    },
    ChatMessage { text: String },
    SwitchPermission { name: String, enabled: bool },
    ClickTime(i64),
    Authorize,
    Close,
    SAS,
    Config((String, Option<String>)),
    RawMessage(Vec<u8>),
    FS(FS),
    Test,
    SyncConfig(Option<Box<(Config, Config2)>>),
    ClipboardFile(ClipboardFile),
    ClipboardFileEnabled(bool),
    ClipboardNonFile(Option<(String, Vec<ClipboardNonFile>)>),
    PrivacyModeState((i32, PrivacyModeState, String)),
    Disconnected,
    DataPortableService(DataPortableService),
    SwitchSidesRequest(String),
    SwitchSidesUuid(String, String, SwitchSidesUuidAction, Option<bool>),
    SwitchSidesBack,
    UrlLink(String),
    VoiceCallIncoming,
    StartVoiceCall,
    VoiceCallResponse(bool),
    CloseVoiceCall(String),
    SyncWinCpuUsage(Option<f64>),
    FileTransferLog((String, String)),
    CmErr(String),
    ReadJobInitResult { id: i32, file_num: i32, include_hidden: bool, conn_id: i32, result: Result<Vec<u8>, String> },
    FileBlockFromCM { id: i32, file_num: i32, data: Bytes, compressed: bool, conn_id: i32 },
    FileReadDone { id: i32, file_num: i32, conn_id: i32 },
    FileReadError { id: i32, file_num: i32, err: String, conn_id: i32 },
    FileDigestFromCM { id: i32, file_num: i32, last_modified: u64, file_size: u64, is_resume: bool, conn_id: i32 },
    AllFilesResult { id: i32, conn_id: i32, path: String, result: Result<Vec<u8>, String> },
    TrustedDeviceManagement(Box<authority::Request>),
    TrustedDeviceResponse(Result<authority::Response, String>),
    SecurityConfigError(String),
    CmWindowClosed,
}

/// Eine Verbindung innerhalb des Prozesses, mit denselben Funktionen wie im Original
#[derive(Debug)]
pub struct Verbindung {
    tx: UnboundedSender<Data>,
    rx: UnboundedReceiver<Data>,
}
pub type Connection = Verbindung;
/// Die Quellen nennen die Art der Verbindung als Typ; hier führt sie immer zur selben.
pub trait Art {
    type Verbindung;
}
pub type ConnectionTmpl<T> = <T as Art>::Verbindung;
#[cfg(windows)]
impl Art for crate::ConnectionClient {
    type Verbindung = Verbindung;
}

impl Verbindung {
    pub fn paar() -> (Self, Self) {
        let ((a, b), (c, d)) = (unbounded_channel(), unbounded_channel());
        (Self { tx: a, rx: d }, Self { tx: c, rx: b })
    }
    pub async fn send(&mut self, data: &Data) -> ResultType<()> {
        if self.tx.send(data.clone()).is_err() {
            bail!("Verbindung im Prozess ist zu")
        }
        Ok(())
    }
    pub async fn next(&mut self) -> ResultType<Option<Data>> {
        match self.rx.recv().await {
            Some(data) => Ok(Some(data)),
            None => bail!("Verbindung im Prozess ist zu"),
        }
    }
    pub async fn next_timeout(&mut self, ms: u64) -> ResultType<Option<Data>> {
        timeout(ms, self.next()).await?
    }
    pub async fn send_takeover_close(&mut self, _ms: u64) -> ResultType<()> {
        Ok(())
    }
    /// Rohdaten gibt es nur bei Dateien, und die sind nicht enthalten
    pub async fn send_raw(&mut self, _data: Bytes) -> ResultType<()> {
        bail!("nicht enthalten")
    }
    pub async fn next_raw(&mut self) -> ResultType<BytesMut> {
        bail!("nicht enthalten")
    }
}

pub async fn connect(_ms: u64, postfix: &str) -> ResultType<Verbindung> {
    if postfix == "_cm" {
        return crate::host::manager();
    }
    bail!("kein RustDesk-Dienst")
}
pub async fn connect_root_service(_ms: u64) -> ResultType<Verbindung> {
    bail!("kein RustDesk-Dienst")
}
pub fn connect_to_user_session(_session: Option<u32>) -> ResultType<()> {
    bail!("kein RustDesk-Dienst")
}
/// Zugang für andere Prozesse: gibt es nicht
pub struct Zugang;
pub async fn new_listener(_postfix: &str) -> ResultType<Zugang> {
    bail!("nicht enthalten")
}
pub async fn start_with_listener(_postfix: &str, _incoming: Zugang) {}
pub fn start(_postfix: &str) -> ResultType<()> {
    bail!("nicht enthalten")
}
pub struct CheckIfRestart;
impl CheckIfRestart {
    pub fn new() -> Self {
        Self
    }
}

/// Nur der eingetragene Server. Ohne Eintrag kommt eine leere Adresse zurück und nie der öffentliche RustDesk-Server.
pub async fn get_rendezvous_server(_ms: u64) -> (String, Vec<String>) {
    let server = Config::get_option("custom-rendezvous-server");
    if server.is_empty() {
        return (String::new(), Vec::new());
    }
    (Config::get_rendezvous_server(), vec![server])
}

pub async fn get_options_async() -> HashMap<String, String> {
    Config::get_options()
}
pub async fn get_nat_type(_ms: u64) -> i32 {
    Config::get_nat_type()
}
pub fn get_id() -> String {
    Config::get_id()
}
pub fn set_option(key: &str, value: &str) {
    Config::set_option(key.into(), value.into());
}
pub fn get_socks_ws() {}
pub fn test_rendezvous_server() -> ResultType<()> {
    Ok(())
}
pub fn send_url_scheme(_url: String) -> ResultType<()> {
    Ok(())
}
pub fn start_pa() {}
