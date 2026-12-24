#!/usr/bin/env bash
# Sucht wirklich im Netz und meldet jeden Absturz: search.sh app.apk ausgabeordner [abi] [skiagl|skiavk]
set -uo pipefail
apk=$(realpath "$1"); out=$2; abi=${3:-}; gpu=${4:-}; app=dev.oxide.browser; mkdir -p "$out"; cd "$out"
read -r W H < <(adb shell wm size | tail -1 | grep -o '[0-9]*x[0-9]*' | tr x ' ')
D=$(adb shell wm density | tail -1 | grep -o '[0-9]*$'); B=$((H-54*D/160)); M=$((W/2)); n=0
shot() { n=$((n+1)); adb exec-out screencap -p > "$(printf %02d-%s.png $n "$1")"; }
adb uninstall $app >/dev/null 2>&1
adb install ${abi:+--abi $abi} "$apk" || exit 1
[ -n "$gpu" ] && { adb root >/dev/null; sleep 3; adb wait-for-device; adb shell setprop debug.hwui.renderer $gpu; }
echo "=== $out ==="; adb logcat -c; adb logcat -b crash -c
bad=0
# „Reagiert nicht“: festhalten, wo jeder Faden steht, und ob sich die App von selbst erholt.
hangs() {
  adb logcat -d | grep -q "ANR in $app" || return 1
  echo "FEHLER: Oxide reagiert nicht bei: $1"; adb root >/dev/null 2>&1; sleep 2; adb wait-for-device; local p; p=$(adb shell pidof $app)
  adb exec-out "debuggerd -b $p" > haenger-jetzt.txt 2>&1; adb exec-out "cat /data/anr/anr_*" > haenger-anr.txt 2>&1
  sleep 20; shot haenger; adb exec-out "debuggerd -b $p" > haenger-spaeter.txt 2>&1; adb logcat -d > logcat.txt; exit 1
}
alive() { hangs "$1"; local p; adb get-state >/dev/null 2>&1 || { echo "FEHLER: Gerät weg (Grafiktreiber abgestürzt?) bei: $1"; exit 1; }; p=$(adb shell pidof $app); if [ -n "$p" ] && [ "$p" = "$pid" ]; then echo "ok: $1"; else bad=1; echo "FEHLER: Absturz bei: $1"; adb shell am start -W -n $app/.MainActivity >/dev/null; sleep 5; pid=$(adb shell pidof $app); fi; }
adb shell am start -W -n $app/.MainActivity >/dev/null; sleep 8; pid=$(adb shell pidof $app); shot start
adb shell dumpsys package $app | grep -m1 primaryCpuAbi; adb shell dumpsys gfxinfo $app | grep -m1 Pipeline
search() { # Text, Art des Abschickens
  shot vorher; adb shell input tap $M $B; sleep 3; adb shell input text "$1"; sleep 4; shot "tippen"; alive "tippen $1"
  if [ "$2" = enter ]; then adb shell input keyevent ENTER; else adb shell input tap $M $((H*48/100)); fi
  sleep 9; shot "ergebnis"; alive "suche $1 ($2)"
  adb shell input swipe $M $((H*7/10)) $M $((H*3/10)) 300; sleep 2; adb shell input tap $((W*3/10)) $((H*45/100)); sleep 8; shot "treffer"; alive "treffer $1"
  adb shell input keyevent BACK; sleep 2; adb shell input swipe $M $((H*3/10)) $M $((H*7/10)) 300; sleep 2; alive "zurück $1"
}
search youtube.com enter
search wetter%sberlin enter
search nachrichten vorschlag
adb shell am start -a android.intent.action.VIEW -d https://www.spiegel.de/ $app >/dev/null; sleep 12; shot spiegel; alive "spiegel.de"
adb shell am start -a android.intent.action.VIEW -d "https://www.google.com/search?q=pixel" $app >/dev/null; sleep 9; shot google; alive "google"
echo "--- Abstürze"; adb logcat -b crash -d | head -150
adb shell dumpsys activity exit-info $app | head -40
adb logcat -d > logcat.txt
[ -n "$gpu" ] && adb shell setprop debug.hwui.renderer "''"
exit $bad
