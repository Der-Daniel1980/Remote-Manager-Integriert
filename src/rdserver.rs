//! Geräteliste und Adressbücher vom RustDesk-Server lesen und als Verbindungen übernehmen (docs/RUSTDESK.md §3): von RustDesk
//! Server Pro und vom freien sctgdesk-server, dessen Abfragen etwas anders heißen. Dazu die Anmeldung: im Browser (OpenID Connect) oder mit Benutzername und Kennwort.
//! Es wird nur gelesen. Das Token geht als Kopfzeile über stdin an curl, nie über die Befehlszeile.
//! Kennwörter und Kennwort-Prüfsummen, die Adressbücher mitliefern können, werden nicht gelesen.

use crate::http::{self, Request, Resp};
use crate::model::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use zeroize::Zeroize;

/// Einträge je Seite; der Server darf weniger liefern
const PAGE_SIZE: usize = 100;
/// Schutz vor einem Server, der immer weitere Seiten meldet
const MAX_PAGES: usize = 2000;

/// Zugang zum Server. Kein `Debug`, damit das Token nicht aus Versehen in einer Ausgabe landet.
#[derive(Clone)]
pub struct Server {
    pub url: String,
    pub token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

/// Meldung, wenn „RustDesk verwenden“ abgewählt ist
pub const OFF: &str = "RustDesk ist ausgeschaltet (Einstellungen → RustDesk → „RustDesk verwenden“).";

impl Server {
    /// Zugang aus den Einstellungen im Tresor
    pub fn of(d: &VaultData) -> Result<Server, String> {
        if !d.rustdesk() {
            return Err(if crate::fassung::RUSTDESK { OFF } else { crate::fassung::NO_RUSTDESK }.into());
        }
        if d.rustdesk_server.is_empty() || d.rustdesk_token.is_empty() {
            return Err("Der RustDesk-Server ist noch nicht eingerichtet. Bitte unter „Einstellungen → RustDesk“ die Adresse eintragen und anmelden.".into());
        }
        Ok(Server { url: check_server(&d.rustdesk_server, d.rustdesk_allow_http)?, token: check_token(&d.rustdesk_token)? })
    }
}

/// Adresse prüfen und vereinheitlichen (ohne Schrägstrich und „/api“ am Ende). Unverschlüsseltes http nur zum eigenen
/// Rechner oder wenn der Benutzer es ausdrücklich erlaubt hat – das Token wäre sonst unterwegs lesbar.
pub fn check_server(url: &str, allow_http: bool) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix("/api").unwrap_or(u).trim_end_matches('/').to_string();
    let Some(rest) = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")) else {
        return Err("Bitte die Adresse des RustDesk-Servers mit https:// (oder http://) angeben, z. B. https://rustdesk.firma.example".into());
    };
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || host.starts_with(':') || u.chars().any(|c| c.is_whitespace() || c.is_control() || "\"\\?#@".contains(c)) {
        return Err("Die Adresse des RustDesk-Servers ist ungültig.".into());
    }
    if u.starts_with("http://") && !allow_http && !http::is_local_http(&u) {
        return Err("Die Adresse beginnt mit http:// – Token und Geräteliste gingen unverschlüsselt durchs Netz. Bitte eine https-Adresse verwenden oder „Unverschlüsselte Verbindung erlauben“ ankreuzen (nur im eigenen Netz oder über VPN).".into());
    }
    Ok(u)
}

/// Beginnt die Adresse mit http:// und zeigt nicht auf den eigenen Rechner?
pub fn is_unencrypted(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("http://") && !http::is_local_http(u)
}

pub fn check_token(token: &str) -> Result<String, String> {
    let t = token.trim();
    if t.is_empty() {
        return Err("Bitte anmelden oder ein API-Token eintragen.".into());
    }
    if t.chars().any(|c| c.is_whitespace() || c.is_control() || !c.is_ascii()) {
        return Err("Das API-Token enthält unzulässige Zeichen – bitte noch einmal vollständig kopieren.".into());
    }
    Ok(t.to_string())
}

/// Ein Gerät, zusammengeführt aus Geräteliste und Adressbüchern
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub guid: String,
    /// Name im Adressbuch
    pub alias: String,
    /// Rechnername
    pub host_name: String,
    /// angemeldeter Benutzer auf dem Gerät
    pub user: String,
    pub os: String,
    pub notes: String,
    /// Gerätegruppe
    pub group: String,
    pub books: Vec<String>,
    pub tags: Vec<String>,
    /// zuletzt am Server gemeldet, Zeitangabe des Servers (UTC); leer = unbekannt
    pub last_online: String,
}

impl Device {
    /// Name für die Verbindung: Alias aus dem Adressbuch, sonst Rechnername, sonst die ID
    pub fn name(&self) -> &str {
        [&self.alias, &self.host_name, &self.id].into_iter().map(|s| s.trim()).find(|s| !s.is_empty()).unwrap_or("")
    }

