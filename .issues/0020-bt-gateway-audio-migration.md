Status: done
Updated: 2026-12-28

# Linux gateway Bluetooth audio migration

- Root cause: Linux daemon ran with bt_capable=false and endpoint zero under
  default env; PipeWire playback stayed pinned to analog default sink after
  promotion, and Android shared placeholder MAC AA:BB:CC:DD:EE:02.
- Linux auto-detects Bluetooth adapter and connected BT audio device under
  `--bt-driver auto` when flags omitted.
- PipeWire playback stream dynamically retargets to `bluez_output.<MAC>.*`
  when local role is gateway and endpoint known; falls back to base sink;
  retries after BT connect/route changes. New native `ebt_pw_set_bt_target`.
- Linux `bluetoothctl disconnect` now targets tracked endpoint; connect accepts
  already-connected device.
- Android detects connected A2DP device endpoint/name at engine start, shares
  real BT_INFO, and sanitizes legacy placeholder MAC prefs.
- Core ignores placeholder example MACs from BT_INFO/GATEWAY_CLAIM.
- Linux gateway also moves system default sink and application streams to the
  Bluetooth sink (`bluez_output...`); candidate mode moves them to `<prefix>-in`
  for capture.
- Verified live: default sink + EdgeBT sink-input on
  bluez_output.88_0E_85_C9_E8_58.1, headset Connected: yes.
- Linux bluetoothctl connect/disconnect run on worker threads so daemon IPC
  stays responsive during gateway switch; UI IPC timeout raised to 5s.
- Verified live: TAKE_LEADER IPC response 39ms while bluetoothctl runs async.
- Tests: make test, build-linux, build-android pass.
