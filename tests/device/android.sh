#!/usr/bin/env bash
# Bedient die App auf einem laufenden Emulator/Gerät und legt Bildschirmfotos ab.
# Aufruf: android.sh app.apk ausgabeordner [tempo-faktor]
set -uo pipefail
apk=$1; out=$2; slow=${3:-1}; app=dev.oxide.browser; here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"; out=$(cd "$out" && pwd); apk=$(realpath "$apk"); cd "$out"; rm -f results.txt
python3 "$here/server.py" 8098 & server=$!; trap 'kill $server' EXIT
read -r W H < <(adb shell wm size | tail -1 | grep -o '[0-9]*x[0-9]*' | tr x ' ')
D=$(adb shell wm density | tail -1 | grep -o '[0-9]*$')
wait_() { sleep "$(python3 -c "print($1*$slow)")"; }
tap() { adb shell input tap "$(python3 -c "print(int($W*$1))")" "$(python3 -c "print(int($H-$2*$D/160))")"; wait_ "${3:-1.2}"; } # x als Anteil, y in dp von unten
swipe() { adb shell input swipe $(python3 -c "W,H,d=$W,$H,$D/160;print(int(W*$1),int(H-$2*d),int(W*$3),int(H-$4*d),$5)"); wait_ "${6:-1.2}"; }
n=0
shot() { n=$((n+1)); local f; f=$(printf %02d-%s.png $n "$1"); adb exec-out screencap -p > "$f"; echo "$f"; }

