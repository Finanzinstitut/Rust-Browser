#!/usr/bin/env bash
# Baut die Gegenprobe-App ohne Gradle: build.sh ziel.apk
set -euo pipefail
out=$(realpath -m "$1"); cd "$(dirname "$0")"; w=$(mktemp -d)
bt=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1); jar=$(ls -d "$ANDROID_HOME"/platforms/android-*/android.jar | sort -V | tail -1)
javac -nowarn --release 11 -cp "$jar" -d "$w/c" $(find src -name '*.java')
"$bt/d8" --min-api 29 --lib "$jar" --output "$w" $(find "$w/c" -name '*.class')
"$bt/aapt2" link -I "$jar" --manifest AndroidManifest.xml -o "$w/a.apk"; (cd "$w" && zip -q a.apk classes.dex)
"$bt/zipalign" -f 4 "$w/a.apk" "$w/b.apk"
keytool -genkeypair -keystore "$w/k" -storepass android -alias a -keyalg RSA -validity 30 -dname CN=Test 2>/dev/null
"$bt/apksigner" sign --ks "$w/k" --ks-pass pass:android --out "$out" "$w/b.apk"; rm -r "$w"
