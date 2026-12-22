//! OneDrive als Abgleichsziel (docs/SYNC.md §6) – zwei Wege, die bei gleichen Vorgaben dieselbe Datei meinen:
//! - Ordner-Weg: die Abgleichsdatei liegt in einem Ordner, den ein OneDrive-Client synchronisiert;
//! - Direkt-Anmeldung: Microsoft Graph mit OAuth (Authorization Code Flow mit PKCE über den Systembrowser).
//! Das Refresh-Token der Direkt-Anmeldung liegt im Systemspeicher (secrets.rs), nie in der Konfigurationsdatei.

use crate::http::{self, enc, Request, Resp};
use crate::remote::{PutResult, Remote};
use crate::secrets::{self, Kind};
use crate::xml;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const DEFAULT_REMOTE_PATH: &str = "RemoteManagerIntegriert/vault-integriert.rmv";
const SCOPE: &str = "Files.ReadWrite offline_access";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Folder,
    Graph,
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub mode: Mode,
    /// Ordner-Weg: voller Pfad der Abgleichsdatei
    pub file: String,
    /// Direkt: Anwendungs-ID der App-Registrierung
    pub client_id: String,
    /// Direkt: common | organizations | consumers | Domäne | Verzeichnis-ID
    pub tenant: String,
    /// Direkt: Anzeigename des angemeldeten Kontos (nur Anzeige)
    pub account: String,
    /// Direkt: Pfad ab der OneDrive-Wurzel
    pub remote_path: String,
    pub etag: String,
    pub pending: bool,
}

fn config_file(vault: &Path) -> PathBuf {
    let (id, _) = crate::vault::path_id(vault);
    crate::paths::local_dir().join(format!("onedrive-{id}.xml"))
}

impl Config {
    pub fn from_xml(text: &str) -> Option<Config> {
        let root = xml::parse(text.trim_start_matches('\u{feff}')).ok()?;
        if root.name != "OneDriveConfig" {
            return None;
        }
        let c = Config {
            mode: if root.child_text("Mode").trim() == "graph" { Mode::Graph } else { Mode::Folder },
            file: root.child_text("File"),
            client_id: root.child_text("ClientId"),
            // leer (von Hand bearbeitet, andere Version) = common, wie bei der Eingabe
            tenant: Some(root.child_text("Tenant").trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| "common".into()),
            account: root.child_text("Account"),
            remote_path: root.child_text("RemotePath"),
            etag: root.child_text("ETag"),
            pending: root.child_text("Pending").trim() == "true",
        };
        let usable = match c.mode {
            Mode::Folder => !c.file.trim().is_empty(),
            Mode::Graph => !c.client_id.trim().is_empty() && !c.remote_path.trim().is_empty(),
        };
        usable.then_some(c)
    }

    pub fn to_xml(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<OneDriveConfig>\r\n  <Mode>{}</Mode>\r\n  <File>{}</File>\r\n  <ClientId>{}</ClientId>\r\n  <Tenant>{}</Tenant>\r\n  <Account>{}</Account>\r\n  <RemotePath>{}</RemotePath>\r\n  <ETag>{}</ETag>\r\n  <Pending>{}</Pending>\r\n</OneDriveConfig>\r\n",
            if self.mode == Mode::Graph { "graph" } else { "folder" },
            xml::escape(&self.file),
            xml::escape(&self.client_id),
            xml::escape(&self.tenant),
            xml::escape(&self.account),
            xml::escape(&self.remote_path),
            xml::escape(&self.etag),
            self.pending
        )
    }

    pub fn load(vault: &Path) -> Option<Config> {
        Config::from_xml(&std::fs::read_to_string(config_file(vault)).ok()?)
    }

    pub fn save(&self, vault: &Path) -> std::io::Result<()> {
        crate::paths::write_replace(&config_file(vault), &self.to_xml())
    }

    pub fn remove(vault: &Path) {
        let _ = std::fs::remove_file(config_file(vault));
        clear_token(vault);
    }

    /// Kurzbeschreibung für Meldungen und das Menü
    pub fn describe(&self) -> String {
        match self.mode {
            Mode::Folder => format!("Ordner: {}", self.file),
            Mode::Graph if self.account.is_empty() => format!("Microsoft-Anmeldung: {}", self.remote_path),
            Mode::Graph => format!("Microsoft-Anmeldung ({}): {}", self.account, self.remote_path),
        }
    }

    /// Abgleichsziel für einen Durchlauf. Direkt-Anmeldung: holt dafür ein Zugriffstoken.
    pub fn target(&self, vault: &Path) -> Result<Box<dyn Remote>, String> {
        Ok(match self.mode {
            Mode::Folder => Box::new(FolderTarget { file: PathBuf::from(&self.file), synced: !self.etag.is_empty() }),
            Mode::Graph => Box::new(GraphTarget::open(vault, self)?),
        })
    }
}

