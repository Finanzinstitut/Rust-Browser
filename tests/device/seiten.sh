#!/bin/bash
# Lädt echte Seiten mit der eigenen Engine und legt Bilder ab: seiten.sh probe ausgabe
agent="Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Oxide/1.0"
probe=$1; out=$(mkdir -p "$2"; realpath "$2")
one() {
    d=$(mktemp -d); u=$2
    # Ein paar Seiten ganz aufnehmen, um sie später ohne Netz nachzustellen
    case $1 in duckduckgo|github|wetter|youtube|yt-suche|heise|amazon) export AUFNAHME="$out/aufnahme/$1";; *) unset AUFNAHME;; esac
    printf 'open %s\nidle\nwait 3000\nshot %s/a.ppm\nwheel 640 500 900\nwait 1200\nshot %s/b.ppm\nspeed\nstate\njs document.documentElement.outerHTML.length+" Zeichen, "+document.querySelectorAll("*").length+" Elemente, Text: "+document.body.innerText.slice(0,300)\njs %s\njs "ABZUG"+document.documentElement.outerHTML\n' "$u" "$d" "$d" "${3:-0}" |
        OXIDE_LOG=1 OXIDE_STILL=1 timeout 40 "$probe" "$d/daten" 1280 800 1 > "$out/$1.txt" 2>&1
    echo "$1: Ende $?, $(grep -v '^gezeichnet' "$out/$1.txt" | grep -c .) Meldungen, $(grep -o '[0-9]* Bilder.*' "$out/$1.txt")"
    python3 "$(dirname "$0")/abzug.py" "$out/$1.txt" "$u" "$out/$1.html"
    sed -i '/^> ABZUG/,$d' "$out/$1.txt"
    for k in a b; do [ -f "$d/$k.ppm" ] && python3 "$(dirname "$0")/ppm.py" "$d/$k.ppm" "$out/$1-$k.png"; done
}
while read -r name url frage; do
    one "$name" "$url" "$frage" &
    while [ "$(jobs -r | wc -l)" -ge 4 ]; do wait -n; done
done <<'L'
wikipedia https://de.wikipedia.org/wiki/Rust_(Programmiersprache)
google https://www.google.com/search?q=rust+programmiersprache&hl=de document.documentElement.outerHTML.slice(0,9000)
duckduckgo https://duckduckgo.com/?q=rust [typeof(DDG),typeof(deepPreloaderOnLoad),typeof(DDG?.deep),typeof(React),Object.keys(DDG??{}).join(),performance.getEntriesByType('resource').map(e=>e.name).join()].join('|')
ddghtml https://html.duckduckgo.com/html/?q=rust
bing https://www.bing.com/search?q=rust
heise https://www.heise.de/ [...document.querySelectorAll('a-img')].slice(0,2).map(e=>e.outerHTML+' ## '+e.shadowRoot?.innerHTML).join('|')
tagesschau https://www.tagesschau.de/
spiegel https://www.spiegel.de/
github https://github.com/rust-lang/rust
rustdoc https://doc.rust-lang.org/std/vec/struct.Vec.html
mdn https://developer.mozilla.org/de/docs/Web/CSS/transition
hn https://news.ycombinator.com/
stackoverflow https://stackoverflow.com/questions/tagged/rust
amazon https://www.amazon.de/
ebay https://www.ebay.de/
reddit https://www.reddit.com/r/rust/ document.documentElement.outerHTML.slice(0,9000)
yt-suche https://www.youtube.com/results?search_query=rust document.querySelectorAll('ytd-video-renderer').length
youtube https://www.youtube.com/ document.querySelector('ytd-app')?.outerHTML.slice(0,2000)
wetter https://www.wetter.com/ [...document.querySelectorAll('img')].slice(0,6).map(e=>e.outerHTML).join('|')
chefkoch https://www.chefkoch.de/ [...document.querySelectorAll('picture,img')].slice(0,3).map(e=>e.outerHTML).join('|')
example https://example.com/
L
wait
# Bilder zum Nachprüfen der eigenen Leser
mkdir -p "$out/bilder"
for n in wetter heise chefkoch; do
    grep '^Bild' "$out/$n.txt" | grep -o 'https://.*' | grep -v '\.svg' | head -14 | nl | while read -r i u; do curl -sL -m 8 -A "$agent" -H 'Accept: image/webp,*/*' "$u" -o "$out/bilder/$n-$i"; done
done
