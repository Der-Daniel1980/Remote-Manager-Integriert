#!/usr/bin/env bash
# Startet einen eigenen RustDesk-Server (hbbs, hbbr) mit eigenem Schlüsselpaar in $RM_TEST. Beenden: kern/test/ende.sh
set -euo pipefail
D="${RM_TEST:-$HOME/.cache/rm-kern/test}"
B="$(find "$D/server" -name hbbs -type f | head -1)"; [ -n "$B" ] || { echo "hbbs fehlt unter $D/server (LIESMICH.md)" >&2; exit 1; }
B="$(dirname "$B")"; chmod +x "$B/hbbs" "$B/hbbr"
mkdir -p "$D/srv" "$D/logs"; cd "$D/srv"
if ss -ltn | grep -qE ':2111[5-9] '; then echo "Ein Port zwischen 21115 und 21119 ist belegt" >&2; exit 1; fi
# in WSL die Adresse, unter der Windows die Gegenstelle erreicht
IP="${RM_TEST_IP:-$(ip -4 route get 1.1.1.1 | grep -oE 'src [0-9.]+' | cut -d' ' -f2)}"; echo "$IP" > "$D/ip"
setsid nohup "$B/hbbr" -k _ > "$D/logs/hbbr.log" 2>&1 < /dev/null & echo $! > "$D/pid-hbbr"
setsid nohup "$B/hbbs" -r "$IP:21117" -k _ > "$D/logs/hbbs.log" 2>&1 < /dev/null & echo $! > "$D/pid-hbbs"
sleep 2
echo "Server: $IP   Schlüssel: $(cat id_ed25519.pub)"
