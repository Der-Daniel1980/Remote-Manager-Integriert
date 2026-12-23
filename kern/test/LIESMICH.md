# Testaufbau für die eingebaute Sitzung

Eigener RustDesk-Server und eigene Gegenstelle in WSL oder Linux, ohne root und ohne die öffentlichen RustDesk-Server. Alles liegt in
`$RM_TEST` (Vorgabe `~/.cache/rm-kern/test`), Schlüssel und Kennwort entstehen beim ersten Start neu.

## Einmal vorbereiten

1. `rustdesk-server-linux-amd64.zip` von <https://github.com/rustdesk/rustdesk-server/releases> nach `$RM_TEST/server` entpacken.
2. Pakete der Gegenstelle nach `$RM_TEST/root` **entpacken** (`dpkg-deb -x <paket> $RM_TEST/root`), nicht installieren: das `.deb` der
   RustDesk-Version aus `kern/STAND` von <https://github.com/rustdesk/rustdesk/releases> sowie `xvfb`, `openbox`, `xterm`, `x11-apps`, `x11-xkb-utils`, `x11-xserver-utils`,
   `dbus-daemon` samt fehlenden Abhängigkeiten (`apt-get download …`; `ldd` nennt, was fehlt).

## Starten und beenden

```bash
kern/test/server.sh         # nennt Adresse und öffentlichen Schlüssel
kern/test/gegenstelle.sh    # ID 700100200, Kennwort in $RM_TEST/kennwort; Tastaturbelegung: RM_TEST_LAYOUT (Vorgabe de); zwei Bildschirme: RM_TEST_MONITORS=2; Zwischenablage verbieten: RM_TEST_CLIPBOARD=N
kern/test/ende.sh
```

## Prüfen

Die Tests unter Windows und in WSL nacheinander laufen lassen: Beide starten Übungsserver auf denselben Ports, und WSL teilt sich `localhost` mit Windows.

„Diesen PC freigeben“, von der Anfrage bis zum Trennen, auf zwei virtuellen Bildschirmen (`Xvfb`, `openbox`, `xdotool`, `xclip`, `xterm`):
`kern/test/server.sh`, dann `kern/test/freigabe.sh target/debug/remote-manager-integriert`. Jeder Schritt meldet `ok` oder `FEHLER`; Dauer rund eine Minute.
Die Windows-Fassung lässt sich ebenso mit Wine starten (`wine remote-manager-integriert.exe --host`). Tippen geht dort nicht: Wine 9 verwirft
Tasten, die nur als Scancode kommen, und so schickt RustDesk sie unter Windows.

Ohne Oberfläche: `cargo-zigbuild build --release --target x86_64-pc-windows-gnu -p rm-kern --example probe`, dann `probe.exe` unter Windows
mit `RMK_SERVER`, `RMK_KEY`, `RMK_ID`, `RMK_PASSWORD` und `RMK_BMP=<bild.bmp>`.

Mit dem echten Sitzungsfenster (öffnet ein Fenster auf dem Bildschirm):
`cargo-zigbuild test --no-run --target x86_64-pc-windows-gnu --bin remote-manager-integriert`, dann die erzeugte Datei unter Windows mit
`session_live --ignored --nocapture`. Die Umgebungsvariablen stehen am Test in `src/sessionui.rs`. Mit `RM_SESSION_REAL=1` und dem
Schritt `front` tippt der Test wirklich; er drückt nur Tasten, solange sein eigenes Fenster vorn ist.

Unter Linux dasselbe mit `cargo test --bin remote-manager-integriert session_live -- --ignored --nocapture`, am besten auf einem eigenen Bildschirm
(`Xvfb` mit `openbox`, für Wayland `sway` mit `WLR_BACKENDS=headless`). Tippen übernimmt `xdotool`. `wtype` unter Wayland belegt die Tasten künstlich:
Das erste Zeichen kommt als Esc an, die weiteren als 1, 2, 3 – das ist kein Fehler des Kerns, er überträgt Tastenlagen.

Dateifenster und Terminalfenster, gegen die Gegenstelle auf virtuellen Bildschirmen: `kern/test/server.sh`, `kern/test/gegenstelle.sh`, dann
`kern/test/dateien.sh target/debug/remote-manager-integriert`. Verglichen wird, was auf der Platte steht; Dauer unter einer Minute.