// ---------------- Refresh-Token ----------------

pub fn store_token(vault: &Path, token: &str) -> Result<(), String> {
    secrets::store(vault, Kind::OneDrive, token)
}

pub fn load_token(vault: &Path) -> Option<String> {
    secrets::load(vault, Kind::OneDrive).filter(|t| !t.is_empty())
}

pub fn clear_token(vault: &Path) {
    secrets::clear(vault, Kind::OneDrive)
}

// ---------------- Ordner-Weg (§6.2) ----------------

/// OneDrive-Ordner dieses Rechners, falls erkennbar
pub fn onedrive_root() -> Option<PathBuf> {
    #[cfg(windows)]
    let candidates: Vec<PathBuf> = ["OneDriveCommercial", "OneDrive", "OneDriveConsumer"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    #[cfg(not(windows))]
    let candidates: Vec<PathBuf> = dirs::home_dir().map(|h| h.join("OneDrive")).into_iter().collect();
    candidates.into_iter().find(|p| p.is_dir())
}

/// Vorschlag für die Abgleichsdatei: `<OneDrive-Ordner>/RemoteManagerIntegriert/vault-integriert.rmv`
pub fn default_folder_file() -> Option<PathBuf> {
    onedrive_root().map(|r| r.join("RemoteManagerIntegriert").join("vault-integriert.rmv"))
}

/// Prüft die Eingabe für die Abgleichsdatei und liefert ihren vollständigen Pfad. Ein Ordner wird um `vault.rmv` ergänzt.
pub fn check_folder_file(vault: &Path, input: &str) -> Result<PathBuf, String> {
    let input = input.trim().trim_matches('"').trim();
    if input.is_empty() || input.chars().any(|c| c.is_control()) {
        return Err("Bitte die Datei im OneDrive-Ordner angeben, z. B. …/OneDrive/RemoteManagerIntegriert/vault-integriert.rmv".into());
    }
    let mut p = crate::paths::absolute(Path::new(input));
    if p.is_dir() {
        p = p.join("vault.rmv");
    }
    if p.file_name().is_none() {
        return Err("Bitte eine Datei angeben, nicht nur ein Laufwerk.".into());
    }
    if crate::vault::path_id(&p).1 == crate::vault::path_id(vault).1 {
        return Err("Das ist der lokale Tresor selbst. Für den Abgleich braucht es eine zweite Datei im OneDrive-Ordner.".into());
    }
    // Der Ordner darüber muss schon da sein – ein Tippfehler soll keinen neuen Ordnerbaum anlegen
    let parent = p.parent().unwrap_or(Path::new(""));
    if !parent.is_dir() && !parent.parent().is_some_and(Path::is_dir) {
        return Err(format!("Der Ordner {} existiert nicht.", parent.display()));
    }
    Ok(p)
}

/// ETag des Ordner-Wegs: SHA-256 des Inhalts als Hex
pub fn content_tag(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Abgleichsdatei in einem vom OneDrive-Client synchronisierten Ordner
pub struct FolderTarget {
    pub file: PathBuf,
    /// hier wurde schon einmal abgeglichen – der Ordner der Datei muss also da sein
    pub synced: bool,
}

impl Remote for FolderTarget {
    fn label(&self) -> &'static str {
        "OneDrive"
    }

    fn place(&self) -> &'static str {
        "im OneDrive-Ordner"
    }

    fn get(&self) -> Result<Option<(Vec<u8>, String)>, String> {
        match std::fs::read(&self.file) {
            Ok(b) => {
                let tag = content_tag(&b);
                Ok(Some((b, tag)))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("OneDrive-Ordner: {} lässt sich nicht lesen ({e}).", self.file.display())),
        }
    }

    fn put(&self, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String> {
        let current = self.get()?.map(|(_, tag)| tag);
        if current.as_deref() != if_match {
            return Ok(PutResult::Conflict);
        }
        let fail = |e: std::io::Error| format!("OneDrive-Ordner: {} lässt sich nicht schreiben ({e}).", self.file.display());
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let _ = std::fs::remove_file(&tmp);
        crate::sshpkg::write_user_only(&tmp, data).map_err(fail)?;
        if std::fs::rename(&tmp, &self.file).is_err() {
            // Zieldatei gerade vom OneDrive-Client geöffnet: direkt überschreiben
            let r = std::fs::write(&self.file, data);
            let _ = std::fs::remove_file(&tmp);
            r.map_err(fail)?;
        }
        Ok(PutResult::Ok(content_tag(data)))
    }

    fn ensure_folders(&self) -> Result<(), String> {
        let Some(dir) = self.file.parent() else { return Ok(()) };
        if dir.is_dir() {
            return Ok(());
        }
        // Höchstens den Ordner der Datei selbst anlegen, und auch den nur beim ersten Mal. Fehlt mehr, ist der OneDrive-Ordner
        // verschoben oder nicht eingehängt: ein neu angelegter Ordner würde von niemandem übertragen, der Abgleich
        // meldete aber Erfolg.
        if self.synced || !dir.parent().is_some_and(Path::is_dir) {
            return Err(format!(
                "OneDrive-Ordner: {} ist nicht vorhanden. Läuft OneDrive bzw. ist der Ordner eingehängt? Wurde er verschoben oder gelöscht, bitte „OneDrive verbinden“ erneut ausführen.",
                dir.display()
            ));
        }
        std::fs::create_dir(dir).map_err(|e| format!("OneDrive-Ordner: {} lässt sich nicht anlegen ({e}).", dir.display()))
    }

    fn verify_delay_ms(&self) -> u64 {
        0
    }
}

// ---------------- Direkt-Anmeldung (§6.3) ----------------

/// Adresse aus der Umgebung – nur für Tests und nur zum eigenen Rechner
fn base(var: &str, default: &str) -> String {
    match std::env::var(var) {
        Ok(v) if http::is_local_http(&v) => v.trim_end_matches('/').to_string(),
        _ => default.to_string(),
    }
}

fn login_base() -> String {
    base("RM_ONEDRIVE_LOGIN", "https://login.microsoftonline.com")
}

fn graph_base() -> String {
    base("RM_ONEDRIVE_GRAPH", "https://graph.microsoft.com/v1.0")
}

/// Anwendungs-ID (GUID) der App-Registrierung
pub fn check_client_id(s: &str) -> Result<String, String> {
    let s = s.trim().trim_matches(['{', '}']).to_lowercase();
    let ok = s.len() == 36 && s.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() });
    if ok { Ok(s) } else { Err("Die Anwendungs-ID hat die Form 00000000-0000-0000-0000-000000000000 (steht in der App-Registrierung unter „Übersicht“).".into()) }
}

