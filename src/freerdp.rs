//! RDP unter Linux: wertet aus, warum FreeRDP sich beendet hat, und entscheidet, ob eine Rückfrage weiterhilft
//! (Kennwort, geändertes Zertifikat, Server ohne NLA). FreeRDP selbst kann nicht fragen, weil es ohne Terminal läuft.
//! Nur Textauswertung, daher auf jedem System testbar. Geprüft mit FreeRDP 2.11 und 3 (docs/RDP-LINUX.md).

use std::path::{Component, Path, PathBuf};

/// Was der Benutzer beantworten muss, damit die Verbindung klappt
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// Benutzer und Kennwort; `error` ist beim ersten Fragen leer
    Login { error: String },
    /// Das gemerkte Zertifikat passt nicht mehr; `store` ist die Datei, in der FreeRDP das alte gemerkt hat
    Certificate { fingerprint: String, store: PathBuf },
    /// Der Server kann keine Anmeldung auf Netzwerkebene
    NoNla,
}

#[derive(Debug, PartialEq)]
pub enum End {
    /// ordentlich beendet (Fenster geschlossen, abgemeldet)
    Quiet,
    Ask(Question),
    Error(String),
}

/// Womit gestartet wurde
pub struct Started {
    /// mit Anmeldung auf Netzwerkebene, also mit Kennwort
    pub nla: bool,
    /// Einstellung „Warnen“: unbekannte Zertifikate beim ersten Mal annehmen
    pub tofu: bool,
    pub seconds: u64,
}

/// `code`: Endcode von xfreerdp, None = durch ein Signal beendet. `err`: die letzten Zeilen der Fehlerausgabe.
pub fn end(code: Option<i32>, err: &str, s: &Started) -> End {
    if s.seconds < 20 && err.lines().any(microphone_failed) {
        return End::Error("Das Mikrofon lässt sich auf diesem Rechner nicht öffnen, deshalb hat FreeRDP die Verbindung beendet.\n\nBitte in den Einstellungen der Verbindung „Mikrofon“ ausschalten.".into());
    }
    let Some(code) = code else { return End::Quiet };
    // 1/2/11/12: getrennt oder abgemeldet, vom Server oder vom Benutzer
    if [0, 1, 2, 11, 12].contains(&code) {
        return End::Quiet;
    }
    let name = reason(err).unwrap_or(match code {
        133 => "SECURITY_NEGO_CONNECT_FAILED",
        134 => "LOGON_FAILURE",
        141 => "CONNECT_FAILED",
        143 => "TLS_CONNECT_FAILED",
        145 => "CONNECT_CANCELLED",
        _ => "",
    });
    let text = match name {
        "CONNECT_CANCELLED" => return End::Quiet,
        "LOGON_FAILURE" | "WRONG_PASSWORD" | "AUTHENTICATION_FAILED" | "NO_OR_MISSING_CREDENTIALS" if s.nla => {
            return End::Ask(Question::Login { error: "Benutzername oder Kennwort ist falsch.".into() });
        }
        "SECURITY_NEGO_CONNECT_FAILED" if s.nla => return End::Ask(Question::NoNla),
        "SECURITY_NEGO_CONNECT_FAILED" | "HYBRID_REQUIRED_BY_SERVER" => {
            "Der Server verlangt die Anmeldung auf Netzwerkebene (NLA). Bitte diese Einstellung bei der Verbindung wieder einschalten."
        }
        "TLS_CONNECT_FAILED" => {
            if let Some(q) = changed_certificate(err).filter(|_| s.tofu) {
                return End::Ask(q);
            }
            if err.contains("certificate not trusted") {
                "Das Zertifikat des Servers ist nicht vertrauenswürdig, und die Einstellung „Wenn die Serverauthentifizierung fehlschlägt“ steht auf „Nicht verbinden“."
            } else {
                "Es kam keine verschlüsselte Verbindung (TLS) zum Server zustande."
            }
        }
        "DNS_ERROR" | "DNS_NAME_NOT_FOUND" => "Der Rechnername wurde nicht gefunden. Bitte Schreibweise, Netzwerk und VPN prüfen.",
        "CONNECT_FAILED" | "CONNECT_TRANSPORT_FAILED" => "Der Rechner ist nicht erreichbar. Bitte prüfen, ob er läuft, ob Remotedesktop dort eingeschaltet ist und ob Port, Netzwerk, VPN und Firewall stimmen.",
        "ACCOUNT_LOCKED_OUT" => "Das Benutzerkonto ist gesperrt.",
        "ACCOUNT_DISABLED" => "Das Benutzerkonto ist deaktiviert.",
        "ACCOUNT_EXPIRED" => "Das Benutzerkonto ist abgelaufen.",
        "ACCOUNT_RESTRICTION" => "Eine Einschränkung des Benutzerkontos verhindert die Anmeldung, zum Beispiel ein leeres Kennwort oder die Anmeldezeiten.",
        "PASSWORD_EXPIRED" | "PASSWORD_CERTAINLY_EXPIRED" => "Das Kennwort ist abgelaufen und muss erst geändert werden.",
        "PASSWORD_MUST_CHANGE" => "Das Kennwort muss vor der ersten Anmeldung geändert werden.",
        "LOGON_TYPE_NOT_GRANTED" | "INSUFFICIENT_PRIVILEGES" | "SERVER_INSUFFICIENT_PRIVILEGES" => "Dieser Benutzer darf sich auf dem Rechner nicht per Remotedesktop anmelden.",
        "ACCESS_DENIED" | "SERVER_DENIED_CONNECTION" => "Der Server hat die Verbindung abgelehnt.",
        "KDC_UNREACHABLE" => "Der Anmeldeserver der Domäne (Kerberos) ist nicht erreichbar.",
        "NTLM_BLOCKED" => "Der Server lässt die Anmeldung mit Kennwort über NTLM nicht zu, er verlangt Kerberos.",
        "TARGET_BOOTING" => "Der Rechner startet gerade. Bitte gleich noch einmal versuchen.",
        "DISCONNECTED_BY_OTHER_CONNECTION" => "Die Sitzung wurde von einer anderen Anmeldung übernommen.",
        "IDLE_TIMEOUT" => "Die Sitzung wurde wegen Untätigkeit getrennt.",
        "LOGON_TIMEOUT" => "Die Zeit für die Anmeldung ist abgelaufen.",
        _ if err.contains("failed to open display") => "FreeRDP findet keine grafische Oberfläche. Unter Wayland wird dafür XWayland gebraucht.",
        // unbekannter Grund: nur melden, wenn es wie ein misslungener Start aussieht
        _ if s.seconds >= 20 => return End::Quiet,
        _ => "",
    };
    let details: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
    let details = details[details.len().saturating_sub(4)..].join("\n");
    End::Error(if text.is_empty() { format!("FreeRDP hat sich mit Code {code} beendet:\n\n{details}") } else { format!("{text}\n\n(FreeRDP: Code {code}{}{name})", if name.is_empty() { "" } else { ", " }) })
}

