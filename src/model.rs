//! Datenmodell des Tresors.

use std::collections::BTreeSet;
use zeroize::Zeroizing;

pub const RDP: &str = "RDP";
pub const SSH: &str = "SSH";
pub const RUSTDESK: &str = "RustDesk";
/// Verbindung nutzt die Standard-Zugangsdaten
pub const CRED_DEFAULT: &str = "";
/// Verbindung ohne Zugangsdaten (Client fragt nach)
pub const CRED_NONE: &str = "-";

pub const CLEANUP_ON_EXIT: &str = "onexit";
pub const CLEANUP_AFTER_60: &str = "after60";
pub const CLEANUP_KEEP: &str = "keep";
pub const LAUNCH_DEFAULT_RDP: &str = "default";
pub const LAUNCH_FILE: &str = "file";

/// Schlüssel in `Connection::options`: gespeichertes Kennwort eines RustDesk-Geräts als „<ID> <Schlüssel des Servers> <Kennwort>“.
/// Bei den Optionen, weil frühere Versionen und die Fassung ohne RustDesk dort auch Unbekanntes beim Speichern behalten; ein eigenes
/// Element ginge ihnen verloren. Mit ID und Server, damit es nach einer Änderung (auch durch eine frühere Version) nie an ein anderes
/// Gerät geht.
const RUSTDESK_PASSWORD: &str = "rustdesk-password";
/// Angaben zum gespeicherten Kennwort als „<ID> <zuletzt geändert> <Schlüssel des Geräts>“, der Schlüssel als Fingerabdruck und leer, solange
/// er nicht bekannt ist. Ein eigener Eintrag, damit 0.12.0 das Kennwort weiter lesen kann. Er bleibt auch, wenn das Kennwort entfernt wird:
/// Sonst brächte der Abgleich es zurück ([`Connection::merge_password`]).
const RUSTDESK_PASSWORD_INFO: &str = "rustdesk-password-info";
pub const MOST_PASSWORD: usize = 500;

/// Zeitstempel für „nie“ im .NET-Format
pub const NEVER: &str = "0001-01-01T00:00:00";

#[derive(Clone, Default, PartialEq)]
pub struct Setting {
    pub key: String,
    pub value: String,
}

impl std::fmt::Debug for Setting {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}={:?}", self.key, if self.key == RUSTDESK_PASSWORD { "…" } else { &self.value })
    }
}

pub fn get_setting<'a>(list: &'a [Setting], key: &str) -> Option<&'a str> {
    list.iter().find(|s| s.key == key).map(|s| s.value.as_str())
}

pub fn set_setting(list: &mut Vec<Setting>, key: &str, value: Option<&str>) {
    list.retain(|s| s.key != key);
    if let Some(v) = value {
        list.push(Setting { key: key.to_string(), value: v.to_string() });
    }
}

/// Schutz vor Options-Injektion (z. B. Host „-oProxyCommand=…“ bei ssh): nur Zeichen, die in Hostnamen/IPs vorkommen
pub fn host_problem(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty() {
        return Some("Bitte einen Host angeben.".into());
    }
    if host.starts_with('-') || host.starts_with('/') {
        return Some("Der Host darf nicht mit „-“ oder „/“ beginnen.".into());
    }
    host.chars()
        .find(|ch| !(ch.is_alphanumeric() || ".-_:[]%".contains(*ch)))
        .map(|ch| format!("Der Host enthält ein unzulässiges Zeichen („{ch}“)."))
}

