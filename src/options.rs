//! Optionskatalog für RDP und SSH. RustDesk hat hier keine Optionen – Anzeige, Ton usw. regelt der RustDesk-Client selbst.
//! Jede Verbindung speichert nur Abweichungen; alles andere kommt aus den Standard-Einstellungen.

use crate::model::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Choice,
    Text,
    MultiText,
}

/// Wo die Option wirkt
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scope {
    All,
    WindowsOnly,
    LinuxOnly,
}

pub struct OptDef {
    pub key: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub desc: &'static str,
    pub kind: Kind,
    pub values: &'static [&'static str],
    pub labels: &'static [&'static str],
    pub factory: &'static str,
    pub scope: Scope,
}

impl OptDef {
    pub fn label_of(&self, value: &str) -> String {
        if self.kind != Kind::Choice {
            return if value.is_empty() { "(leer)".into() } else { value.replace('\n', " · ") };
        }
        match self.values.iter().position(|v| *v == value) {
            Some(i) => self.labels[i].to_string(),
            None => value.to_string(),
        }
    }

    pub fn visible_here(&self) -> bool {
        // hat in den Einstellungen und auf der Hauptseite ein eigenes Feld
        if self.key == RDP_CLIENT {
            return false;
        }
        match self.scope {
            Scope::All => true,
            Scope::WindowsOnly => cfg!(windows),
            Scope::LinuxOnly => !cfg!(windows),
        }
    }
}

/// Womit alle RDP-Verbindungen geöffnet werden. Gilt nur zentral: Abweichungen an einer Verbindung zählen nicht.
pub const RDP_CLIENT: &str = "client";

const ON_OFF: &[&str] = &["1", "0"];
const ON_OFF_L: &[&str] = &["Ein", "Aus"];

macro_rules! b {
    ($cat:expr, $key:expr, $label:expr, $factory:expr, $desc:expr, $scope:expr) => {
        OptDef { category: $cat, key: $key, label: $label, factory: $factory, desc: $desc, kind: Kind::Choice, values: ON_OFF, labels: ON_OFF_L, scope: $scope }
    };
}
macro_rules! c {
    ($cat:expr, $key:expr, $label:expr, $factory:expr, $desc:expr, $scope:expr, $values:expr, $labels:expr) => {
        OptDef { category: $cat, key: $key, label: $label, factory: $factory, desc: $desc, kind: Kind::Choice, values: $values, labels: $labels, scope: $scope }
    };
}
macro_rules! t {
    ($cat:expr, $key:expr, $label:expr, $desc:expr, $kind:expr, $scope:expr) => {
        OptDef { category: $cat, key: $key, label: $label, factory: "", desc: $desc, kind: $kind, values: &[], labels: &[], scope: $scope }
    };
}

use Scope::*;
/// mstsc handelt NLA selbst aus; dort wirkt die Einstellung nur im eingebauten Fenster
const NLA_LABEL: &str = if cfg!(windows) { "Anmeldung auf Netzwerkebene (NLA), nur eingebautes Fenster" } else { "Anmeldung auf Netzwerkebene (NLA)" };
const NLA_SCOPE: Scope = if crate::rdpsession::available() { All } else { LinuxOnly };
const LR: &str = "Lokale Ressourcen";
const AZ: &str = "Anzeige";
const VB: &str = "Verbindung";
const ER: &str = "Erweitert";
const TE: &str = "Terminal";

#[cfg(windows)]
const CLIENT_LABELS: &[&str] = &["Windows-Remotedesktop (mstsc)", "IronRDP (eingebaut)"];
#[cfg(windows)]
const CLIENT_DESC: &str = "IronRDP kann nicht: alle Monitore gleichzeitig, Remote Credential Guard, WebAuthn, Kameras und Standort.";
#[cfg(not(windows))]
const CLIENT_LABELS: &[&str] = &["FreeRDP", "IronRDP (eingebaut)"];
#[cfg(not(windows))]
const CLIENT_DESC: &str = "IronRDP kann nicht: alle Monitore gleichzeitig, Remote Credential Guard und Smartcards.";