/// Mandant: leer = common; sonst Domäne oder Verzeichnis-ID
pub fn check_tenant(s: &str) -> Result<String, String> {
    let s = s.trim().to_lowercase();
    if s.is_empty() {
        return Ok("common".into());
    }
    let ok = s.len() <= 253 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && !s.starts_with(['.', '-']);
    if ok { Ok(s) } else { Err("Mandant: bitte die Domäne (z. B. firma.de), die Verzeichnis-ID oder „common“ angeben.".into()) }
}

/// Pfad ab der OneDrive-Wurzel, mit „/“ getrennt
pub fn check_remote_path(s: &str) -> Result<String, String> {
    let parts: Vec<&str> = s.trim().split(['/', '\\']).map(str::trim).filter(|p| !p.is_empty()).collect();
    let bad = |p: &&str| *p == "." || *p == ".." || p.ends_with('.') || p.chars().any(|c| c.is_control() || "\"*:<>?|".contains(c));
    if parts.is_empty() || parts.iter().any(bad) {
        return Err("Bitte einen gültigen Dateipfad angeben, z. B. RemoteManagerIntegriert/vault-integriert.rmv".into());
    }
    Ok(parts.join("/"))
}

pub struct Tokens {
    pub access: String,
    pub refresh: String,
}

