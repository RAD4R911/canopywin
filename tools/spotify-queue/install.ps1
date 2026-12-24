# Adds canopy-queue.js to the Spotify desktop app (or takes it out again with -Remove), then restarts Spotify.
# Run it again after a Spotify update. The untouched file is kept as Apps\xpui.before-canopy.
param([switch]$Remove)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$dir = Join-Path $env:APPDATA 'Spotify'
$spa = Join-Path $dir 'Apps\xpui.spa'
$bak = Join-Path $dir 'Apps\xpui.before-canopy'
$tmp = Join-Path $dir 'Apps\xpui.canopy-new'
$tag = '<script defer="defer" src="/canopy/queue.js"></script>'
if (-not (Test-Path $spa)) { throw "Spotify was not found at $spa" }

function Read-Text($zip, $name) {
    $r = New-Object IO.StreamReader $zip.GetEntry($name).Open()
    try { $r.ReadToEnd() } finally { $r.Dispose() }
}
function Write-Text($zip, $name, $text) {
    $old = $zip.GetEntry($name)
    if ($old) { $old.Delete() }
    $w = New-Object IO.StreamWriter $zip.CreateEntry($name).Open(), (New-Object Text.UTF8Encoding $false)
    try { $w.Write($text) } finally { $w.Dispose() }
}

# work on a copy, so a failure leaves Spotify as it was
Copy-Item $spa $tmp -Force
$zip = [IO.Compression.ZipFile]::Open($tmp, 'Update')
try {
    $html = Read-Text $zip 'index.html'
    $had = $html.Contains($tag)
    $html = $html.Replace($tag, '')
    if ($Remove) {
        $e = $zip.GetEntry('canopy/queue.js')
        if ($e) { $e.Delete() }
    } else {
        if (-not $html.Contains('</body>')) { throw 'Spotify''s page looks different than expected; nothing was changed' }
        $html = $html.Replace('</body>', "$tag</body>")
        Write-Text $zip 'canopy/queue.js' ([IO.File]::ReadAllText((Join-Path $PSScriptRoot 'canopy-queue.js')))
    }
    Write-Text $zip 'index.html' $html
} finally { $zip.Dispose() }

# the finished file has to open again and hold what we put in
$zip = [IO.Compression.ZipFile]::OpenRead($tmp)
try { $ok = (Read-Text $zip 'index.html').Contains($tag) -ne [bool]$Remove -and $zip.GetEntry('xpui.js') } finally { $zip.Dispose() }
if (-not $ok) { Remove-Item $tmp; throw 'The new file did not check out; nothing was changed' }

$running = @(Get-Process Spotify -ErrorAction SilentlyContinue)
$running | Where-Object { $_.MainWindowHandle -ne 0 } | ForEach-Object { [void]$_.CloseMainWindow() }
if ($running) { Start-Sleep 2 }
Get-Process Spotify -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 1
if (-not $had -and -not $Remove) { Copy-Item $spa $bak -Force }
Move-Item $tmp $spa -Force
if ($running) { & explorer.exe (Join-Path $dir 'Spotify.exe') }
if ($Remove) { 'Removed from Spotify.' } else { 'Installed into Spotify.' }