    /// Vorschlag für den Unterordner: Gerätegruppe, sonst Adressbuch
    pub fn folder(&self) -> &str {
        if self.group.is_empty() { self.books.first().map(String::as_str).unwrap_or("") } else { &self.group }
    }

    /// Trifft die Suche zu? Alle Wörter müssen vorkommen, die ID auch in Dreiergruppen geschrieben
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let hay = [&self.id, &self.alias, &self.host_name, &self.user, &self.os, &self.notes, &self.group, &self.books.join("\n"), &self.tags.join("\n")]
            .iter()
            .map(|s| s.to_lowercase())
            .collect::<Vec<_>>()
            .join("\n");
        let digits = clean_rustdesk_id(&q);
        (digits.chars().all(|c| c.is_ascii_digit()) && self.id.contains(&digits)) || q.split_whitespace().all(|w| hay.contains(w))
    }

    /// Zuletzt gemeldet, in Ortszeit
    pub fn last_online_display(&self) -> String {
        self.last_online_at().map(|t| t.format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()
    }

    pub fn last_online_at(&self) -> Option<chrono::DateTime<chrono::Local>> {
        let t = ts(&self.last_online);
        chrono::DateTime::from_timestamp_micros(t).filter(|_| t != i64::MIN).map(|d| d.with_timezone(&chrono::Local))
    }
}

/// Ergebnis einer Abfrage
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub devices: Vec<Device>,
    /// Teile, die sich nicht lesen ließen (z. B. fehlende Berechtigung für Adressbücher)
    pub warnings: Vec<String>,
    /// Alle Teile vollständig gelesen? Nur dann lässt sich sagen, dass ein Gerät auf dem Server fehlt.
    pub complete: bool,
}

struct ApiError {
    status: u16,
    text: String,
}

/// Fremden Text für eine Meldung kürzen; enthält er das Token, wird es unkenntlich gemacht
fn foreign_text(s: &str, token: &str) -> String {
    let s = if token.is_empty() { s.to_string() } else { s.replace(token, "…") };
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if s.chars().count() > 200 { s.chars().take(200).collect::<String>() + " …" } else { s }
}

fn check(resp: &Resp, token: &str) -> Result<Value, ApiError> {
    let err = |text: String| Err(ApiError { status: resp.status, text });
    let json = resp.json();
    let said = json.as_ref().and_then(|j| j.get("error")).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(|s| foreign_text(s, token));
    let extra = said.as_ref().map(|s| format!(" Meldung des Servers: {s}")).unwrap_or_default();
    match resp.status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => {
            let to = resp.header("Location").map(|l| format!(" ({})", foreign_text(l, token))).unwrap_or_default();
            return err(format!("Die Adresse leitet auf eine andere weiter{to}. Bitte die endgültige Adresse des RustDesk-Servers eintragen."));
        }
        401 => return err(format!("Der RustDesk-Server lehnt das API-Token ab (ungültig oder abgelaufen). Bitte unter „Einstellungen → RustDesk“ neu anmelden.{extra}")),
        403 => return err(format!("Dem API-Token fehlt die Berechtigung (Lesen).{extra}")),
        404 => return err(format!("Der RustDesk-Server kennt diese Abfrage nicht (HTTP 404) – falsche Adresse oder eine Version ohne diese Funktion.{extra}")),
        s => return err(format!("Der RustDesk-Server antwortet mit HTTP {s}.{extra}")),
    }
    if let Some(s) = said {
        return err(format!("Der RustDesk-Server meldet: {s}"));
    }
    match json {
        Some(j) => Ok(j),
        None => err("Die Antwort stammt nicht von der API eines RustDesk-Servers. Bitte Adresse und Port prüfen (üblich ist Port 21114).".into()),
    }
}

/// Abfrage der API. `POST` nur, wo der Server Lesen so verlangt (Adressbücher des sctgdesk-servers) und für die Anmeldung.
fn call(url: &str, token: &str, body: Option<&str>) -> Result<Value, ApiError> {
    let mut r = Request::new(if body.is_some() { "POST" } else { "GET" }, url);
    r.headers.push(("Accept", "application/json".into()));
    if let Some(b) = body {
        r.headers.push(("Content-Type", "application/json".into()));
        r.body = Some(b.as_bytes());
    }
    if !token.is_empty() {
        r = r.bearer(token);
    }
    let mut resp = http::send(&r).map_err(|e| ApiError { status: 0, text: format!("RustDesk-Server {e}") })?;
    let res = check(&resp, token);
    // Adressbücher können Kennwörter enthalten
    resp.body.zeroize();
    res
}