fn send(r: &Request) -> Result<Resp, String> {
    http::send(r).map_err(|e| format!("OneDrive {e}"))
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(300).collect()
}

fn token_request(client_id: &str, tenant: &str, fields: &[(&str, &str)]) -> Result<Tokens, String> {
    let url = format!("{}/{}/oauth2/v2.0/token", login_base(), enc(tenant));
    let mut r = Request::new("POST", &url);
    r.form = Some(http::form(&[&[("client_id", client_id)], fields].concat()));
    let resp = send(&r)?;
    let v = resp.json().ok_or_else(|| format!("Unerwartete Antwort der Microsoft-Anmeldung (HTTP {}).", resp.status))?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    if resp.status != 200 {
        return Err(match s("error").as_str() {
            "invalid_grant" | "interaction_required" => "OneDrive-Anmeldung abgelaufen oder widerrufen – bitte „OneDrive verbinden“ erneut ausführen.".into(),
            code => format!("Microsoft-Anmeldung fehlgeschlagen ({code}): {}", first_line(&s("error_description"))),
        });
    }
    let t = Tokens { access: s("access_token"), refresh: s("refresh_token") };
    if t.access.is_empty() {
        return Err("Unvollständige Antwort der Microsoft-Anmeldung.".into());
    }
    Ok(t)
}

/// Neues Zugriffstoken über das Refresh-Token (§6.3 „Je Abgleich“)
pub fn refresh(client_id: &str, tenant: &str, refresh_token: &str) -> Result<Tokens, String> {
    token_request(client_id, tenant, &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("scope", SCOPE)])
}

/// Laufende Anmeldung im Browser
pub struct Login {
    /// Microsoft-Anmeldeseite, im Browser zu öffnen
    pub url: String,
    client_id: String,
    tenant: String,
    redirect_uri: String,
    verifier: String,
    state: String,
    listeners: Vec<TcpListener>,
}

/// Anmeldung vorbereiten: lokalen Port öffnen und die Adresse der Anmeldeseite bilden
pub fn login_begin(client_id: &str, tenant: &str) -> Result<Login, String> {
    let client_id = check_client_id(client_id)?;
    let tenant = check_tenant(tenant)?;
    let fail = |e: std::io::Error| format!("Lokaler Port für die Anmeldung konnte nicht geöffnet werden: {e}");
    // Browser lösen „localhost“ teils zuerst nach ::1 auf – darum derselbe Port auf beiden Adressen. Hält dort schon ein
    // anderes Programm den Port, ginge die Antwort des Browsers an dieses: dann einen anderen Port nehmen.
    let mut listeners = Vec::new();
    let mut port = 0;
    for _ in 0..8 {
        let v4 = TcpListener::bind(("127.0.0.1", 0)).map_err(fail)?;
        port = v4.local_addr().map_err(fail)?.port();
        match TcpListener::bind(("::1", port)) {
            Ok(v6) => listeners = vec![v4, v6],
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            // kein IPv6 auf diesem Rechner: dann löst der Browser auch nicht dorthin auf
            Err(_) => listeners = vec![v4],
        }
        break;
    }
    if listeners.is_empty() {
        return Err("Lokaler Port für die Anmeldung konnte nicht geöffnet werden.".into());
    }
    for l in &listeners {
        l.set_nonblocking(true).map_err(fail)?;
    }
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let mut rnd = [0u8; 32];
    rand::fill(&mut rnd);
    let verifier = b64.encode(rnd);
    let challenge = b64.encode(Sha256::digest(verifier.as_bytes()));
    let state = crate::model::new_id();
    let redirect_uri = format!("http://localhost:{port}");
    let query = http::form(&[
        ("client_id", &client_id),
        ("response_type", "code"),
        ("redirect_uri", &redirect_uri),
        ("response_mode", "query"),
        ("scope", SCOPE),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ]);
    let url = format!("{}/{}/oauth2/v2.0/authorize?{query}", login_base(), enc(&tenant));
    Ok(Login { url, client_id, tenant, redirect_uri, verifier, state, listeners })
}

