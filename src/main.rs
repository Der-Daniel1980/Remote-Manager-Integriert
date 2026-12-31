// Remote Manager Integriert – RDP, SSH und (als Modul) RustDesk (Windows + Linux/KDE)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod askpass;
mod dialogs;
mod gruppen;
mod online;
mod pmui;
mod rdpui;
mod rdui;
mod icon;
#[cfg(rustdesk_kern)]
mod anmeldung;
#[cfg(rustdesk_kern)]
mod dateien;
#[cfg(any(rustdesk_kern, rdp_kern))]
mod fernbild;
#[cfg(rustdesk_kern)]
mod hostrun;
#[cfg(rustdesk_kern)]
mod hostwin;
#[cfg(ki_kern)]
mod kibild;
#[cfg(ki_kern)]
mod kisitzung;
#[cfg(rdp_kern)]
mod rdpwin;
#[cfg(rustdesk_kern)]
mod sessionui;
#[cfg(rustdesk_kern)]
mod terminal;
mod widgets;

use rmcore::update::{Updater, einspielen};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Von ssh als SSH_ASKPASS aufgerufen
    if std::env::var_os("RM_ASKPASS_PORT").is_some() && args.len() >= 2 && args[1] != "--vault" {
        std::process::exit(askpass::run(&args[1..].join(" ")));
    }

    // Updates (docs/UPDATE.md): kurze Aufrufe durch den Helfer und der Helfer selbst
    if args.get(1).is_some_and(|a| a == einspielen::SAY_VERSION) {
        return println!("{}", env!("CARGO_PKG_VERSION"));
    }
    if args.get(1).is_some_and(|a| a == einspielen::SWITCH) {
        return einspielen::run_helper(&rmcore::paths::local_dir(), &args);
    }

    // Fenster einer eingebauten RustDesk-Sitzung: eigener Prozess, ohne Tresor
    #[cfg(rustdesk_kern)]
    if args.get(1).is_some_and(|a| a == rmcore::session::SWITCH) {
        return sessionui::run();
    }
    #[cfg(rdp_kern)]
    if args.get(1).is_some_and(|a| a == rmcore::rdpsession::SWITCH) {
        return rdpwin::run();
    }
    // Sitzung ohne Fenster für Claude
    #[cfg(ki_kern)]
    if args.get(1).is_some_and(|a| a == rmcore::ki::SWITCH) {
        return kisitzung::run();
    }
    // Diesen PC freigeben: der Prozess dafür und seine Fenster
    #[cfg(rustdesk_kern)]
    if args.get(1).is_some_and(|a| a == rmcore::host::SWITCH) {
        return hostrun::run();
    }
    #[cfg(rustdesk_kern)]
    if args.get(1).is_some_and(|a| a == rmcore::host::WINDOW_SWITCH) {
        return hostwin::run();
    }

    if args.get(1).is_some_and(|a| a == einspielen::PROBE) {
        return probe();
    }

    let updater = Updater::new(&rmcore::paths::local_dir(), true);
    if einspielen::wait_for_helper(updater.place(), &args) {
        return;
    }

    let mut vault_path = rmcore::paths::default_vault();
    if let Some(i) = args.iter().position(|a| a == "--vault") {
        if let Some(p) = args.get(i + 1) {
            vault_path = rmcore::paths::absolute(&PathBuf::from(p));
        }
    }

    // Nur eine Instanz je Tresor (sonst überschreiben sich die Änderungen). Unter Windows zusätzlich Mutex und Signal: ein
    // zweiter Start holt damit das laufende Fenster nach vorn.
    let (id, _) = rmcore::vault::path_id(&vault_path);
    let lock_path = rmcore::paths::local_dir().join(format!("instance-{id}.lock"));
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path);
    let lock = lock.ok().filter(|f| f.try_lock().is_ok());
    #[cfg(windows)]
    match rmcore::platform::claim_instance(&vault_path) {
        // läuft schon und holt sein Fenster selbst nach vorn
        Err(()) => return updater.confirm(),
        Ok(Some(activation)) if lock.is_some() => {
            std::thread::spawn(move || {
                while activation.wait() {
                    rmcore::platform::raise_own_window();
                }
            });
        }
        Ok(_) => {}
    }
    let Some(_lock) = lock else {
        updater.confirm();
        info("Remote Manager Integriert läuft für diesen Tresor bereits.");
        return;
    };
    if einspielen::at_start(updater.place(), &args) {
        return;
    }
    // ein dabei verworfenes Update soll nicht mehr angeboten werden
    let updater = Updater::new(&rmcore::paths::local_dir(), true);

    std::thread::spawn(rmcore::launch::sweep_leftovers);

    let _ = eframe::run_native("remote-manager-integriert", options(true), Box::new(move |cc| Ok(Box::new(app::App::new(cc, vault_path, updater, args)))));
}

fn options(visible: bool) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(widgets::WINDOW_TITLE)
            .with_app_id("remote-manager-integriert")
            .with_inner_size(widgets::START_SIZE)
            .with_min_inner_size(widgets::MIN_SIZE)
            .with_icon(widgets::app_icon())
            .with_visible(visible),
        ..Default::default()
    }
}

/// Startet das Programm auf diesem Rechner? Fenster und Grafik werden angelegt, aber nie gezeigt; es gibt keinen Tresor und keine Anfrage
/// ins Netz. Scheitert etwas, bleibt die Version ungenannt.
fn probe() {
    let nothing = std::env::temp_dir().join(format!("rm-probestart-{}", rmcore::model::new_id()));
    let updater = Updater::new(&nothing, false);
    let _ = eframe::run_native(
        "remote-manager-integriert",
        options(false),
        Box::new(move |cc| {
            drop(app::App::new(cc, nothing.join("leer.rmv"), updater, Vec::new()));
            println!("{}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0)
        }),
    );
}

fn info(text: &str) {
    rfd::MessageDialog::new().set_title(widgets::APP_NAME).set_description(text).set_level(rfd::MessageLevel::Info).show();
}
