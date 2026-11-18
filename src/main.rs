// Remote Manager – RDP & SSH (Windows + Linux/KDE)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod askpass;
mod dialogs;
mod pmui;
mod icon;
mod widgets;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Von ssh als SSH_ASKPASS aufgerufen
    if std::env::var_os("RM_ASKPASS_PORT").is_some() && args.len() >= 2 && args[1] != "--vault" {
        std::process::exit(askpass::run(&args[1..].join(" ")));
    }

    let mut vault_path = rmcore::paths::default_vault();
    if let Some(i) = args.iter().position(|a| a == "--vault") {
        if let Some(p) = args.get(i + 1) {
            vault_path = rmcore::paths::absolute(&PathBuf::from(p));
        }
    }

    // Nur eine Instanz je Tresor (sonst überschreiben sich die Änderungen). Die Sperrdatei gilt unter den Rust-Starts; unter
    // Windows zusätzlich Mutex und Signal gemeinsam mit der C#-Version – ein zweiter Start holt das laufende Fenster nach vorn.
    let (id, _) = rmcore::vault::path_id(&vault_path);
    let lock_path = rmcore::paths::local_dir().join(format!("instance-{id}.lock"));
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path);
    let lock = lock.ok().filter(|f| f.try_lock().is_ok());
    #[cfg(windows)]
    match rmcore::platform::claim_instance(&vault_path) {
        // Rust läuft schon und holt sein Fenster selbst nach vorn
        Err(()) if lock.is_none() => return,
        Err(()) => {
            info("Für diesen Tresor ist bereits die C#-Version des Remote Managers geöffnet.\n\nBeide gleichzeitig würden sich gegenseitig Änderungen überschreiben – bitte dort weiterarbeiten oder sie zuerst beenden.");
            return;
        }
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
        info("Der Remote Manager läuft für diesen Tresor bereits.");
        return;
    };

    std::thread::spawn(rmcore::launch::sweep_leftovers);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Remote Manager – RDP & SSH")
            .with_app_id("remote-manager")
            .with_inner_size(widgets::START_SIZE)
            .with_min_inner_size(widgets::MIN_SIZE)
            .with_icon(widgets::app_icon()),
        ..Default::default()
    };
    let _ = eframe::run_native("remote-manager", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, vault_path)))));
}

fn info(text: &str) {
    rfd::MessageDialog::new().set_title("Remote Manager").set_description(text).set_level(rfd::MessageLevel::Info).show();
}
