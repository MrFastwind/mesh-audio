Status: open
Updated: 2026-12-24

# Validate with real Bluetooth hardware and multiple hosts

Loopback and fake-audio integration tests pass. Validate real LAN and Bluetooth behavior.

## Scope

- Two or more hosts on same LAN with automatic discovery.
- Real `bluetoothctl` connect/disconnect and handoff between BT-capable hosts.
- PulseAudio capture and playback to actual Bluetooth output/headset.
- Location/signal-quality source feeding `ebt_on_location` and `ebt_on_bt_link`.
- Android APK install on device, UDP election against Linux peer, A2DP connect/handoff, mic capture and gateway playback, log export/share without adb.
