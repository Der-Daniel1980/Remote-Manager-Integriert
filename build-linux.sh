#!/usr/bin/env bash
# Baut Remote Manager Integriert unter Linux. Mit „install“ zusätzlich nach ~/.local (Programm, KDE-Startmenü, Symbol).
#   ./build-linux.sh            -> target/release/remote-manager-integriert (+ remote-manager-integriert-ssh, remote-manager-integriert-cli)
#   ./build-linux.sh install    -> zusätzlich ~/.local/bin, ~/.local/share/applications, Symbol
#   ./build-linux.sh paket      -> dist/RemoteManagerIntegriert-Linux-x86_64.tar.gz für ein Release (docs/UPDATE.md §4)
#   ./build-linux.sh [install|paket] --ohne-rustdesk   -> Fassung ohne RustDesk (docs/MODULE.md), braucht weniger Pakete
set -euo pipefail
cd "$(dirname "$0")"

install= paket= rustdesk=1 module=()
for a in "$@"; do
    case "$a" in
        install) install=1 ;;
        paket) paket=1 ;;
        --ohne-rustdesk) rustdesk= module=(--no-default-features --features rdp,mcp) ;;
        *) echo "Aufruf: $0 [install] [paket] [--ohne-rustdesk]" >&2; exit 2 ;;
    esac
done
[[ "$(uname -m)" == x86_64 ]] || rustdesk= # nur dort gibt es die eingebauten Fenster für RustDesk und RDP

if ! command -v cargo >/dev/null; then
    echo "Rust fehlt. Installation (ohne root):  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    exit 1
fi

# Was zum Bauen fehlt, auf einmal nennen
need=()
command -v cc >/dev/null || need+=("C-Compiler")
if [[ -n "$rustdesk" ]]; then
    for t in c++ git perl cmake ninja make nasm pkg-config; do command -v "$t" >/dev/null || need+=("$t"); done
    if command -v pkg-config >/dev/null; then
        for p in openssl x11 xi xtst xcb-shm xcb-randr xkbcommon alsa; do pkg-config --exists "$p" || need+=("Entwicklerpaket für $p"); done
    fi
    [[ -n "${LIBCLANG_PATH:-}" ]] || compgen -G "/usr/lib*/libclang*.so*" >/dev/null || compgen -G "/usr/lib/*/libclang*.so*" >/dev/null \
        || compgen -G "/usr/lib*/llvm*/lib*/libclang*.so*" >/dev/null || need+=("libclang")
elif [[ "$(uname -m)" == x86_64 ]]; then
    for t in c++ cmake make pkg-config; do command -v "$t" >/dev/null || need+=("$t"); done
    ! command -v pkg-config >/dev/null || pkg-config --exists alsa || need+=("Entwicklerpaket für alsa")