/// Alle Seiten einer Liste lesen. Der Server darf die Seitengröße kleiner wählen als gewünscht: Schluss ist, wenn alles
/// Gemeldete da ist oder eine Seite leer bleibt.
fn pages(server: &Server, body: Option<&str>, path: &str, extra: &str) -> Result<Vec<Value>, ApiError> {
    let mut all: Vec<Value> = Vec::new();
    for page in 1..=MAX_PAGES {
        let mut v = call(&format!("{}{path}?{extra}current={page}&pageSize={PAGE_SIZE}", server.url), &server.token, body)?;
        let total = v.get("total").and_then(Value::as_u64);
        let Some(Value::Array(part)) = v.get_mut("data").map(Value::take) else {
            // ohne Treffer fehlt „data“ (oder ist null)
            return match total {
                Some(t) if (all.len() as u64) < t => Err(ApiError { status: 200, text: "Der RustDesk-Server hat eine unvollständige Liste geliefert.".into() }),
                Some(_) => Ok(all),
                None => Err(ApiError { status: 200, text: "Der RustDesk-Server hat eine unerwartete Antwort geliefert.".into() }),
            };
        };
        let n = part.len();
        all.extend(part);
        if n == 0 || total.map_or(n < PAGE_SIZE, |t| all.len() as u64 >= t) {
            return Ok(all);
        }
    }
    Err(ApiError { status: 200, text: "Der RustDesk-Server liefert zu viele Seiten.".into() })
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// Zeitangabe der letzten Meldung. Der sctgdesk-server trennt Datum und Uhrzeit mit einem Leerzeichen und nennt bei Geräten, die
/// sich nie gemeldet haben, den 16.11.2011. Vor 2020 gab es RustDesk nicht: Solche Angaben zählen als unbekannt,
/// ebenso Zeiten in der Zukunft (bis auf einen Tag für eine falsche Uhr).
fn last_report(s: &str) -> String {
    let s = s.replacen(' ', "T", 1);
    let latest = (chrono::Utc::now() + chrono::TimeDelta::days(1)).timestamp_micros();
    if (ts("2020-01-01T00:00:00")..=latest).contains(&ts(&s)) { s } else { String::new() }
}

fn device_of(v: &Value) -> Option<Device> {
    let id = clean_rustdesk_id(&text(v, "id"));
    // was sich nicht verbinden ließe (oder eine Option einschleusen könnte), wird gar nicht erst angeboten
    if rustdesk_id_problem(&id).is_some() {
        return None;
    }
    let info = v.get("info").cloned().unwrap_or_default();
    let mut notes = text(v, "note");
    notes.truncate(notes.char_indices().nth(4000).map(|(i, _)| i).unwrap_or(notes.len()));
    Some(Device {
        id,
        guid: text(v, "guid"),
        // so heißt er bei Server Pro bzw. beim sctgdesk-server
        host_name: [text(&info, "device_name"), text(&info, "hostname")].into_iter().find(|s| !s.is_empty()).unwrap_or_default(),
        user: text(&info, "username"),
        // „windows / Windows 11 Pro - 24H2“: der zweite Teil sagt schon alles
        os: text(&info, "os").split(" / ").take(2).last().unwrap_or_default().trim().to_string(),
        notes,
        group: text(v, "device_group_name"),
        last_online: last_report(&text(v, "last_online")),
        ..Default::default()
    })
}

fn peer_of(v: &Value, book: &str) -> Option<Device> {
    let id = clean_rustdesk_id(&text(v, "id"));
    if rustdesk_id_problem(&id).is_some() {
        return None;
    }
    // „password“ und „hash“ stehen auch in dieser Antwort und werden bewusst nicht übernommen
    Some(Device {
        id,
        alias: text(v, "alias"),
        host_name: text(v, "hostname"),
        user: text(v, "username"),
        os: text(v, "platform"),
        notes: text(v, "note"),
        books: vec![book.to_string()],
        tags: v.get("tags").and_then(Value::as_array).map(|t| t.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default(),
        ..Default::default()
    })
}

/// Geräte mit gleicher ID zusammenführen: Angaben aus der Geräteliste zuerst, Lücken aus den Adressbüchern
fn combine(list: Vec<Device>) -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for d in list {
        let Some(&i) = at.get(&d.id) else {
            at.insert(d.id.clone(), out.len());
            out.push(d);
            continue;
        };
        let have = &mut out[i];
        for (own, other) in [
            (&mut have.guid, d.guid),
            (&mut have.alias, d.alias),
            (&mut have.host_name, d.host_name),
            (&mut have.user, d.user),
            (&mut have.os, d.os),
            (&mut have.notes, d.notes),
            (&mut have.group, d.group),
            (&mut have.last_online, d.last_online),
        ] {
            if own.is_empty() {
                *own = other;
            }
        }
        for (own, other) in [(&mut have.books, d.books), (&mut have.tags, d.tags)] {
            for x in other {
                if !own.contains(&x) {
                    own.push(x);
                }
            }
        }
    }
    out.sort_by_cached_key(|d| (d.name().to_lowercase(), d.id.clone()));
    out
}

/// Geräteliste ohne Adressbücher, dazu der Text, den der Server bei deren Abfrage verlangt.
/// Der sctgdesk-server kennt `/api/devices` nicht. Bei ihm heißt die Abfrage anders, und Adressbücher gibt er nur auf POST heraus.
fn device_list(server: &Server) -> (Result<Vec<Value>, ApiError>, Option<&'static str>) {
    let devices = pages(server, None, "/api/devices", "");
    if devices.as_ref().is_err_and(|e| e.status == 404) {
        match pages(server, None, "/api/peers", "") {
            Err(e) if e.status == 404 => {}
            other => return (other, Some("{}")),
        }
    }
    (devices, None)
}

/// Wann sich die Geräte zuletzt gemeldet haben, soweit bekannt (blockiert)
pub fn last_online(server: &Server) -> Result<HashMap<String, chrono::DateTime<chrono::Local>>, String> {
    let list = device_list(server).0.map_err(|e| e.text)?;
    Ok(list.iter().filter_map(device_of).filter_map(|d| Some((d.last_online_at()?, d.id))).map(|(t, id)| (id, t)).collect())
}

/// Geräteliste und Adressbücher lesen (blockiert – im Hintergrund aufrufen). Fehlt nur einem Teil die Berechtigung, steht das
/// in `warnings`; ein Fehler ist es erst, wenn gar nichts gelesen werden konnte.
pub fn fetch(server: &Server) -> Result<Listing, String> {
    let mut list = Vec::new();
    let mut warnings = Vec::new();
    let mut read_something = false;
    let mut first_error = None;

    let (devices, body) = device_list(server);
    match devices {
        Ok(v) => {
            read_something = true;
            list.extend(v.iter().filter_map(device_of));
        }
        // nicht erreichbar oder Token ungültig: das gilt für alle weiteren Abfragen genauso
        Err(e) if e.status == 0 || e.status == 401 => return Err(e.text),
        Err(e) => {
            warnings.push(format!("Geräteliste: {}", e.text));
            first_error = Some(e.text);
        }
    }

    match books(server, body) {
        Ok((peers, mut warn)) => {
            read_something = true;
            list.extend(peers);
            warnings.append(&mut warn);
        }
        Err(e) => {
            warnings.push(if e.status == 404 { "Adressbücher: Der Server stellt sie über die API nicht bereit (nötig ist Server Pro 1.6.5 oder neuer oder der sctgdesk-server).".into() } else { format!("Adressbücher: {}", e.text) });
            first_error.get_or_insert(e.text);
        }
    }

    if !read_something {
        return Err(first_error.unwrap_or_else(|| "Der RustDesk-Server hat nichts geliefert.".into()));
    }
    Ok(Listing { devices: combine(list), complete: warnings.is_empty(), warnings })
}

fn books(server: &Server, body: Option<&str>) -> Result<(Vec<Device>, Vec<String>), ApiError> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut warnings = Vec::new();
    let mut failed = None;
    let mut any = false;
    match call(&format!("{}/api/ab/personal", server.url), &server.token, body) {
        Ok(v) => {
            any = true;
            let guid = text(&v, "guid");
            if !guid.is_empty() {
                found.push((guid, "Eigenes Adressbuch".into()));
            }
        }
        Err(e) => failed = Some(e),
    }
    match pages(server, body, "/api/ab/shared/profiles", "") {
        Ok(v) => {
            for b in &v {
                let guid = text(b, "guid");
                if !guid.is_empty() && !found.iter().any(|(g, _)| *g == guid) {
                    let name = text(b, "name");
                    found.push((guid, if name.is_empty() { "Adressbuch".into() } else { name }));
                }
            }
            if let Some(e) = failed.take() {
                warnings.push(format!("Eigenes Adressbuch: {}", e.text));
            }
        }
        Err(e) if any => warnings.push(format!("Geteilte Adressbücher: {}", e.text)),
        Err(e) => return Err(failed.unwrap_or(e)),
    }
    let mut out = Vec::new();
    for (guid, name) in found {
        match pages(server, body, "/api/ab/peers", &format!("ab={}&", http::enc(&guid))) {
            Ok(v) => out.extend(v.iter().filter_map(|p| peer_of(p, &name))),
            Err(e) => warnings.push(format!("Adressbuch „{name}“: {}", e.text)),
        }
    }
    Ok((out, warnings))
}

