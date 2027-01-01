# Packs the built program: package.ps1 <folder with nabu.exe> <output folder>
param([string]$Programs, [string]$Out)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$Programs = (Resolve-Path $Programs).Path
New-Item -Force -ItemType Directory $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$version = (& "$Programs/nabu.exe" --version).Split(' ')[1]

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $iscc)) {
    choco install innosetup --no-progress -y
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup could not be installed' }
}
& $iscc /Q "/DAppVersion=$version" "/DSourceDir=$Programs" "/DOutputDir=$Out" "$root\packaging\windows\nabu.iss"
if ($LASTEXITCODE -ne 0) { throw "Inno Setup stopped with code $LASTEXITCODE" }

$files = "$Programs/nabu.exe", "$root/LICENSE", "$root/THIRD-PARTY-LICENSES.txt"
Compress-Archive -Force -Path $files -DestinationPath "$Out/nabu-$version-windows-x64.zip"
Write-Host "packed Nabu $version"
