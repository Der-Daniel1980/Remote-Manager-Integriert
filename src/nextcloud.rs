//! Nextcloud-Anbindung (docs/SYNC.md §4): Konfiguration je Tresor, App-Passwort im Systemspeicher,
//! WebDAV (GET/PUT/MKCOL/PROPFIND mit ETag) und Login Flow v2 – über das Programm `curl`
//! (in Windows 10/11 und jedem Linux vorhanden; nutzt den Zertifikatsspeicher des Systems).
//! Zugangsdaten gehen über stdin an curl, nie über die Kommandozeile.

use crate::xml;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const DEFAULT_REMOTE_PATH: &str = "RemoteManager/vault.rmv";

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub server: String,
    pub user: String,
    pub remote_path: String,
    pub etag: String,
    pub pending: bool,
}

fn config_file(vault: &Path) -> PathBuf {
    let (id, _) = crate::vault::path_id(vault);
    crate::paths::local_dir().join(format!("nextcloud-{id}.xml"))
}

impl Config {
    pub fn load(vault: &Path) -> Option<Config> {
        let text = std::fs::read_to_string(config_file(vault)).ok()?;
        let root = xml::parse(text.trim_start_matches('\u{feff}')).ok()?;
        if root.name != "NextcloudConfig" {
            return None;
        }
        let c = Config {
            server: root.child_text("Server"),
            user: root.child_text("User"),
            remote_path: root.child_text("RemotePath"),
            etag: root.child_text("ETag"),
            pending: root.child_text("Pending").trim() == "true",
        };
        (!c.server.is_empty() && !c.user.is_empty()).then_some(c)
    }

    pub fn save(&self, vault: &Path) -> std::io::Result<()> {
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<NextcloudConfig>\r\n  <Server>{}</Server>\r\n  <User>{}</User>\r\n  <RemotePath>{}</RemotePath>\r\n  <ETag>{}</ETag>\r\n  <Pending>{}</Pending>\r\n</NextcloudConfig>\r\n",
            xml::escape(&self.server),
            xml::escape(&self.user),
            xml::escape(&self.remote_path),
            xml::escape(&self.etag),
            self.pending
        );
        std::fs::write(config_file(vault), text)
    }

    pub fn remove(vault: &Path) {
        let _ = std::fs::remove_file(config_file(vault));
        clear_password(vault);
    }

    pub fn file_url(&self) -> String {
        let path: Vec<String> = self.remote_path.split('/').filter(|s| !s.is_empty()).map(enc).collect();
        format!("{}/remote.php/dav/files/{}/{}", self.server, enc(&self.user), path.join("/"))
    }
}

// ---------------- App-Passwort ----------------

#[cfg(windows)]
pub fn store_password(vault: &Path, pw: &str) -> Result<(), String> {
    let (id, full) = crate::vault::path_id(vault);
    let enc = crate::platform::protect(pw.as_bytes(), &format!("Nextcloud|{full}"))?;
    std::fs::write(crate::paths::local_dir().join(format!("nextcloud-{id}.bin")), enc).map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn load_password(vault: &Path) -> Option<String> {
    let (id, full) = crate::vault::path_id(vault);
    let enc = std::fs::read(crate::paths::local_dir().join(format!("nextcloud-{id}.bin"))).ok()?;
    String::from_utf8(crate::platform::unprotect(&enc, &format!("Nextcloud|{full}")).ok()?).ok()
}

#[cfg(windows)]
pub fn clear_password(vault: &Path) {
    let (id, _) = crate::vault::path_id(vault);
    crate::sshpkg::wipe_and_delete(&crate::paths::local_dir().join(format!("nextcloud-{id}.bin")));
}

#[cfg(not(windows))]
pub fn store_password(vault: &Path, pw: &str) -> Result<(), String> {
    let (id, full) = crate::vault::path_id(vault);
    let mut child = Command::new("secret-tool")
        .args(["store", &format!("--label=Remote Manager Nextcloud ({full})"), "application", "remote-manager", "nextcloud", &id])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "secret-tool nicht gefunden – bitte „libsecret-tools“ installieren (für das Nextcloud-App-Passwort).".to_string())?;
    child.stdin.take().unwrap().write_all(pw.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(format!("Secret Service: {}", String::from_utf8_lossy(&out.stderr))) }
}

