//! Terminal: Teil der Schnittstelle in `viewer.rs`. Die Shell läuft am Gerät; hier gehen nur ihre Ausgaben und die Tasten durch.
use super::{lock, Phase, Screen, Viewer};
use base::message_proto::{terminal_response::Union, TerminalResponse};
use std::io::Read;
use std::sync::Arc;

/// Je Fenster eine Shell; die Nummer gilt nur innerhalb unserer Verbindung
const NUMBER: i32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Terminal {
    /// Die Shell läuft
    Opened,
    Output(Vec<u8>),
    /// Die Shell wurde beendet
    Closed { exit_code: i32 },
    Error(String),
}

/// RustDesk schickt Ausgaben in kleinen Stücken, nach einer Pause höchstens 1 MB. Mehr wäre ein Versuch, das Fenster zu beschäftigen
const MAX_OUTPUT: usize = 4 * 1024 * 1024;

fn output(data: &[u8], compressed: bool) -> Vec<u8> {
    if !compressed {
        return data[..data.len().min(MAX_OUTPUT)].to_vec();
    }
    let mut out = Vec::new();
    match zstd::Decoder::new(data).and_then(|d| d.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut out)) {
        Ok(n) if n <= MAX_OUTPUT => out,
        _ => Vec::new(),
    }
}

/// Wird im Thread der Verbindung gerufen: Nimmt der Empfänger nichts mehr an, wartet die Gegenstelle, und es staut sich nichts im Speicher.
pub type TerminalSink = Arc<dyn Fn(Terminal) + Send + Sync>;

impl Screen {
    pub(super) fn terminal(&self, response: TerminalResponse) {
        let event = match response.union {
            Some(Union::Opened(o)) if o.terminal_id == NUMBER => {
                if o.success { Terminal::Opened } else { Terminal::Error(o.message) }
            }
            Some(Union::Data(d)) if d.terminal_id == NUMBER => Terminal::Output(output(&d.data, d.compressed)),
            Some(Union::Closed(c)) if c.terminal_id == NUMBER => Terminal::Closed { exit_code: c.exit_code },
            // Fehler beim Öffnen nennen nicht immer die Nummer
            Some(Union::Error(e)) if e.terminal_id == NUMBER || e.terminal_id == 0 => Terminal::Error(e.message),
            _ => return,
        };
        let sink = self.s.terminal.read().unwrap().clone();
        if let Some(sink) = sink {
            sink(event);
        }
        self.wake();
    }
}

impl Viewer {
    /// Wohin die Ausgaben gehen
    pub fn set_terminal(&self, sink: TerminalSink) {
        *self.shared().terminal.write().unwrap() = Some(sink);
    }

    /// Shell starten; erst nach der Anmeldung ([`Phase::Running`])
    pub fn open_terminal(&self, rows: u16, cols: u16) {
        if lock(&self.shared().status).phase == Phase::Running {
            self.session.open_terminal(NUMBER, rows.into(), cols.into());
        }
    }

    pub fn resize_terminal(&self, rows: u16, cols: u16) {
        self.session.resize_terminal(NUMBER, rows.into(), cols.into());
    }

    pub fn terminal_input(&self, text: String) {
        if !text.is_empty() {
            self.session.send_terminal_input(NUMBER, text);
        }
    }

    /// Dasselbe zum Mitnehmen in den Empfänger der Ausgaben: Manche Abfragen einer Shell muss das Terminal sofort beantworten
    pub fn terminal_writer(&self) -> Arc<dyn Fn(String) + Send + Sync> {
        let session = self.session.clone();
        Arc::new(move |text| session.send_terminal_input(NUMBER, text))
    }

    pub(super) fn end_terminal(&self) {
        self.session.close_terminal(NUMBER);
    }
}

#[cfg(feature = "selbsttest")]
pub mod selbsttest {
    use super::*;
    use base::message_proto::{TerminalClosed, TerminalData, TerminalError, TerminalOpened};
    use std::sync::Mutex;

    pub fn ausgaben() {
        let v = Screen::default();
        let seen: Arc<Mutex<Vec<Terminal>>> = Default::default();
        let sink = seen.clone();
        *v.s.terminal.write().unwrap() = Some(Arc::new(move |e| sink.lock().unwrap().push(e)));
        let data = |terminal_id, data: &[u8], compressed| {
            let mut r = TerminalResponse::new();
            r.set_data(TerminalData { terminal_id, data: data.to_vec().into(), compressed, ..Default::default() });
            r
        };
        let mut opened = TerminalResponse::new();
        opened.set_opened(TerminalOpened { terminal_id: 1, success: true, ..Default::default() });
        v.terminal(opened);
        v.terminal(data(1, b"hallo", false));
        v.terminal(data(1, &hbb_common::compress::compress(&[b'x'; 5000]), true));
        v.terminal(data(2, b"fremd", false));
        assert!(output(&hbb_common::compress::compress(&vec![0; MAX_OUTPUT + 1]), true).is_empty(), "aufgeblasen");
        assert_eq!(output(&hbb_common::compress::compress(&vec![0; MAX_OUTPUT]), true).len(), MAX_OUTPUT);
        let mut closed = TerminalResponse::new();
        closed.set_closed(TerminalClosed { terminal_id: 1, exit_code: 3, ..Default::default() });
        v.terminal(closed);
        let mut error = TerminalResponse::new();
        error.set_error(TerminalError { message: "nein".into(), ..Default::default() });
        v.terminal(error);
        assert_eq!(*seen.lock().unwrap(), [
            Terminal::Opened,
            Terminal::Output(b"hallo".to_vec()),
            Terminal::Output(vec![b'x'; 5000]),
            Terminal::Closed { exit_code: 3 },
            Terminal::Error("nein".into())
        ]);
    }
}