/// RustDesk-ID zum Lesen: Ziffern in Dreiergruppen, wie im RustDesk-Fenster
pub fn group_digits(id: &str) -> String {
    if id.len() < 6 || !id.chars().all(|c| c.is_ascii_digit()) {
        return id.to_string();
    }
    let mut out = String::new();
    for (i, c) in id.chars().enumerate() {
        if i > 0 && (id.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// RustDesk-ID ohne Leerzeichen – RustDesk zeigt sie in Dreiergruppen an („123 456 789“), so wird sie oft auch kopiert
pub fn clean_rustdesk_id(id: &str) -> String {
    id.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Prüft eine RustDesk-ID (nach `clean_rustdesk_id`): Zahl oder eigener Name, auch „ID@Server“ oder eine IP-Adresse.
/// Der Client baut daraus ungeprüft eine Adresse („rustdesk://connect/<ID>“) – „?“, „&“, „=“ und „/“ könnten dort weitere
/// Angaben einschleusen (z. B. ein Kennwort), ein „-“ am Anfang eine Option.
pub fn rustdesk_id_problem(id: &str) -> Option<String> {
    let id = clean_rustdesk_id(id);
    if id.is_empty() {
        return Some("Bitte eine RustDesk-ID angeben.".into());
    }
    if id.starts_with('-') || id.starts_with('@') {
        return Some("Die RustDesk-ID darf nicht mit „-“ oder „@“ beginnen.".into());
    }
    if id.len() > 200 {
        return Some("Die RustDesk-ID ist zu lang.".into());
    }
    id.chars()
        .find(|ch| !(ch.is_ascii_alphanumeric() || ".-_:[]@".contains(*ch)))
        .map(|ch| format!("Die RustDesk-ID enthält ein unzulässiges Zeichen („{ch}“)."))
}

/// Host bzw. RustDesk-ID je nach Art der Verbindung prüfen
pub fn target_problem(kind: &str, host: &str) -> Option<String> {
    if kind == RUSTDESK { rustdesk_id_problem(host) } else { host_problem(host) }
}

/// Jump-Host(s) für ssh -J: [benutzer@]host[:port], mehrere durch Komma getrennt
pub fn jump_problem(jump: &str) -> Option<String> {
    for part in jump.split(',') {
        let p = part.trim();
        if p.is_empty() || p.starts_with('-') {
            return Some(format!("Jump-Host ungültig („{part}“)."));
        }
        if let Some(ch) = p.chars().find(|ch| !(ch.is_alphanumeric() || ".-_:[]%@".contains(*ch))) {
            return Some(format!("Der Jump-Host enthält ein unzulässiges Zeichen („{ch}“)."));
        }
    }
    None
}

/// Zeitstempel (UTC) für Modified/Löschmarken – Format siehe docs/SYNC.md §1.1
pub fn now_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

/// Zeitstempel für eine Änderung an einem vorhandenen Eintrag: jetzt – aber auf jeden Fall später als sein bisheriges
/// `Modified`. Stammt das von einem Rechner, dessen Uhr vorgeht, würde eine Änderung mit „jetzt“ beim Zusammenführen
/// gegen den alten Stand verlieren (und eine Löschung den Eintrag wieder auftauchen lassen).
pub fn now_after(previous: &str) -> String {
    let now = chrono::Utc::now().timestamp_micros();
    let before = ts(previous);
    time(if before != i64::MIN && before >= now { before + 1 } else { now })
}

/// Kleinstmögliche Änderung: Frühere Versionen übernehmen den Eintrag, gegen jede andere Änderung auf einem anderen PC verliert er aber
pub fn just_after(previous: &str) -> String {
    match ts(previous) {
        i64::MIN => now_utc(),
        t => time(t.saturating_add(1)),
    }
}

fn time(micros: i64) -> String {
    chrono::DateTime::from_timestamp_micros(micros).unwrap_or_else(chrono::Utc::now).format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

/// Zeitstempel als Mikrosekunden seit 1970 (UTC); fehlend/„nie“ = i64::MIN
pub fn ts(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() || s.starts_with("0001-01-01") {
        return i64::MIN;
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return t.timestamp_micros();
    }
    // .NET ohne Zeitzone (DateTimeKind.Unspecified) als UTC behandeln
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").map(|t| t.and_utc().timestamp_micros()).unwrap_or(i64::MIN)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tombstone {
    pub id: String,
    pub when: String,
}

/// Ordnerpfad normalisieren: Ebenen an „/“ trennen, trimmen, leere entfernen, mit „ / “ verbinden
pub fn normalize_folder(p: &str) -> String {
    p.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" / ")
}

/// Liegt eine Verbindung mit Ordner `group` im Ordner `folder` (einschließlich Unterordner)?
pub fn in_folder(group: &str, folder: &str) -> bool {
    folder.is_empty() || group == folder || group.starts_with(&format!("{folder} / "))
}

pub fn new_id() -> String {
    let mut b = [0u8; 16];
    rand::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Quelle von Zugangsdaten (docs/PASSWORTMANAGER.md §1): leer = im Tresor
pub const SOURCE_LOCAL: &str = "";
pub const SOURCE_BITWARDEN: &str = "bitwarden";
pub const SOURCE_PASSBOLT: &str = "passbolt";

/// Kennung eines Eintrags im Passwortmanager: 1–64 Zeichen aus 0-9 a-z A-Z -, nicht mit „-“ am Anfang
/// (sie steht als Argument auf der Befehlszeile des Hersteller-Programms und darf keine Option sein)
pub fn valid_source_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

#[derive(Clone, Debug, Default)]
pub struct Credential {
    pub id: String,
    pub name: String,
    pub user_name: String,
    pub domain: String,
    pub password: String,
    pub private_key: String,
    pub public_key: String,
    pub key_passphrase: String,
    pub key_file: String,
    pub notes: String,
    pub modified: String,
    /// leer = im Tresor, sonst `bitwarden` / `passbolt` (Kennwort kommt beim Verbinden von dort)
    pub source: String,
    /// Kennung des Eintrags im Passwortmanager
    pub source_id: String,
}

impl Credential {
    pub fn new() -> Self {
        Credential { id: new_id(), modified: now_utc(), ..Default::default() }
    }

    /// Inhaltlich gleich (ohne Modified)?
    pub fn same_content(&self, o: &Credential) -> bool {
        self.id == o.id
            && self.name == o.name
            && self.user_name == o.user_name
            && self.domain == o.domain
            && self.password == o.password
            && self.private_key == o.private_key
            && self.public_key == o.public_key
            && self.key_passphrase == o.key_passphrase
            && self.key_file == o.key_file
            && self.notes == o.notes
            && self.source == o.source
            && self.source_id == o.source_id
    }

    /// Kennwort (ggf. SSH-Schlüssel) kommt aus einem Passwortmanager
    pub fn is_external(&self) -> bool {
        !self.source.is_empty()
    }

    /// Anzeigename der Quelle („Bitwarden“, „Passbolt“) – leer bei „im Tresor“
    pub fn source_label(&self) -> &str {
        match self.source.as_str() {
            SOURCE_LOCAL => "",
            SOURCE_BITWARDEN => "Bitwarden",
            SOURCE_PASSBOLT => "Passbolt",
            other => other,
        }
    }

    /// Wird beim Verbinden ein Kennwort übergeben (gespeichert oder aus dem Passwortmanager)?
    pub fn passes_password(&self) -> bool {
        self.is_external() || !self.password.is_empty()
    }

    pub fn has_key(&self) -> bool {
        !self.private_key.is_empty() || !self.key_file.is_empty()
    }

    /// DOMÄNE\Benutzer für RDP
    pub fn rdp_user(&self) -> String {
        if self.user_name.is_empty() {
            return String::new();
        }
        if self.domain.is_empty() || self.user_name.contains('\\') || self.user_name.contains('@') {
            return self.user_name.clone();
        }
        format!("{}\\{}", self.domain, self.user_name)
    }

    pub fn display_name(&self) -> String {
        let user = self.rdp_user();
        let mut n = if self.name.is_empty() { user.clone() } else { self.name.clone() };
        if !self.name.is_empty() && !user.is_empty() && self.name != user {
            n = format!("{n}  ({user})");
        }
        if n.is_empty() { "(ohne Namen)".into() } else { n }
    }
}

/// Angaben des RustDesk-Servers zu einer übernommenen Verbindung, Stand des letzten Abgleichs. Weicht ein Feld der
/// Verbindung davon ab, hat es der Benutzer geändert – der nächste Abgleich lässt es dann in Ruhe.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerCopy {
    pub id: String,
    /// Kennung des Geräts auf dem Server; bleibt gleich, wenn die RustDesk-ID geändert wird (nur Geräteliste)
    pub guid: String,
    pub name: String,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub credential_id: String,
    pub notes: String,
    pub options: Vec<Setting>,
    pub last_used: String,
    pub modified: String,
    /// vom RustDesk-Server übernommen (nur RustDesk)
    pub server: Option<ServerCopy>,
}

impl Connection {
    pub fn new(kind: &str) -> Self {
        Connection {
            id: new_id(),
            name: String::new(),
            kind: kind.to_string(),
            group: String::new(),
            host: String::new(),
            port: 0,
            credential_id: CRED_DEFAULT.into(),
            notes: String::new(),
            options: Vec::new(),
            last_used: NEVER.into(),
            modified: now_utc(),
            server: None,
        }
    }

    pub fn is_rdp(&self) -> bool {
        self.kind == RDP
    }

    pub fn is_ssh(&self) -> bool {
        self.kind == SSH
    }

    /// Nach einer Änderung von Art oder ID aufrufen: zeigt die Verbindung jetzt auf ein anderes Gerät, gehört der gemerkte
    /// Serverstand nicht mehr dazu (er würde sonst Angaben des alten Geräts nachführen)
    pub fn check_server_link(&mut self) {
        if !self.is_rustdesk() || self.server.as_ref().is_some_and(|s| s.id != self.host) {
            self.server = None;
        }
        // Dasselbe gilt für das gespeicherte Kennwort
        let mine = |s: &Setting| self.kind == RUSTDESK && s.value.split(' ').next() == Some(clean_rustdesk_id(&self.host).as_str());
        let keep = self.options.iter().filter(|s| ![RUSTDESK_PASSWORD, RUSTDESK_PASSWORD_INFO].contains(&s.key.as_str()) || mine(s)).cloned().collect();
        self.options = keep;
    }

    /// Gespeichertes RustDesk-Kennwort setzen oder (leer) entfernen; `server_key`: `VaultData::rustdesk_session.key`
    pub fn set_rustdesk_password(&mut self, server_key: &str, password: &str) {
        let value = Zeroizing::new(format!("{} {server_key} {password}", clean_rustdesk_id(&self.host)));
        let set = self.is_rustdesk() && !password.is_empty() && !server_key.is_empty();
        // Nur wer nie eines hatte, braucht auch keinen Vermerk
        if set || get_setting(&self.options, RUSTDESK_PASSWORD).is_some() || get_setting(&self.options, RUSTDESK_PASSWORD_INFO).is_some() {
            let (when, key) = self.password_info().unwrap_or_default();
            let info = format!("{} {} {}", clean_rustdesk_id(&self.host), now_after(when), if set { key } else { "" });
            set_setting(&mut self.options, RUSTDESK_PASSWORD_INFO, Some(&info));
        }
        set_setting(&mut self.options, RUSTDESK_PASSWORD, set.then_some(value.as_str()));
    }

    /// Zuletzt geändert und Schlüssel des Geräts, wenn beides zu dieser ID gehört
    fn password_info(&self) -> Option<(&str, &str)> {
        let mut parts = get_setting(&self.options, RUSTDESK_PASSWORD_INFO).filter(|_| self.is_rustdesk())?.splitn(3, ' ');
        let mine = parts.next() == Some(clean_rustdesk_id(&self.host).as_str());
        Some((parts.next()?, parts.next().unwrap_or_default())).filter(|_| mine)
    }

    /// Schlüssel des Geräts, für das das gespeicherte Kennwort gilt; leer = noch nicht bekannt
    pub fn rustdesk_device_key(&self) -> &str {
        self.password_info().map_or("", |i| i.1)
    }

    /// Ändert den Zeitpunkt des Kennworts nicht: Sonst brächte schon das Verbinden ein anderswo entferntes zurück
    /// (Kennwörter aus 0.12.0 haben keinen und bekommen [`NEVER`]).
    pub fn set_rustdesk_device_key(&mut self, key: &str) {
        let when = self.password_info().map(|i| i.0).filter(|w| ts(w) != i64::MIN).unwrap_or(NEVER);
        let info = format!("{} {when} {key}", clean_rustdesk_id(&self.host));
        set_setting(&mut self.options, RUSTDESK_PASSWORD_INFO, Some(&info));
    }

    /// Beim Zusammenführen: `self` ist der neuere Eintrag. Wurde das Kennwort in `other` später geändert oder entfernt, gilt das von dort,
    /// auch wenn hier danach etwas anderes geändert wurde.
    pub fn merge_password(&mut self, other: &Connection) {
        let when = |c: &Connection| c.password_info().map_or(i64::MIN, |i| ts(i.0));
        if !(self.is_rustdesk() && other.is_rustdesk()) || clean_rustdesk_id(&self.host) != clean_rustdesk_id(&other.host) || when(other) < when(self) {
            return;
        }
        let (mine, theirs) = (self.rustdesk_device_key(), other.rustdesk_device_key());
        // Zwei verschiedene bei gleichem Stand: Auf jedem PC gewinnt derselbe, sonst schöben sie sich ihren gegenseitig zu
        let better = !theirs.is_empty() && (mine.is_empty() || theirs > mine && ts(&self.modified) == ts(&other.modified));
        if when(other) > when(self) {
            for key in [RUSTDESK_PASSWORD, RUSTDESK_PASSWORD_INFO] {
                set_setting(&mut self.options, key, get_setting(&other.options, key));
            }
        } else if better && get_setting(&self.options, RUSTDESK_PASSWORD).is_some() {
            // Dasselbe Kennwort, nur drüben schon mit dem Schlüssel des Geräts
            self.set_rustdesk_device_key(theirs);
        } else {
            return;
        }
        // Neuer als beide Seiten, damit auch frühere Versionen diesen Stand übernehmen; auf jedem PC derselbe Zeitpunkt
        self.modified = time(ts(&self.modified).max(ts(&other.modified)).saturating_add(1));
    }

    pub fn is_rustdesk(&self) -> bool {
        self.kind == RUSTDESK
    }

    /// Üblicher Port; 0 = kein Port (RustDesk)
    pub fn default_port(&self) -> u16 {
        match self.kind.as_str() {
            RDP => 3389,
            RUSTDESK => 0,
            _ => 22,
        }
    }

    /// Host mit Port bzw. RustDesk-ID; reine Zahlen in Dreiergruppen wie im RustDesk-Fenster („123 456 789“)
    pub fn host_display(&self) -> String {
        if self.is_rustdesk() {
            return group_digits(&clean_rustdesk_id(&self.host));
        }
        if self.port > 0 { format!("{}:{}", self.host, self.port) } else { self.host.clone() }
    }

    pub fn last_used_display(&self) -> String {
        if self.last_used.starts_with("0001") || self.last_used.is_empty() {
            return String::new();
        }
        match chrono::DateTime::parse_from_rfc3339(&self.last_used) {
            Ok(t) => t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string(),
            Err(_) => self.last_used.chars().take(16).collect::<String>().replace('T', " "),
        }
    }

    pub fn touch(&mut self) {
        // .NET schreibt 7 Nachkommastellen; chrono kann 6 – beides liest XmlSerializer
        self.last_used = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string();
    }
}

#[derive(Clone, Debug)]
pub struct VaultData {
    pub version: i32,
    pub credentials: Vec<Credential>,
    pub connections: Vec<Connection>,
    pub rdp_defaults: Vec<Setting>,
    pub ssh_defaults: Vec<Setting>,
    pub default_rdp_credential_id: String,
    pub default_ssh_credential_id: String,
    pub credential_cleanup: String,
    pub rdp_launch_mode: String,
    pub folders: Vec<String>,
    pub deleted: Vec<Tombstone>,
    pub settings_modified: String,
    /// Adresse der API des RustDesk-Servers (Pro), leer = nicht eingerichtet
    pub rustdesk_server: String,
    /// API-Token – nur hier im verschlüsselten Tresor
    pub rustdesk_token: String,
    /// Der Benutzer hat unverschlüsseltes http zu `rustdesk_server` ausdrücklich erlaubt
    pub rustdesk_allow_http: bool,
    /// „RustDesk verwenden“ ist abgewählt: alles dazu ist ausgeblendet, Verbindungen und Angaben bleiben im Tresor
    pub rustdesk_off: bool,
    /// ID-Server, Relay-Server und Schlüssel für eingebaute Sitzungen
    pub rustdesk_session: crate::session::SessionServer,
}

impl Default for VaultData {
    fn default() -> Self {
        VaultData {
            version: 1,
            credentials: Vec::new(),
            connections: Vec::new(),
            rdp_defaults: Vec::new(),
            ssh_defaults: Vec::new(),
            default_rdp_credential_id: String::new(),
            default_ssh_credential_id: String::new(),
            credential_cleanup: CLEANUP_ON_EXIT.into(),
            rdp_launch_mode: LAUNCH_DEFAULT_RDP.into(),
            folders: Vec::new(),
            deleted: Vec::new(),
            settings_modified: String::new(),
            rustdesk_server: String::new(),
            rustdesk_token: String::new(),
            rustdesk_allow_http: false,
            rustdesk_off: false,
            rustdesk_session: Default::default(),
        }
    }
}

impl VaultData {
    /// Alles zu RustDesk zeigen? Nein, wenn es abgewählt ist oder diese Fassung es nicht enthält
    pub fn rustdesk(&self) -> bool {
        crate::fassung::RUSTDESK && !self.rustdesk_off
    }

    /// Wird diese Verbindung angezeigt?
    pub fn shows(&self, c: &Connection) -> bool {
        self.rustdesk() || !c.is_rustdesk()
    }

    pub fn visible(&self) -> impl Iterator<Item = &Connection> {
        self.connections.iter().filter(|c| self.shows(c))
    }

    pub fn find_credential(&self, id: &str) -> Option<&Credential> {
        if id.is_empty() || id == CRED_NONE {
            return None;
        }
        self.credentials.iter().find(|c| c.id == id)
    }

    /// Löst „Standard“ zur tatsächlichen Anmeldung auf. RustDesk fragt selbst nach dem Kennwort – dort gibt es keine.
    pub fn resolve_credential(&self, c: &Connection) -> Option<&Credential> {
        if c.credential_id == CRED_NONE || c.is_rustdesk() {
            return None;
        }
        if c.credential_id == CRED_DEFAULT {
            let id = if c.is_rdp() { &self.default_rdp_credential_id } else { &self.default_ssh_credential_id };
            return self.find_credential(id);
        }
        self.find_credential(&c.credential_id)
    }

    /// Gespeichertes Kennwort eines RustDesk-Geräts, wenn es zu dieser ID und zum jetzigen Server gehört. Sonst fragt das Fenster.
    pub fn rustdesk_password<'a>(&self, c: &'a Connection) -> Option<&'a str> {
        let mut parts = get_setting(&c.options, RUSTDESK_PASSWORD).filter(|_| c.is_rustdesk())?.splitn(3, ' ');
        let fits = parts.next() == Some(clean_rustdesk_id(&c.host).as_str()) && parts.next() == Some(self.rustdesk_session.key.as_str());
        parts.next().filter(|p| fits && !p.is_empty() && !self.rustdesk_session.key.is_empty())
    }

    pub fn defaults_for(&self, kind: &str) -> &Vec<Setting> {
        if kind == RDP { &self.rdp_defaults } else { &self.ssh_defaults }
    }

    pub fn groups(&self) -> Vec<String> {
        let set: BTreeSet<String> = self.connections.iter().map(|c| c.group.clone()).filter(|g| !g.is_empty()).collect();
        set.into_iter().collect()
    }

    pub fn usage_count(&self, cred_id: &str) -> usize {
        let mut n = self.connections.iter().filter(|c| !c.is_rustdesk() && c.credential_id == cred_id).count();
        if self.default_rdp_credential_id == cred_id {
            n += self.connections.iter().filter(|c| c.is_rdp() && c.credential_id == CRED_DEFAULT).count();
        }
        if self.default_ssh_credential_id == cred_id {
            n += self.connections.iter().filter(|c| c.is_ssh() && c.credential_id == CRED_DEFAULT).count();
        }
        n
    }

    /// Löschmarke setzen bzw. aktualisieren (für den Abgleich mit anderen Rechnern)
    pub fn tombstone(&mut self, id: &str) {
        self.tombstone_after(id, "");
    }

    /// Löschmarke für einen Eintrag mit diesem `Modified`: sicher später als sein letzter Stand
    pub fn tombstone_after(&mut self, id: &str, modified: &str) {
        let when = now_after(modified);
        match self.deleted.iter_mut().find(|t| t.id == id) {
            Some(t) => t.when = when,
            None => self.deleted.push(Tombstone { id: id.to_string(), when }),
        }
    }

    /// Ordner als angelegt (`folder+:`) bzw. gelöscht (`folder:`) markieren – sicher später als die Marken, die es zu ihm
    /// schon gibt. Stammen die von einem Rechner, dessen Uhr vorgeht, würde „jetzt“ beim Zusammenführen verlieren.
    fn mark_folder(&mut self, path: &str, created: bool) {
        let (gone, made) = (format!("folder:{path}"), format!("folder+:{path}"));
        let latest = self.deleted.iter().filter(|t| t.id == gone || t.id == made).max_by_key(|t| ts(&t.when)).map(|t| t.when.clone()).unwrap_or_default();
        if created {
            self.deleted.retain(|t| t.id != gone);
        }
        self.tombstone_after(if created { &made } else { &gone }, &latest);
    }

    pub fn delete_connections(&mut self, ids: &[String]) {
        for id in ids {
            let modified = self.connections.iter().find(|c| &c.id == id).map(|c| c.modified.clone()).unwrap_or_default();
            self.tombstone_after(id, &modified);
        }
        self.connections.retain(|c| !ids.contains(&c.id));
    }

    /// Anmeldung löschen (mit Löschmarke); Verweise darauf fallen auf „Standard“ zurück
    pub fn delete_credential(&mut self, id: &str) {
        let modified = self.credentials.iter().find(|c| c.id == id).map(|c| c.modified.clone()).unwrap_or_default();
        self.credentials.retain(|c| c.id != id);
        self.tombstone_after(id, &modified);
        self.fix_credential_refs();
    }

    /// Alle Ordner (ausdrücklich angelegte + aus Verbindungen, inkl. Elternordner), sortiert
    pub fn all_folders(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = BTreeSet::new();
        for p in self.folders.iter().map(|f| normalize_folder(f)).chain(self.connections.iter().map(|c| normalize_folder(&c.group))) {
            let parts: Vec<&str> = p.split(" / ").filter(|s| !s.is_empty()).collect();
            for i in 1..=parts.len() {
                set.insert(parts[..i].join(" / "));
            }
        }
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort_by_key(|a| a.to_lowercase());
        v
    }

    pub fn add_folder(&mut self, path: &str) {
        let p = normalize_folder(path);
        if !p.is_empty() && !self.folders.contains(&p) {
            self.folders.push(p.clone());
            self.mark_folder(&p, true);
        }
    }

    /// Ordner umbenennen/verschieben (inkl. Unterordner und Verbindungen)
    pub fn rename_folder(&mut self, old: &str, new: &str) {
        let (old, new) = (normalize_folder(old), normalize_folder(new));
        if old.is_empty() || new.is_empty() || in_folder(&new, &old) {
            return;
        }
        // Gespeicherte Pfade können anders geschrieben sein („Kunden/Muster“, Leerzeichen am Ende) – der Baum zeigt sie
        // normalisiert, also muss das Umbenennen sie auch so vergleichen, sonst bleiben solche Verbindungen zurück.
        let map = |p: &str| -> Option<String> {
            let p = normalize_folder(p);
            if p == old {
                Some(new.clone())
            } else {
                p.strip_prefix(&format!("{old} / ")).map(|rest| normalize_folder(&format!("{new} / {rest}")))
            }
        };
        let affected: Vec<String> = self.all_folders().into_iter().filter(|f| in_folder(f, &old)).collect();
        for f in &mut self.folders {
            if let Some(n) = map(f) {
                *f = n;
            }
        }
        for c in &mut self.connections {
            if let Some(n) = map(&c.group) {
                c.group = n;
                c.modified = now_after(&c.modified);
            }
        }
        for f in affected {
            self.mark_folder(&f, false);
            if let Some(n) = map(&f) {
                self.mark_folder(&n, true);
                if !self.folders.contains(&n) {
                    self.folders.push(n);
                }
            }
        }
        self.folders.sort();
        self.folders.dedup();
    }

    /// Leeren Ordner löschen; Fehlertext, wenn noch Verbindungen darin liegen
    pub fn delete_folder(&mut self, path: &str) -> Result<(), String> {
        let p = normalize_folder(path);
        let n = self.connections.iter().filter(|c| in_folder(&normalize_folder(&c.group), &p)).count();
        if n > 0 {
            let hidden = self.connections.iter().filter(|c| !self.shows(c) && in_folder(&normalize_folder(&c.group), &p)).count();
            let why = if crate::fassung::RUSTDESK { "RustDesk ausgeschaltet ist" } else { "diese Fassung kein RustDesk enthält" };
            let note = if hidden > 0 { format!(" Davon sind {hidden} gerade ausgeblendet, weil {why}.") } else { String::new() };
            return Err(format!("Der Ordner enthält noch {n} Verbindung(en). Bitte zuerst verschieben oder löschen.{note}"));
        }
        let affected: Vec<String> = self.all_folders().into_iter().filter(|f| in_folder(f, &p)).collect();
        self.folders.retain(|f| !in_folder(&normalize_folder(f), &p));
        for f in affected {
            self.mark_folder(&f, false);
        }
        Ok(())
    }

    /// Nach dem Löschen von Zugangsdaten: verwaiste Verweise auf „Standard“ zurücksetzen
    pub fn fix_credential_refs(&mut self) {
        let ids: BTreeSet<String> = self.credentials.iter().map(|c| c.id.clone()).collect();
        for c in &mut self.connections {
            if c.credential_id != CRED_DEFAULT && c.credential_id != CRED_NONE && !ids.contains(&c.credential_id) {
                c.credential_id = CRED_DEFAULT.into();
            }
        }
        if !ids.contains(&self.default_rdp_credential_id) {
            self.default_rdp_credential_id.clear();
        }
        if !ids.contains(&self.default_ssh_credential_id) {
            self.default_ssh_credential_id.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustdesk_can_be_hidden() {
        let mut d = VaultData::default();
        for (kind, group) in [(RUSTDESK, "Werk"), (SSH, "Büro")] {
            let mut c = Connection::new(kind);
            c.group = group.into();
            d.add_folder(group);
            d.connections.push(c);
        }
        if crate::fassung::RUSTDESK {
            assert_eq!(d.visible().count(), 2);
            assert!(!d.delete_folder("Werk").unwrap_err().contains("ausgeblendet"));
        }
        d.rustdesk_off = true;
        assert!(d.visible().all(|c| c.kind == SSH) && d.visible().count() == 1);
        // der Ordner sieht leer aus, ist es aber nicht
        assert!(d.delete_folder("Werk").unwrap_err().contains("1 gerade ausgeblendet"));
        assert!(!d.delete_folder("Büro").unwrap_err().contains("ausgeblendet"));
    }

    #[test]
    fn rustdesk_ids() {
        for ok in ["123456789", "123 456 789", "mein-pc_01", "123456789@rd.example:21116", "192.0.2.7:21118", "[2001:db8::1]"] {
            assert!(rustdesk_id_problem(ok).is_none(), "{ok}");
        }
        for bad in ["", "  ", "-connect", "- 1", "@server", "1?password=x", "1&relay=true", "1/r", "1=2", "a\"b", "ä1", "1;2", "1%20"] {
            assert!(rustdesk_id_problem(bad).is_some(), "{bad}");
        }
        assert!(target_problem(RUSTDESK, "123 456 789").is_none() && target_problem(SSH, "123 456 789").is_some());
        let mut c = Connection::new(RUSTDESK);
        for (id, shown) in [("123456789", "123 456 789"), ("1234567890", "1 234 567 890"), ("mein-pc", "mein-pc"), ("192.0.2.7", "192.0.2.7"), ("12 34 56", "123 456")] {
            c.host = id.into();
            assert_eq!(c.host_display(), shown);
        }
        assert_eq!(c.default_port(), 0);
        // RustDesk fragt selbst nach dem Kennwort: nie eine gespeicherte Anmeldung, auch nicht die Standard-Anmeldung
        let mut d = VaultData::default();
        let k = Credential::new();
        d.default_ssh_credential_id = k.id.clone();
        d.credentials.push(k.clone());
        assert!(d.resolve_credential(&c).is_none());
        c.credential_id = k.id.clone();
        assert!(d.resolve_credential(&c).is_none());
        d.connections.push(c);
        assert_eq!(d.usage_count(&k.id), 0);
    }

    #[test]
    fn rustdesk_passwords() {
        let mut d = VaultData::default();
        let mut c = Connection::new(RUSTDESK);
        c.host = "123 456 789".into();
        c.set_rustdesk_password("", "geheim");
        assert!(c.options.is_empty(), "ohne eigenen Server gibt es nichts zu speichern");
        d.rustdesk_session.key = "KEY=".into();
        for pw in ["geheim", " mit  Leerzeichen ", "ä<&>\"'"] {
            c.set_rustdesk_password("KEY=", pw);
            assert_eq!(d.rustdesk_password(&c), Some(pw));
            assert!(c.options.len() == 2 && !format!("{c:?}").contains(pw));
        }
        // anders geschrieben, aber dasselbe Gerät
        c.host = "123456789".into();
        c.check_server_link();
        assert!(d.rustdesk_password(&c).is_some());
        // anderer Server, andere ID, andere Art: nie weitergeben
        d.rustdesk_session.key = "ANDERER=".into();
        assert!(d.rustdesk_password(&c).is_none());
        d.rustdesk_session.key.clear();
        assert!(d.rustdesk_password(&c).is_none());
        d.rustdesk_session.key = "KEY=".into();
        let other = Connection { host: "123456780".into(), ..c.clone() };
        assert!(d.rustdesk_password(&other).is_none());
        for mut x in [other, Connection { kind: SSH.into(), ..c.clone() }] {
            assert!(d.rustdesk_password(&x).is_none());
            x.check_server_link();
            assert!(x.options.is_empty());
        }
        c.set_rustdesk_password("KEY=", "");
        assert!(d.rustdesk_password(&c).is_none() && get_setting(&c.options, RUSTDESK_PASSWORD).is_none());
        assert_eq!(c.options.len(), 1, "der Vermerk, dass es entfernt wurde");
    }

    #[test]
    fn the_key_belongs_to_the_device() {
        let mut c = Connection::new(RUSTDESK);
        c.host = "123456789".into();
        c.set_rustdesk_password("KEY=", "geheim");
        assert_eq!(c.rustdesk_device_key(), "");
        c.set_rustdesk_device_key("aabb ccdd");
        assert_eq!(c.rustdesk_device_key(), "aabb ccdd");
        c.set_rustdesk_password("KEY=", "neu");
        assert_eq!(c.rustdesk_device_key(), "aabb ccdd", "neues Kennwort, dasselbe Gerät");
        let other = Connection { host: "123456780".into(), ..c.clone() };
        assert_eq!(other.rustdesk_device_key(), "");
        c.set_rustdesk_password("KEY=", "");
        assert_eq!(c.rustdesk_device_key(), "");
        // Kennwort aus 0.12.0, noch ohne Vermerk
        c.options.retain(|s| s.key != RUSTDESK_PASSWORD_INFO);
        set_setting(&mut c.options, RUSTDESK_PASSWORD, Some("123456789 KEY= alt"));
        assert_eq!(c.rustdesk_device_key(), "");
        c.set_rustdesk_device_key("ee");
        assert!(c.rustdesk_device_key() == "ee" && c.password_info().is_some_and(|i| ts(i.0) == i64::MIN));
    }

    #[test]
    fn hosts() {
        assert!(host_problem("srv1.firma.local").is_none());
        assert!(host_problem("fe80::1%12").is_none() && host_problem("[::1]").is_none());
        assert!(host_problem("-oProxyCommand=calc").is_some());
        assert!(host_problem("srv1 -oProxyCommand=calc").is_some());
        assert!(host_problem("a\"b").is_some() && host_problem("a;b").is_some() && host_problem("").is_some());
        assert!(jump_problem("admin@bastion.firma.de:2222,jump2").is_none());
        assert!(jump_problem("-oProxyCommand=calc").is_some() && jump_problem("a@b,-oX=y").is_some() && jump_problem("a b").is_some());
    }
}
