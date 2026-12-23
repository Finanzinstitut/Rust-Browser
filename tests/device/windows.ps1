# Startet oxide.exe auf einem echten Windows, bedient es per Tastatur und legt Bildschirmfotos ab.
param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path; $Exe = (Resolve-Path $Exe).Path
$env:OXIDE_DATA = Join-Path $Out 'data'
$server = Start-Process python -ArgumentList "$PSScriptRoot\server.py", '8098' -WorkingDirectory $Out -PassThru -NoNewWindow
Start-Sleep 2
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type 'using System;using System.Runtime.InteropServices;public class W{[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();[DllImport("user32.dll")]public static extern bool ShowWindow(IntPtr h,int c);}'
[W]::SetProcessDPIAware() | Out-Null
$script:n = 0
function Shot($name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $img = New-Object Drawing.Bitmap $b.Width, $b.Height
    $g = [Drawing.Graphics]::FromImage($img); $g.CopyFromScreen(0, 0, 0, 0, $img.Size)
    $script:n++; $img.Save((Join-Path $Out ('{0:00}-{1}.png' -f $script:n, $name)))
}
function Keys($k, $wait = 1.5) { [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds ($wait * 1000) }
$app = Start-Process $Exe -PassThru
Start-Sleep 9; $app.Refresh(); [W]::SetForegroundWindow($app.MainWindowHandle) | Out-Null; Shot 'start'
Keys '^l' 1; Keys 'http://localtest.me:8098/' 1; Shot 'eingabe'; Keys '{ENTER}' 1.5; Shot 'laedt'; Start-Sleep 7; Shot 'seite'
Keys '^h' 2; Shot 'verlauf'; Keys '{ESC}' 1
Keys '^t' 3; Shot 'neuer_tab'
Keys '^w' 2; Shot 'geschlossen'
Keys '{F11}' 2; Shot 'vollbild'; Keys '{F11}' 2
$app.Refresh()
"Läuft noch: $(-not $app.HasExited), Fenster: $($app.MainWindowTitle), Speicher: $([int]($app.WorkingSet64/1MB)) MB"
'--- Ergebnisse der Testseite'; Get-Content -Encoding utf8 (Join-Path $Out 'results.txt')
if (-not $app.HasExited) { $app.CloseMainWindow() | Out-Null; Start-Sleep 3; "Sauber beendet: $($app.HasExited)" }
Stop-Process -Id $server.Id
Remove-Item -Recurse -Force $env:OXIDE_DATA -ErrorAction SilentlyContinue