pub static RDP_OPTIONS: &[OptDef] = &[
    b!(LR, "clipboard", "Zwischenablage", "1", "Zwischenablage zwischen lokalem PC und Server teilen.", All),
    b!(LR, "printers", "Drucker", "1", "Lokale Drucker in der Sitzung bereitstellen.", All),
    c!(LR, "drives", "Laufwerke", "none", "Lokale Laufwerke in der Sitzung bereitstellen.", All,
       &["none", "all", "dynamic"], &["Keine", "Alle Laufwerke", "Nur später angeschlossene (z. B. USB-Sticks)"]),
    b!(LR, "smartcards", "Smartcards / Windows Hello for Business", "1", "Smartcards weiterreichen.", All),
    b!(LR, "webauthn", "WebAuthn (Passkeys, Sicherheitsschlüssel)", "1", "Passkeys und FIDO-Schlüssel in der Sitzung verwenden.", WindowsOnly),
    b!(LR, "comports", "COM-Anschlüsse", "0", "Serielle Schnittstellen weiterreichen.", WindowsOnly),
    b!(LR, "pnp", "Plug-&-Play-Geräte", "0", "Unterstützte Plug-&-Play-Geräte weiterreichen.", WindowsOnly),
    b!(LR, "camera", "Kameras", "0", "Lokale Kameras bereitstellen.", WindowsOnly),
    b!(LR, "location", "Standort", "0", "Standort an die Sitzung weitergeben.", WindowsOnly),
    c!(LR, "audio", "Audiowiedergabe", "0", "Wo der Ton der Sitzung abgespielt wird.", All,
       &["0", "1", "2"], &["Auf diesem Computer", "Auf dem Remotecomputer", "Nicht wiedergeben"]),
    b!(LR, "mic", "Mikrofon", "0", "Lokales Mikrofon in der Sitzung verwenden.", All),
    c!(LR, "keyboard", "Windows-Tastenkombinationen", "2", "Wo Tastenkombinationen wie Alt+Tab wirken.", All,
       &["0", "1", "2"], &["Auf diesem Computer", "Auf dem Remotecomputer", "Nur im Vollbildmodus"]),
    c!(AZ, "screenmode", "Anzeige", "2", "Vollbild oder Fenster.", All, &["2", "1"], &["Vollbild", "Fenster"]),
    c!(AZ, "resolution", "Auflösung", "auto", "Größe der Sitzung.", All,
       &["auto", "1280x720", "1366x768", "1440x900", "1600x900", "1680x1050", "1920x1080", "1920x1200", "2560x1440"],
       &["Automatisch", "1280 × 720", "1366 × 768", "1440 × 900", "1600 × 900", "1680 × 1050", "1920 × 1080", "1920 × 1200", "2560 × 1440"]),
    b!(AZ, "multimon", "Alle Monitore verwenden", "0", "Sitzung über alle lokalen Monitore.", All),
    b!(AZ, "dynres", "Auflösung bei Fenstergröße anpassen", "1", "Sitzung passt sich der Fenstergröße an.", All),
    b!(AZ, "smartsizing", "Inhalt skalieren (Smart Sizing)", "0", "Inhalt ins Fenster einpassen.", All),
    b!(AZ, "connbar", "Verbindungsleiste im Vollbild", "1", "Leiste oben im Vollbildmodus anzeigen.", All),
    c!(AZ, "bpp", "Farbtiefe", "32", "Farbtiefe der Sitzung.", All, &["32", "24", "16", "15"], &["32 Bit", "24 Bit", "16 Bit", "15 Bit"]),
    c!(VB, RDP_CLIENT, "RDP öffnen mit", "system", CLIENT_DESC, All, &["system", "builtin"], CLIENT_LABELS),
    b!(VB, "admin", "Administratorsitzung (/admin)", "0", "Mit der Administrator-/Konsolensitzung verbinden.", All),
    c!(VB, "logon", "Anmeldeverfahren", "normal",
       "Normal: Zugangsdaten werden übergeben. Restricted Admin / Remote Credential Guard: Anmeldung ohne Kennwortübergabe.", All,
       &["normal", "restricted", "remoteguard"], &["Normal (Zugangsdaten übergeben)", "Restricted Admin", "Remote Credential Guard"]),
    b!(VB, "nla", NLA_LABEL, "1",
       "Aus nur für Server ohne NLA, z. B. Linux mit xrdp: Das Kennwort wird dann nicht übergeben, die Anmeldung erfolgt auf dem Bildschirm des Servers.", NLA_SCOPE),
    c!(VB, "authlevel", "Wenn die Serverauthentifizierung fehlschlägt", "2",
       "Unbekanntes Serverzertifikat. Unter Linux: Warnen = beim ersten Mal annehmen (TOFU).", All,
       &["2", "1", "0"], &["Warnen", "Nicht verbinden", "Ohne Warnung verbinden"]),
    b!(VB, "reconnect", "Automatisch wiederverbinden", "1", "Bei Verbindungsabbruch neu verbinden.", All),
    c!(VB, "experience", "Verbindungsqualität", "7", "Optimierung der Übertragung.", All,
       &["7", "6", "4", "2", "1"], &["Automatisch erkennen", "LAN", "Breitband (hoch)", "Langsames Breitband", "Modem"]),
    t!(VB, "gateway", "RD-Gateway (Server)", "Leer = kein Gateway. Beispiel: gateway.firma.de", Kind::Text, All),
    b!(VB, "gatewaycreds", "Gateway mit denselben Zugangsdaten", "1", "Dieselben Zugangsdaten für Gateway und Server.", WindowsOnly),
    t!(ER, "extra", "Zusätzliche .rdp-Einstellungen", "Je Zeile eine Einstellung im .rdp-Format, z. B.  disable wallpaper:i:1", Kind::MultiText, WindowsOnly),
    t!(ER, "freerdpextra", "Zusätzliche FreeRDP-Parameter", "Werden an xfreerdp angehängt, z. B.  /scale:140 /gfx:avc444", Kind::Text, LinuxOnly),
];

