#!/usr/bin/env bash
# Prüft „Diesen PC freigeben“ von Anfang bis Ende: Freigabe-Prozess auf einem virtuellen Bildschirm, unser Sitzungsfenster auf einem
# zweiten, dazwischen der eigene Testserver (vorher kern/test/server.sh). Braucht Xvfb, openbox, xdotool, xclip, xterm.
#   kern/test/freigabe.sh <remote-manager-integriert>     Bilder und Protokolle in $RM_TEST_OUT (Vorgabe $RM_TEST/freigabe)
# RM_TEST_XTERM: anderer Aufruf für xterm, falls es in einer abgeschotteten Umgebung nicht startet
set -uo pipefail
P="$(readlink -f "$1")"; D="${RM_TEST:-$HOME/.cache/rm-kern/test}"; O="${RM_TEST_OUT:-$D/freigabe}"
read -r IP KEY <<< "${RM_TEST_SERVER:-$(cat "$D/ip") $(cat "$D/srv/id_ed25519.pub")}"
A="${RM_TEST_HOST:-:9}"; B="${RM_TEST_GUEST:-:8}"; FAILED=0
rm -rf "$O"; mkdir -p "$O"; cd "$O"
trap 'kill $(jobs -p) 2>/dev/null; pkill -P $$ 2>/dev/null' EXIT
export LIBGL_ALWAYS_SOFTWARE=1
# eigene Ablage, damit nichts von einer echten Einrichtung gelesen oder überschrieben wird
export HOME="$O/heim"; unset XDG_CONFIG_HOME XDG_DATA_HOME; mkdir -p "$HOME"

ok() { if "${@:2}"; then echo "ok      $1"; else echo "FEHLER  $1"; FAILED=1; fi; }
until_ok() { for _ in $(seq "${N:-60}"); do "$@" && return 0; sleep 0.25; done; return 1; }
h() { DISPLAY=$A xdotool "$@"; }
g() { DISPLAY=$B xdotool "$@"; }
event() { grep -q "$1" ereignisse; }
value() { grep "^{\"$1\"" ereignisse | tail -1 | sed -E 's/^\{"[a-z]+":"?([^"]*)"?\}$/\1/'; }
peers() { grep -c '"peer"' ereignisse; }
more() { [ "$(peers)" -gt "$1" ]; }
picture() { DISPLAY=$1 import -window root "$O/$2.png" 2>/dev/null; }
order() { echo "$1" >> auftrag; }
ended() { grep -q ENDE host.log; }
dialog() { h search --name "$1" 2>/dev/null | tail -1; }
button() { # Fenstertitel, Abstand vom rechten Rand
  local w; w=$(dialog "$1"); [ -n "$w" ] || return 1; eval "$(h getwindowgeometry --shell "$w")"
  h mousemove $((X + WIDTH - $2)) $((Y + HEIGHT - 34)); sleep 0.2; h click 1; }
start_host() { : > auftrag; : > host.log; tail -f auftrag | { DISPLAY=$A "$P" --host > ereignisse 2>> host.log; echo "ENDE $?" >> host.log; } &
  order "{\"address\":\"$IP\",\"relay\":\"$IP\",\"key\":\"$KEY\"}"; }
connect() { local n; n=$(peers); [ -z "${GUEST:-}" ] || kill "$GUEST" 2>/dev/null; sleep 0.3
  printf '{"id":"%s","name":"Freigabe","address":"%s","relay":"%s","key":"%s","always_relay":true}' "$(value id)" "$IP" "$IP" "$KEY" > gast.json
  DISPLAY=$B "$P" --session < gast.json > gast.log 2>&1 & GUEST=$!
  until_ok more "$n" || return 1
  CONN=$(grep '"peer"' ereignisse | tail -1 | sed -E 's/.*"conn":([0-9]+).*/\1/'); sleep 1.5; }
