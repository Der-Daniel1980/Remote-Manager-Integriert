#!/usr/bin/env bash
# Baut den Remote Manager unter Linux. Mit „install“ zusätzlich nach ~/.local (Programm, KDE-Startmenü, Symbol).
#   ./build-linux.sh            -> target/release/remote-manager (+ remote-manager-ssh, remote-manager-cli)
#   ./build-linux.sh install    -> zusätzlich ~/.local/bin, ~/.local/share/applications, Symbol
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v cargo >/dev/null; then
    echo "Rust fehlt. Installation (ohne root):  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    exit 1
fi
if ! command -v cc >/dev/null; then
    echo "C-Linker fehlt (z. B. „sudo apt install build-essential“ bzw. „sudo dnf install gcc“)."
    exit 1
fi

cargo build --release

if [[ "${1:-}" == "install" ]]; then
    install -Dm755 target/release/remote-manager      "$HOME/.local/bin/remote-manager"
    install -Dm755 target/release/remote-manager-ssh  "$HOME/.local/bin/remote-manager-ssh"
    install -Dm755 target/release/remote-manager-cli  "$HOME/.local/bin/remote-manager-cli"
    install -Dm644 packaging/remote-manager.desktop   "$HOME/.local/share/applications/remote-manager.desktop"
    install -Dm644 packaging/remote-manager.png       "$HOME/.local/share/icons/hicolor/256x256/apps/remote-manager.png"
    command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
    echo "Installiert: ~/.local/bin/remote-manager (Startmenü: „Remote Manager“)."
fi

missing=()
command -v xfreerdp3 >/dev/null || command -v xfreerdp >/dev/null || command -v sdl-freerdp3 >/dev/null || missing+=("FreeRDP (RDP)")
command -v ssh >/dev/null || missing+=("OpenSSH-Client")
command -v konsole >/dev/null || missing+=("Konsole (oder anderes Terminal)")
command -v secret-tool >/dev/null || missing+=("secret-tool (nur für „automatisch entsperren“)")
if ((${#missing[@]})); then
    echo
    echo "Zur Laufzeit fehlen noch: ${missing[*]}"
    echo "  Kubuntu/Debian:  sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools"
    echo "  Fedora KDE:      sudo dnf install freerdp openssh-clients konsole libsecret"
    echo "  openSUSE:        sudo zypper install freerdp openssh-clients konsole libsecret-tools"
    echo "  Arch/Manjaro:    sudo pacman -S freerdp openssh konsole libsecret"
fi