// ---------------- Anmeldung ----------------

/// Kennung, mit der sich der Remote Manager anmeldet. Bewusst keine RustDesk-ID: Der sctgdesk-server ordnet das Gerät mit dieser
/// ID dem Benutzer zu, und das soll kein echtes treffen.
const LOGIN_ID: &str = "remote-manager";

/// Laufende Anmeldung
pub struct Login {
    server: String,
    code: String,
    uuid: String,
    /// Anmeldeseite, im Browser zu öffnen
    pub url: String,
}

pub struct LoginResult {
    pub token: String,
    pub user: String,
}

/// Anmeldedienste des Servers (z. B. „keycloak“); leer, wenn er keine Anmeldung im Browser anbietet
pub fn login_providers(server: &str) -> Result<Vec<String>, String> {
    match call(&format!("{server}/api/login-options"), "", None) {
        Ok(v) => Ok(providers_of(&v)),
        Err(e) if e.status == 404 => Ok(Vec::new()),
        Err(e) => Err(e.text),
    }
}

/// `["oidc/keycloak"]` oder `["common-oidc/[{\"name\":\"keycloak\"}]"]`; anderes (z. B. „webauth“) bleibt weg
fn providers_of(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v.as_array().into_iter().flatten().filter_map(Value::as_str) {
        let names = if let Some(name) = s.strip_prefix("oidc/") {
            vec![name.to_string()]
        } else if let Some(list) = s.strip_prefix("common-oidc/") {
            serde_json::from_str::<Value>(list).ok().and_then(|l| l.as_array().map(|l| l.iter().map(|p| text(p, "name")).collect())).unwrap_or_default()
        } else {
            Vec::new()
        };
        for n in names {
            if !n.is_empty() && !n.chars().any(char::is_control) && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

pub fn login_start(server: &str, provider: &str) -> Result<Login, String> {
    let uuid = login_uuid();
    let ask = serde_json::json!({ "op": provider, "id": LOGIN_ID, "uuid": uuid, "deviceInfo": device_info() });
    let v = call(&format!("{server}/api/oidc/auth"), "", Some(&ask.to_string())).map_err(|e| e.text)?;
    let (url, code) = (text(&v, "url"), text(&v, "code"));
    if url.is_empty() || code.is_empty() {
        return Err(format!("Der RustDesk-Server kann die Anmeldung mit „{}“ nicht starten.", foreign_text(provider, "")));
    }
    if !(url.starts_with("https://") || http::is_local_http(&url)) || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"') {
        return Err("Die Anmeldeseite, die der RustDesk-Server nennt, hat keine https-Adresse. Sie wird nicht geöffnet, weil dein Kennwort sonst unterwegs lesbar wäre.".into());
    }
    Ok(Login { server: server.into(), code, uuid, url })
}

/// None = noch nicht angemeldet
pub fn login_poll(l: &Login) -> Result<Option<LoginResult>, String> {
    let url = format!("{}/api/oidc/auth-query?code={}&id={LOGIN_ID}&uuid={}", l.server, http::enc(&l.code), http::enc(&l.uuid));
    match call(&url, "", None) {
        Ok(v) => login_of(&v),
        // Server Pro meldet das Warten als Fehlertext
        Err(e) if e.text.contains("No authed oidc") => Ok(None),
        Err(e) => Err(e.text),
    }
}

/// Anmeldung mit einem Konto des Servers. Das Kennwort geht nur in diese eine Anfrage (Inhalt, nicht Adresse) und wird nirgends gemerkt.
pub fn login_password(server: &str, user: &str, password: &str) -> Result<LoginResult, String> {
    let ask = serde_json::json!({
        "username": user, "password": password, "id": LOGIN_ID, "uuid": login_uuid(), "autoLogin": false, "type": "account", "deviceInfo": device_info()
    });
    let body = zeroize::Zeroizing::new(ask.to_string());
    let wrong = || "Benutzername oder Kennwort ist falsch, oder das Konto ist nicht freigeschaltet.".to_string();
    match call(&format!("{server}/api/login"), "", Some(&body)) {
        Ok(v) => login_of(&v)?.ok_or_else(wrong),
        Err(e) if e.status == 401 || e.text.contains("Wrong") => Err(wrong()),
        // falls der Server die Anfrage wiederholt
        Err(e) => Err(if password.is_empty() { e.text } else { e.text.replace(password, "…") }),
    }
}

fn login_uuid() -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(new_id())
}

/// bewusst ohne den Namen dieses Rechners
fn device_info() -> Value {
    serde_json::json!({ "name": "Remote Manager", "os": if cfg!(windows) { "windows" } else { "linux" }, "type": "client" })
}

fn login_of(v: &Value) -> Result<Option<LoginResult>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let token = text(v, "access_token");
    if token.is_empty() {
        return Err("Der RustDesk-Server hat die Anmeldung nicht abgeschlossen (z. B. weil er zusätzlich einen Code verlangt). Bitte ein API-Token eintragen.".into());
    }
    Ok(Some(LoginResult { token: check_token(&token)?, user: v.get("user").map(|u| foreign_text(&text(u, "name"), &token)).unwrap_or_default() }))
}

