//! Warum eine Verbindung nicht zustande kam oder endete, in verständlichen Worten

use ironrdp_connector::{ConnectorError, ConnectorErrorKind};
use ironrdp_pdu::nego::FailureCode;
use std::error::Error;
use std::io::ErrorKind as Io;

#[derive(Debug, PartialEq)]
pub enum Why {
    /// Benutzer oder Kennwort stimmen nicht: noch einmal fragen
    Login(String),
    /// Der Server kann keine Anmeldung auf Netzwerkebene
    NoNla,
    Text(String),
}

fn text(t: &str) -> Why {
    Why::Text(t.into())
}

/// NTSTATUS bzw. Win32-Code, mit dem der Server die Anmeldung ablehnt
fn status(code: u32) -> Option<Why> {
    // HRESULT_FROM_NT / HRESULT_FROM_WIN32 auf denselben Nenner bringen
    let code = if code & 0xF000_0000 == 0xD000_0000 { code & !0x1000_0000 } else { code };
    Some(match code {
        0xC000006D | 0xC000006A | 0xC0000064 | 0x8007052E => Why::Login("Benutzername oder Kennwort ist falsch.".into()),
        0xC0000234 | 0x80070775 => text("Das Benutzerkonto ist gesperrt."),
        0xC0000072 | 0x80070533 => text("Das Benutzerkonto ist deaktiviert."),
        0xC0000193 | 0x80070701 => text("Das Benutzerkonto ist abgelaufen."),
        0xC0000071 | 0x80070532 => text("Das Kennwort ist abgelaufen und muss erst geändert werden."),
        0xC0000224 | 0x80070773 => text("Das Kennwort muss vor der ersten Anmeldung geändert werden."),
        0xC000006E | 0x8007052F => text("Eine Einschränkung des Benutzerkontos verhindert die Anmeldung, zum Beispiel ein leeres Kennwort."),
        0xC000006F | 0x80070530 => text("Die Anmeldung ist zu dieser Uhrzeit nicht erlaubt."),
        0xC0000070 | 0x80070531 => text("Dieser Benutzer darf sich an diesem Rechner nicht anmelden."),
        0xC000015B | 0x80070569 => text("Dieser Benutzer darf sich auf dem Rechner nicht per Remotedesktop anmelden."),
        0xC000005E | 0x8007051F | 0x80090311 => text("Der Anmeldeserver der Domäne ist nicht erreichbar."),
        0xC0000418 | 0x80090302 => text("Der Server lässt die Anmeldung mit Kennwort über NTLM nicht zu, er verlangt Kerberos."),
        0xC0000022 | 0x80070005 => text("Der Server hat die Anmeldung abgelehnt."),
        0xC0000133 | 0x80090324 => text("Die Uhren dieses Rechners und des Servers weichen zu stark voneinander ab."),
        _ => return None,
    })
}

fn io(e: &std::io::Error, encrypted: bool) -> Option<Why> {
    let raw = e.raw_os_error();
    Some(match e.kind() {
        Io::TimedOut | Io::HostUnreachable | Io::NetworkUnreachable | Io::ConnectionRefused | Io::AddrNotAvailable | Io::NetworkDown => {
            text("Der Rechner ist nicht erreichbar. Bitte prüfen, ob er läuft, ob Remotedesktop dort eingeschaltet ist und ob Port, Netzwerk, VPN und Firewall stimmen.")
        }
        // WSAHOST_NOT_FOUND, WSATRY_AGAIN, WSANO_DATA
        _ if matches!(raw, Some(11001 | 11002 | 11004)) || e.to_string().contains("failed to lookup address") => {
            text("Der Rechnername wurde nicht gefunden. Bitte Schreibweise, Netzwerk und VPN prüfen.")
        }
        Io::ConnectionReset | Io::ConnectionAborted | Io::BrokenPipe | Io::UnexpectedEof => {
            text(if encrypted { "Der Server hat die Verbindung während der Anmeldung getrennt." } else { "Der Server hat die Verbindung sofort wieder getrennt. Antwortet dort wirklich Remotedesktop?" })
        }
        _ => return None,
    })
}