/// Prozentkodierung auflösen („+“ = Leerzeichen)
fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && hex(b[i + 1]).is_some() && hex(b[i + 2]).is_some() => {
                out.push((hex(b[i + 1]).unwrap() * 16 + hex(b[i + 2]).unwrap()) as u8);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl Login {
    /// Wartet auf die Umleitung des Browsers (bis `cancel` gesetzt ist, höchstens 10 Minuten) und tauscht den Code
    /// gegen die Token.
    pub fn wait(self, cancel: &AtomicBool) -> Result<Tokens, String> {
        let deadline = Instant::now() + Duration::from_secs(600);
        let code = loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("abgebrochen".into());
            }
            if Instant::now() > deadline {
                return Err("Keine Anmeldung innerhalb von 10 Minuten.".into());
            }
            let mut done = None;
            for l in &self.listeners {
                if let Ok((stream, _)) = l.accept() {
                    done = self.answer(stream);
                    if done.is_some() {
                        break;
                    }
                }
            }
            match done {
                Some(r) => break r?,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        token_request(
            &self.client_id,
            &self.tenant,
            &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &self.redirect_uri), ("code_verifier", &self.verifier), ("scope", SCOPE)],
        )
    }

    /// Eine Anfrage an den lokalen Port beantworten. Some = Anmeldung beendet (Code oder Fehler von Microsoft);
    /// None = irgendeine andere Anfrage (z. B. favicon, oder ohne unser `state`) – weiter warten.
    fn answer(&self, mut stream: TcpStream) -> Option<Result<String, String>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let head = String::from_utf8_lossy(&buf);
        let mut parts = head.lines().next().unwrap_or("").split_whitespace();
        let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let params: Vec<(String, String)> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (dec(k), dec(v))).collect();
        let p = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        // Nur Antworten mit unserem state zählen – sonst könnte jede Webseite die Anmeldung stören oder einen fremden Code unterschieben
        let ours = method == "GET" && path == "/" && p("state") == Some(self.state.as_str());
        let result = match (ours, p("error"), p("code")) {
            (true, Some(err), _) => Some(Err(format!("Microsoft hat die Anmeldung abgelehnt ({err}): {}", first_line(p("error_description").unwrap_or(""))))),
            (true, None, Some(code)) if !code.is_empty() => Some(Ok(code.to_string())),
            _ => None,
        };
        let (status, text) = match &result {
            None => ("404 Not Found", "Nicht gefunden.".to_string()),
            Some(Ok(_)) => ("200 OK", "Anmeldung abgeschlossen. Dieses Fenster kann geschlossen werden.".to_string()),
            Some(Err(e)) => ("200 OK", e.clone()),
        };
        let body = format!(
            "<!doctype html><html lang=\"de\"><head><meta charset=\"utf-8\"><title>Remote Manager Integriert</title></head><body style=\"font-family:sans-serif;margin:3em\"><h2>Remote Manager Integriert</h2><p>{}</p></body></html>",
            html_escape(&text)
        );
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len());
        let _ = stream.flush();
        result
    }
}

