Status: in-progress
Updated: 2026-12-28

# Android platform adapter

Implement Android Local Manager adapter against the frozen core ABI.

## Scope

- JNI bridge from Android Java shell to native core.
- UDP control + TCP audio transport with Android lifecycle handling.
- Bluetooth permissions and Bluetooth audio endpoint integration.
- State-gated capture and gateway playback; non-gateway has no local render.
- Persistent on-device logging accessible without debugger.

## Acceptance

- [x] Android app compiles and exposes core state.
- [ ] Heartbeat and election work against Linux peers.
- [ ] Bluetooth handoff and audio routing work on device.

## Notes

- App: Java Activity + `EngineRunner`; JNI shim `android/app/src/main/cpp/edge_bt_jni.c`. Audio uses TCP length-prefixed frames; capture/playback reconcile from `state_changed`, release on non-gateway/down.
- Rust core cross-built for `arm64-v8a` and `x86_64`; Gradle debug APK builds via `make build-android`.
- Logging: in-app log view, Share log, logcat tag `EdgeBT`, rotating file at `/sdcard/Android/data/com.edgebt.app/files/logs/edge-bt.log`.
- App installed and opened on connected device (layout crash fixed). Udp peer heartbeat/election + A2DP handoff on device still pending in `0005`.
- Paired devices persisted in SharedPreferences; pending join requests + Accept/Reject, Search devices, and Take gateway UI added.