// ---------------- Übernehmen und Abgleichen ----------------

/// Verbindungen, die zu diesem Gerät gehören: vom Server übernommene (gleiche ID oder gleiches Gerät mit neuer ID) …
fn linked(c: &Connection, d: &Device) -> bool {
    c.is_rustdesk() && c.server.as_ref().is_some_and(|s| s.id == d.id || (!d.guid.is_empty() && s.guid == d.guid))
}

/// … und selbst angelegte mit derselben ID
fn same_id(c: &Connection, d: &Device) -> bool {
    c.is_rustdesk() && clean_rustdesk_id(&c.host).eq_ignore_ascii_case(&d.id)
}

/// Vorhandene Verbindung zu einem Gerät
pub fn existing<'a>(data: &'a VaultData, d: &Device) -> Option<&'a Connection> {
    data.connections.iter().find(|c| linked(c, d)).or_else(|| data.connections.iter().find(|c| same_id(c, d)))
}

/// Kennungen aller RustDesk-Verbindungen – für die schnelle Frage „gibt es das Gerät schon?“ bei langen Listen
pub struct Known {
    ids: HashSet<String>,
    guids: HashSet<String>,
}

impl Known {
    pub fn of(data: &VaultData) -> Known {
        let mut k = Known { ids: HashSet::new(), guids: HashSet::new() };
        for c in data.connections.iter().filter(|c| c.is_rustdesk()) {
            k.ids.insert(clean_rustdesk_id(&c.host).to_lowercase());
            if let Some(s) = &c.server {
                k.ids.insert(s.id.to_lowercase());
                k.guids.insert(s.guid.clone());
            }
        }
        k.guids.remove("");
        k
    }

