# Öffnet echte Seiten mit dem offiziellen Servo und fotografiert sie: Wie weit trägt die Engine?
param([string]$Exe, [string]$Out, [string[]]$Pages)
New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$i = 0
foreach ($p in $Pages) {
    $name, $url, $wait = $p.Split('|')
    $app = Start-Process $Exe -ArgumentList '--enable-experimental-web-platform-features', '--window-size', '1000x640', $url -PassThru -RedirectStandardError "$Out\$name.err.txt" -RedirectStandardOutput "$Out\$name.out.txt"
    foreach ($s in 1..2) {
        Start-Sleep ([int]$wait / 2)
        $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $img = New-Object Drawing.Bitmap $b.Width, $b.Height
        [Drawing.Graphics]::FromImage($img).CopyFromScreen(0, 0, 0, 0, $img.Size); $img.Save("$Out\$name-$s.png")
    }
    $app.Refresh()
    '{0}: laeuft={1} CPU={2:0}s RAM={3}MB' -f $name, (-not $app.HasExited), $app.TotalProcessorTime.TotalSeconds, [int]($app.WorkingSet64 / 1MB)
    if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
}