/// Ohne Tonsystem bricht FreeRDP mit eingeschaltetem Mikrofon die ganze Sitzung ab, Version 3 mit Code 0. Mit
/// „Automatisch wiederverbinden“ versucht es das sogar endlos, deshalb beendet der Launcher es bei dieser Zeile selbst.
pub fn microphone_failed(line: &str) -> bool {
    line.contains("audin") && line.contains("reported an error")
}

/// Letzter Grund aus der Fehlerausgabe, ohne `ERRCONNECT_` bzw. `ERRINFO_`
fn reason(err: &str) -> Option<&str> {
    let (at, len) = ["ERRCONNECT_", "ERRINFO_"].iter().filter_map(|p| err.rfind(p).map(|i| (i, p.len()))).max()?;
    let rest = &err[at + len..];
    let end = rest.find(|c: char| !(c.is_ascii_uppercase() || c == '_')).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|n| !n.is_empty())
}

fn changed_certificate(err: &str) -> Option<Question> {
    let after = |text: &str| err.lines().rev().find_map(|l| l.split_once(text).map(|(_, r)| r.trim()));
    if !err.contains("HOST IDENTIFICATION") {
        return None;
    }
    let store = after("Add correct host key in ")?.split(" to get rid of").next()?;
    let fingerprint = after("sent by the remote host is ")?;
    Some(Question::Certificate { fingerprint: fingerprint.trim_end_matches('.').chars().filter(|c| c.is_ascii_hexdigit() || *c == ':').collect(), store: store.into() })
}

