//! Freigabe-Prozess (`--host`, siehe `rmcore::host`): lässt den Kern arbeiten, meldet dem Hauptfenster den Stand und öffnet zu jeder
//! Verbindung ein Fenster. Ohne sichtbares Fenster gibt es keine Verbindung: Geht es zu, endet auch sie.

use rm_kern::host as kern;
use rm_kern::viewer::{self, ServerConfig};
use rmcore::host::{CORE_NAME, Event, Order, Peer, WINDOW_SWITCH, server_from_line};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// So viele Fragen stehen höchstens gleichzeitig auf dem Bildschirm; was darüber ist, wird abgelehnt
const MAX_WINDOWS: usize = 4;

/// Verbindung → Leitung zu ihrem Fenster
static WINDOWS: Mutex<Option<HashMap<i32, ChildStdin>>> = Mutex::new(None);

fn windows<T>(f: impl FnOnce(&mut HashMap<i32, ChildStdin>) -> T) -> T {
    f(WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

fn report(e: &Event) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", e.to_line()).and_then(|()| out.flush());
}

pub fn run() {
    let mut lines = std::io::stdin().lines().map_while(Result::ok);
    let Some(server) = lines.next().and_then(|l| server_from_line(&l)) else { return };
    let server = ServerConfig { address: server.address, relay: server.relay, key: server.key, always_relay: false };
    if let Err(e) = viewer::prepare(CORE_NAME).and_then(|()| kern::start(&server, on_event)) {
        return report(&Event::Error(e));
    }
    for line in lines {
        match Order::from_line(&line) {
            Some(Order::NewPassword) => kern::new_password(),
            Some(Order::Close(conn)) => kern::close(conn),
            None => {}
        }
    }
    // Das Hauptfenster ist zu oder hat ausgeschaltet
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2));
        std::process::exit(0);
    });
    kern::stop();
    std::thread::sleep(Duration::from_millis(300));
    std::process::exit(0);
}

fn on_event(e: kern::Event) {
    let e = match e {
        kern::Event::Id(v) => Event::Id(v),
        kern::Event::Password(v) => Event::Password(v),
        kern::Event::Online(v) => Event::Online(v),
        kern::Event::Peer { conn, id, name, accepted } => {
            let peer = Peer { conn, id: rmcore::host::plain(&id), name: rmcore::host::plain(&name), accepted };
            show(&peer);
            Event::Peer(peer)
        }
        kern::Event::Gone { conn } => {
            windows(|w| w.remove(&conn));
            Event::Gone(conn)
        }
    };
    report(&e);
}

/// Fenster öffnen oder auf den neuen Stand bringen
fn show(peer: &Peer) {
    let line = format!("{}\n", peer.to_line());
    let known = windows(|w| w.get_mut(&peer.conn).map(|i| i.write_all(line.as_bytes()).is_ok()));
    if known == Some(true) {
        return;
    }
    if known.is_some() || windows(|w| w.len()) >= MAX_WINDOWS || open(peer.conn, &line).is_err() {
        kern::close(peer.conn);
    }
}

fn open(conn: i32, line: &str) -> std::io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?).arg(WINDOW_SWITCH).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err(std::io::ErrorKind::BrokenPipe.into()) };
    if let Err(e) = input.write_all(line.as_bytes()) {
        let _ = child.kill();
        return Err(e);
    }
    windows(|w| w.insert(conn, input));
    std::thread::spawn(move || {
        for answer in BufReader::new(output).lines().map_while(Result::ok) {
            if answer != "annehmen" {
                kern::close(conn);
            } else if let Err(e) = kern::accept(conn) {
                let note = serde_json::json!({ "note": e });
                windows(|w| w.get_mut(&conn).map(|i| writeln!(i, "{note}")));
            }
        }
        // Fenster zu: abgelehnt bzw. getrennt
        kern::close(conn);
        let _ = child.wait();
    });
    Ok(())
}
