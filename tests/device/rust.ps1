# Richtet Oxide mit der Rust-Engine neben der bisherigen Ausgabe ein und prüft, dass Tabs, Anmeldungen und
# Tresor übernommen werden; danach Bilder von echten Seiten. Nur für Wegwerf-Rechner.
param([string]$Old, [string]$New, [string]$Out)
$ErrorActionPreference = 'Continue'; $script:bad = 0
[Console]::OutputEncoding = [Text.Encoding]::UTF8
New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
foreach ($hive in 'HKCU', 'HKLM') {
    $key = "${hive}:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
    New-Item -Force $key | Out-Null; New-ItemProperty -Force $key -Name '*' -Value $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS | Out-Null
}
$server = Start-Process python -ArgumentList "$PSScriptRoot\server.py", '8098' -WorkingDirectory $Out -PassThru -NoNewWindow
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type 'using System;using System.Runtime.InteropServices;public class M{[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")]public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();}'
[M]::SetProcessDPIAware() | Out-Null
function Ui($code) { node "$PSScriptRoot\cdp.mjs" ui $code }
function Page($code) { node "$PSScriptRoot\cdp.mjs" localtest.me $code }
function Check($name, $ok, $info) { "{0} {1} {2}" -f $(if ($ok) { 'OK    ' } else { $script:bad++; 'FEHLER' }), $name, $info }
function Screen($name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $img = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($img).CopyFromScreen(0, 0, 0, 0, $img.Size); $img.Save((Join-Path $Out "$name.png")); $img.Dispose()
}
function Engine { @(Get-Process oxide-rust -ErrorAction SilentlyContinue) }
$login = 'http://localtest.me:8098/login'; $dir = "$env:LOCALAPPDATA\Programs\Oxide Rust"

# Bisherige Ausgabe mit Daten füllen
Start-Process (Resolve-Path $Old).Path -ArgumentList '--install'; Start-Sleep 12
Ui "await new Promise(r=>setTimeout(r,2500)); await send('vault_create',{password:'Regenbogen-47-Kiesel'}); await send('vault_store',{url:'$login',username:'lena',password:'geheim-1'}); await host('go',{url:'$login'}); return 'angelegt'"
Start-Sleep 3
Page "for (let i=0;i<60&&document.readyState!=='complete';i++) await new Promise(r=>setTimeout(r,250)); document.cookie='sitzung=bleibt;max-age=999999;path=/'; return document.cookie"
Start-Sleep 3
$app = Get-Process Oxide -ErrorAction SilentlyContinue | Where-Object MainWindowHandle | Select-Object -First 1

# Rust-Ausgabe einrichten; sie schließt die alte und übernimmt deren Daten
Remove-Item -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt'), (Join-Path $Out 'results.txt')
$clock = [Diagnostics.Stopwatch]::StartNew()
Start-Process (Resolve-Path $New).Path -ArgumentList '--install'
while (-not ((Engine) | Where-Object MainWindowHandle) -and $clock.Elapsed.TotalSeconds -lt 60) { Start-Sleep -Milliseconds 300 }
"Fenster nach {0:n1} s" -f $clock.Elapsed.TotalSeconds
Start-Sleep 12; Screen 'start'
Check 'Rust-Engine laeuft' ((Engine).Count -eq 1)
Check 'alte Ausgabe geschlossen, aber noch installiert' ($app.HasExited -and (Test-Path "$env:LOCALAPPDATA\Programs\Oxide\Oxide.exe"))
Check 'Verknuepfung' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Oxide Rust.lnk")
$c = Get-Content -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt') | Select-Object -First 1
Check 'Tab und Anmeldung uebernommen' ($c -like '*sitzung=bleibt*') $c
$p = (Engine)[0]; if ($p) {
    "Speicher: {0:n0} MB" -f ($p.WorkingSet64 / 1MB)
    'Nicht von Windows geladene Bibliotheken: ' + (($p.Modules | Where-Object { $_.FileName -notlike "$env:SystemRoot*" }).Count)
    Check 'kein Edge beteiligt' (-not ($p.Modules | Where-Object { $_.ModuleName -match 'webview|msedge|EmbeddedBrowser' }))
    $p.CloseMainWindow() | Out-Null; Check 'beendet sich sauber' ($p.WaitForExit(15000))
}
Check 'Cookies gesichert' ((Get-Content -Raw -ErrorAction SilentlyContinue "$env:LOCALAPPDATA\Oxide\rust\cookie_jar.json") -like '*sitzung=bleibt*')
Remove-Item (Join-Path $Out 'cookies.txt') -ErrorAction SilentlyContinue
$clock.Restart(); Start-Process "$dir\Oxide.exe"
while (-not ((Engine) | Where-Object MainWindowHandle) -and $clock.Elapsed.TotalSeconds -lt 40) { Start-Sleep -Milliseconds 100 }
"Zweiter Start: Fenster nach {0:n1} s" -f $clock.Elapsed.TotalSeconds; Start-Sleep 8; Screen 'zweiter-start'
$c = Get-Content -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt') | Select-Object -First 1
Check 'nach Neustart noch angemeldet' ($c -like '*sitzung=bleibt*') $c
(Engine) | ForEach-Object { $_.CloseMainWindow() | Out-Null; $_.WaitForExit(15000) | Out-Null }

# Echte Seiten, jede in einem frischen Profil
$exe = Get-ChildItem $dir -Recurse -Filter oxide-rust.exe | Select-Object -First 1 -Expand FullName
$sites = [ordered]@{ google = 'https://www.google.com/search?q=rust'; youtube = 'https://www.youtube.com/'; wikipedia = 'https://de.wikipedia.org/wiki/Rust_(Programmiersprache)'; heise = 'https://www.heise.de/'; github = 'https://github.com/servo/servo'; amazon = 'https://www.amazon.de/'; reddit = 'https://www.reddit.com/'; mp4 = 'https://test-videos.co.uk/vids/bigbuckbunny/mp4/h264/360/Big_Buck_Bunny_360_10s_1MB.mp4' }
foreach ($s in $sites.GetEnumerator()) {
    $env:OXIDE_DATA = Join-Path $env:RUNNER_TEMP "daten-$($s.Key)"
    $p = Start-Process $exe -ArgumentList $s.Value -PassThru; Start-Sleep 16; Screen $s.Key; $p.Refresh()
    Check "Seite $($s.Key) ohne Absturz" (-not $p.HasExited) ("{0:n0} MB" -f ($p.WorkingSet64 / 1MB))
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
Stop-Process -Id $server.Id
"$script:bad Fehler"; exit $script:bad
