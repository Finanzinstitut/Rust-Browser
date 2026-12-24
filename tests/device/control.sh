#!/usr/bin/env bash
# Gegenprobe: dieselben Seiten in Androids eigener WebView-Test-App unter Vulkan. Friert auch sie ein,
# liegt es am Grafiktreiber des Emulators und nicht an Oxide. Aufruf: control.sh ausgabeordner
set -uo pipefail
app=org.chromium.webview_shell; mkdir -p "$1"; cd "$1"
adb shell pm list packages | grep webview; adb shell pm path $app || { echo "Test-App fehlt"; exit 2; }
adb root >/dev/null; sleep 3; adb wait-for-device; adb shell setprop debug.hwui.renderer skiavk; adb shell am force-stop $app; adb logcat -c
read -r W H < <(adb shell wm size | tail -1 | grep -o '[0-9]*x[0-9]*' | tr x ' '); n=0
for url in https://m.youtube.com/ "https://duckduckgo.com/?q=wetter+berlin" https://www.wetter.com/deutschland/berlin/DE0001020.html "https://duckduckgo.com/?q=nachrichten" https://www.ndr.de/ https://www.spiegel.de/ "https://www.google.com/search?q=pixel" https://www.wetter.de/ https://m.youtube.com/; do
  n=$((n+1)); adb shell "am start -a android.intent.action.VIEW -d '$url' -n $app/.WebViewBrowserActivity" >/dev/null; sleep 9
  for _ in 1 2 3; do adb shell input swipe $((W/2)) $((H*7/10)) $((W/2)) $((H*3/10)) 300; sleep .7; adb shell input swipe $((W/2)) $((H*3/10)) $((W/2)) $((H*7/10)) 300; sleep .7; done
  [ $n = 1 ] && adb shell dumpsys gfxinfo $app | grep -m1 Pipeline
  adb exec-out screencap -p > "$(printf %02d.png $n)"
  if adb logcat -d | grep -q "ANR in $app"; then
    echo "Eingefroren bei: $url"; p=$(adb shell pidof $app); adb exec-out "debuggerd -b $p" > haenger.txt 2>&1; sleep 20; adb exec-out "debuggerd -b $p" > haenger-spaeter.txt 2>&1; adb logcat -d > logcat.txt; exit 0
  fi
  adb get-state >/dev/null 2>&1 || { echo "Emulator weg bei: $url"; exit 0; }
  echo "ok: $url"
done
adb logcat -d > logcat.txt