/// Anzeigename des angemeldeten Kontos (nur Anzeige – Fehler sind egal)
pub fn account_name(access: &str) -> Option<String> {
    let url = format!("{}/me/drive?$select=id,driveType,owner", graph_base());
    let resp = send(&Request::new("GET", &url).bearer(access)).ok()?;
    let v = resp.json()?;
    v.pointer("/owner/user/displayName").and_then(|x| x.as_str()).map(|s| s.chars().filter(|c| !c.is_control()).take(120).collect())
}

fn graph_error(r: &Resp) -> String {
    let code: String = r.json().and_then(|v| v.pointer("/error/code").and_then(|c| c.as_str()).map(str::to_string)).unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    match r.status {
        401 => "OneDrive lehnt die Anmeldung ab – bitte „OneDrive verbinden“ erneut ausführen.".into(),
        403 => "OneDrive verweigert den Zugriff (HTTP 403).".into(),
        507 => "OneDrive-Speicher ist voll (HTTP 507).".into(),
        s if code.is_empty() => format!("OneDrive antwortet mit HTTP {s}."),
        s => format!("OneDrive antwortet mit HTTP {s} ({code})."),
    }
}

/// Datei in OneDrive über Microsoft Graph
pub struct GraphTarget {
    /// `{Graph}/me/drive/root:/{Pfad}`
    item: String,
    /// Elternordner der Datei, von oben nach unten
    parents: Vec<String>,
    access: String,
}

impl GraphTarget {
    pub fn new(cfg: &Config, access: String) -> GraphTarget {
        let mut parts: Vec<String> = cfg.remote_path.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
        let item = format!("{}/me/drive/root:/{}", graph_base(), parts.iter().map(|p| enc(p)).collect::<Vec<_>>().join("/"));
        parts.pop();
        GraphTarget { item, parents: parts, access }
    }

    /// Für einen Abgleich: Zugriffstoken über das gespeicherte Refresh-Token holen; ein neues Refresh-Token wird gespeichert.
    pub fn open(vault: &Path, cfg: &Config) -> Result<GraphTarget, String> {
        let stored = load_token(vault).ok_or("OneDrive: Anmeldung fehlt – bitte „OneDrive verbinden“ erneut ausführen.")?;
        let t = refresh(&cfg.client_id, &cfg.tenant, &stored)?;
        // Nur ersetzen, wenn dort noch das eben benutzte Token liegt: wurde inzwischen getrennt (oder neu verbunden),
        // darf dieser Abgleich kein Token zurückschreiben. Gelingt das Speichern nicht, gilt das bisherige in aller
        // Regel weiter – der Abgleich läuft trotzdem.
        if !t.refresh.is_empty() && t.refresh != stored && load_token(vault).as_deref() == Some(stored.as_str()) {
            let _ = store_token(vault, &t.refresh);
        }
        Ok(GraphTarget::new(cfg, t.access))
    }

    /// Vorab signierte Adresse ohne Anmeldung abrufen
    fn download(&self, url: &str) -> Result<Vec<u8>, String> {
        if !(url.starts_with("https://") || (http::is_local_http(url) && http::is_local_http(&graph_base()))) {
            return Err("OneDrive liefert eine unerwartete Download-Adresse.".into());
        }
        let mut r = Request::new("GET", url);
        r.follow_redirects = true;
        let d = send(&r)?;
        if d.status != 200 {
            return Err(format!("OneDrive: Herunterladen fehlgeschlagen (HTTP {}).", d.status));
        }
        Ok(d.body)
    }
}

