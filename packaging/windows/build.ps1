$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Push-Location $root
cargo build --release -p mesh-audio-windows --target x86_64-pc-windows-msvc
$bin = Join-Path $root "target\x86_64-pc-windows-msvc\release"
$stage = Join-Path $root "dist\MeshAudio-windows-x86_64"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item (Join-Path $bin "mesh-audio-windows.exe") $stage
Copy-Item (Join-Path $bin "mesh-audio-ui.exe") $stage
Copy-Item (Join-Path $root "assets\branding\meshaudio.ico") $stage
Copy-Item (Join-Path $root "LICENSE") $stage
Copy-Item (Join-Path $root "DISCLAIMER.md") $stage
Copy-Item (Join-Path $PSScriptRoot "install.ps1") $stage
Copy-Item (Join-Path $PSScriptRoot "uninstall.ps1") $stage
Copy-Item (Join-Path $PSScriptRoot "README-windows.txt") $stage
$zip = Join-Path $root "dist\MeshAudio-windows-x86_64.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Write-Host "Packaged $zip"
Pop-Location
