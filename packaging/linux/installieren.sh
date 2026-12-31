#!/usr/bin/env bash
# Installiert Remote Manager Integriert aus diesem Ordner nach ~/.local (Programm, Startmenü, Symbol). Ohne root.
# Ein vorhandenes Programm wird ersetzt; Tresor und Einstellungen bleiben unberührt.
set -euo pipefail
cd "$(dirname "$0")"
bin="$HOME/.local/bin" share="$HOME/.local/share" name=remote-manager-integriert
mkdir -p "$bin"
# das Hauptprogramm zuletzt und jedes in einem Schritt: Ein Abbruch lässt nie ein halbes Programm zurück
for p in "$name-ssh" "$name-cli" "$name"; do
    install -m755 "$p" "$bin/$p.neu"
    mv -f "$bin/$p.neu" "$bin/$p"
done
install -Dm644 "$name.desktop" "$share/applications/$name.desktop"
# Voller Pfad: Nicht jede Sitzung sucht in ~/.local/bin, das Startmenü fände das Programm sonst nicht
sed -i "s|^Exec=.*|Exec=\"$bin/$name\"|" "$share/applications/$name.desktop"
install -Dm644 "$name.png" "$share/icons/hicolor/256x256/apps/$name.png"
install -Dm644 -t "$share/doc/$name" LICENSE README.md licenses/*
command -v update-desktop-database >/dev/null && update-desktop-database "$share/applications" || true
echo "Installiert: ~/.local/bin/$name (Startmenü: „Remote Manager Integriert“)."
