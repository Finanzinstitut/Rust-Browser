#!/usr/bin/env bash
# Aktualisiert die mitgelieferten Filterlisten (crates/core/assets/engine.dat.gz).
set -euo pipefail
cd "$(dirname "$0")/.."
asset=crates/core/assets/engine.dat.gz
[ -f "$asset" ] || : > "$asset"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
run() { cargo run -q --release -p oxide-core --example build_engine -- "$@"; }
run | while read -r i url; do echo "url = \"$url\""; echo "output = \"$tmp/$i.txt\""; done > "$tmp/curl.cfg"
curl -fsSL --retry 3 --parallel -K "$tmp/curl.cfg"
run "$tmp" "$asset"
