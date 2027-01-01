# Trashes files with Nabu and has Windows restore them: test-bin.ps1 <nabu.exe>
# Only for a throwaway Windows, because it adds to the history and the Recycle Bin.
param([string]$Nabu)
$ErrorActionPreference = 'Stop'
$Nabu = (Resolve-Path $Nabu).Path
$work = (Get-Item (New-Item -ItemType Directory "$HOME\nabu-bin-$PID")).FullName
$shell = New-Object -ComObject Shell.Application

function Assert([bool]$Good, [string]$Why) { if (-not $Good) { throw $Why } }
function Get-Mine { @($shell.Namespace(10).Items() | Where-Object { $_.ExtendedProperty('System.Recycle.DeletedFrom') -like "$work*" }) }

# The first round can find no bin yet, and then the shell makes it.
foreach ($round in 1, 2, 3) {
    New-Item -ItemType Directory "$work\folder v1.2\inside" | Out-Null
    Set-Content "$work\folder v1.2\inside\a.txt" ('x' * 3000)
    Set-Content "$work\caf$([char]0xE9) $([char]0x590F).txt" 'text'
    Set-Content "$work\.settings" 'text'
    Set-ItemProperty "$work\.settings" IsReadOnly $true
    $names = @(Get-ChildItem $work).Name

    & $Nabu trash "$work\*"
    Assert ($LASTEXITCODE -eq 0) 'nabu trash failed'
    Assert (@(Get-ChildItem -Force $work).Count -eq 0) 'something was not trashed'
    $items = Get-Mine
    Assert ($items.Count -eq 3) "Windows shows $($items.Count) of 3 items"
    foreach ($item in $items) {
        Write-Host "round ${round}: '$($item.Name)', $($item.ExtendedProperty('System.Size')) bytes, deleted $($item.ExtendedProperty('System.Recycle.DateDeleted'))"
        $age = [DateTime]::UtcNow - $item.ExtendedProperty('System.Recycle.DateDeleted')
        Assert ([math]::Abs($age.TotalMinutes) -lt 5) 'the time is wrong'
    }

    if ($round -lt 3) {
        foreach ($item in $items) { $item.InvokeVerb('undelete') }
        for ($i = 0; $i -lt 100 -and (Get-Mine).Count; $i++) { Start-Sleep -Milliseconds 100 }
    } else {
        & $Nabu undo
        Assert ($LASTEXITCODE -eq 0) 'nabu undo failed'
    }
    Assert ((Get-Mine).Count -eq 0) 'something is still in the bin'
    Assert ((@(Get-ChildItem $work).Name -join '|') -eq ($names -join '|')) 'not everything came back'
    Assert ((Get-Content "$work\folder v1.2\inside\a.txt").Length -eq 3000) 'the folder came back changed'
    Remove-Item -Recurse -Force $work\*
}
Remove-Item -Recurse -Force $work
Write-Host 'Windows restores what Nabu trashes.'
