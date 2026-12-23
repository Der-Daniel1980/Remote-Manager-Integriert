//! Laufwerke, Drucker, Smartcards und Anschlüsse dieses Rechners in der Sitzung

use crate::plan::Wants;
use ironrdp_client::rdp::RdpClient;

/// Hält, was für die Dauer der Sitzung leben muss
#[derive(Default)]
pub struct Devices {
    #[cfg(windows)]
    _watcher: Option<ironrdp_rdpdr_native::LogicalDriveWatcher>,
}

#[cfg(windows)]
pub fn attach(client: RdpClient, wants: &Wants) -> (RdpClient, Devices, Vec<String>) {
    use ironrdp_client::rdp::RdpInputEvent;
    use ironrdp_rdpdr_native::*;
    let list: Vec<&str> = wants.drives.split(';').map(str::trim).filter(|d| !d.is_empty()).collect();
    let all = list.contains(&"*");
    let dynamic = all || list.iter().any(|d| d.eq_ignore_ascii_case("DynamicDrives"));
    if list.is_empty() && !wants.printers && !wants.smartcards && !wants.ports {
        return (client, Devices::default(), vec![]);
    }
    let mut notes = vec![];
    let letters = list.iter().filter(|d| d.len() <= 3).filter_map(|d| d.chars().next());
    let selection = LogicalDriveSelection::from_letters(all, letters);
    let build = || -> Result<WindowsRdpdrBackendFactory, String> {
        let mut f = WindowsRdpdrBackendFactory::from_drives(vec![]).map_err(|e| e.to_string())?;
        if !list.is_empty() {
            f = f.with_logical_drives(selection.clone()).map_err(|e| e.to_string())?.with_dynamic_drives(dynamic);
        }
        f = f.with_smartcard(wants.smartcards);
        if wants.printers {
            f = f.with_printer_redirection(WindowsPrinterRedirection::new(WindowsPrinterSelection::All));
        }
        if wants.ports {
            f = f.with_port_redirection(WindowsPortRedirection::all());
        }
        Ok(f)
    };
    let client = match build() {
        Ok(f) => client.with_rdpdr_backend_factory(Box::new(f)),
        Err(e) => return (client, Devices::default(), vec![format!("Laufwerke und Geräte stehen nicht zur Verfügung: {e}")]),
    };
    let watcher = dynamic.then(|| {
        let input = client.input_sender();
        LogicalDriveWatcher::spawn(selection, move |change| {
            let event = match change {
                LogicalDriveChange::Arrived(d) => RdpInputEvent::AddRdpdrDrive { device_id: d.device_id(), name: d.display_name() },
                LogicalDriveChange::Removed(d) => RdpInputEvent::RemoveRdpdrDrive { device_id: d.device_id() },
            };
            input.rdpdr_drive_hotplug_available() && input.try_send(event).is_ok()
        })
    });
    let watcher = match watcher {
        Some(Err(e)) => {
            notes.push(format!("Später angeschlossene Laufwerke erscheinen nicht: {e}"));
            None
        }
        w => w.and_then(Result::ok),
    };
    (client, Devices { _watcher: watcher }, notes)
}

/// Dieser Ordner im Benutzerordner wird unter Linux statt der Laufwerke freigegeben
#[cfg(target_os = "linux")]
const SHARED_FOLDER: &str = "Remote-Austausch";

/// Unter Linux gibt es keine Laufwerksbuchstaben. Freigegeben wird ein eigener Ordner und nicht der ganze Benutzerordner: Darin liegen
/// Schlüssel und Kennwörter, die den Server nichts angehen. Gedruckt wird über CUPS.
#[cfg(target_os = "linux")]
pub fn attach(client: RdpClient, wants: &Wants) -> (RdpClient, Devices, Vec<String>) {
    use ironrdp_rdpdr_native::{backend::NixRdpdrBackendFactory, printer::PrintTarget};
    let mut notes = vec![];
    if wants.ports {
        notes.push("Serielle Anschlüsse kann das eingebaute RDP-Fenster unter Linux nicht weitergeben.".into());
    }
    let home = std::env::var("HOME").ok().filter(|h| std::path::Path::new(h).is_dir());
    let mut drive = None;
    if let Some(folder) = home.as_ref().filter(|_| !wants.drives.is_empty()).map(|h| std::path::Path::new(h).join(SHARED_FOLDER)) {
        match std::fs::create_dir_all(&folder) {
            Ok(()) => {
                notes.push(format!("Der Server sieht als Laufwerk nur den Ordner „{SHARED_FOLDER}“ in deinem Benutzerordner."));
                drive = folder.to_str().map(str::to_string);
            }
            Err(e) => notes.push(format!("Der Ordner {} ließ sich nicht anlegen, es wird kein Laufwerk freigegeben: {e}", folder.display())),
        }
    }
    if drive.is_none() && !wants.printers {
        return (client, Devices::default(), notes);
    }
    let mut f = NixRdpdrBackendFactory::new(drive.clone().unwrap_or_else(|| "/nonexistent".into()));
    if drive.is_some() {
        f = f.with_drive(1, SHARED_FOLDER.into());
    }
    if wants.printers {
        f = f.with_printer("Standarddrucker".into(), PrintTarget::DefaultPrinter);
    }
    (client.with_rdpdr_backend_factory(Box::new(f)), Devices::default(), notes)
}
