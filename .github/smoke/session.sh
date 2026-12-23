#!/bin/bash
# Temporary (v0.2.0 dry run). session.sh TAG MODE CMD...: drive the app on its simulator.
# MODE old: scan the whole frame, quit. MODE new: Library first, then two crops, scan, Library, Edit.
T=$1; MODE=$2; shift 2
export FLEXDRUM_SIM_SPEED=40
CONF="$HOME/.config/Flexdrum"; OUT="$HOME/Flexdrum"
shot(){ import -window root "$T-$1.png" || echo "$T: no screenshot $1"; }
key(){ xdotool key "$1"; sleep "${2:-3}"; }
drag(){ xdotool mousemove "$1" "$2" mousedown 1; sleep .2; xdotool mousemove $((($1+$3)/2)) $((($2+$4)/2)); sleep .2; xdotool mousemove "$3" "$4"; sleep .2; xdotool mouseup 1; sleep 2; }
files(){ find "$OUT" -name '*.fff' 2>/dev/null | wc -l; }
wait_files(){ for _ in $(seq 90); do [ "$(files)" -ge "$1" ] && break; sleep 1; done; sleep 15; echo "$T: $(files) scan files (wanted $1)"; [ "$(files)" -ge "$1" ] || BAD=1; }
BAD=0
"$@" --simulator >"$T.log" 2>&1 & P=$!
for _ in $(seq 60); do W=$(xdotool search --onlyvisible --name Flexdrum 2>/dev/null | tail -1); [ -n "$W" ] && break; sleep .5; done
[ -n "$W" ] || { echo "$T: no window"; tail -20 "$T.log"; exit 1; }
xdotool windowsize "$W" 1440 900 windowmove "$W" 0 0; xdotool windowfocus "$W"; sleep 12; shot 1-start
if [ "$MODE" = old ]; then
  key Escape; n=$(files); key ctrl+r 5; wait_files $((n+1)); shot 2-scanned
else
  [ "$MODE" = fresh ] && key Escape
  shot 2-ready
  key ctrl+2 5; shot 3-library; key ctrl+1
  drag 400 300 560 420; drag 600 300 760 420; shot 4-crops
  n=$(files); key ctrl+r 5; shot 5-scanning; wait_files $((n+2)); shot 6-scanned
  key ctrl+2 5; shot 7-library; key ctrl+3 5; shot 8-edit; key ctrl+1
fi
kill -0 $P 2>/dev/null || { echo "$T: EXITED EARLY"; tail -30 "$T.log"; exit 1; }
key ctrl+q 3; for _ in $(seq 20); do kill -0 $P 2>/dev/null || break; sleep .5; done
# Still saving: the quit guard asks. Confirm it.
if kill -0 $P 2>/dev/null; then shot 9-quit-asks; echo "$T: the quit guard asked"; xdotool mousemove 915 505 click 1; for _ in $(seq 20); do kill -0 $P 2>/dev/null || break; sleep .5; done; fi
if kill -0 $P 2>/dev/null; then shot 9-quit-stuck; echo "$T: still running after Quit"; BAD=1; kill $P; wait $P; else wait $P; echo "$T: quit with $?"; fi
grep -hiE 'panic|ERROR' "$T.log" "$CONF"/Logs/*.log 2>/dev/null | sort -u | head -8
echo "$T: library schema $(sqlite3 "$CONF/library.sqlite" 'pragma user_version'), scans $(sqlite3 "$CONF/library.sqlite" 'select count(*) from scans'), rated $(sqlite3 "$CONF/library.sqlite" 'select count(*) from scans where rating=4'), backups: $(cd "$CONF" && ls *.bak 2>/dev/null | tr '\n' ' ')"
exit $BAD
