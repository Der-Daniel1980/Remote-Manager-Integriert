//! Welche RustDesk-Geräte sind gerade am eigenen ID-Server angemeldet (docs/RUSTDESK.md §3.4)? Dieselbe Abfrage, die auch RustDesk für
//! seine Geräteliste stellt: eine Anfrage über TCP an den Port unter dem des ID-Servers, Antwort ist ein Bit je Gerät.
//! Weder Anfrage noch Antwort sind verschlüsselt oder unterschrieben. Das Ergebnis ist deshalb nur ein Hinweis für die Anzeige;
//! verbinden lässt sich immer.

use crate::session::SessionServer;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Üblicher Port des ID-Servers
const ID_PORT: u16 = 21116;
/// So lange darf eine Anfrage insgesamt dauern
const TIMEOUT: Duration = Duration::from_secs(6);
/// Geräte je Anfrage; der Server beantwortet je Verbindung nur eine
const BATCH: usize = 1000;
/// Die Antwort hat ein Bit je Gerät; mehr als das hier ist keine
const MAX_FRAME: usize = 64 * 1024;

/// ID → angemeldet? Blockiert, also im Hintergrund aufrufen. Ein Fehler heißt „unbekannt“, nicht „offline“.
pub fn query(server: &SessionServer, ids: &[String]) -> Result<HashMap<String, bool>, String> {
    // prüft auch, dass es nicht die öffentlichen Server sind
    let server = server.check()?;
    if !server.is_set() {
        return Err("Es ist kein ID-Server eingetragen.".into());
    }
    let (host, port) = match server.address.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().unwrap_or(ID_PORT)),
        None => (server.address.as_str(), ID_PORT),
    };
    let mut out = HashMap::with_capacity(ids.len());
    for part in ids.chunks(BATCH) {
        let states = ask(host, port.saturating_sub(1), part, Instant::now() + TIMEOUT).map_err(|e| format!("Online-Abfrage: {e}"))?;
        out.extend(part.iter().cloned().zip(states));
    }
    Ok(out)
}