#[cfg(windows)]
const TERM_LABELS: &[&str] = &["Windows Terminal (Tab im gemeinsamen Fenster)", "Windows Terminal (eigenes Fenster)", "Konsolenfenster"];
#[cfg(not(windows))]
const TERM_LABELS: &[&str] = &["Konsole (neuer Tab)", "Konsole (eigenes Fenster)", "Anderes Terminal (x-terminal-emulator/xterm)"];

pub static SSH_OPTIONS: &[OptDef] = &[
    c!(TE, "terminal", "Öffnen in", "wt-tab", "Wo die SSH-Sitzung geöffnet wird.", All, &["wt-tab", "wt-window", "console"], TERM_LABELS),
    b!(TE, "autofill", "Kennwort/Passphrase automatisch eingeben", "1", "Gespeichertes Kennwort bzw. Passphrase je einmal über SSH_ASKPASS übergeben.", All),
    c!(TE, "keeppause", "Fenster nach Fehler offen lassen", "1", "Bei Verbindungsfehlern bleibt das Fenster offen.", All, &["1", "0"], &["Ja", "Nein"]),
    c!(VB, "hostkey", "Unbekannte Hostschlüssel", "ask", "Server, die noch nicht in known_hosts stehen.", All,
       &["ask", "accept-new", "no"], &["Nachfragen", "Neue automatisch annehmen", "Nicht prüfen (unsicher)"]),
    c!(VB, "keepalive", "Keepalive", "30", "Regelmäßiges Lebenszeichen.", All,
       &["0", "15", "30", "60", "120"], &["Aus", "alle 15 Sekunden", "alle 30 Sekunden", "alle 60 Sekunden", "alle 120 Sekunden"]),
    b!(VB, "compression", "Komprimierung (-C)", "0", "Datenstrom komprimieren.", All),
    b!(VB, "agentfwd", "Agent-Weiterleitung (-A)", "0", "SSH-Agent weiterreichen – nur bei vertrauenswürdigen Servern.", All),
    b!(VB, "x11", "X11-Weiterleitung (-X)", "0", "Grafische Programme weiterleiten.", All),
    t!(VB, "jump", "Jump-Host (-J)", "Leer = direkt. Beispiel: admin@bastion.firma.de:22", Kind::Text, All),
    t!(VB, "forwards", "Portweiterleitungen", "Je Zeile:  L 8080:localhost:80  |  R 9000:localhost:9000  |  D 1080", Kind::MultiText, All),
    t!(ER, "command", "Befehl nach der Anmeldung", "Wird auf dem Server ausgeführt (mit -t). Leer = normale Shell.", Kind::Text, All),
    t!(ER, "extra", "Zusätzliche ssh-Parameter", "Unverändert an ssh übergeben, z. B.  -o Ciphers=aes256-gcm@openssh.com", Kind::Text, All),
];

