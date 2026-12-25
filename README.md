# Oxide

Ein Browser für **Android** (`.apk`) und **Windows 11** (`.exe`) mit Glas-Oberfläche, eingebautem Werbeblocker und verschlüsseltem Passwort-Tresor. Der Kern ist in Rust geschrieben und auf beiden Systemen derselbe.

## Aufbau

| Ordner | Inhalt |
| --- | --- |
| `crates/core` | Rust-Kern: Werbeblocker, Tresor, Import, Verlauf, Lesezeichen, Adressleiste |
| `crates/desktop` | Windows-App (Rust, `tao` + `wry`, Oberfläche in HTML/CSS/JS) |
| `crates/rust` | Windows-App ohne Edge: dieselbe Oberfläche auf der Rust-Engine [Servo](https://servo.org) (in Arbeit) |
| `crates/android` | JNI-Brücke zum Kern |
| `android` | Android-Oberfläche (Kotlin, Jetpack Compose) |
| `tests` | Browser-Tests der Skripte sowie Bedientests auf echtem Windows und Android |

Webseiten zeigt die Engine des Systems an: Android System WebView bzw. Microsoft Edge WebView2, beides Chromium. Sicherheitsupdates der Engine kommen damit automatisch vom System. Die Ausgabe in `crates/rust` zeichnet Seiten stattdessen selbst mit Servo. Servo ist jünger als Chromium: Manche Seiten sehen anders aus oder laufen noch nicht, und Seiten laufen ohne eigene Sandbox.

## Werbeblocker

Oxide benutzt [adblock-rust](https://github.com/brave/adblock-rust), die Engine von Brave, mit 16 Filterlisten (uBlock Origin, EasyList, EasyPrivacy, Listen gegen Cookie-Banner, AdGuard-Listen für deutsche und mobile Seiten …). Er sperrt Anfragen, entfernt Tracking-Parameter, blendet leere Werbeflächen aus, führt uBlock-Scriptlets aus (z. B. für YouTube) und verwirft Pop-ups, die ohne Klick aufgehen. Die Listen aktualisieren sich täglich.

Kein Blocker erwischt immer alles: Seiten ändern ihre Werbung laufend, und Werbung, die vom selben Server wie der Inhalt kommt, ist manchmal nicht zu unterscheiden. Auf Android kann WebView außerdem Unteranfragen nur sperren oder ersetzen, nicht umschreiben.

## Passwort-Tresor

- Das Master-Passwort wird mit Argon2id (64 MiB) gestreckt; jeder Eintrag ist einzeln mit XChaCha20-Poly1305 verschlüsselt.
- Alles bleibt auf dem Gerät. Ein vergessenes Master-Passwort lässt sich nicht zurücksetzen. Ändern kannst du es unten in der Passwortliste.
- Bei offenem Tresor trägt Oxide Benutzername und Passwort von selbst ein: nur auf genau der gespeicherten Adresse, nur in leere Felder und nie beim Registrieren. Auf anderen Seiten derselben Domain genügt ein Klick. Ist der Tresor gesperrt, lässt er sich direkt auf der Seite öffnen.
- Android: Entsperren per Fingerabdruck oder Gesicht über den Hardware-Schlüsselspeicher, Sperre nach einer Minute im Hintergrund, keine Bildschirmfotos.

## Aus anderen Browsern übernehmen

- **Windows** findet Chrome, Edge, Brave, Firefox und andere selbst und übernimmt Verlauf und Lesezeichen direkt.
- **Android** erlaubt keiner App, die Daten anderer Browser zu lesen. Dort wählst du eine exportierte Datei aus; die App zeigt für jeden Browser den Weg.
- **Passwörter** geben Browser auf beiden Systemen nur als CSV-Export heraus.
- Erkannt werden Passwort-CSV, Lesezeichen-HTML, Google Takeout (ZIP/JSON) und Firefox' `places.sqlite`.

## Gesten auf dem Handy

| Geste | Wirkung |
| --- | --- |
| Vom Rand wischen | Zurück, mit Vorschau |
| Leiste antippen | Suchen oder Adresse eingeben |
| Leiste seitlich wischen | Tab wechseln |
| Leiste nach oben wischen | Tab-Übersicht |
| Leiste nach unten wischen | Leiste schrumpft zum Griff |
| Leiste gedrückt halten und ziehen | Leiste nach oben oder unten versetzen |
| Tab in der Übersicht seitlich wischen | Tab schließen |

## Bauen

**Windows** (auf Windows mit den Visual-C++-Buildtools):

```
cargo build --release -p oxide-desktop
```

Unter Linux geht es mit MinGW: `cargo build --release --target x86_64-pc-windows-gnu -p oxide-desktop`.

Beim ersten Öffnen richtet sich `oxide.exe` unter `%LOCALAPPDATA%\Programs\Oxide` ein. Eine neuere Datei zu öffnen aktualisiert die installierte; die Daten liegen getrennt davon in `%LOCALAPPDATA%\Oxide` und bleiben. Mit gesetztem `OXIDE_DATA` startet die Datei ohne Einrichtung mit diesem Datenordner.

**Android** (JDK 17+, Android SDK 36, NDK 28.2.13676358, `cargo install cargo-ndk`, `rustup target add aarch64-linux-android`):

```
gradle -p android assembleRelease
```

Signiert wird mit `android/keystore.properties` (`storeFile`, `storePassword`, `keyAlias`, `keyPassword`); fehlt die Datei, mit dem Debug-Schlüssel. Updates installiert Android nur, wenn sie mit demselben Schlüssel signiert sind.

Filterlisten neu einbacken: `tools/update-filters.sh`.

## Tests

```
cargo test --release -p oxide-core
cargo build --release -p oxide-core --example page_script && node tests/web/content.test.js target/release/examples/page_script
node tests/web/ui.test.js bilder/
```

`.github/workflows/build.yml` baut beide Apps und bedient sie auf einem echten Windows und einem Android-Emulator. Bildschirmfotos und Programme liegen danach als Artefakte am Lauf.

## Lizenz

GPL-3.0, weil die Filterlisten und Scriptlets von uBlock Origin darunter stehen.
