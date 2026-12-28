Status: done
Updated: 2026-12-28

# Android settings cleanup and autostart

- Settings dialog now grouped into Behavior, General, Bluetooth, Network,
  Election, Audio & Logs; single-column fields, labeled fallback quality,
  auto-detected BT endpoint hint, styled dark inputs/checkboxes.
- Added `autoStart` preference / "Start engine when app opens" checkbox.
- MainActivity.onServiceConnected starts engine from prefs when autoStart is
  enabled and service is not already running.
- Android build + APK install + launch verified.
