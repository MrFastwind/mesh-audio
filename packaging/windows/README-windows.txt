MeshAudio for Windows
=====================
Author: MrFastwind
Source: https://github.com/MrFastwind/mesh-audio
License: GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)

MeshAudio routes local-network audio from Android/Linux/Windows peers to the
selected gateway, which plays mixed audio to the Windows default output device.
The desktop dashboard opens in your default browser at http://127.0.0.1:47102/.

Install:
  Right-click install.ps1 -> Run with PowerShell (or:
  powershell -ExecutionPolicy Bypass -File .\install.ps1)
  Optional: .\install.ps1 -AutoStart

Run:
  Start Menu -> MeshAudio (starts daemon if needed and opens dashboard)

Notes:
- Windows uses WASAPI loopback capture of the default playback device and
  renders gateway output to the Windows default output device. Pair/connect
  your Bluetooth headset in Windows Settings and select it as the default
  output device.
- Allow inbound UDP 47100 (control) and TCP 47101 (audio) in Windows Firewall
  for LAN peers. Dashboard HTTP API is loopback-only (127.0.0.1:47102).
- Logs: %LOCALAPPDATA%\MeshAudio\mesh-audio.log
- Paired devices: %LOCALAPPDATA%\MeshAudio\paired-<device-id>.list
- Uninstall: powershell -ExecutionPolicy Bypass -File .\uninstall.ps1
