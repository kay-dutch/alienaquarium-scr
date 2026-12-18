# Portions copyright (c) 2026 kay-dutch, from matrixdreams-scr, MIT.
# Build AlienAquarium.scr, the Windows screensaver.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows-scr.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows-scr.ps1 -Install
#
# The result is dist\AlienAquarium.scr (the dist profile: the release build
# with fat LTO, stripped, as the macOS bundle).  -Install copies it to
# %SystemRoot%\System32 (needs an elevated prompt) or, without elevation, to
# %LOCALAPPDATA%\AlienAquarium and tells you how to pick it.  A .scr is just
# an .exe with another name.
param([switch]$Install)
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

cargo build --profile dist -p fluoddity-scr
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item target\dist\fluoddity-scr.exe "dist\AlienAquarium.scr" -Force
Write-Host "built dist\AlienAquarium.scr"

if ($Install) {
    $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if ($isAdmin) {
        Copy-Item "dist\AlienAquarium.scr" (Join-Path $env:SystemRoot "System32\AlienAquarium.scr") -Force
        Write-Host "installed to System32; choose Alien Aquarium in Settings > Personalization > Lock screen > Screen saver settings"
    } else {
        $dest = Join-Path $env:LOCALAPPDATA "AlienAquarium"
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        Copy-Item "dist\AlienAquarium.scr" $dest -Force
        Write-Host "installed to $dest\AlienAquarium.scr"
        Write-Host "Right-click it and choose Install, or run it with /s to try it."
    }
}
