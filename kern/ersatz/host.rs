//! Schnittstelle für unsere Oberfläche: diesen PC freigeben. Meldet ID, Einmalkennwort und Verbindungen und nimmt Annehmen, Ablehnen
//! und Trennen entgegen.
//!
//! Läuft in einem eigenen Prozess mit eigenem Namen und Datenordner, getrennt vom Sitzungsfenster und vom installierten RustDesk.
//! Freigegeben werden nur Bild, Maus, Tastatur und Text in der Zwischenablage (`OPTIONS`, `allowed`).
use crate::ipc::{Data, Verbindung};
use crate::viewer::{self, ServerConfig};
use base::config::keys;
use hbb_common::config::{self, Config, LocalConfig};
use hbb_common::tokio::{self, sync::mpsc};
use hbb_common::{bail, get_time, log, password_security as password, rand::Rng, ResultType};
use std::collections::HashMap;
use std::sync::{atomic::Ordering, Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// ID dieses PCs. Kommt auch später noch einmal, wenn der Server eine andere verlangt.
    Id(String),
    /// Einmalkennwort. Nach jeder Verbindung gibt es ein neues.
    Password(String),
    /// Beim ID-Server angemeldet, also erreichbar?
    Online(bool),
    /// Jemand möchte sich verbinden (`accepted` = nein) oder ist verbunden. Name und ID nennt die Gegenseite selbst.
    Peer { conn: i32, id: String, name: String, accepted: bool },
    /// Verbindung vorbei
    Gone { conn: i32 },
}

/// Feste Einstellungen: Sie gelten vor allem, was in einer Datei steht oder von außen kommt.
const OPTIONS: &[(&str, &str)] = &[
    (keys::OPTION_VERIFICATION_METHOD, "use-temporary-password"),
    (keys::OPTION_APPROVE_MODE, ""), // Einmalkennwort oder Annehmen
    (keys::OPTION_TEMPORARY_PASSWORD_LENGTH, "8"),
    (keys::OPTION_ALLOW_NUMERNIC_ONE_TIME_PASSWORD, "N"),
    (keys::OPTION_ACCESS_MODE, "custom"),
    (keys::OPTION_ENABLE_KEYBOARD, "Y"),
    (keys::OPTION_ENABLE_CLIPBOARD, "Y"),
    (keys::OPTION_ENABLE_FILE_TRANSFER, "N"),
    (keys::OPTION_ENABLE_CAMERA, "N"),
    (keys::OPTION_ENABLE_TERMINAL, "N"),
    (keys::OPTION_ENABLE_AUDIO, "N"),
    (keys::OPTION_ENABLE_TUNNEL, "N"),
    (keys::OPTION_ENABLE_REMOTE_RESTART, "N"),
    (keys::OPTION_ENABLE_RECORD_SESSION, "N"),
    (keys::OPTION_ENABLE_BLOCK_INPUT, "N"),
    (keys::OPTION_ENABLE_PRIVACY_MODE, "N"),
    (keys::OPTION_ENABLE_REMOTE_PRINTER, "N"),
    (keys::OPTION_ENABLE_TRUSTED_DEVICES, "N"),
    (keys::OPTION_ENABLE_LAN_DISCOVERY, "N"),
    (keys::OPTION_ENABLE_CHECK_UPDATE, "N"),
    (keys::OPTION_ALLOW_AUTO_UPDATE, "N"),
    (keys::OPTION_ALLOW_REMOTE_CONFIG_MODIFICATION, "N"),
    (keys::OPTION_ALLOW_AUTO_RECORD_INCOMING, "N"),
    (keys::OPTION_ALLOW_REMOVE_WALLPAPER, "N"),
    (keys::OPTION_DIRECT_SERVER, "N"),
    (keys::OPTION_ALLOW_WEBSOCKET, "N"),
    ("stop-service", "N"),
];

/// Was überhaupt freigegeben werden kann (kern/patches/03)
pub fn allowed(option: &str) -> bool {
    [keys::OPTION_ENABLE_KEYBOARD, keys::OPTION_ENABLE_CLIPBOARD].contains(&option)
}