adb install -r "$apk" || exit 1
adb reverse tcp:8098 tcp:8098
adb shell settings put system screen_off_timeout 1800000
adb shell cmd overlay enable com.android.internal.systemui.navbar.gestural 2>/dev/null; wait_ 3
printf 'name,url,username,password,note\nTest,http://localtest.me:8098/,anna,"Geheim,123!",\nShop,https://shop.example/,anna@example.org,abc,\n' > passwoerter.csv
adb push passwoerter.csv /sdcard/Download/ >/dev/null
adb logcat -c
adb shell am start -W -n $app/.MainActivity; wait_ 5; shot start
adb shell am start -W -a android.intent.action.VIEW -d http://localtest.me:8098/ $app; wait_ 7; shot seite
swipe .5 200 .5 700 300; shot gescrollt
swipe .5 500 .5 200 300; shot zurueckgescrollt
adb shell am start -a android.intent.action.VIEW -d http://localtest.me:8098/zwei $app; wait_ 4
swipe .3 54 .9 54 250; shot tabwechsel
tap .5 54 2.5; shot suche
adb shell input text test; wait_ 2; shot vorschlaege
adb shell input keyevent BACK; wait_ 1; adb shell input keyevent BACK; wait_ 1.5; shot nach_zurueck
tap .91 54 2; shot menue
tap .16 60 2; shot verlauf      # Dock im Menü: erstes Feld
tap .87 62 2; shot einstellungen
tap .68 62 2; shot import
tap .5 62 2; adb emu screenrecord screenshot "$out" >/dev/null 2>&1; shot tresor
adb shell input keyevent BACK; wait_ 1.5
swipe .5 54 .5 400 250 2; shot tabs
adb shell input keyevent BACK; wait_ 1.5
adb shell input motionevent DOWN 2 $((H/2)); for x in 20 60 120 200 280; do adb shell input motionevent MOVE $((W*x/1080)) $((H/2)); done; wait_ .3; shot zurueckgeste
adb shell input motionevent UP $((W*280/1080)) $((H/2)); wait_ 2; shot nach_geste
# --- Import, Tresor, Ausfüllen
# Tippt auf ein Element mit diesem Text (nur in Fenstern ohne Daueranimation, also außerhalb von Oxide).
tap_text() {
  local at try
  for try in $(seq 12); do
  adb shell uiautomator dump /data/local/tmp/ui.xml >/dev/null 2>&1
  at=$(adb exec-out cat /data/local/tmp/ui.xml | python3 -c "
import re,sys
m=re.search(r'text=\"[^\"]*'+re.escape(sys.argv[1])+r'[^\"]*\"[^>]*bounds=\"\[(\d+),(\d+)\]\[(\d+),(\d+)\]', sys.stdin.read())
print((int(m[1])+int(m[3]))//2, (int(m[2])+int(m[4]))//2) if m else sys.exit(1)" "$1") && break; sleep 2
  done
  [ -n "$at" ] || { echo "FEHLER: '$1' nicht gefunden"; return 1; }
  adb shell input tap $at; wait_ 2
}
secure() { shot "$1" >/dev/null; mkdir -p tmp; adb emu screenrecord screenshot "$out/tmp" >/dev/null 2>&1; sleep 1; mv "$(ls -t tmp/*.png | head -1)" "$(printf %02d-%s.png $n "$1")"; echo "$1 (gesichert)"; }
top() { adb shell input tap "$(python3 -c "print(int($W*$1))")" "$(python3 -c "print(int($2*$D/160))")"; wait_ "${3:-1.2}"; } # y in dp von oben
tap .91 54 2; tap .68 60 2                       # Menü → Import
top .5 249 4
adb shell uiautomator dump /data/local/tmp/ui.xml >/dev/null 2>&1; adb exec-out cat /data/local/tmp/ui.xml | grep -q passwoerter.csv || { top .07 78 2; tap_text Downloads; } # „Zuletzt“ ist manchmal leer
tap_text passwoerter.csv; wait_ 3  # Datei auswählen → verlangt erst einen Tresor
secure tresor_anlegen
top .4 278 1; adb shell input text Testpasswort9; wait_ .5; top .4 365 1; adb shell input text Testpasswort9; adb shell input keyevent ENTER; wait_ 7
secure importiert
tap .5 62 3; secure passwoerter
adb shell input keyevent BACK; wait_ 1; adb shell am start -a android.intent.action.VIEW -d http://localtest.me:8098/login $app >/dev/null; wait_ 6; shot anmeldung
tap .4 130 3; shot ausgefuellt
# Nach einem Neustart ist der Tresor zu: Angebot erscheint trotzdem, nach dem Öffnen wird eingetragen
echo '"--- Neustart"' >> results.txt
adb shell am force-stop $app; adb shell am start -a android.intent.action.VIEW -d http://localtest.me:8098/login $app >/dev/null; wait_ 8; shot gesperrt
tap .8 130 3; secure oeffnen; top .4 186 1; adb shell input text Testpasswort9; adb shell input keyevent ENTER; wait_ 6; shot entsperrt_ausgefuellt
sed -n '/Neustart/,$p' results.txt | grep -q ausgefuellt && echo "OK     nach dem Entsperren eingetragen" || echo "FEHLER nach dem Entsperren nichts eingetragen"
# --- Hell, quer, Leiste versetzen
adb shell input swipe $((W/2)) $((H-54*D/160)) $((W/2)) $((H-54*D/160)) 600; adb shell input motionevent DOWN $((W/2)) $((H-54*D/160)); wait_ .8
for y in 80 60 40 20 15; do adb shell input motionevent MOVE $((W/2)) $((H*y/100)); done; shot leiste_ziehen
adb shell input motionevent UP $((W/2)) $((H*15/100)); wait_ 2; shot leiste_oben
adb shell settings put system accelerometer_rotation 0; adb shell settings put system user_rotation 1; wait_ 4; shot quer
adb shell settings put system user_rotation 0; wait_ 3
adb shell am start -a android.intent.action.VIEW -d http://localtest.me:8098/ $app >/dev/null; wait_ 6; shot leiste_oben_farbig
adb shell input motionevent DOWN $((W/2)) $((H*98/1000)); wait_ .8 # und wieder zurück nach unten
for y in 20 40 60 80 90; do adb shell input motionevent MOVE $((W/2)) $((H*y/100)); done
adb shell input motionevent UP $((W/2)) $((H*90/100)); wait_ 3; shot leiste_wieder_unten
swipe .5 300 .5 560 900; for i in 1 2 3 4 5 6; do swipe .5 372 .5 400 700 1; shot text_am_rand; done # keine Schlieren neben der Uhr
adb shell pidof $app || echo "FEHLER: App läuft nicht mehr"
adb logcat -d | grep -E "AndroidRuntime|FATAL|oxide|Oxide|$app.*(E|F) " | tail -40 > log.txt
echo "--- Ergebnisse der Testseite"; cat results.txt
echo "--- Fehler"; grep -A25 "FATAL EXCEPTION" log.txt || echo keine
