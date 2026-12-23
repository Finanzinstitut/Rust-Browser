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
adb logcat -c
adb shell am start -W -n $app/.MainActivity; wait_ 5; shot start
adb shell am start -W -a android.intent.action.VIEW -d http://localtest.me:8098/ $app; wait_ 7; shot seite
swipe .5 500 .5 200 300; shot gescrollt
swipe .5 200 .5 700 300; shot zurueckgescrollt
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
adb shell pidof $app || echo "FEHLER: App läuft nicht mehr"
adb logcat -d | grep -E "AndroidRuntime|FATAL|oxide|Oxide|$app.*(E|F) " | tail -40 > log.txt
echo "--- Ergebnisse der Testseite"; cat results.txt
echo "--- Fehler"; grep -A25 "FATAL EXCEPTION" log.txt || echo keine