/// Entfernt das von FreeRDP gemerkte Zertifikat genau dieses Rechners; das neue wird beim nächsten Verbinden gemerkt.
/// `folder`: Ordner von FreeRDP (`~/.config/freerdp`). Der Pfad stammt aus einer Fehlerausgabe, in der auch Angaben des
/// Servers stehen, deshalb wird nur innerhalb dieses Ordners etwas geändert.
pub fn forget_certificate(store: &Path, folder: &Path, host: &str, port: u16) -> Result<(), String> {
    let inside = store.strip_prefix(folder).ok().filter(|r| r.components().all(|c| matches!(c, Component::Normal(_))));
    let inside = inside.ok_or("Der Speicherort der FreeRDP-Zertifikate ist unerwartet, es wurde nichts geändert.")?;
    let port = if port > 0 { port } else { 3389 };
    let host = host.trim().trim_matches(['[', ']']).to_lowercase();
    let failed = |e: std::io::Error| format!("{}: {e}", store.display());
    let file = store.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if inside == Path::new("known_hosts2") {
        // Version 2: eine Zeile je Rechner, „Rechner Port Fingerabdruck …“
        let text = std::fs::read_to_string(store).map_err(failed)?;
        let other = |l: &&str| {
            let mut w = l.split_whitespace();
            !(w.next().is_some_and(|h| h.trim_matches(['[', ']']).to_lowercase() == host) && w.next() == Some(port.to_string().as_str()))
        };
        let kept: String = text.lines().filter(other).map(|l| format!("{l}\n")).collect();
        return std::fs::write(store, kept).map_err(failed);
    }
    // Version 3: eine Datei je Rechner
    if inside.starts_with("server") && file == format!("{host}_{port}.pem") {
        return std::fs::remove_file(store).map_err(failed);
    }
    Err("Das gemerkte Zertifikat gehört zu einem anderen Rechner, es wurde nichts geändert.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NLA: Started = Started { nla: true, tofu: true, seconds: 1 };

    #[test]
    fn quiet_ends() {
        for code in [Some(0), Some(1), Some(2), Some(11), Some(12), None] {
            assert_eq!(end(code, "[ERROR] ERRCONNECT_CONNECT_FAILED [0x00020006]", &NLA), End::Quiet, "{code:?}");
        }
        assert_eq!(end(Some(145), "", &NLA), End::Quiet);
        assert_eq!(end(Some(77), "irgendwas", &Started { seconds: 60, ..NLA }), End::Quiet);
    }

    #[test]
    fn questions() {
        let v2 = "x - nla_recv_pdu:freerdp_set_last_error_ex ERRCONNECT_LOGON_FAILURE [0x00020014]\ntransport_check_fds: - -1";
        assert!(matches!(end(Some(134), v2, &NLA), End::Ask(Question::Login { error }) if !error.is_empty()));
        assert!(matches!(end(Some(134), "", &NLA), End::Ask(Question::Login { .. })), "auch nur am Code erkennbar");
        assert_eq!(end(Some(133), "[rdp_client_connect]: ERRCONNECT_SECURITY_NEGO_CONNECT_FAILED [0x0002000C]", &NLA), End::Ask(Question::NoNla));
        assert!(matches!(end(Some(133), "", &Started { nla: false, ..NLA }), End::Error(e) if e.contains("NLA")));
    }

    #[test]
    fn messages() {
        assert!(matches!(end(Some(141), "[freerdp_tcp_default_connect]: ERRCONNECT_CONNECT_FAILED [0x00020006]", &NLA), End::Error(e) if e.contains("nicht erreichbar")));
        // nach langer Zeit abgerissen: trotzdem melden
        assert!(matches!(end(Some(147), "ERRCONNECT_CONNECT_TRANSPORT_FAILED [", &Started { seconds: 900, ..NLA }), End::Error(_)));
        assert!(matches!(end(Some(5), "ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION (0x00000005)", &NLA), End::Error(e) if e.contains("übernommen")));
        assert!(matches!(end(Some(255), "eins\nzwei", &NLA), End::Error(e) if e.contains("255") && e.contains("zwei")));
        for code in [Some(0), Some(131), None] {
            assert!(matches!(end(code, "[checkChannelErrorEvent]: audin_oss_thread_func reported an error. Error was 1359", &NLA), End::Error(e) if e.contains("Mikrofon")));
        }
    }

    #[test]
    fn certificates() {
        let err = "@    WARNING: NEW HOST IDENTIFICATION!     @\nThe fingerprint for the host key sent by the remote host is 9a:53:48\nAdd correct host key in /h/.config/freerdp/server/srv1_3389.pem to get rid of this message.\ncertificate not trusted, aborting.\nERRCONNECT_TLS_CONNECT_FAILED [0x00020008]";
        let want = Question::Certificate { fingerprint: "9a:53:48".into(), store: "/h/.config/freerdp/server/srv1_3389.pem".into() };
        assert_eq!(end(Some(143), err, &NLA), End::Ask(want));
        // „Nicht verbinden“ bleibt dabei
        assert!(matches!(end(Some(143), err, &Started { tofu: false, ..NLA }), End::Error(e) if e.contains("Nicht verbinden")));
    }

    #[test]
    fn forget_only_this_host() {
        let dir = std::env::temp_dir().join(format!("rm-freerdp-{}", crate::model::new_id()));
        let folder = dir.join("freerdp");
        std::fs::create_dir_all(folder.join("server")).unwrap();
        let known = folder.join("known_hosts2");
        std::fs::write(&known, "srv1 3389 aa:bb x y\nsrv1 3390 cc x y\nsrv2 3389 dd x y\n").unwrap();
        forget_certificate(&known, &folder, "SRV1", 0).unwrap();
        assert_eq!(std::fs::read_to_string(&known).unwrap(), "srv1 3390 cc x y\nsrv2 3389 dd x y\n");

        let pem = folder.join("server").join("srv1_3389.pem");
        std::fs::write(&pem, "x").unwrap();
        assert!(forget_certificate(&pem, &folder, "srv1", 3390).is_err() && pem.exists());
        assert!(forget_certificate(&pem, &folder, "srv2", 3389).is_err() && pem.exists(), "anderer Rechner, gleicher Port");
        forget_certificate(&pem, &folder, "srv1", 3389).unwrap();
        assert!(!pem.exists());

        // außerhalb des Ordners wird nichts angefasst
        let foreign = dir.join("server_3389.pem");
        std::fs::write(&foreign, "x").unwrap();
        for p in [foreign.clone(), folder.join("server").join("..").join("..").join("server_3389.pem")] {
            assert!(forget_certificate(&p, &folder, "server", 3389).is_err());
        }
        assert!(foreign.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
