Status: done
Updated: 2026-12-28

# BT link quality reporting and false gateway switch

- Last two AUTO switches (epochs 60 and 62) happened because Note 8 gateway
  reported bt_connected=0 bt_quality=0 while A2DP was actually connected;
  Linux reported static quality=100 and won low-quality handoff after 3s dwell.
- Android EngineRunner now syncs NativeCore.onBtLink on A2DP connect/disconnect
  and probes A2DP link every 2s (RSSI via hidden getRssi when available, else
  configured quality). Updates are queued to engine thread.
- Linux main polls bluetoothctl info every 2s and calls on_bt_link with actual
  connected state and RSSI when BlueZ exposes it (RSSI dBm -> 0..100); fallback
  configured quality when connected without RSSI, 0 when disconnected.
- Core on_bt_link logs Info on state change, Debug on quality-only updates.
- Test B isolated with --bt-driver noop; initial Noop link simulates configured
  quality for integration tests.
- Checks: cargo fmt, make test, build-linux, build-android, install-linux,
  install-android.
- Regression fix: Note 8 BluetoothManager.getConnectedDevices(A2DP) throws
  Profile not supported; use A2DP proxy connection state fallback, tri-state
  unknown, ignore transient disconnecting, debounce 3 probe misses before link
  loss. Prevents gateway relinquish/reconnect loop.
