#!/usr/bin/env bash
# Startet eine eigene Gegenstelle: RustDesk für Linux auf einem virtuellen Bildschirm, in eigenen Namensräumen (ohne root).
# Dort zeigen alle öffentlichen RustDesk-Server auf 127.0.0.1. Vorher: kern/test/server.sh
set -euo pipefail
D="${RM_TEST:-$HOME/.cache/rm-kern/test}"; ID="${RM_TEST_ID:-700100200}"
ICH="$(readlink -f "$0")"

case "${STUFE:-0}" in
0) # Start im Hintergrund
  [ -f "$D/ip" ] || { echo "Erst kern/test/server.sh starten" >&2; exit 1; }
  mkdir -p "$D/home" "$D/logs"
  [ -f "$D/kennwort" ] || (umask 077; head -c 12 /dev/urandom | base64 | tr -d '+/=' > "$D/kennwort")
  cp "$ICH" "$D/gegenstelle.sh"
  STUFE=1 RM_TEST="$D" RM_TEST_ID="$ID" setsid nohup unshare -Urm --propagation private bash "$D/gegenstelle.sh" > "$D/logs/gegenstelle.log" 2>&1 < /dev/null &
  echo $! > "$D/pid-gegenstelle"
  sleep 8; pgrep -g "$(cat "$D/pid-gegenstelle")" -l || { cat "$D/logs/gegenstelle.log" >&2; exit 1; }
  echo "Gegenstelle $ID läuft, Kennwort in $D/kennwort" ;;
1) # Dateisysteme: ohne root entpackte Pakete unter $D/root über das System legen, eigene hosts-Datei
  for p in usr/bin usr/share usr/lib/x86_64-linux-gnu etc; do
    mkdir -p "$D/ov/$p/up" "$D/ov/$p/work" "$D/root/$p"
    mount -t overlay overlay -o "lowerdir=$D/root/$p:/$p,upperdir=$D/ov/$p/up,workdir=$D/ov/$p/work,userxattr" "/$p"
  done
  # Dateien und Terminal gibt es nur, wenn am Gerät jemand angemeldet ist. Das fragt RustDesk systemd-logind, das hier nicht läuft
  cat > /usr/bin/loginctl <<'L'
#!/bin/sh
case "$*" in
  *"-p "*) # nur die verlangte Angabe
    set -- $(printf '%s ' "$@" | sed 's/.*-p *\([A-Za-z]*\).*/\1/')
    case "$1" in State) v=active ;; Seat) v=seat0 ;; Type) v=x11 ;; Active) v=yes ;; *) v= ;; esac; printf '%s=%s\n' "$1" "$v" ;;
  *show-session*) printf 'State=active\nSeat=seat0\nType=x11\nActive=yes\n' ;;
  *) printf 'SESSION  UID USER SEAT  TTY\n1 1000 test seat0 tty1\n\n1 sessions listed.\n' ;;
esac
L
  chmod 755 /usr/bin/loginctl
  mount -t tmpfs tmpfs /tmp; mkdir -m 1777 /tmp/.X11-unix
  mount -t tmpfs tmpfs /run; mkdir -p /run/user/1000 /run/dbus; chmod 700 /run/user/1000
  rm -f /etc/hosts
  { echo "127.0.0.1 localhost testgeraet"; for h in rs-ny. rs-sg. rs-cn. admin. api. www. ''; do echo "127.0.0.1 ${h}rustdesk.com"; done; } > /etc/hosts
  exec env -i STUFE=2 RM_TEST="$D" RM_TEST_ID="$ID" RM_TEST_LAYOUT="${RM_TEST_LAYOUT:-de}" RM_TEST_MONITORS="${RM_TEST_MONITORS:-1}" RM_TEST_CLIPBOARD="${RM_TEST_CLIPBOARD:-Y}" PATH=/usr/bin:/bin HOME="$D/home" XDG_RUNTIME_DIR=/run/user/1000 LANG=C.UTF-8 USER=test \
    unshare -U --map-user=1000 --map-group=1000 bash "$ICH" ;;
2) # Bildschirm :7 mit Fenstermanager, Terminal und Uhr, darauf RustDesk mit eigenem Server
  export DISPLAY=:7 XDG_SESSION_TYPE=x11
  C="$HOME/.config/rustdesk"; mkdir -p "$C"; IP="$(cat "$D/ip")"
  printf "id = '%s'\npassword = '%s'\n" "$ID" "$(cat "$D/kennwort")" > "$C/RustDesk.toml"
  cat > "$C/RustDesk2.toml" <<E
rendezvous_server = '$IP:21116'
nat_type = 1
serial = 0

[options]
custom-rendezvous-server = '$IP'
relay-server = '$IP'
key = '$(cat "$D/srv/id_ed25519.pub")'
api-server = 'http://127.0.0.1:9'
verification-method = 'use-permanent-password'
approve-mode = 'password'
allow-only-conn-window-open = 'N'
enable-check-update = 'N'
enable-clipboard = '$RM_TEST_CLIPBOARD'
E
  W=1280; [ "$RM_TEST_MONITORS" = 1 ] || W=2080 # zweiter Bildschirm rechts daneben, 800 × 600
  Xvfb :7 -screen 0 ${W}x800x24 -noreset -nolisten tcp > "$D/logs/xvfb.log" 2>&1 & sleep 1
  if [ "$W" != 1280 ]; then
    { xrandr --setmonitor links 1280/320x800/200+0+0 screen; xrandr --setmonitor rechts 800/200x600/150+1280+0 none; xrandr --listmonitors; } > "$D/logs/bildschirme.log" 2>&1
  fi
  dbus-daemon --session --address=unix:path=/run/user/1000/bus --nofork > /dev/null 2>&1 &
  export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
  openbox > "$D/logs/openbox.log" 2>&1 &
  xterm -geometry 90x24+60+60 -fa Monospace -fs 13 -e bash --norc -c 'cd; PS1="test> " exec bash --norc -i' &
  xclock -geometry 160x160+1050+60 -update 1 &
  [ "$W" = 1280 ] || xterm -geometry 40x10+1340+80 -fa Monospace -fs 13 -T rechts -e bash --norc -c 'cd; PS1="rechts> " exec bash --norc -i' &
  # Der Kern schickt Tastenlagen, das Zeichen bestimmt die Gegenstelle. Erst nach dem Start: vorher gibt es die Tastatur für künstliche Eingaben nicht
  (sleep 4; setxkbmap -device 5 "$RM_TEST_LAYOUT"; setxkbmap "$RM_TEST_LAYOUT"; setxkbmap -query > "$D/logs/tasten.log"; setxkbmap -device 5 -query >> "$D/logs/tasten.log") &
  sleep 1; exec /usr/share/rustdesk/rustdesk --server > "$D/logs/rustdesk.log" 2>&1 ;;
esac