struct Peer {
    tx: mpsc::UnboundedSender<Data>,
    id: String,
    name: String,
    accepted: bool,
}

struct Host {
    on: Box<dyn Fn(Event) + Send + Sync>,
    peers: Mutex<HashMap<i32, Peer>>,
    _lock: std::fs::File,
}
static HOST: OnceLock<Host> = OnceLock::new();

/// Freigabe starten; sie endet mit dem Prozess. Vorher `viewer::prepare` mit einem eigenen Namen aufrufen.
pub fn start(server: &ServerConfig, on: impl Fn(Event) + Send + Sync + 'static) -> Result<(), String> {
    if server.address.trim().is_empty() || server.key.trim().is_empty() {
        return Err("Der eigene RustDesk-Server ist nicht eingetragen.".into());
    }
    #[cfg(target_os = "linux")]
    if x11rb::connect(None).is_err() {
        return Err("Freigeben geht unter Linux nur mit X11.".into());
    }
    std::fs::create_dir_all(viewer::data_dir()).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(viewer::data_dir().join("freigabe.lock")).map_err(|e| e.to_string())?;
    // Nach dem Aus- und Einschalten braucht der vorige Prozess noch einen Moment
    if !(0..30).any(|_| lock.try_lock().is_ok() || { std::thread::sleep(std::time::Duration::from_millis(100)); false }) {
        return Err("Dieser PC ist schon freigegeben, von einem anderen Fenster des Remote Managers.".into());
    }
    viewer::set_server(server);
    config::OVERWRITE_SETTINGS.write().unwrap().extend(OPTIONS.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    // Wege, für die der Kern fremde Server im Internet befragt
    let mut local = config::OVERWRITE_LOCAL_SETTINGS.write().unwrap();
    for k in [keys::OPTION_ENABLE_WEBRTC, keys::OPTION_ENABLE_IPV6_PUNCH, keys::OPTION_ENABLE_UDP_PUNCH] {
        local.insert(k.into(), "N".into());
    }
    drop(local);
    // Keine Meldungen an einen API-Server: Mit dieser Einstellung kennt der Kern dessen Adresse nicht
    config::BUILTIN_SETTINGS.write().unwrap().insert(keys::OPTION_REGISTER_DEVICE.into(), "N".into());
    own_id();
    password::update_temporary_password();
    #[cfg(windows)]
    crate::platform::see_real_pixels();
    if HOST.set(Host { on: Box::new(on), peers: Default::default(), _lock: lock }).is_err() {
        return Err("Die Freigabe läuft schon.".into());
    }
    std::thread::spawn(watch);
    std::thread::spawn(run);
    Ok(())
}

/// Merker, welche ID diese Fassung vergeben hat
const OWN_ID: &str = "eigene-id";

/// RustDesk leitet die ID beim ersten Start aus der Netzwerkkarte ab. Das wäre dieselbe wie die eines installierten RustDesk, und beide
/// stritten sich beim Server darum. Deshalb bekommt die Freigabe vor der ersten Anmeldung eine zufällige.
fn own_id() {
    let id = Config::get_id();
    if id.is_empty() || LocalConfig::get_option(OWN_ID) != id {
        let id = hbb_common::rand::thread_rng().gen_range(1_000_000_000..2_000_000_000u32).to_string();
        Config::set_id(&id);
        LocalConfig::set_option(OWN_ID.into(), id);
    }
}

#[tokio::main]
async fn run() {
    #[cfg(windows)]
    base::platform::windows::start_cpu_performance_monitor();
    crate::common::set_server_running(true);
    crate::server::input_service::fix_key_down_timeout_loop();
    if let Err(e) = crate::trusted_devices::initialize() {
        log::error!("{e}");
    }
    crate::rendezvous_mediator::RendezvousMediator::start_all().await;
}

/// ID, Kennwort und Erreichbarkeit ändern sich im Kern ohne Meldung
fn watch() {
    let Some(host) = HOST.get() else { return };
    let (mut id, mut word, mut online) = (String::new(), String::new(), None);
    loop {
        let now = Config::get_id();
        if now != id {
            LocalConfig::set_option(OWN_ID.into(), now.clone());
            id = now.clone();
            (host.on)(Event::Id(now));
        }
        let now = password::temporary_password();
        if now != word {
            word = now.clone();
            (host.on)(Event::Password(now));
        }
        let now = Some(config::get_online_state() > 0);
        if now != online {
            online = now;
            (host.on)(Event::Online(now == Some(true)));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// Neues Einmalkennwort; das alte gilt sofort nicht mehr. Bestehende Verbindungen bleiben.
pub fn new_password() {
    password::update_temporary_password();
}

/// Anfrage annehmen. Klickt gerade jemand aus der Ferne, zählt das nicht: Wer schon verbunden ist, soll nicht den Nächsten hereinlassen.
pub fn accept(conn: i32) -> Result<(), String> {
    let Some(host) = HOST.get() else { return Ok(()) };
    let mut peers = host.peers.lock().unwrap();
    if peers.values().any(|p| p.accepted) && get_time() - crate::server::CLICK_TIME.load(Ordering::SeqCst) < 1000 {
        return Err("Annehmen kann nur, wer am PC sitzt.".into());
    }
    let Some(p) = peers.get_mut(&conn).filter(|p| !p.accepted) else { return Ok(()) };
    p.accepted = true;
    p.tx.send(Data::Authorize).ok();
    let e = Event::Peer { conn, id: p.id.clone(), name: p.name.clone(), accepted: true };
    drop(peers);
    (host.on)(e);
    Ok(())
}

/// Anfrage ablehnen oder Verbindung trennen
pub fn close(conn: i32) {
    if let Some(p) = HOST.get().and_then(|h| h.peers.lock().unwrap().get(&conn).map(|p| p.tx.clone())) {
        p.send(Data::Close).ok();
    }
}

/// Vor dem Ende des Prozesses: alle trennen und Tasten loslassen, die eine Gegenseite noch hält
pub fn stop() {
    if let Some(host) = HOST.get() {
        for p in host.peers.lock().unwrap().values() {
            p.tx.send(Data::Close).ok();
        }
        crate::server::input_service::fix_key_down_timeout_at_exit();
    }
}

/// Der Kern öffnet hierüber zu jeder Verbindung sein Fenster zum Annehmen; bei uns wird daraus eine Meldung.
pub(crate) fn manager() -> ResultType<Verbindung> {
    if HOST.get().is_none() {
        bail!("keine Freigabe")
    }
    let (kern, wir) = Verbindung::paar();
    tokio::spawn(manage(wir));
    Ok(kern)
}

async fn manage(mut link: Verbindung) {
    let Some(host) = HOST.get() else { return };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut conn = None;
    loop {
        tokio::select! {
            data = link.next() => match data {
                Ok(Some(Data::Login { id, peer_id, name, authorized, .. })) => {
                    // Kommt nach jedem Kennwortversuch noch einmal
                    conn = Some(id);
                    let accepted = {
                        let mut peers = host.peers.lock().unwrap();
                        let p = peers.entry(id).or_insert(Peer { tx: tx.clone(), id: String::new(), name: String::new(), accepted: false });
                        (p.id, p.name) = (peer_id.clone(), name.clone());
                        p.accepted |= authorized;
                        p.accepted
                    };
                    (host.on)(Event::Peer { conn: id, id: peer_id, name, accepted });
                }
                Ok(Some(Data::VoiceCallIncoming)) => {
                    link.send(&Data::VoiceCallResponse(false)).await.ok();
                }
                Ok(Some(Data::Close | Data::Disconnected)) | Err(_) => break,
                Ok(_) => {}
            },
            Some(data) = rx.recv() => {
                if link.send(&data).await.is_err() {
                    break;
                }
            }
        }
    }
    if let Some(conn) = conn {
        host.peers.lock().unwrap().remove(&conn);
        (host.on)(Event::Gone { conn });
    }
}