pub fn connect(e: &ConnectorError, nla: bool) -> Why {
    match e.kind() {
        ConnectorErrorKind::Negotiation(f) => {
            let code = f.code();
            if nla && [FailureCode::SSL_REQUIRED_BY_SERVER, FailureCode::SSL_NOT_ALLOWED_BY_SERVER].contains(&code) {
                return Why::NoNla;
            }
            if code == FailureCode::HYBRID_REQUIRED_BY_SERVER {
                return text("Der Server verlangt die Anmeldung auf Netzwerkebene (NLA). Bitte diese Einstellung bei der Verbindung wieder einschalten.");
            }
            if code == FailureCode::SSL_CERT_NOT_ON_SERVER {
                return text("Der Server hat kein Zertifikat für die verschlüsselte Verbindung.");
            }
        }
        ConnectorErrorKind::Credssp(s) => {
            if let Some(w) = s.nstatus.and_then(|n| status(n.0)).or_else(|| status(s.error_type as u32)) {
                return w;
            }
            if s.error_type == sspi::ErrorKind::LogonDenied {
                return Why::Login("Benutzername oder Kennwort ist falsch.".into());
            }
        }
        ConnectorErrorKind::AccessDenied => return Why::Login("Der Server hat die Anmeldung abgelehnt.".into()),
        _ => {}
    }
    let mut next: Option<&(dyn Error + 'static)> = Some(e);
    let mut encrypted = false;
    while let Some(e) = next {
        let t = e.to_string();
        encrypted |= t.contains("CredSSP") || t.contains("credssp");
        if let Some(w) = e.downcast_ref::<std::io::Error>().and_then(|e| io(e, encrypted)) {
            return w;
        }
        next = e.source();
    }
    Why::Text(format!("Die Verbindung kam nicht zustande.\n\n({})", chain(e)))
}

/// Meldung samt Ursachen; Stellen im Quelltext der Bibliothek sagen dem Benutzer nichts
pub fn chain(e: &(dyn Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut next = Some(e);
    while let Some(e) = next {
        let t = e.to_string();
        let t = match t.strip_prefix('[').and_then(|r| r.split_once("] ")) {
            Some((place, rest)) => format!("{}: {rest}", place.split(" @ ").next().unwrap_or(place)),
            None => t,
        };
        if !parts.iter().any(|p| p.contains(&t)) {
            parts.push(t);
        }
        next = e.source();
    }
    parts.join(": ")
}

/// Grund, den der Server beim Trennen nennt; `None` = ordentlich beendet
pub fn ended(code: u32) -> Option<String> {
    let t = match code {
        // getrennt oder abgemeldet, vom Benutzer selbst oder einem Verwalter
        0x0 | 0x2 | 0xB | 0xC => return None,
        0x1 => "Die Sitzung wurde von einem Verwalter getrennt.",
        0x3 => "Die Sitzung wurde wegen Untätigkeit getrennt.",
        0x4 => "Die Zeit für die Anmeldung oder die Sitzung ist abgelaufen.",
        0x5 => "Die Sitzung wurde von einer anderen Anmeldung übernommen.",
        0x6 => "Der Server hat nicht genug Arbeitsspeicher für die Sitzung.",
        0x7 => "Der Server hat die Verbindung abgelehnt.",
        0x9 => "Dieser Benutzer darf sich auf dem Rechner nicht per Remotedesktop anmelden.",
        0xA => "Der Server nimmt keine gespeicherten Anmeldedaten an.",
        0x19 => "Der Server wird heruntergefahren.",
        0x1A => "Der Server startet neu.",
        0x1C => "Die Sitzung wurde gesperrt.",
        0x100..=0x10A => "Der Server hat keine Lizenz für diese Verbindung (Remotedesktop-Lizenzierung).",
        0x400..=0x412 => "Der Verbindungsbroker konnte die Sitzung keinem Rechner zuordnen.",
        _ => return Some(format!("Der Server hat die Sitzung beendet (Code 0x{code:X}).")),
    };
    Some(t.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logon_errors() {
        assert!(matches!(status(0xC000006D), Some(Why::Login(_))));
        assert!(matches!(status(0x8007052E), Some(Why::Login(_))));
        assert_eq!(status(0xD0000234), status(0xC0000234), "HRESULT_FROM_NT");
        assert!(matches!(status(0xC0000224), Some(Why::Text(t)) if t.contains("geändert")));
        assert_eq!(status(0x12345678), None);
    }

    #[test]
    fn network_errors() {
        let e = |k: Io| io(&std::io::Error::from(k), false);
        assert!(matches!(e(Io::ConnectionRefused), Some(Why::Text(t)) if t.contains("nicht erreichbar")));
        assert!(matches!(e(Io::ConnectionReset), Some(Why::Text(t)) if t.contains("wirklich Remotedesktop")));
        assert_eq!(e(Io::Other), None);
        assert!(matches!(io(&std::io::Error::from_raw_os_error(11001), false), Some(Why::Text(_))));
        let e = std::io::Error::other("failed to lookup address information: Name or service not known");
        assert!(matches!(io(&e, false), Some(Why::Text(t)) if t.contains("Rechnername")));
    }

    #[test]
    fn no_source_paths() {
        let e = std::io::Error::other("[read step @ /home/x/src/rdp.rs:12] custom error");
        assert_eq!(chain(&e), "read step: custom error");
    }

    #[test]
    fn endings() {
        assert_eq!(ended(0xC), None);
        assert!(ended(0x5).unwrap().contains("übernommen"));
        assert!(ended(0x10CA).unwrap().contains("0x10CA"));
    }
}
