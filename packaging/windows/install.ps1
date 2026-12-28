param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\MeshAudio",
    [switch]$AutoStart,
    [switch]$NoStartMenu
)
$ErrorActionPreference = "Stop"
$src = Split-Path -Parent $MyInvocation.MyCommand.Path
$files = @(
    "mesh-audio-windows.exe",
    "mesh-audio-ui.exe",
    "meshaudio.ico",
    "LICENSE",
    "DISCLAIMER.md",
    "README-windows.txt"
)
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
foreach ($f in $files) {
    $p = Join-Path $src $f
    if (Test-Path $p) { Copy-Item -Force $p (Join-Path $InstallDir $f) }
}
$ui = Join-Path $InstallDir "mesh-audio-ui.exe"
if (-not $NoStartMenu) {
    $startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
    New-Item -ItemType Directory -Force -Path $startMenu | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut((Join-Path $startMenu "MeshAudio.lnk"))
    $lnk.TargetPath = $ui
    $lnk.WorkingDirectory = $InstallDir
    $lnk.IconLocation = (Join-Path $InstallDir "meshaudio.ico")
    $lnk.Description = "MeshAudio distributed audio routing"
    $lnk.Save()
}
if ($AutoStart) {
    $startup = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Startup"
    New-Item -ItemType Directory -Force -Path $startup | Out-Null
    Copy-Item -Force (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\MeshAudio.lnk") (Join-Path $startup "MeshAudio.lnk")
}
Write-Host "Installed MeshAudio to $InstallDir"
Write-Host "Launch from Start Menu (MeshAudio) or run: $ui"