pub fn for_kind(kind: &str) -> &'static [OptDef] {
    match kind {
        RDP => RDP_OPTIONS,
        RUSTDESK => &[],
        _ => SSH_OPTIONS,
    }
}

pub fn find(kind: &str, key: &str) -> Option<&'static OptDef> {
    for_kind(kind).iter().find(|o| o.key == key)
}

pub fn fill_factory_defaults(d: &mut VaultData) {
    d.rdp_defaults = RDP_OPTIONS.iter().map(|o| Setting { key: o.key.into(), value: o.factory.into() }).collect();
    d.ssh_defaults = SSH_OPTIONS.iter().map(|o| Setting { key: o.key.into(), value: o.factory.into() }).collect();
}

/// Neue Optionen mit Werkseinstellung ergänzen (unbekannte Schlüssel bleiben erhalten)
pub fn upgrade(d: &mut VaultData) {
    for o in RDP_OPTIONS {
        if get_setting(&d.rdp_defaults, o.key).is_none() {
            d.rdp_defaults.push(Setting { key: o.key.into(), value: o.factory.into() });
        }
    }
    for o in SSH_OPTIONS {
        if get_setting(&d.ssh_defaults, o.key).is_none() {
            d.ssh_defaults.push(Setting { key: o.key.into(), value: o.factory.into() });
        }
    }
}

pub fn default_value(d: &VaultData, kind: &str, key: &str) -> String {
    if let Some(v) = get_setting(d.defaults_for(kind), key) {
        return v.to_string();
    }
    find(kind, key).map(|o| o.factory.to_string()).unwrap_or_default()
}

pub fn effective(d: &VaultData, c: &Connection, key: &str) -> String {
    match get_setting(&c.options, key) {
        Some(v) if key != RDP_CLIENT => v.to_string(),
        _ => default_value(d, &c.kind, key),
    }
}

/// Wirksame Werte einer Verbindung (für Start im Hintergrund unabhängig vom Tresor)
#[derive(Clone)]
pub struct Resolved(pub Vec<(String, String)>);

impl Resolved {
    pub fn new(d: &VaultData, c: &Connection) -> Self {
        let mut v: Vec<(String, String)> = for_kind(&c.kind).iter().map(|o| (o.key.to_string(), effective(d, c, o.key))).collect();
        for s in &c.options {
            if !v.iter().any(|(k, _)| k == &s.key) {
                v.push((s.key.clone(), s.value.clone()));
            }
        }
        Resolved(v)
    }

    pub fn get(&self, key: &str) -> &str {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
    }

    /// Wert nur für diesen Start ändern
    pub fn set(&mut self, key: &str, value: &str) {
        self.0.retain(|(k, _)| k != key);
        self.0.push((key.into(), value.into()));
    }
}
