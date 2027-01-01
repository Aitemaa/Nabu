# Installs, uses and removes the packed program: test-installer.ps1 <folder with the installer>
# Only for a throwaway Windows, because it installs Nabu and changes PATH.
param([string]$Dist)
$ErrorActionPreference = 'Stop'
$setup = (Get-Item "$Dist/nabu-*-windows-x64-setup.exe").FullName
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER'
$folder = "$env:LOCALAPPDATA\Programs\Nabu Files"
$menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Nabu Files.lnk"
$extra = 'HKCU:\Software\Classes\Directory\shell\nabu\command'

function Assert([bool]$Good, [string]$Why) { if (-not $Good) { throw $Why } }
function UserPath { [Environment]::GetEnvironmentVariable('Path', 'User') }
function Install([string[]]$More) {
    $run = Start-Process -Wait -PassThru $setup ($silent + $More)
    Assert ($run.ExitCode -eq 0) "the installer ended with $($run.ExitCode)"
}

$before = UserPath
Install
Assert (Test-Path $menu) 'the Start menu entry is missing'
Assert ((UserPath).Split(';') -contains $folder) 'nabu is not on PATH'
Assert (-not (Test-Path $extra)) 'the folder menu was added without asking'

$work = (New-Item -ItemType Directory "$env:TEMP\nabu-installer-$PID").FullName
New-Item -ItemType Directory "$work\in" | Out-Null
Set-Content "$work\a.txt" 'one'
$env:Path += ";$folder"
nabu --version
nabu move "$work\a.txt" "$work\in\" | Out-Null
Assert (Test-Path "$work\in\a.txt") 'nabu did not move the file'
nabu undo | Out-Null
Assert (Test-Path "$work\a.txt") 'nabu did not put the file back'

Install '/TASKS="foldermenu,addtopath"'
Assert ((Get-ItemProperty $extra).'(default)' -eq "`"$folder\nabu.exe`" open `"%1`"") 'the folder menu is wrong'
Assert (((UserPath).Split(';') | Where-Object { $_ -eq $folder }).Count -eq 1) 'nabu is on PATH more than once'

Start-Process -Wait "$folder\unins000.exe" $silent
for ($i = 0; $i -lt 100 -and (Test-Path "$folder\nabu.exe"); $i++) { Start-Sleep -Milliseconds 100 }
Assert (-not (Test-Path "$folder\nabu.exe")) 'the program is still there'
Assert (-not (Test-Path $menu)) 'the Start menu entry is still there'
Assert (-not (Test-Path $extra)) 'the folder menu is still there'
Assert ("$(UserPath)".TrimEnd(';') -eq "$before".TrimEnd(';')) 'PATH is not as it was'
Remove-Item -Recurse -Force $work
Write-Host 'Installed, used and removed without leftovers.'
