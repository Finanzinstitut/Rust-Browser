# Öffnet eine neue Oxide.exe über einer laufenden alten und prüft, dass alle Daten bleiben und die Anmelde-Karte
# zuverlässig über der Seite steht. Nur für Wegwerf-Rechner: benutzt den echten Datenordner.
param([string]$Old, [string]$New, [string]$Out)
$ErrorActionPreference = 'Continue'; $script:bad = 0
[Console]::OutputEncoding = [Text.Encoding]::UTF8
New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
# Oxide gibt eigene Startoptionen vor; dann zählt nur die Richtlinie.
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
    [Drawing.Graphics]::FromImage($img).CopyFromScreen(0, 0, 0, 0, $img.Size); $img.Save((Join-Path $Out "$name.png")); $img
}
$login = 'http://localtest.me:8098/login'
$dir = "$env:LOCALAPPDATA\Programs\Oxide"
Start-Process (Resolve-Path $Old).Path -ArgumentList '--install'
Start-Sleep 12
$app = Get-Process | Where-Object { $_.Path -eq "$dir\Oxide.exe" } | Select-Object -First 1
Get-CimInstance Win32_Process -Filter "name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -notlike '*--type=*' } | ForEach-Object { 'WebView2: ' + $_.CommandLine }
try { (Invoke-WebRequest -TimeoutSec 5 http://127.0.0.1:9333/json).Content } catch { "Kein Zugang: $_" }
Ui "await new Promise(r=>setTimeout(r,2500)); await send('vault_create',{password:'Regenbogen-47-Kiesel'}); await send('vault_store',{url:'$login',username:'lena',password:'geheim-1'}); await send('bookmark_toggle',{url:'$login',title:'Merken'}); await host('go',{url:'$login'}); return 'angelegt'"
if ($LASTEXITCODE) { 'Keine Verbindung zur Webview'; Stop-Process -Id $server.Id; exit 1 }
Start-Sleep 3
Page "for (let i=0;i<60&&document.readyState!=='complete';i++) await new Promise(r=>setTimeout(r,250)); document.cookie='sitzung=bleibt;max-age=999999;path=/'; localStorage.x='auch'; return document.cookie"
Start-Sleep 3

$setup = Start-Process (Resolve-Path $New).Path -ArgumentList '--install' -PassThru
$setup.WaitForExit(40000) | Out-Null; Start-Sleep 6; $app.Refresh()
$running = @(Get-Process | Where-Object { $_.Path -eq "$dir\Oxide.exe" })
Check 'alte Version beendet' $app.HasExited
Check 'neue Version laeuft' ($running.Count -eq 1) (Get-Content "$dir\version.txt")
Check 'Datei ersetzt' ((Get-FileHash "$dir\Oxide.exe").Hash -eq (Get-FileHash $New).Hash)
Check 'Startmenue' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Oxide.lnk")
$tab = Ui "return current().url"; Check 'Tab noch da' ($tab -eq $login) $tab
$c = Page "return document.cookie+' '+localStorage.x"; Check 'Anmeldung noch da' ($c -eq 'sitzung=bleibt auch') $c
$v = Ui "await send('vault_unlock',{password:'Regenbogen-47-Kiesel'}); return (await send('vault_matches',{url:'$login'})).map(l=>l.username).join()+' '+(await send('bookmarked',{url:'$login'}))"
Check 'Passwort und Lesezeichen noch da' ($v -eq 'lena true') $v

function Last { Get-Content -Encoding utf8 (Join-Path $Out 'results.txt') | Select-Object -Last 1 }
# Ein Konto: Oxide trägt es ohne Klick ein und fragt nichts.
Remove-Item -ErrorAction SilentlyContinue (Join-Path $Out 'results.txt')
Ui "await host('go',{url:'http://localtest.me:8098/zwei'}); await new Promise(r=>setTimeout(r,900)); await host('go',{url:'$login'}); return 1" | Out-Null; Start-Sleep 3
$r = Last; $k = Ui "return !!document.querySelector('#card.show')"
Check 'Login von selbst eingetragen' ($r -like '*lena*geheim-1*' -and $k -eq 'false') "$r Karte: $k"; (Screen 'automatisch').Dispose()
# Gesperrter Tresor: Karte erscheint trotzdem, nach dem Oeffnen wird eingetragen.
Remove-Item -ErrorAction SilentlyContinue (Join-Path $Out 'results.txt')
Ui "await send('vault_lock'); await host('go',{url:'http://localtest.me:8098/zwei'}); await new Promise(r=>setTimeout(r,900)); await host('go',{url:'$login'}); return 1" | Out-Null; Start-Sleep 2
(Screen 'gesperrt').Dispose()
$k = Ui "const p=document.querySelector('#card.show input'); if(!p) return 'keine Karte'; p.value='Regenbogen-47-Kiesel'; document.querySelector('#card .pri').click(); await new Promise(r=>setTimeout(r,3000)); return 'Karte da'"
$r = Last; Check 'Nach dem Oeffnen eingetragen' ($k -eq 'Karte da' -and $r -like '*lena*geheim-1*') "$k $r"
# Zwei Konten: Auswahl bleibt stehen.
Ui "await send('vault_store',{url:'$login',username:'max',password:'geheim-m'}); return 1" | Out-Null
$n = Ui "const ok=()=>card?.kind==='fill'&&document.querySelector('#card').classList.contains('show'); let n=0; for(let i=0;i<12;i++){ await host('go',{url:'http://localtest.me:8098/zwei'}); await new Promise(r=>setTimeout(r,350)); await host('go',{url:'$login'}); await new Promise(r=>setTimeout(r,600)); for(let k=0;k<20&&!ok();k++) await new Promise(r=>setTimeout(r,120)); n+=ok() } return n"
Check 'Karte bei jedem Laden' ($n -eq '12') "$n von 12"
$p = (Ui "const r=document.querySelector('#card').getBoundingClientRect(), w=[...document.querySelectorAll('#card .row')].find(r=>r.textContent.includes('max')).getBoundingClientRect(), k=devicePixelRatio; return [screenX*k+(r.x+7)*k, screenY*k+(r.y+r.height/2)*k, screenX*k+(w.x+w.width/2)*k, screenY*k+(w.y+w.height/2)*k].map(Math.round).join()").Split(',')
$px = (Screen 'karte').GetPixel([int]$p[0], [int]$p[1])
Check 'Karte steht sichtbar ueber der Seite' ($px.R -eq 27 -and $px.G -eq 23 -and $px.B -eq 40) $px
[M]::SetCursorPos([int]$p[2], [int]$p[3]) | Out-Null; Start-Sleep -Milliseconds 300; [M]::mouse_event(2, 0, 0, 0, 0); [M]::mouse_event(4, 0, 0, 0, 0); Start-Sleep 2
$r = Last
Check 'Klick auf die Karte fuellt aus' ($r -like '*max*geheim-m*') $r
Page "const f=document.forms[0]; f.user.value='neu'; f.querySelector('[type=password]').value='geheim-2'; f.action='/zwei'; f.requestSubmit(); return 'abgeschickt'"
Start-Sleep 3
$s = Ui "return current().url.split('?')[0]+' '+document.querySelector('#card.show .top div')?.textContent"
Check 'Speichern-Frage ueberlebt die Weiterleitung' ($s -like '*/zwei Passwort speichern*') $s
(Screen 'speichern').Dispose()
Ui "document.querySelector('#card .pri').click(); return 1" | Out-Null; Start-Sleep 1; (Screen 'hinweis').Dispose()
$v = Ui "return (await send('vault_matches',{url:'$login'})).map(l=>l.username).sort().join()"; Check 'Gespeichert' ($v -eq 'lena,max,neu') $v
# Aktualisieren aus dem Browser heraus: der Testserver spielt GitHub und bietet dieselbe Datei als 99.0.0 an.
$next = [IO.File]::ReadAllBytes((Resolve-Path $New).Path) + [Text.Encoding]::ASCII.GetBytes('neu')
[IO.File]::WriteAllBytes((Join-Path $Out 'Oxide.exe'), $next)
$hash = (Get-FileHash (Join-Path $Out 'Oxide.exe')).Hash.ToLower()
@{ tag_name = 'v99.0.0'; body = 'Neu in dieser Version: Test'; assets = @(@{ name = 'Oxide.exe'; size = $next.Length; digest = "sha256:$hash"; browser_download_url = 'http://127.0.0.1:8098/Oxide.exe' }) } |
    ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8NoBOM (Join-Path $Out 'latest.json')
Ui "await host('go',{url:'http://localtest.me:8098/zwei'}); return 1" | Out-Null; Start-Sleep 3
$running | ForEach-Object { $_.CloseMainWindow() | Out-Null }; Start-Sleep 4
$env:OXIDE_UPDATE_URL = 'http://127.0.0.1:8098/latest.json'
$first = Start-Process "$dir\Oxide.exe" -PassThru; Start-Sleep 14
$c = Ui "return document.querySelector('#card.show .top div')?.textContent"; Check 'Update-Meldung erscheint' ($c -eq 'Oxide 99.0.0 ist da') $c
(Screen 'update').Dispose()
Ui "[...document.querySelectorAll('#card button')].find(b=>b.textContent==='Jetzt aktualisieren').click(); return 1" | Out-Null
Start-Sleep 22; $first.Refresh()
$running = @(Get-Process | Where-Object { $_.Path -eq "$dir\Oxide.exe" })
Check 'nach Klick neu gestartet' ($first.HasExited -and $running.Count -eq 1) "$($running.Count) Fenster"
Check 'heruntergeladene Datei installiert' ((Get-FileHash "$dir\Oxide.exe").Hash -eq $hash)
$t = Ui "return current().url.split('?')[0]+' '+(await send('vault_state')).exists"; Check 'Tab und Tresor nach dem Update' ($t -like '*/zwei True' -or $t -like '*/zwei true') $t
(Screen 'danach').Dispose()
Check 'aufgeraeumt' (-not (Test-Path "$dir\Oxide.update.exe"))
$running | ForEach-Object { $_.CloseMainWindow() | Out-Null }; Start-Sleep 2; Stop-Process -Id $server.Id
"$script:bad Fehler"; exit $script:bad