    pub fn has(&self, d: &Device) -> bool {
        self.ids.contains(&d.id.to_lowercase()) || self.guids.contains(&d.guid)
    }
}

fn copy_of(d: &Device) -> ServerCopy {
    ServerCopy { id: d.id.clone(), guid: d.guid.clone(), name: d.name().to_string(), notes: d.notes.clone() }
}

/// Zielordner für ein Gerät
pub fn target_folder(base: &str, subfolders: bool, d: &Device) -> String {
    // „/“ im Namen einer Gruppe ergäbe sonst weitere Ebenen
    let sub = d.folder().replace('/', "-");
    normalize_folder(&if subfolders { format!("{base}/{sub}") } else { base.to_string() })
}

/// Geräte als Verbindungen anlegen; schon vorhandene werden ausgelassen. Ergebnis: Anzahl der neuen.
pub fn take(data: &mut VaultData, devices: &[Device], base: &str, subfolders: bool) -> usize {
    let mut n = 0;
    for d in devices {
        if rustdesk_id_problem(&d.id).is_some() || existing(data, d).is_some() {
            continue;
        }
        let mut c = Connection::new(RUSTDESK);
        c.name = d.name().to_string();
        c.host = d.id.clone();
        c.notes = d.notes.clone();
        c.group = target_folder(base, subfolders, d);
        c.server = Some(copy_of(d));
        data.connections.push(c);
        n += 1;
    }
    n
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refreshed {
    /// Verbindungen mit neuen Angaben vom Server
    pub updated: usize,
    /// übernommene Verbindungen, deren Gerät der Server nicht mehr nennt (sie bleiben erhalten)
    pub missing: Vec<String>,
    /// Hat sich im Tresor etwas geändert (auch nur der gemerkte Serverstand)?
    pub changed: bool,
}

/// Übernommene Verbindungen mit dem Stand des Servers auffrischen. ID, Name und Notizen folgen dem Server nur, solange der
/// Benutzer sie nicht geändert hat; Ordner und alles andere bleiben immer, wie sie sind. Gelöscht wird nichts.
pub fn refresh(data: &mut VaultData, listing: &Listing) -> Refreshed {
    let mut r = Refreshed::default();
    let by_id: HashMap<&str, &Device> = listing.devices.iter().map(|d| (d.id.as_str(), d)).collect();
    let by_guid: HashMap<&str, &Device> = listing.devices.iter().filter(|d| !d.guid.is_empty()).map(|d| (d.guid.as_str(), d)).collect();
    // selbst angelegte Verbindungen zu bekannten Geräten merken sich ab jetzt den Serverstand, ohne ihre Angaben zu ändern
    let taken: HashSet<String> = data.connections.iter().filter(|c| c.is_rustdesk()).filter_map(|c| c.server.as_ref().map(|s| s.id.clone())).collect();
    for c in data.connections.iter_mut().filter(|c| c.is_rustdesk()) {
        let Some(old) = c.server.clone() else {
            let id = clean_rustdesk_id(&c.host);
            if let Some(d) = by_id.get(id.as_str()).filter(|_| !taken.contains(&id)) {
                c.server = Some(copy_of(d));
                c.modified = now_after(&c.modified);
                r.changed = true;
            }
            continue;
        };
        // das Gerät selbst zählt mehr als die ID: sie könnte inzwischen ein anderes Gerät haben
        let found = by_guid.get(old.guid.as_str()).filter(|_| !old.guid.is_empty()).or_else(|| by_id.get(old.id.as_str()));
        let Some(d) = found else {
            if listing.complete {
                r.missing.push(c.name.clone());
            }
            continue;
        };
        let mut new = copy_of(d);
        if new.guid.is_empty() {
            new.guid = old.guid.clone();
        }
        if new == old {
            continue;
        }
        let mut visible = false;
        for (field, was, now) in [(&mut c.host, &old.id, &new.id), (&mut c.name, &old.name, &new.name), (&mut c.notes, &old.notes, &new.notes)] {
            if field == was && was != now {
                *field = now.clone();
                visible = true;
            }
        }
        c.server = Some(new);
        c.modified = now_after(&c.modified);
        r.changed = true;
        r.updated += usize::from(visible);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str) -> Device {
        Device { id: id.into(), guid: format!("g{id}"), host_name: name.into(), ..Default::default() }
    }

    fn listing(devices: Vec<Device>) -> Listing {
        Listing { devices, warnings: Vec::new(), complete: true }
    }

    #[test]
    fn addresses_and_tokens() {
        for (given, wanted) in [("https://rd.example/", "https://rd.example"), (" https://rd.example/api/ ", "https://rd.example"), ("https://rd.example:21114/pfad", "https://rd.example:21114/pfad"), ("http://127.0.0.1:21114", "http://127.0.0.1:21114")] {
            assert_eq!(check_server(given, false).unwrap(), wanted);
        }
        assert!(check_server("http://rd.example:21114", false).unwrap_err().contains("unverschlüsselt"));
        assert_eq!(check_server("http://rd.example:21114", true).unwrap(), "http://rd.example:21114");
        assert!(is_unencrypted("http://rd.example") && !is_unencrypted("https://rd.example") && !is_unencrypted("http://localhost:1"));
        for bad in ["", "rd.example", "ftp://x", "https://", "https://:80", "https://u:p@rd.example", "https://rd.example?x=1", "https://rd .example", "https://a\"b", "https://rd.example#x"] {
            assert!(check_server(bad, true).is_err(), "{bad}");
        }
        assert_eq!(check_token(" rapi_abc ").unwrap(), "rapi_abc");
        assert!(check_token("").is_err() && check_token("a b").is_err() && check_token("a\r\nX: y").is_err() && check_token("ä").is_err());
        assert!(!foreign_text("Token rapi_abc\nungültig", "rapi_abc").contains("rapi_abc"));
    }

    #[test]
    fn browser_login() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(providers_of(&v(r#"["oidc/keycloak","oidc/keycloak","webauth/x","oidc/"]"#)), ["keycloak"]);
        assert_eq!(providers_of(&v(r#"["common-oidc/[{\"name\":\"keycloak\"},{\"name\":\"github\"}]","common-oidc/kaputt"]"#)), ["keycloak", "github"]);
        assert!(providers_of(&v("[]")).is_empty() && providers_of(&v("{}")).is_empty());
        assert!(login_of(&Value::Null).unwrap().is_none(), "noch nicht angemeldet");
        let l = login_of(&v(r#"{"access_token":"abc/+=","type":"access_token","user":{"name":"eva"}}"#)).unwrap().unwrap();
        assert_eq!((l.token.as_str(), l.user.as_str()), ("abc/+=", "eva"));
        assert!(login_of(&v(r#"{"type":"email_check"}"#)).is_err() && login_of(&v(r#"{"access_token":"a b"}"#)).is_err());
    }

    #[test]
    fn combine_and_search() {
        let a = Device { user: "eva".into(), group: "Büro".into(), ..dev("123456789", "PC-01") };
        let b = Device { id: "123456789".into(), alias: "Empfang".into(), books: vec!["Team".into()], tags: vec!["wichtig".into()], ..Default::default() };
        let l = combine(vec![a, dev("5", ""), b]);
        assert_eq!(l.len(), 2);
        let d = l.iter().find(|d| d.id == "123456789").unwrap();
        assert_eq!((d.name(), d.folder(), d.host_name.as_str(), d.guid.as_str()), ("Empfang", "Büro", "PC-01", "g123456789"));
        assert_eq!(l.iter().find(|d| d.id == "5").unwrap().name(), "5");
        for q in ["", "empf", "PC-01 eva", "123 456", "456789", "WICHTIG", "team"] {
            assert!(d.matches(q), "{q}");
        }
        assert!(!d.matches("eva lager") && !d.matches("999"));
        let t = Device { last_online: "2026-05-04T10:20:30.123456789".into(), ..Default::default() };
        assert!(t.last_online_display().starts_with("04.05.2026"), "{}", t.last_online_display());
        assert_eq!(Device::default().last_online_display(), "");
        // der Vorgabewert des sctgdesk-servers
        assert_eq!(last_report("2011-11-16 11:55:19"), "");
        assert_eq!(last_report("2026-12-23 19:07:01"), "2026-12-23T19:07:01");
        assert_eq!(last_report("9999-12-31 00:00:00"), "");
        assert_eq!((last_report(""), last_report("gestern")), (String::new(), String::new()));
    }

    #[test]
    fn secrets_and_bad_ids_are_dropped() {
        let v: Value = serde_json::from_str(r#"{"id":"123 456 789","alias":"A","password":"geheim-1","hash":"geheim-2","tags":null}"#).unwrap();
        let d = peer_of(&v, "Buch").unwrap();
        assert!(!format!("{d:?}").contains("geheim"));
        assert_eq!((d.id.as_str(), d.tags.len()), ("123456789", 0));
        for bad in [r#"{"id":"-x"}"#, r#"{"id":"1?password=x"}"#, r#"{"id":""}"#, r#"{}"#, r#"{"id":5}"#] {
            let v: Value = serde_json::from_str(bad).unwrap();
            assert!(peer_of(&v, "B").is_none() && device_of(&v).is_none(), "{bad}");
        }
    }

    #[test]
    fn take_and_refresh() {
        let mut data = VaultData::default();
        let mut own = Connection::new(RUSTDESK);
        (own.name, own.host) = ("Selbst angelegt".into(), "333 333 333".into());
        data.connections.push(own);
        let mut a = Device { notes: "Notiz".into(), group: "Haus A/B".into(), ..dev("111111111", "PC-A") };
        let b = dev("222222222", "PC-B");
        let c = dev("333333333", "PC-C");
        assert_eq!(take(&mut data, &[a.clone(), b.clone(), c.clone()], "RustDesk", true), 2, "die selbst angelegte zählt als vorhanden");
        assert_eq!(take(&mut data, &[a.clone(), b.clone(), c.clone()], "RustDesk", true), 0, "keine Doppelten");
        assert_eq!((data.connections[1].group.as_str(), data.connections[2].group.as_str()), ("RustDesk / Haus A-B", "RustDesk"));

        // selbst angelegte: merkt sich nur den Serverstand
        let r = refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()]));
        assert_eq!((r.updated, r.changed, r.missing.len()), (0, true, 0));
        assert_eq!(data.connections[0].name, "Selbst angelegt");
        assert!(!refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()])).changed, "ohne Änderung bleibt der Tresor unverändert");

        // Änderungen auf dem Server kommen an …
        a.host_name = "PC-A neu".into();
        a.notes = "Neue Notiz".into();
        assert_eq!(refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()])).updated, 1);
        assert_eq!((data.connections[1].name.as_str(), data.connections[1].notes.as_str()), ("PC-A neu", "Neue Notiz"));

        // … eigene Änderungen bleiben, der Ordner immer
        data.connections[1].name = "Mein Name".into();
        data.connections[1].group = "Anderswo".into();
        a.host_name = "PC-A noch neuer".into();
        a.notes = "Dritte Notiz".into();
        a.group = "Haus C".into();
        refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()]));
        assert_eq!((data.connections[1].name.as_str(), data.connections[1].notes.as_str(), data.connections[1].group.as_str()), ("Mein Name", "Dritte Notiz", "Anderswo"));

        // neue ID desselben Geräts: Verbindung folgt, keine zweite
        a.id = "buero-a".into();
        assert_eq!(take(&mut data, &[a.clone()], "", false), 0);
        refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()]));
        assert_eq!(data.connections[1].host, "buero-a");

        // fehlt ein Gerät, bleibt die Verbindung; bei unvollständiger Liste wird nichts als fehlend gemeldet
        let r = refresh(&mut data, &listing(vec![a.clone(), c.clone()]));
        assert_eq!(r.missing, ["PC-B"]);
        assert_eq!(data.connections.len(), 3);
        assert!(refresh(&mut data, &Listing { complete: false, ..listing(vec![]) }).missing.is_empty());

        // gelöscht heißt: wieder „neu“, aber nicht von selbst wieder da
        let id = data.connections[2].id.clone();
        data.delete_connections(&[id]);
        refresh(&mut data, &listing(vec![a.clone(), b.clone(), c.clone()]));
        assert_eq!(data.connections.len(), 2);
        assert!(existing(&data, &b).is_none());
    }

    #[test]
    fn answers() {
        let resp = |status: u16, body: &str| Resp { status, headers: vec![("Location".into(), "https://neu.example/".into())], body: body.as_bytes().to_vec() };
        let text = |status: u16, body: &str| check(&resp(status, body), "rapi_x").map(|_| String::new()).unwrap_or_else(|e| e.text);
        assert_eq!(text(200, r#"{"total":0}"#), "");
        assert!(text(200, r#"{"error":"Kein Zugriff"}"#).contains("Kein Zugriff"));
        assert!(text(200, "<html>").contains("21114"));
        assert!(text(401, "").contains("Token") && text(403, r#"{"error":"no rapi_x"}"#).contains("Berechtigung") && !text(403, r#"{"error":"no rapi_x"}"#).contains("rapi_x"));
        assert!(text(302, "").contains("https://neu.example/"));
        assert!(text(404, "").contains("404") && text(502, "").contains("502"));
    }
}