impl Remote for GraphTarget {
    fn label(&self) -> &'static str {
        "OneDrive"
    }

    fn place(&self) -> &'static str {
        "in OneDrive"
    }

    fn get(&self) -> Result<Option<(Vec<u8>, String)>, String> {
        let url = format!("{}?select=id,eTag,@microsoft.graph.downloadUrl", self.item);
        let resp = send(&Request::new("GET", &url).bearer(&self.access))?;
        match resp.status {
            200 => {
                let v = resp.json().ok_or("Unerwartete Antwort von OneDrive.")?;
                let etag = v.get("eTag").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let body = match v.get("@microsoft.graph.downloadUrl").and_then(|x| x.as_str()) {
                    Some(dl) => self.download(dl)?,
                    None => {
                        // ohne Download-Adresse in den Eigenschaften: über /content, das auf sie umleitet
                        let content = format!("{}:/content", self.item);
                        let c = send(&Request::new("GET", &content).bearer(&self.access))?;
                        match (c.status, c.header("Location")) {
                            (200, _) => c.body,
                            (301 | 302 | 303 | 307 | 308, Some(to)) => self.download(to)?,
                            _ => return Err(graph_error(&c)),
                        }
                    }
                };
                Ok(Some((body, etag)))
            }
            404 => Ok(None),
            _ => Err(graph_error(&resp)),
        }
    }

    fn put(&self, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String> {
        if if_match == Some("") {
            // ohne eTag wäre das Hochladen bedingungslos – dann lieber gar nicht überschreiben
            return Err("OneDrive liefert keinen eTag – ohne ihn wird die Datei nicht überschrieben.".into());
        }
        let mut url = format!("{}:/content", self.item);
        if if_match.is_none() {
            url += "?@microsoft.graph.conflictBehavior=fail";
        }
        let mut r = Request::new("PUT", &url).bearer(&self.access);
        r.body = Some(data);
        r.headers.push(("Content-Type", "application/octet-stream".into()));
        if let Some(e) = if_match.filter(|e| !e.is_empty()) {
            r.headers.push(("If-Match", e.to_string()));
        }
        let resp = send(&r)?;
        match resp.status {
            200 | 201 => Ok(PutResult::Ok(resp.json().and_then(|v| v.get("eTag").and_then(|x| x.as_str()).map(str::to_string)).unwrap_or_default())),
            412 | 409 => Ok(PutResult::Conflict),
            404 => Err("Ordner in OneDrive fehlt (HTTP 404).".into()),
            _ => Err(graph_error(&resp)),
        }
    }

    fn ensure_folders(&self) -> Result<(), String> {
        let graph = graph_base();
        for (i, name) in self.parents.iter().enumerate() {
            let url = if i == 0 {
                format!("{graph}/me/drive/root/children")
            } else {
                format!("{graph}/me/drive/root:/{}:/children", self.parents[..i].iter().map(|p| enc(p)).collect::<Vec<_>>().join("/"))
            };
            let body = serde_json::json!({ "name": name, "folder": {}, "@microsoft.graph.conflictBehavior": "fail" }).to_string();
            let mut r = Request::new("POST", &url).bearer(&self.access);
            r.body = Some(body.as_bytes());
            r.headers.push(("Content-Type", "application/json".into()));
            let resp = send(&r)?;
            if !matches!(resp.status, 200 | 201 | 409) {
                return Err(graph_error(&resp));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_checks() {
        assert_eq!(check_client_id(" {11111111-2222-3333-4444-555555555555} ").unwrap(), "11111111-2222-3333-4444-555555555555");
        assert!(check_client_id("11111111-2222-3333-4444-55555555555").is_err());
        assert!(check_client_id("11111111-2222-3333-4444-55555555555g").is_err());
        assert_eq!(check_tenant("").unwrap(), "common");
        assert_eq!(check_tenant(" Firma.DE ").unwrap(), "firma.de");
        assert!(check_tenant("firma.de/x").is_err() && check_tenant("a b").is_err());
        assert_eq!(check_remote_path(" /RemoteManagerIntegriert\\Mein Tresor.rmv/ ").unwrap(), "RemoteManagerIntegriert/Mein Tresor.rmv");
        assert!(check_remote_path("a/../b").is_err() && check_remote_path("").is_err() && check_remote_path("a/b?.rmv").is_err());
        assert_eq!(dec("a%20b+c%2Fd%"), "a b c/d%");
        assert_eq!(dec("%C3%A4"), "ä");
    }

    #[test]
    fn config_round_trip() {
        let c = Config { mode: Mode::Graph, client_id: "11111111-2222-3333-4444-555555555555".into(), tenant: "firma.de".into(), account: "Ä & <B>".into(), remote_path: "RemoteManagerIntegriert/vault-integriert.rmv".into(), etag: "\"{X},1\"".into(), pending: true, ..Default::default() };
        let back = Config::from_xml(&c.to_xml()).unwrap();
        assert_eq!((back.mode, back.account.as_str(), back.etag.as_str(), back.pending), (Mode::Graph, "Ä & <B>", "\"{X},1\"", true));
        let f = Config { mode: Mode::Folder, file: r"C:\Users\x\OneDrive - Firma\RemoteManagerIntegriert\vault-integriert.rmv".into(), ..Default::default() };
        let back = Config::from_xml(&f.to_xml()).unwrap();
        assert_eq!((back.mode, back.file), (Mode::Folder, f.file));
        assert!(Config::from_xml(&Config::default().to_xml()).is_none(), "ohne Datei bzw. Anwendungs-ID nicht nutzbar");
        assert!(Config::from_xml("<NextcloudConfig/>").is_none());
    }

    #[test]
    fn folder_target() {
        let dir = std::env::temp_dir().join(format!("rm-od-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = FolderTarget { file: dir.join("RemoteManagerIntegriert").join("vault-integriert.rmv"), synced: false };
        assert!(t.get().unwrap().is_none());
        t.ensure_folders().unwrap();
        let PutResult::Ok(tag1) = t.put(b"eins", None).unwrap() else { panic!("neu anlegen") };
        assert_eq!(t.get().unwrap().unwrap(), (b"eins".to_vec(), tag1.clone()));
        assert!(matches!(t.put(b"x", None).unwrap(), PutResult::Conflict), "Datei existiert inzwischen");
        assert!(matches!(t.put(b"x", Some("veraltet")).unwrap(), PutResult::Conflict));
        let PutResult::Ok(tag2) = t.put(b"zwei", Some(&tag1)).unwrap() else { panic!("ersetzen") };
        assert_ne!(tag1, tag2);
        assert_eq!(t.get().unwrap().unwrap().0, b"zwei");
        assert!(!dir.join("RemoteManagerIntegriert").join("vault-integriert.rmv.tmp").exists());

        // Ordner verschoben oder nicht eingehängt: melden statt einen neuen anzulegen, den niemand überträgt
        let gone = dir.join("OneDrive").join("RemoteManagerIntegriert").join("vault-integriert.rmv");
        assert!(FolderTarget { file: gone.clone(), synced: false }.ensure_folders().unwrap_err().contains("nicht vorhanden"));
        assert!(!dir.join("OneDrive").exists());
        std::fs::create_dir(dir.join("OneDrive")).unwrap(); // leerer Einhängepunkt
        assert!(FolderTarget { file: gone.clone(), synced: true }.ensure_folders().is_err(), "schon einmal abgeglichen");
        assert!(!dir.join("OneDrive").join("RemoteManagerIntegriert").exists());
        FolderTarget { file: gone, synced: false }.ensure_folders().unwrap();
        assert!(dir.join("OneDrive").join("RemoteManagerIntegriert").is_dir(), "beim ersten Mal wird er angelegt");

        // Eingabeprüfung: Ordner wird ergänzt, der lokale Tresor selbst und fehlende Ordner werden abgelehnt
        let vault = dir.join("lokal.rmv");
        assert_eq!(check_folder_file(&vault, &dir.display().to_string()).unwrap(), dir.join("vault.rmv"));
        assert!(check_folder_file(&vault, &vault.display().to_string()).is_err());
        assert!(check_folder_file(&vault, &dir.join("gibt").join("es").join("nicht.rmv").display().to_string()).is_err());
        assert!(check_folder_file(&vault, &dir.join("Neu").join("vault.rmv").display().to_string()).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
