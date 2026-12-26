# Prüft Oxide Pur (eigene Engine) auf einem echten Windows neben dem bisherigen Oxide. Nur für Wegwerf-Rechner.
param([string]$Old, [string]$New, [string]$Out)
$ErrorActionPreference = 'Continue'; $script:bad = 0; $script:n = 0
[Console]::OutputEncoding = [Text.Encoding]::UTF8
New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path; $New = (Resolve-Path $New).Path
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
foreach ($hive in 'HKCU', 'HKLM') {
    $key = "${hive}:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
    New-Item -Force $key | Out-Null; New-ItemProperty -Force $key -Name '*' -Value $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS | Out-Null
}
$server = Start-Process python -ArgumentList "$PSScriptRoot\server.py", '8098' -WorkingDirectory $Out -PassThru -NoNewWindow
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type 'using System;using System.Runtime.InteropServices;public class M{public struct R{public int l,t,r,b;}[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out R r);[DllImport("user32.dll")]public static extern bool ShowWindow(IntPtr h,int c);[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")]public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();}'
[M]::SetProcessDPIAware() | Out-Null
function Ui($code) { node "$PSScriptRoot\cdp.mjs" ui $code }
function Page($code) { node "$PSScriptRoot\cdp.mjs" localtest.me $code }
function Check($name, $ok, $info) { "{0} {1} {2}" -f $(if ($ok) { 'OK    ' } else { $script:bad++; 'FEHLER' }), $name, $info }
function Screen($name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $img = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($img).CopyFromScreen(0, 0, 0, 0, $img.Size); $script:n++; $img.Save((Join-Path $Out ('{0:00}-{1}.png' -f $script:n, $name))); $img.Dispose()
}
function Pur { @(Get-Process Oxide-Pur, oxide-pur -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Sort-Object Id -Unique) }
function Front { $p = (Pur)[0]; if ($p) { [M]::SetForegroundWindow($p.MainWindowHandle) | Out-Null } }
function Keys($k, $wait = 1) { [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds ($wait * 1000) }
function Go($url, $wait = 3) { Front; Keys '^l' 0.5; Keys $url 0.5; Keys '{ENTER}' $wait }
# Klick relativ zur linken oberen Ecke des Fensters; negative Werte zählen von rechts und unten.
function Click($x, $y, $wait = 0.8) {
    $r = New-Object M+R; [M]::GetWindowRect((Pur)[0].MainWindowHandle, [ref]$r) | Out-Null
    $px = $(if ($x -lt 0) { $r.r } else { $r.l }) + $x; $py = $(if ($y -lt 0) { $r.b } else { $r.t }) + $y
    [M]::SetCursorPos($px, $py) | Out-Null; Start-Sleep -Milliseconds 150; [M]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 40; [M]::mouse_event(4, 0, 0, 0, 0); Start-Sleep -Milliseconds ($wait * 1000)
}
function Rect { $r = New-Object M+R; [M]::GetWindowRect((Pur)[0].MainWindowHandle, [ref]$r) | Out-Null; "$($r.l),$($r.t),$($r.r),$($r.b)" }
function Wait-Pur($limit) { $c = [Diagnostics.Stopwatch]::StartNew(); while (-not (Pur) -and $c.Elapsed.TotalSeconds -lt $limit) { Start-Sleep -Milliseconds 50 }; $c.Elapsed.TotalSeconds }
$login = 'http://localtest.me:8098/login'; $dir = "$env:LOCALAPPDATA\Programs\Oxide Pur"

# Bisheriges Oxide mit Tresor und Anmeldung
Start-Process (Resolve-Path $Old).Path -ArgumentList '--install'; Start-Sleep 11
Ui "await new Promise(r=>setTimeout(r,2000)); await send('vault_create',{password:'Regenbogen-47-Kiesel'}); await send('vault_store',{url:'$login',username:'lena',password:'geheim-1'}); await host('go',{url:'$login'}); return 'angelegt'"
Start-Sleep 3
Page "for (let i=0;i<60&&document.readyState!=='complete';i++) await new Promise(r=>setTimeout(r,250)); document.cookie='sitzung=bleibt;max-age=999999;path=/'; return document.cookie"
Start-Sleep 3
$app = Get-Process Oxide -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
$before = (Get-FileHash "$env:LOCALAPPDATA\Programs\Oxide\Oxide.exe").Hash

# Einrichten, während das bisherige Oxide offen ist
Start-Process $New -ArgumentList '--install'
"Fenster nach {0:n1} s (mit Einrichten)" -f (Wait-Pur 30); Start-Sleep 3; Screen 'neben-altem'
$app.Refresh(); Check 'bisheriges Oxide laeuft weiter' (-not $app.HasExited)
Check 'Verknuepfung' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Oxide Pur.lnk")
$p = (Pur)[0]; Check 'genau ein Fenster' ((Pur).Count -eq 1); $p.CloseMainWindow() | Out-Null; Check 'beendet sich sauber' ($p.WaitForExit(8000))
$app.CloseMainWindow() | Out-Null; $app.WaitForExit(15000) | Out-Null; Start-Sleep 4

# Zweiter Start: Anmeldungen werden aus dem alten Profil kopiert
$env:OXIDE_LOG = '1'
Start-Process "$dir\Oxide-Pur.exe" -RedirectStandardError (Join-Path $Out 'log.txt')
"Fenster nach {0:n2} s" -f (Wait-Pur 20); Start-Sleep 2; Screen 'start'
$p = (Pur)[0]
Check 'kein fremder Browser im Programm' (-not ($p.Modules | Where-Object { $_.ModuleName -match 'webview|msedge|EmbeddedBrowser|mshtml|libEGL|jscript' }))
'Eigene Dateien im Prozess: ' + (($p.Modules | Where-Object { $_.FileName -notlike "$env:SystemRoot*" }).ModuleName -join ', ')
Remove-Item -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt')
Go $login 4; Screen 'anmeldung'
$c = Get-Content -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt') | Select-Object -First 1
Check 'Anmeldung aus dem bisherigen Oxide uebernommen' ($c -like '*sitzung=bleibt*') $c
Check 'Profil des bisherigen Oxide unveraendert installiert' ((Get-FileHash "$env:LOCALAPPDATA\Programs\Oxide\Oxide.exe").Hash -eq $before)
# Gesperrter Tresor: Die Karte fragt gleich auf der Seite nach dem Master-Passwort
Remove-Item -ErrorAction SilentlyContinue (Join-Path $Out 'results.txt')
Keys 'Regenbogen-47-Kiesel' 0.5; Keys '{ENTER}' 4; Screen 'tresor-offen'
$r = Get-Content -Encoding utf8 -ErrorAction SilentlyContinue (Join-Path $Out 'results.txt') | Select-Object -Last 1
Check 'Tresor auf der Seite geoeffnet, Login ausgefuellt' ($r -like '*lena*geheim-1*') $r
Go 'http://localtest.me:8098/' 4; Screen 'testseite'
'--- Ergebnisse der Testseite'; Get-Content -Encoding utf8 -ErrorAction SilentlyContinue (Join-Path $Out 'results.txt')

# Fenster
$small = Rect; $full = [Windows.Forms.Screen]::PrimaryScreen.Bounds
Keys '{F11}' 1.5; Screen 'vollbild'; $r = New-Object M+R; [M]::GetWindowRect($p.MainWindowHandle, [ref]$r) | Out-Null
Check 'Vollbild fuellt den Bildschirm' ($r.l -le 0 -and $r.t -le 0 -and $r.r -ge $full.Width -and $r.b -ge $full.Height) (Rect); Keys '{F11}' 1.5
Check 'Groesse nach dem Vollbild wieder wie vorher' ((Rect) -eq $small) (Rect)
[M]::ShowWindow($p.MainWindowHandle, 3) | Out-Null; Start-Sleep 1; Screen 'maximiert'; "Maximiert: $(Rect), vorher $small"
[M]::ShowWindow($p.MainWindowHandle, 9) | Out-Null; Start-Sleep 1; Check 'Groesse nach dem Maximieren wieder wie vorher' ((Rect) -eq $small) (Rect)
Keys '% ' 0.5; Screen 'systemmenue'; Keys '{ESC}' 0.5; Keys '{F11}' 1.5
Check 'Tasten gehen nach dem Systemmenue weiter' ((Rect) -ne $small) (Rect); if ((Rect) -ne $small) { Keys '{F11}' 1 }
Keys '^t' 1.5; Screen 'neuer-tab'; Keys '^h' 2; Screen 'verlauf'; Keys '^w' 1
$p.Refresh(); "Speicher: {0:n0} MB" -f ($p.WorkingSet64 / 1MB)
$p.CloseMainWindow() | Out-Null; Check 'beendet sich sauber' ($p.WaitForExit(8000))

# Selbst aktualisieren: Der Testserver bietet eine neuere Fassung an, ein Klick auf der Karte genügt
$next = Join-Path $Out 'Oxide-Pur.exe'; [IO.File]::WriteAllBytes($next, [IO.File]::ReadAllBytes($New) + [byte[]](1..16)); $hash = (Get-FileHash $next).Hash.ToLower()
$asset = @{ name = 'Oxide-Pur.exe'; size = (Get-Item $next).Length; digest = "sha256:$hash"; browser_download_url = 'http://127.0.0.1:8098/Oxide-Pur.exe' }
[IO.File]::WriteAllText((Join-Path $Out 'latest.json'), (ConvertTo-Json -Depth 5 -InputObject @(@{ tag_name = 'pur-v99.0.0'; body = '- Testnotiz'; assets = @($asset) })))
$env:OXIDE_UPDATE_URL = 'http://127.0.0.1:8098/latest.json'
Start-Process "$dir\Oxide-Pur.exe" -RedirectStandardError (Join-Path $Out 'update.txt'); Wait-Pur 20 | Out-Null; Start-Sleep 9; Screen 'neue-version'
$old = (Pur)[0].Id; Front; Click -117 236 1; Screen 'aktualisiert-gerade'; Start-Sleep 9; Screen 'nach-dem-update'
Check 'Aktualisierung eingespielt' ((Get-FileHash "$dir\Oxide-Pur.exe").Hash.ToLower() -eq $hash)
$p = (Pur)[0]; Check 'startet danach von selbst neu' ($p -and $p.Id -ne $old)
$env:OXIDE_UPDATE_URL = $null; Go $login 4; Screen 'login-nach-update'
$c = Get-Content -ErrorAction SilentlyContinue (Join-Path $Out 'cookies.txt') | Select-Object -Last 1
Check 'Anmeldung nach der Aktualisierung noch da' ($c -like '*sitzung=bleibt*') $c
if ($p) { $p.CloseMainWindow() | Out-Null; Check 'beendet sich sauber' ($p.WaitForExit(8000)) }
Remove-Item $next, (Join-Path $Out 'latest.json') -ErrorAction SilentlyContinue

# Echte Seiten, jede in einem frischen Profil
$sites = [ordered]@{ wikipedia = 'https://de.wikipedia.org/wiki/Rust_(Programmiersprache)'; google = 'https://www.google.com/search?q=rust'; heise = 'https://www.heise.de/'; github = 'https://github.com/rust-lang/rust' }
foreach ($s in $sites.GetEnumerator()) {
    $env:OXIDE_DATA = Join-Path $env:RUNNER_TEMP "daten-$($s.Key)"
    $p = Start-Process $New -ArgumentList $s.Value -PassThru -RedirectStandardError (Join-Path $Out "$($s.Key).txt"); Start-Sleep 12; Screen $s.Key; $p.Refresh()
    Check "Seite $($s.Key) ohne Absturz" (-not $p.HasExited) ("{0:n0} MB" -f ($p.WorkingSet64 / 1MB))
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
Stop-Process -Id $server.Id
"$script:bad Fehler"; exit $script:bad