fn ask(host: &str, port: u16, ids: &[String], end: Instant) -> std::io::Result<Vec<bool>> {
    let mut last = Error::new(ErrorKind::NotFound, "Der Name des Servers ist unbekannt.");
    for addr in (host, port).to_socket_addrs()? {
        // antwortet die erste Adresse nicht (z. B. IPv6), bleibt Zeit für die nächste
        match TcpStream::connect_timeout(&addr, left(end)?.min(TIMEOUT / 2)) {
            Ok(mut s) => {
                s.set_write_timeout(Some(left(end)?))?;
                s.write_all(&frame(&request(ids)))?;
                // davor kann der Server anderes schicken, etwa das Angebot zu verschlüsseln
                for _ in 0..4 {
                    if let Some(states) = response(&read_frame(&mut s, end)?) {
                        return bits(states, ids.len()).ok_or_else(|| bad("Die Antwort ist zu kurz."));
                    }
                }
                return Err(bad("Der Server hat nicht geantwortet."));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn bad(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

fn left(end: Instant) -> std::io::Result<Duration> {
    let d = end.saturating_duration_since(Instant::now());
    if d.is_zero() { Err(ErrorKind::TimedOut.into()) } else { Ok(d) }
}

/// Wie `read_exact`, aber die Frist gilt für alles zusammen und nicht für jedes Stück
fn read_all(s: &mut TcpStream, mut buf: &mut [u8], end: Instant) -> std::io::Result<()> {
    while !buf.is_empty() {
        s.set_read_timeout(Some(left(end)?))?;
        match s.read(buf) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf = &mut buf[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

// ---------------- Rahmen (hbb_common/src/bytes_codec.rs) ----------------

/// Länge in 1 bis 4 Bytes, die untersten zwei Bits nennen deren Anzahl
fn frame(data: &[u8]) -> Vec<u8> {
    let n = data.len();
    let extra = [0x3F, 0x3FFF, 0x3F_FFFF].iter().filter(|max| n > **max).count();
    let head = ((n as u32) << 2 | extra as u32).to_le_bytes();
    [&head[..=extra], data].concat()
}

fn read_frame(s: &mut TcpStream, end: Instant) -> std::io::Result<Vec<u8>> {
    let mut head = [0u8; 4];
    read_all(s, &mut head[..1], end)?;
    let extra = usize::from(head[0] & 3);
    read_all(s, &mut head[1..=extra], end)?;
    let n = (u32::from_le_bytes(head) >> 2) as usize;
    if n > MAX_FRAME {
        return Err(bad("Die Antwort ist zu groß."));
    }
    let mut data = vec![0; n];
    read_all(s, &mut data, end)?;
    Ok(data)
}

// ---------------- Nachrichten (hbb_common/protos/rendezvous.proto) ----------------

const ONLINE_REQUEST: u64 = 23;
const ONLINE_RESPONSE: u64 = 24;

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n > 0x7F {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn bytes_field(out: &mut Vec<u8>, number: u64, data: &[u8]) {
    varint(out, number << 3 | 2);
    varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

/// `RendezvousMessage { online_request { peers } }`. Die eigene ID bleibt leer, der Server wertet sie nicht aus.
fn request(ids: &[String]) -> Vec<u8> {
    let (mut inner, mut out) = (Vec::new(), Vec::new());
    ids.iter().for_each(|id| bytes_field(&mut inner, 2, id.as_bytes()));
    bytes_field(&mut out, ONLINE_REQUEST, &inner);
    out
}

fn take_varint(data: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for i in 0..10 {
        let (b, rest) = data.split_first()?;
        *data = rest;
        n |= u64::from(b & 0x7F) << (7 * i);
        if b & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

/// Inhalt des Feldes `number` (Bytes oder Nachricht); None, wenn es fehlt oder die Nachricht beschädigt ist
fn find(mut data: &[u8], number: u64) -> Option<&[u8]> {
    while !data.is_empty() {
        let tag = take_varint(&mut data)?;
        let len = match tag & 7 {
            0 => {
                take_varint(&mut data)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(take_varint(&mut data)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (field, rest) = data.split_at_checked(len)?;
        if tag == number << 3 | 2 {
            return Some(field);
        }
        data = rest;
    }
    None
}

/// `states` aus `RendezvousMessage { online_response { states } }`
fn response(data: &[u8]) -> Option<&[u8]> {
    find(data, ONLINE_RESPONSE).map(|r| find(r, 1).unwrap_or_default())
}

/// Ein Bit je Gerät, das höchste zuerst
fn bits(states: &[u8], n: usize) -> Option<Vec<bool>> {
    (states.len() >= n.div_ceil(8)).then(|| (0..n).map(|i| states[i / 8] & (0x80 >> (i % 8)) != 0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("{}", 100_000_000 + i)).collect()
    }

    /// Server für eine Verbindung je Antwort; gibt die gelesenen Anfragen zurück
    fn serve(answers: Vec<Vec<u8>>) -> (SessionServer, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        // Der ID-Server lauscht einen Port höher als die Abfrage; er selbst wird hier nie angesprochen
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port() + 1;
        let t = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|a| {
                    let (mut s, _) = l.accept().unwrap();
                    let got = read_frame(&mut s, Instant::now() + TIMEOUT).unwrap();
                    s.write_all(&a).unwrap();
                    got
                })
                .collect()
        });
        (SessionServer { address: format!("127.0.0.1:{port}"), key: "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".into(), ..Default::default() }, t)
    }

    fn answer(states: &[u8]) -> Vec<u8> {
        let (mut inner, mut out) = (Vec::new(), Vec::new());
        bytes_field(&mut inner, 1, states);
        bytes_field(&mut out, ONLINE_RESPONSE, &inner);
        frame(&out)
    }

    #[test]
    fn one_bit_per_device() {
        let ids = ids(9);
        // davor das Angebot zu verschlüsseln (Feld 25), wie es neuere Server schicken
        let mut hello = Vec::new();
        bytes_field(&mut hello, 25, &[10, 1, 7, 16, 1]);
        let (server, t) = serve(vec![[frame(&hello), answer(&[0b1010_0000, 0b1000_0000])].concat()]);
        let got = query(&server, &ids).unwrap();
        let online: Vec<usize> = (0..9).filter(|i| got[&ids[*i]]).collect();
        assert_eq!((got.len(), online), (9, vec![0, 2, 8]));
        let asked = t.join().unwrap().remove(0);
        assert_eq!(asked[..2], [0xBA, 0x01], "Feld 23");
        assert!(asked.windows(11).any(|w| w == b"\x12\x09100000008"));
    }

    #[test]
    fn many_devices_go_in_parts() {
        let ids = ids(BATCH + 3);
        let (server, t) = serve(vec![answer(&[0xFF; BATCH / 8]), answer(&[0b0100_0000])]);
        let got = query(&server, &ids).unwrap();
        assert_eq!((got.len(), got.values().filter(|on| **on).count()), (BATCH + 3, BATCH + 1));
        assert!(got[&ids[BATCH + 1]] && !got[&ids[BATCH]]);
        assert_eq!(t.join().unwrap().len(), 2);
    }

    /// Unklares ist ein Fehler und nie „offline“
    #[test]
    fn unclear_answers_are_errors() {
        for a in [answer(&[0xFF]), answer(&[]), frame(&[0xC2, 0x01, 0x7F]), vec![], vec![0xFF; 4], frame(b"")] {
            let (server, t) = serve(vec![a.clone()]);
            assert!(query(&server, &ids(9)).is_err(), "{a:?}");
            t.join().unwrap();
        }
        let public = SessionServer { address: "rs-ny.rustdesk.com".into(), key: "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".into(), ..Default::default() };
        assert!(query(&public, &ids(1)).unwrap_err().contains("öffentlichen"));
        assert!(query(&SessionServer::default(), &ids(1)).is_err());
    }

    #[test]
    fn frame_lengths() {
        for n in [0, 1, 0x3F, 0x40, 0x3FFF, 0x4000, 0xFFFF] {
            let f = frame(&vec![7; n]);
            let head = usize::from(f[0] & 3) + 1;
            assert_eq!(f.len(), n + head);
            let mut len = [0u8; 4];
            len[..head].copy_from_slice(&f[..head]);
            assert_eq!((u32::from_le_bytes(len) >> 2) as usize, n);
        }
        assert_eq!(frame(&[0; 0x40]).len(), 0x42);
    }

    /// Gegen einen echten Server: RM_ONLINE_SERVER=127.0.0.1:21116 RM_ONLINE_KEY=… RM_ONLINE_IDS=700100200,1
    #[test]
    #[ignore = "braucht einen laufenden RustDesk-Server"]
    fn online_live() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let ids: Vec<String> = var("RM_ONLINE_IDS").split(',').map(str::to_string).collect();
        let server = SessionServer { address: var("RM_ONLINE_SERVER"), key: var("RM_ONLINE_KEY"), ..Default::default() };
        let got = query(&server, &ids);
        ids.iter().for_each(|id| println!("{id}: {:?}", got.as_ref().map(|g| g[id])));
        got.unwrap();
    }
}