#[cfg(not(windows))]
pub fn load_password(vault: &Path) -> Option<String> {
    let (id, _) = crate::vault::path_id(vault);
    let out = Command::new("secret-tool").args(["lookup", "application", "remote-manager", "nextcloud", &id]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

#[cfg(not(windows))]
pub fn clear_password(vault: &Path) {
    let (id, _) = crate::vault::path_id(vault);
    let _ = Command::new("secret-tool").args(["clear", "application", "remote-manager", "nextcloud", &id]).output();
}

// ---------------- HTTP über curl ----------------

/// Nur https; http ausschließlich für localhost (Tests). Liefert die Adresse ohne Schrägstrich am Ende.
pub fn check_server(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_string();
    let local = u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost");
    if !(u.starts_with("https://") || local) {
        return Err("Bitte die Nextcloud-Adresse mit https:// angeben.".into());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\') || u.len() < 10 {
        return Err("Die Nextcloud-Adresse ist ungültig.".into());
    }
    Ok(u)
}

/// Prozentkodierung eines Pfadsegments
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn form_enc(s: &str) -> String {
    enc(s)
}

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

fn curl_exe() -> PathBuf {
    if cfg!(windows) {
        let p = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\curl.exe");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("curl")
}

/// Wert für die curl-Konfigurationsdatei (in Anführungszeichen, Steuerzeichen nicht erlaubt)
fn q(s: &str) -> Result<String, String> {
    if s.chars().any(|c| c.is_control()) {
        return Err("Unzulässiges Steuerzeichen in einer Anfrage".into());
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub auth: Option<(&'a str, &'a str)>,
    pub headers: Vec<(&'a str, String)>,
    pub body: Option<&'a [u8]>,
    pub form: Option<String>,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Self {
        Request { method, url, auth: None, headers: Vec::new(), body: None, form: None }
    }
}

pub fn send(r: &Request) -> Result<Resp, String> {
    let dir = crate::paths::secret_dir().join(format!("curl-{}", crate::model::new_id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let res = send_in(r, &dir);
    for f in ["body.in", "body.out", "headers.out"] {
        crate::sshpkg::wipe_and_delete(&dir.join(f));
    }
    let _ = std::fs::remove_dir(&dir);
    res
}

fn send_in(r: &Request, dir: &Path) -> Result<Resp, String> {
    let (body_in, body_out, head_out) = (dir.join("body.in"), dir.join("body.out"), dir.join("headers.out"));
    let mut cfg = String::new();
    cfg += &format!("url = {}\nrequest = {}\n", q(r.url)?, q(r.method)?);
    cfg += "silent\nshow-error\nconnect-timeout = 15\nmax-time = 120\nproto = \"=https,http\"\nnoproxy = \"127.0.0.1,localhost\"\nuser-agent = \"RemoteManager\"\n";
    if cfg!(windows) {
        cfg += "ssl-revoke-best-effort\n";
        if std::env::var_os("HTTPS_PROXY").or_else(|| std::env::var_os("https_proxy")).is_some() {
            // Anmeldung am Firmen-Proxy mit dem Windows-Konto (Negotiate/NTLM), nur falls der Proxy danach fragt
            cfg += "proxy-anyauth\nproxy-user = \":\"\n";
        }
    }
    if let Some((u, p)) = r.auth {
        cfg += &format!("user = {}\n", q(&format!("{u}:{p}"))?);
    }
    for (k, v) in &r.headers {
        cfg += &format!("header = {}\n", q(&format!("{k}: {v}"))?);
    }
    if let Some(b) = r.body {
        crate::sshpkg::write_user_only(&body_in, b).map_err(|e| e.to_string())?;
        cfg += &format!("data-binary = {}\n", q(&format!("@{}", body_in.display()))?);
    }
    if let Some(f) = &r.form {
        cfg += &format!("data = {}\n", q(f)?);
    }
    cfg += &format!("output = {}\ndump-header = {}\nwrite-out = \"%{{http_code}}\"\n", q(&body_out.display().to_string())?, q(&head_out.display().to_string())?);

    let mut cmd = Command::new(curl_exe());
    cmd.args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("curl konnte nicht gestartet werden: {e}"))?;
    child.stdin.take().unwrap().write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let status: u16 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    if status == 0 {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "Nextcloud nicht erreichbar".into() } else { format!("Nextcloud nicht erreichbar: {err}") });
    }
    // letzter Header-Block (nach evtl. „100 Continue“ / Weiterleitungen)
    let head = std::fs::read_to_string(&head_out).unwrap_or_default();
    let last_block = head.replace("\r\n", "\n").split("\n\n").filter(|b| b.trim_start().starts_with("HTTP/")).last().unwrap_or("").to_string();
    let headers = last_block
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect();
    let body = std::fs::read(&body_out).unwrap_or_default();
    Ok(Resp { status, headers, body })
}

fn http_error(r: &Resp) -> String {
    match r.status {
        401 => "Nextcloud lehnt die Anmeldung ab – bitte „Nextcloud verbinden“ erneut ausführen.".into(),
        403 => "Nextcloud verweigert den Zugriff (HTTP 403).".into(),
        404 => "Pfad in der Nextcloud nicht gefunden (HTTP 404).".into(),
        507 => "Nextcloud-Speicher ist voll (HTTP 507).".into(),
        s => format!("Nextcloud antwortet mit HTTP {s}."),
    }
}

// ---------------- WebDAV ----------------

/// GET: None = Datei existiert noch nicht
pub fn get(cfg: &Config, pw: &str) -> Result<Option<(Vec<u8>, String)>, String> {
    let url = cfg.file_url();
    let mut r = Request::new("GET", &url);
    r.auth = Some((&cfg.user, pw));
    let resp = send(&r)?;
    match resp.status {
        200 => {
            let etag = match resp.header("ETag") {
                Some(e) => e.to_string(),
                None => propfind_etag(cfg, pw)?.unwrap_or_default(),
            };
            Ok(Some((resp.body, etag)))
        }
        404 => Ok(None),
        _ => Err(http_error(&resp)),
    }
}

pub enum PutResult {
    Ok(String),
    Conflict,
}

/// PUT mit If-Match (vorhandener Stand) bzw. If-None-Match: * (neue Datei)
pub fn put(cfg: &Config, pw: &str, data: &[u8], if_match: Option<&str>) -> Result<PutResult, String> {
    let url = cfg.file_url();
    let mut r = Request::new("PUT", &url);
    r.auth = Some((&cfg.user, pw));
    r.body = Some(data);
    r.headers.push(("Content-Type", "application/octet-stream".into()));
    match if_match {
        Some(e) => r.headers.push(("If-Match", e.to_string())),
        None => r.headers.push(("If-None-Match", "*".into())),
    }
    let resp = send(&r)?;
    match resp.status {
        200 | 201 | 204 => {
            let etag = match resp.header("ETag").or_else(|| resp.header("OC-ETag")) {
                Some(e) => e.to_string(),
                None => propfind_etag(cfg, pw)?.unwrap_or_default(),
            };
            Ok(PutResult::Ok(etag))
        }
        412 => Ok(PutResult::Conflict),
        409 => Err("Ordner in der Nextcloud fehlt (HTTP 409).".into()),
        _ => Err(http_error(&resp)),
    }
}

fn propfind_etag(cfg: &Config, pw: &str) -> Result<Option<String>, String> {
    let url = cfg.file_url();
    let mut r = Request::new("PROPFIND", &url);
    r.auth = Some((&cfg.user, pw));
    r.headers.push(("Depth", "0".into()));
    r.headers.push(("Content-Type", "application/xml".into()));
    let body = b"<?xml version=\"1.0\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:getetag/></d:prop></d:propfind>";
    r.body = Some(body);
    let resp = send(&r)?;
    if resp.status != 207 {
        return Ok(None);
    }
    let root = xml::parse(&String::from_utf8_lossy(&resp.body)).map_err(|e| e.to_string())?;
    let mut tags = Vec::new();
    root.descendants("getetag", &mut tags);
    Ok(tags.first().map(|t| t.text.trim().to_string()))
}

/// Elternordner von RemotePath anlegen (vorhandene sind kein Fehler)
pub fn ensure_folders(cfg: &Config, pw: &str) -> Result<(), String> {
    let parts: Vec<&str> = cfg.remote_path.split('/').filter(|s| !s.is_empty()).collect();
    let mut path = String::new();
    for p in &parts[..parts.len().saturating_sub(1)] {
        path = if path.is_empty() { enc(p) } else { format!("{path}/{}", enc(p)) };
        let url = format!("{}/remote.php/dav/files/{}/{}", cfg.server, enc(&cfg.user), path);
        let mut r = Request::new("MKCOL", &url);
        r.auth = Some((&cfg.user, pw));
        let resp = send(&r)?;
        if !matches!(resp.status, 201 | 405 | 200) {
            return Err(http_error(&resp));
        }
    }
    Ok(())
}

// ---------------- Login Flow v2 ----------------

#[derive(Clone)]
pub struct LoginStart {
    pub login_url: String,
    pub endpoint: String,
    pub token: String,
}

pub struct LoginResult {
    pub server: String,
    pub user: String,
    pub app_password: String,
}

pub fn login_start(server: &str) -> Result<LoginStart, String> {
    let url = format!("{server}/index.php/login/v2");
    let resp = send(&Request::new("POST", &url))?;
    if resp.status != 200 {
        return Err(format!("Nextcloud-Anmeldung konnte nicht gestartet werden (HTTP {}). Stimmt die Adresse?", resp.status));
    }
    let v: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|_| "Unerwartete Antwort der Nextcloud (kein Login Flow v2).".to_string())?;
    let s = |p: &str| v.pointer(p).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let ls = LoginStart { login_url: s("/login"), endpoint: s("/poll/endpoint"), token: s("/poll/token") };
    // nur Adressen auf derselben Nextcloud öffnen/abfragen
    if ls.token.is_empty() || !same_origin(&ls.login_url, server) || !same_origin(&ls.endpoint, server) {
        return Err("Unerwartete Antwort der Nextcloud (Anmeldeadresse passt nicht zum Server).".into());
    }
    Ok(ls)
}

fn origin(u: &str) -> String {
    let rest = u.split_once("://").map(|(s, r)| (s, r)).unwrap_or(("", u));
    let host = rest.1.split('/').next().unwrap_or("");
    format!("{}://{}", rest.0, host).to_lowercase()
}

fn same_origin(a: &str, b: &str) -> bool {
    !a.is_empty() && origin(a) == origin(b)
}

/// None = noch nicht angemeldet
pub fn login_poll(ls: &LoginStart) -> Result<Option<LoginResult>, String> {
    let mut r = Request::new("POST", &ls.endpoint);
    r.form = Some(format!("token={}", form_enc(&ls.token)));
    let resp = send(&r)?;
    match resp.status {
        200 => {
            let v: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let res = LoginResult { server: check_server(&s("server"))?, user: s("loginName"), app_password: s("appPassword") };
            if res.user.is_empty() || res.app_password.is_empty() {
                return Err("Unvollständige Antwort der Nextcloud.".into());
            }
            Ok(Some(res))
        }
        404 => Ok(None),
        s => Err(format!("Nextcloud-Anmeldung: HTTP {s}")),
    }
}

/// Anmeldeseite im Standardbrowser öffnen (nur http(s)-Adressen)
pub fn open_browser(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")) {
        return Err("Ungültige Anmeldeadresse".into());
    }
    #[cfg(windows)]
    let r = Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    let r = Command::new("xdg-open").arg(url).spawn();
    r.map(|_| ()).map_err(|e| format!("Browser konnte nicht geöffnet werden: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let c = Config { server: "https://cloud.example.de".into(), user: "Anna B".into(), remote_path: "RemoteManager/Mein Tresor.rmv".into(), ..Default::default() };
        assert_eq!(c.file_url(), "https://cloud.example.de/remote.php/dav/files/Anna%20B/RemoteManager/Mein%20Tresor.rmv");
        assert!(check_server("http://evil.example").is_err());
        assert_eq!(check_server("https://cloud.example.de/").unwrap(), "https://cloud.example.de");
        assert!(check_server("http://127.0.0.1:18555").is_ok());
        assert!(same_origin("https://Cloud.example.de/login/v2/flow/x", "https://cloud.example.de"));
        assert!(!same_origin("https://evil.example/x", "https://cloud.example.de"));
        assert!(q("a\"b\\c").unwrap() == "\"a\\\"b\\\\c\"" && q("a\nb").is_err());
    }
}
