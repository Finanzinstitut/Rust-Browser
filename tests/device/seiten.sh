#!/bin/bash
# Lädt echte Seiten mit der eigenen Engine und legt Bilder ab: seiten.sh probe ausgabe
probe=$1; out=$(mkdir -p "$2"; realpath "$2")
one() {
    d=$(mktemp -d); u=$2
    printf 'open %s\nidle\nwait 3000\nshot %s/a.ppm\nwheel 640 500 900\nwait 1200\nshot %s/b.ppm\nspeed\nstate\n' "$u" "$d" "$d" |
        OXIDE_LOG=1 OXIDE_STILL=1 timeout 40 "$probe" "$d/daten" 1280 800 1 > "$out/$1.txt" 2>&1
    echo "$1: Ende $?, $(grep -v '^gezeichnet' "$out/$1.txt" | grep -c .) Meldungen, $(grep -o '[0-9]* Bilder.*' "$out/$1.txt")"
    for k in a b; do [ -f "$d/$k.ppm" ] && python3 "$(dirname "$0")/ppm.py" "$d/$k.ppm" "$out/$1-$k.png"; done
}
while read -r name url; do
    one "$name" "$url" &
    while [ "$(jobs -r | wc -l)" -ge 4 ]; do wait -n; done
done <<'L'
wikipedia https://de.wikipedia.org/wiki/Rust_(Programmiersprache)
google https://www.google.com/search?q=rust+programmiersprache&hl=de
duckduckgo https://duckduckgo.com/?q=rust
bing https://www.bing.com/search?q=rust
heise https://www.heise.de/
tagesschau https://www.tagesschau.de/
spiegel https://www.spiegel.de/
github https://github.com/rust-lang/rust
rustdoc https://doc.rust-lang.org/std/vec/struct.Vec.html
mdn https://developer.mozilla.org/de/docs/Web/CSS/transition
hn https://news.ycombinator.com/
stackoverflow https://stackoverflow.com/questions/tagged/rust
amazon https://www.amazon.de/
ebay https://www.ebay.de/
reddit https://www.reddit.com/r/rust/
youtube https://www.youtube.com/
wetter https://www.wetter.com/
chefkoch https://www.chefkoch.de/
example https://example.com/
L
wait
