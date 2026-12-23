//! remote-manager-integriert-cli: Kommandozeile des Remote Managers für Skripte und KI-Agenten (docs/AUTOMATION.md §2).
//! `mcp` ist der MCP-Server für Claude (docs/CLAUDE-ZUGRIFF.md). Alles andere gibt genau ein JSON-Objekt in einer Zeile aus (UTF-8 ohne BOM, Zeilenende LF); der Exit-Code nennt die Art des Fehlers.
//! Die Arbeit steckt in `rmcore::cli` – dort laufen auch die Tests.

use std::io::Write;

fn main() {
    // Bei einem Programmfehler steht sonst der Text der Panik auf stderr und stdout bliebe leer
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(vault) = rmcore::cli::mcp_vault(&args) {
        rmcore::ki::mcp::run(rmcore::ki::kanal::Ort::of(&vault), std::io::stdin().lock(), Box::new(std::io::stdout()));
        return;
    }
    let (code, json) = std::panic::catch_unwind(|| rmcore::cli::run(&args, &mut std::io::stdin()))
        .unwrap_or_else(|_| (1, r#"{"ok":false,"error":{"code":"error","message":"Interner Fehler im Programm."}}"#.to_string()));
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(json.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    std::process::exit(code);
}
