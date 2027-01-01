# Opens the real window and uses it with keys and the clipboard: test-window.ps1 <nabu.exe> <pictures>
# Only for a throwaway Windows, because it changes files and the clipboard.
param([string]$Nabu, [string]$Pictures)
$ErrorActionPreference = 'Stop'
$Nabu = (Resolve-Path $Nabu).Path
New-Item -Force -ItemType Directory $Pictures | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
$window = [IntPtr]::Zero
$keys = @{ Back = 0x08; Tab = 0x09; Enter = 0x0D; Esc = 0x1B; End = 0x23; Home = 0x24; Up = 0x26; Down = 0x28; Delete = 0x2E; F1 = 0x70; F2 = 0x71 }

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public struct Area { public int Left, Top, Right, Bottom; }
public static class Native {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr picture, uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Area area);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Area area);
}
'@

function Save-Picture([string]$Name) {
    if (-not [Native]::IsWindowVisible($window)) { return }
    Start-Sleep -Milliseconds 300
    $area = New-Object Area
    [Native]::GetWindowRect($window, [ref]$area) | Out-Null
    $bitmap = New-Object Drawing.Bitmap ($area.Right - $area.Left), ($area.Bottom - $area.Top)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $target = $graphics.GetHdc()
    [Native]::PrintWindow($window, $target, 2) | Out-Null
    $graphics.ReleaseHdc($target)
    $bitmap.Save("$Pictures\$Name.png")
    $graphics.Dispose()
    $bitmap.Dispose()
}

function Assert([bool]$Good, [string]$Why) {
    if (-not $Good) { Save-Picture 'failed'; throw $Why }
}

function Wait-For([string]$What, [scriptblock]$Done) {
    for ($i = 0; $i -lt 400; $i++) {
        if (& $Done) { return }
        Start-Sleep -Milliseconds 25
    }
    Save-Picture 'failed'
    throw "waited 10 seconds for $What"
}

function Send-Keys([string[]]$Names) {
    foreach ($name in $Names) {
        [Native]::PostMessageW($window, 0x0100, $keys[$name], 1) | Out-Null
        Start-Sleep -Milliseconds 40
    }
}

function Send-Text([string]$Text) {
    foreach ($char in $Text.ToCharArray()) {
        [Native]::PostMessageW($window, 0x0102, [int]$char, 1) | Out-Null
    }
    Start-Sleep -Milliseconds 60
}

function Find-Nabu {
    $script:window = [Native]::FindWindowW('NabuFilesWindow', [NullString]::Value)
    $window -ne [IntPtr]::Zero -and [Native]::IsWindowVisible($window)
}

$state = "$env:LOCALAPPDATA\nabu\window.json"
function Shown { try { Get-Content -Raw $state | ConvertFrom-Json } catch { $null } }
function Shows([string]$Folder) { (Shown).folder -eq $Folder }
function Chosen([string]$Name) { ((Shown).items | ForEach-Object { Split-Path -Leaf $_ }) -join ',' -eq $Name }

$root = (New-Item -ItemType Directory (Join-Path $env:USERPROFILE "nabu-test-$PID")).FullName
$work = "$root\Work"
New-Item -ItemType Directory "$work\Archive", "$root\Many" | Out-Null
foreach ($name in 'Annual report.txt', 'budget.csv', 'notes.md') { Set-Content "$work\$name" $name }
foreach ($i in 1..10000) { [IO.File]::Create(('{0}\Many\file {1:d5}.txt' -f $root, $i)).Dispose() }

Write-Host 'A file opens its folder, with the file selected, and the terminal goes on'
$clock = [Diagnostics.Stopwatch]::StartNew()
& $Nabu open "$work\notes.md"
Assert ($LASTEXITCODE -eq 0) "nabu open ended with $LASTEXITCODE"
Wait-For 'the window' { Find-Nabu }
Write-Host "shown after about $($clock.ElapsedMilliseconds) ms"
$process = Get-Process nabu
$null = $process.Handle
$inside = New-Object Area
[Native]::GetClientRect($window, [ref]$inside) | Out-Null
Write-Host "$($inside.Right) x $($inside.Bottom) pixels"
Wait-For 'the folder' { Shows $work }
Wait-For 'the file' { Chosen 'notes.md' }
Save-Picture '1-open'

Write-Host 'F2 renames, also with accents'
Send-Keys F2
Send-Text "caf$([char]0xE9) $([char]0x590F)"
Send-Keys Enter
Wait-For 'the new name' { Test-Path "$work\caf$([char]0xE9) $([char]0x590F).md" }
Save-Picture '2-renamed'

Write-Host 'Typing filters, and Enter and Backspace move around'
Send-Text 'arch'
Wait-For 'only the folder' { Chosen 'Archive' }
Send-Keys Enter
Wait-For 'the folder inside' { Shows "$work\Archive" }
Send-Keys Back
Wait-For 'the folder above' { Shows $work }

Write-Host 'Delete moves to the Recycle Bin'
Send-Keys Esc
Send-Text 'budg'
Wait-For 'the file' { Chosen 'budget.csv' }
Send-Keys Delete
Wait-For 'the file to be gone' { -not (Test-Path "$work\budget.csv") }
Save-Picture '3-trashed'
& $Nabu undo | Out-Null
Assert (Test-Path "$work\budget.csv") 'undo did not bring the file back'

Write-Host 'Help'
Send-Keys F1
Save-Picture '4-help'
Send-Keys Esc, Esc, Esc

Write-Host 'Nothing happens while nothing is asked'
Start-Sleep 1
$process.Refresh()
$before = $process.TotalProcessorTime.TotalMilliseconds
Start-Sleep 3
$process.Refresh()
$used = $process.TotalProcessorTime.TotalMilliseconds - $before
Write-Host "idle used $used ms, with $([math]::Round($process.PrivateMemorySize64 / 1MB, 1)) MB of private memory"
Assert ($used -lt 32) 'Nabu is busy while idle'

Write-Host 'Closing leaves nothing running'
[Native]::PostMessageW($window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
Wait-For 'the window to close' { $process.HasExited }

Write-Host 'A folder with 10,000 files'
& $Nabu open "$root\Many"
Wait-For 'the window' { Find-Nabu }
$process = Get-Process nabu
Wait-For 'the folder' { Shows "$root\Many" }
Send-Keys End
Wait-For 'the last file' { Chosen 'file 10000.txt' }
Save-Picture '5-many'
[Native]::PostMessageW($window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
Wait-For 'the window to close' { $process.HasExited }
Remove-Item -Recurse -Force $root
Write-Host 'All window checks passed.'
