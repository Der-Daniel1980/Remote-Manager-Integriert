# Module und Fassungen

Es gibt **einen** Quellcode. Was in ein Programm kommt, bestimmen Cargo-Features:

| Feature | Inhalt | ohne dieses Modul |
|---|---|---|
| `rustdesk` | RustDesk-Kern (`kern/`), Fenster für Fernsteuerung, Dateien und Terminal, „Diesen PC freigeben“, Geräteliste, Start des installierten Clients | nichts davon in Oberfläche und Kommandozeile |
| `rdp` | RDP im eigenen Fenster mit IronRDP (`rdp/`) | RDP nur mit `mstsc` bzw. FreeRDP |
| `mcp` | Claude-Zugriff ([CLAUDE-ZUGRIFF.md](CLAUDE-ZUGRIFF.md)) | kein Eintrag in der Seitenleiste, kein Befehl `mcp` |

Voreingestellt sind alle drei. Der Tresor, SSH, Abgleich, Passwortmanager und Kommandozeile gehören immer dazu.

## 1. Die zwei Fassungen

| Fassung | Bau | Setup |
|---|---|---|
| mit RustDesk | `cargo build` | `RemoteManagerIntegriert-Setup-<Version>.exe` |
| ohne RustDesk | `cargo build --no-default-features --features rdp,mcp` | `RemoteManagerIntegriert-ohne-RustDesk-Setup-<Version>.exe` |

Beide sind dasselbe Programm mit gleichem Namen, Installationsordner und Datenordner: **Die eine ersetzt beim Installieren die andere**,
Tresor und Einstellungen bleiben. Unter „Apps“ steht bei der kleineren „(ohne RustDesk)“, im Programm unter „Info“ ebenso.

**Vorhandene RustDesk-Verbindungen gehen nicht verloren.** Der Tresor hat in beiden Fassungen dasselbe Format. Ohne RustDesk werden dessen
Verbindungen, Serverangaben und Token gelesen, abgeglichen und unverändert wieder geschrieben, nur nicht gezeigt; Startseite und Info sagen,
wie viele es sind. So können auch zwei PCs mit verschiedenen Fassungen denselben Tresor abgleichen. Das prüft `tests/fassungen.rs`.
Wer einen Ordner löscht, in dem solche Verbindungen liegen, wird vorher darauf hingewiesen.

Die Lizenz ist für beide die AGPL-3.0. Die Listen der einkompilierten Bibliotheken unterscheiden sich: `packaging/licenses` und
`packaging/licenses-ohne-rustdesk`.

## 2. Bauen

```bash
./build-windows-wsl.sh            # beide Fassungen: dist/windows und dist/windows-ohne-rustdesk
./build-windows-wsl.sh ohne       # nur die ohne RustDesk; braucht die C-Bibliotheken aus kern/native nicht
./build-linux.sh --ohne-rustdesk  # Linux, auf Wunsch mit „install“
python3 tools/licenses.py         # beide Lizenzlisten
```

`build-installer.ps1` baut danach beide Setups und schreibt beide Prüfsummen nach `dist\SHA256SUMS.txt`. `tools/kern-pruefen.sh` läuft beim Windows-Bau
mit und bricht ab, wenn in der Fassung ohne RustDesk doch Teile des Kerns stecken oder er in der anderen fehlt.

Tests immer in beiden Fassungen: `cargo test` und `cargo test --no-default-features --features rdp,mcp`.

## 3. Im Quellcode

- `build.rs` macht aus Feature und Zielsystem `cfg(rustdesk_kern)`, `cfg(rdp_kern)` und `cfg(ki_kern)`. Kern und IronRDP gibt es nur für Windows
  und Linux auf x86_64; anderswo fehlen sie auch mit eingeschaltetem Feature. An diesen `cfg` hängen ganze Dateien (`src/main.rs`).
- Oberfläche und Kommandozeile fragen Konstanten in `src/fassung.rs` (`RUSTDESK`, `CLAUDE`), nicht `cfg`: So wird jeder Zweig in jeder Fassung
  übersetzt. Ob RustDesk zu zeigen ist, sagt `VaultData::rustdesk()`; dort läuft auch der Schalter „RustDesk verwenden“ zusammen.
- Was RDP- und RustDesk-Fenster teilen, steht in `src/fernbild.rs` und kennt keines von beiden. Bei den Sitzungen für Claude ist es
  `src/kisitzung.rs` mit je einer Datei für RDP und RustDesk.
- **Neues Modul:** Feature in `Cargo.toml` mit seinen optionalen Bibliotheken, falls nötig ein `cfg` in `build.rs`, eine Konstante in
  `src/fassung.rs`. Felder im Tresor liest und schreibt jede Fassung, sonst verlöre die andere beim Abgleich Daten.
