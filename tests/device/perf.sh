#!/usr/bin/env bash
# Misst Bildzeiten beim Ruhen, Scrollen und Wischen: perf.sh [Bits ...]
app=dev.oxide.browser; here=$(cd "$(dirname "$0")" && pwd)
python3 "$here/server.py" 8098 >/dev/null 2>&1 & trap "kill $!" EXIT
read -r W H < <(adb shell wm size | tail -1 | grep -o '[0-9]*x[0-9]*' | tr x ' ')
D=$(adb shell wm density | tail -1 | grep -o '[0-9]*$'); B=$((H-54*D/160)); M=$((W/2))
adb reverse tcp:8098 tcp:8098 >/dev/null
stat() { adb shell dumpsys gfxinfo $app | awk -v n="$1" '/Total frames/{f=$NF} /^50th percentile/{a=$NF} /^90th percentile/{b=$NF} /^50th gpu/{c=$NF} END{printf "  %-10s Bilder %4s  50%% %7s  90%% %7s  GPU 50%% %s\n",n,f,a,b,c}'; adb shell dumpsys gfxinfo $app reset >/dev/null; }
for off in "${@:-0}"; do
  echo "ohne=$off"; adb shell settings put global oxide_off "$off"; adb shell am force-stop $app; sleep 1
  adb shell am start -W -a android.intent.action.VIEW -d http://localtest.me:8098/ $app >/dev/null; sleep 9
  adb shell dumpsys gfxinfo $app reset >/dev/null; sleep 3; stat ruhe
  for i in 1 2 3; do adb shell input swipe $M $((H*6/10)) $M $((H*3/10)) 300; adb shell input swipe $M $((H*3/10)) $M $((H*6/10)) 300; done; sleep 1; stat scrollen
  for i in 1 2 3; do adb shell input swipe $((M-80)) $B $((M+80)) $B 500; sleep .7; done; stat leiste
  adb shell input swipe $M $B $M $((B-900)) 250; sleep 2
  adb shell dumpsys activity $app 2>/dev/null | grep -c . >/dev/null; adb exec-out screencap -p > "perf-$off-hoch.png"; stat hoch
  adb shell input keyevent BACK; sleep 1.5
  adb shell input swipe $M $B $M $B 1500; sleep 1.5; adb exec-out screencap -p > "perf-$off-lang.png"
done
adb shell settings delete global oxide_off >/dev/null