password() { g mousemove 700 480; g type --delay 40 "$1"; g key Return; sleep 3; }
accepted() { grep -q "\"accepted\":true,\"conn\":$CONN," ereignisse; }
gone() { N=40 until_ok event "\"gone\":$CONN}"; }
clip() { [ "$(DISPLAY=$1 timeout 3 xclip -selection clipboard -o 2>/dev/null)" = "$2" ]; }

Xvfb "$A" -screen 0 1280x800x24 -noreset -nolisten tcp > /dev/null 2>&1 &
Xvfb "$B" -screen 0 1400x950x24 -noreset -nolisten tcp > /dev/null 2>&1 & sleep 1
for d in "$A" "$B"; do DISPLAY=$d openbox > /dev/null 2>&1 & done; sleep 0.5
DISPLAY=$A ${RM_TEST_XTERM:-xterm} -T ziel -geometry 80x20+20+40 -e bash --norc -c "cat > '$O/getippt'" > /dev/null 2>&1 &

start_host
ok "beim Server angemeldet" until_ok event '"online":true'
ID=$(value id); WORD=$(value password)
ok "zufällige ID, Kennwort mit 8 Zeichen" test "${#ID}${#WORD}" = 108
# Kennt der Server die ID schon und wurde neu gestartet, dauert es etwas
ok "Anfrage kommt an" connect || for _ in 1 2 3; do connect && break; done
picture "$A" 1-frage
# Der Gast tippt gerade ein Kennwort, während hier angenommen wird: ohne Klick weiter, und nichts davon kommt an (sonst stünde es vor „Hallo Welt“)
g mousemove 700 480; g type --delay 150 'geheimgeheimgeheim' & TYPING=$!; sleep 0.8
ok "Annehmen" button RustDesk-Anfrage 60; wait $TYPING; sleep 3
ok "angenommen" accepted; picture "$B" 1-gast
g mousemove 300 300 click 1; sleep 0.7; g type --delay 60 'Hallo Welt'; g key Return; sleep 1
ok "Maus und Tastatur" grep -qx "Hallo Welt" getippt
picture "$A" 2-host; picture "$B" 2-gast
printf 'vom Gast äöü' | DISPLAY=$B xclip -selection clipboard; ok "Zwischenablage zum Host" until_ok clip "$A" 'vom Gast äöü'
sleep 1; printf 'vom Host €' | DISPLAY=$A xclip -selection clipboard; ok "Zwischenablage zum Gast" until_ok clip "$B" 'vom Host €'
h windowminimize "$(dialog 'steuert diesen PC')"; order "{\"close\":$CONN}"
ok "Trennen aus dem Hauptfenster" gone; sleep 1
ok "minimiertes Fenster ist weg" test -z "$(dialog 'steuert diesen PC|RustDesk-Anfrage')"
WORD=$(value password); order '{"new_password":true}'; sleep 1; NEW=$(value password)
ok "neues Kennwort" test "$WORD" != "$NEW"
connect; password falsch99; password "$WORD"
ok "falsches und altes Kennwort abgewiesen" test -z "$(accepted && echo x)"
password "$NEW"; ok "richtiges Kennwort" accepted
ok "danach gilt ein neues" test "$(value password)" != "$NEW"
h windowclose "$(dialog 'steuert diesen PC')"; ok "Fenster zu heißt getrennt" gone
connect; button RustDesk-Anfrage 170; ok "Ablehnen" gone
DISPLAY=$A "$P" --host <<< "$(head -1 auftrag)" > zweiter 2>/dev/null; ok "nur eine Freigabe je PC" grep -q '^{"error"' zweiter
connect; pkill -P $$ -f 'tail -f auftrag'; ok "Ende mit dem Hauptfenster" until_ok ended
ok "sauber beendet" grep -qx "ENDE 0" host.log
start_host; until_ok event '"online":true'; ok "ID bleibt" test "$(value id)" = "$ID"
sed -i -E 's/("password":")[^"]*/\1…/' ereignisse
exit $FAILED