fi
if ((${#need[@]})); then
    echo "Zum Bauen fehlen: $(printf '%s, ' "${need[@]}" | sed 's/, $//')"
    echo "  Kubuntu/Debian:  sudo apt install build-essential git perl cmake ninja-build nasm pkg-config libclang-dev libssl-dev libx11-dev libxi-dev libxtst-dev libxcb-shm0-dev libxcb-randr0-dev libxkbcommon-dev libasound2-dev"
    echo "  Fedora KDE:      sudo dnf install gcc-c++ git perl cmake ninja-build make nasm pkgconf clang-libs clang-devel openssl-devel libX11-devel libXi-devel libXtst-devel libxcb-devel libxkbcommon-devel alsa-lib-devel"
    echo "  openSUSE:        sudo zypper install gcc-c++ git perl cmake ninja make nasm pkg-config clang-devel libopenssl-devel libX11-devel libXi-devel libXtst-devel libxcb-devel libxkbcommon-devel alsa-devel"
    echo "  Arch/Manjaro:    sudo pacman -S --needed base-devel git perl cmake ninja nasm clang openssl libx11 libxi libxtst libxcb libxkbcommon alsa-lib"
    exit 1
fi

if [[ -n "$rustdesk" ]]; then
    # C-Bibliotheken des RustDesk-Kerns (Bild und Ton); fertige werden nicht neu gebaut
    export RM_KERN_BAU="${RM_KERN_BAU:-$HOME/.cache/rm-kern}"
    export VCPKG_ROOT="$RM_KERN_BAU"
    mkdir -p "$RM_KERN_BAU"
    echo "Baue die Bild- und Tonbibliotheken (nur beim ersten Mal, einige Minuten) …"
    if ! JOBS="${CARGO_BUILD_JOBS:-$(nproc)}" kern/native/bauen.sh linux > "$RM_KERN_BAU/bau.log" 2>&1; then
        tail -20 "$RM_KERN_BAU/bau.log"
        exit 1
    fi
fi

if [[ -n "$paket" ]]; then
    [[ "$(uname -m)" == x86_64 ]] || { echo "Das Paket gibt es nur für x86_64." >&2; exit 1; }
    # Keine Pfade dieses Rechners (Benutzername) in die Programme übernehmen
    export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/remote-manager-integriert"
    export CFLAGS_x86_64_unknown_linux_gnu="-ffile-prefix-map=$HOME=/build" CXXFLAGS_x86_64_unknown_linux_gnu="-include cstdint -ffile-prefix-map=$HOME=/build"
fi
cargo build --release --locked --bins "${module[@]}"
target="${CARGO_TARGET_DIR:-target}/release"

if [[ -n "$install$paket" ]]; then
    # Inhalt des Pakets; „install“ benutzt denselben
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    stage="$tmp/remote-manager-integriert"
    install -Dm755 -t "$stage" "$target"/remote-manager-integriert{,-ssh,-cli} packaging/linux/installieren.sh
    install -Dm644 -t "$stage" README.md LICENSE packaging/remote-manager-integriert.{desktop,png}
    install -Dm644 -t "$stage/licenses" packaging/licenses/*
    if ((${#module[@]})); then
        sed -i -e 's/, SSH- und RustDesk-Verb/ und SSH-Verb/' -e 's/, SSH und RustDesk verw/ und SSH verw/' -e 's/RustDesk;//' "$stage/remote-manager-integriert.desktop"
        install -m644 packaging/licenses-ohne-rustdesk/bibliotheken.txt "$stage/licenses/bibliotheken.txt"
    fi
fi

if [[ -n "$paket" ]]; then
    tools/kern-pruefen.sh "$( ((${#module[@]})) && echo ohne || echo mit )" x86_64-unknown-linux-gnu "$stage"/remote-manager-integriert{,-ssh,-cli}
    archiv="dist/RemoteManagerIntegriert$( ((${#module[@]})) && echo -ohne-RustDesk || true )-Linux-x86_64.tar.gz"
    mkdir -p dist
    tar -C "$tmp" --owner=0 --group=0 --numeric-owner --sort=name -czf "$archiv" remote-manager-integriert
    echo "Fertig: $archiv (braucht glibc $(grep -aohE 'GLIBC_2\.[0-9]+' "$stage"/remote-manager-integriert{,-ssh,-cli} | sort -Vu | tail -1 | cut -d_ -f2) oder neuer)"
fi

if [[ -n "$install" ]]; then
    bash "$stage/installieren.sh"
fi

missing=()
command -v xfreerdp3 >/dev/null || command -v xfreerdp >/dev/null || command -v sdl-freerdp3 >/dev/null || [[ "$(uname -m)" == x86_64 ]] || missing+=("FreeRDP (RDP)")
command -v ssh >/dev/null || missing+=("OpenSSH-Client")
command -v konsole >/dev/null || missing+=("Konsole (oder anderes Terminal)")
command -v zenity >/dev/null || command -v kdialog >/dev/null || missing+=("kdialog oder zenity (Rückfragen bei SSH)")
if [[ "${XDG_SESSION_TYPE:-}" == wayland ]] && ! command -v Xwayland >/dev/null; then
    missing+=("XWayland (für RDP- und RustDesk-Fenster unter Wayland)")
fi
command -v secret-tool >/dev/null || missing+=("secret-tool (nur für „automatisch entsperren“)")
if ((${#missing[@]})); then
    echo
    echo "Zur Laufzeit fehlen noch: ${missing[*]}"
    echo "  Kubuntu/Debian:  sudo apt install freerdp3-x11 openssh-client konsole libsecret-tools"
    echo "  Fedora KDE:      sudo dnf install freerdp openssh-clients konsole libsecret"
    echo "  openSUSE:        sudo zypper install freerdp openssh-clients konsole libsecret-tools"
    echo "  Arch/Manjaro:    sudo pacman -S freerdp openssh konsole libsecret"
fi
