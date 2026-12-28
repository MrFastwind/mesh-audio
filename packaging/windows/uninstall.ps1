param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\MeshAudio",
    [switch]$RemoveData
)
$ErrorActionPreference = "SilentlyContinue"
Get-Process "mesh-audio-windows","mesh-audio-ui" | Stop-Process -Force
$links = @(
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\MeshAudio.lnk"),
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Startup\MeshAudio.lnk")
)
foreach ($l in $links) { if (Test-Path $l) { Remove-Item -Force $l } }
if (Test-Path $InstallDir) { Remove-Item -Recurse -Force $InstallDir }
if ($RemoveData) {
    $data = Join-Path $env:LOCALAPPDATA "MeshAudio"
    if (Test-Path $data) { Remove-Item -Recurse -Force $data }
}
Write-Host "Uninstalled MeshAudio"
