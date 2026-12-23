#!/bin/bash
# Temporary. upgrade.sh OLDCMD NEWCMD: a session on 0.1.2, then the new build on the same data.
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME  # the runner sets these; the checks look in $HOME
D=$(dirname "$0"); rc=0
mkdir -p "$HOME"; : "${DISPLAY:=:99}"; export DISPLAY
(Xvfb "$DISPLAY" -screen 0 1440x900x24 >/dev/null 2>&1 &); sleep 2; (openbox >/dev/null 2>&1 &); sleep 1
C="$HOME/.config/Flexdrum"
if [ -n "$1" ]; then
  bash "$D/session.sh" old old $1 || rc=1
  # What a user of 0.1.2 has: a rated scan and settings that are not the defaults.
  sqlite3 "$C/library.sqlite" 'update scans set rating=4'
  sed -i 's/"brightness": "Dark"/"brightness": "Medium"/; s/"accent": "Amber"/"accent": "Blue"/' "$C/settings.json"
  cp "$C/settings.json" before.json
  bash "$D/session.sh" new new $2 || rc=1
  python3 - "$C/settings.json" <<'P' || rc=1
import json,sys
a=json.load(open("before.json")); b=json.load(open(sys.argv[1]))
d={k:(a[k],b.get(k,"(gone)")) for k in a if a[k]!=b.get(k)}
print("settings that differ after the update:",json.dumps(d)[:1500])
sys.exit(0 if b.get("brightness")=="Medium" and b.get("accent")=="Blue" else 1)
P
else
  bash "$D/session.sh" new fresh $2 || rc=1
fi
s=$(ls new-*.png | sort); montage $s -resize 960x -tile 2x -geometry +4+4 -quality 60 sheet.jpg
echo "SHEET-BEGIN"; base64 -w 4000 sheet.jpg; echo "SHEET-END"
echo "RESULT rc=$rc"; exit $rc
