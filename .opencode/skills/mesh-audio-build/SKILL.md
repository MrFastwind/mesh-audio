---
name: mesh-audio-build
description: >
  Use when building, testing, installing, updating, or uninstalling MeshAudio
  targets: native Rust core, Linux daemon, and Android APK. Covers Makefile
  targets, toolchain env vars, and log locations for non-debug Android runs.
---

# MeshAudio build and install

Use the repo `Makefile` from repo root. It builds native Rust core, Linux
daemon, Rust Android static libs, JNI shim, and Android APK.

## Commands

```sh
make build            # Linux daemon + GTK UI + Android debug APK
make build-linux      # target/release/mesh-audio-linux + target/release/mesh-audio-ui
make build-android    # Rust Android libs + JNI .so + APK
make test             # fmt + clippy + workspace tests + C ABI smoke
make install-linux    # GUI + daemon + desktop + env config + systemd user unit
make install-gui      # mesh-audio-ui + desktop launcher
make install-daemon   # mesh-audio-linux + env config + systemd user service
make start-daemon     # systemctl --user start mesh-audio.service
make stop-daemon      # systemctl --user stop mesh-audio.service
make restart-daemon   # systemctl --user restart mesh-audio.service
make status-daemon    # systemctl --user status mesh-audio.service
make logs-daemon      # journalctl --user -u mesh-audio.service -f
make enable-daemon    # enable --now
make disable-daemon   # disable --now
make firewall-open    # sudo ufw allow 47100/udp + 47101/tcp (required if UFW active)
make firewall-status  # show UFW status
make install-android  # adb install -r to connected device
make uninstall-linux  # remove GUI/daemon/desktop/unit, keep config/state/logs
make uninstall        # remove Linux install + adb uninstall app
make update           # rebuild and reinstall all targets
make clean            # remove cargo target + Gradle/jniLibs outputs
# Windows:
make windows-check    # cargo check mesh-audio-windows for Windows target
make build-windows    # build mesh-audio-windows.exe + mesh-audio-ui.exe (needs Windows target linker)
make package-windows  # build dist/MeshAudio-windows-x86_64.zip with packaging/windows/*
# Linux cross-build of Windows MSVC release:
cargo install cargo-xwin --locked
make windows-check
make package-windows WINDOWS_CROSS=1
```

Windows crate: `crates/windows` (`mesh-audio-windows` + `mesh-audio-ui`).
Windows logs/state: `%LOCALAPPDATA%\MeshAudio\mesh-audio.log` and
`paired-<device-id>.list`. Dashboard HTTP API binds `127.0.0.1:47102` and
serves shared `crates/linux-ui/ui.html`; `mesh-audio-ui.exe` starts daemon if
needed and opens default browser. WASAPI loopback captures default output while
candidate; gateway renders to Windows default output endpoint. Build package on
Windows with `powershell -ExecutionPolicy Bypass -File packaging\windows\build.ps1`.

Options: `BUILD_TYPE=debug|release`, `PREFIX=~/.local`, `ENABLE_SERVICE=1|0`,
`ANDROID_ABIS="arm64-v8a x86_64"`. APK output:
`android/app/build/outputs/apk/<type>/app-<type>.apk`.
Linux paths: config `~/.config/mesh-audio/mesh-audio.env` (`MESH_AUDIO_ARGS`), service
`~/.config/systemd/user/mesh-audio.service`, log `~/.local/state/mesh-audio/mesh-audio.log`,
desktop `~/.local/share/applications/io.github.mrfastwind.meshaudio.desktop`, icons under `~/.local/share/icons/hicolor/.../apps/io.github.mrfastwind.meshaudio.*`. UI auto-detects
`$XDG_RUNTIME_DIR/mesh-audio/control.sock` (override `--socket` or `MESH_AUDIO_SOCKET`).
WebKitGTK 6 dev package (`pkg-config webkitgtk-6.0`) is required for `mesh-audio-ui`.

## Toolchain

`Makefile` auto-detects `../../toolchains` next to the repo:
`toolchains/sdk` (ANDROID_HOME), `toolchains/jdk-*` (JAVA_HOME),
`toolchains/sdk/ndk/*` (ANDROID_NDK_HOME). Override via env if paths differ:

```sh
export JAVA_HOME=/path/to/jdk-21
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/29.0.14206865
```

Needs Android platform 36, build-tools 36.0.0, platform-tools, NDK 29, and
Rust Android targets:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
```

CI/Gitea runners can provision the Android SDK/NDK with:

```sh
ANDROID_HOME=/opt/android-sdk scripts/setup-android-sdk.sh
```

Windows release CI uses Ubuntu 24.04 + `cargo-xwin`:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
make windows-check
make build-windows WINDOWS_CROSS=1
```

## Android testing without debugger

- App logs to external app files dir:
  `/sdcard/Android/data/io.github.mrfastwind.meshaudio/files/logs/mesh-audio.log`
  (rotates at 1 MiB, keeps 3 backups). Same content goes to logcat tag `MeshAudio`
  and in-app log view.
- Use in-app `Share log` menu item to export/copy last 1000 lines.
- Use `Stop` to flush/stop engine; log file persists across runs.
- Set `Log level` (`ERROR`..`TRACE`) in app before Start; default `DEBUG`.
- Permissions: grant `RECORD_AUDIO` for mic capture and `BLUETOOTH_CONNECT`
  for A2DP connect attempt. Bluetooth connect is best-effort hidden A2DP API;
  if it fails, pair/connect headset in Android system settings and check log.
- To reach Linux peer on LAN, set `Peer seeds` to `linux-ip:47100`; on Linux
  add Android as peer or use broadcast.

## Linux logging

Daemon logs to stderr by default. Add persistent rotating log:

```sh
mesh-audio-linux --log-file /var/log/mesh-audio/mesh-audio.log --log-level debug \
  --device-id 1 --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01
```

`--log-max-bytes N` changes rotation threshold (default 2 MiB, 3 backups).
State events still print `EVENT state=... role=... epoch=...` on stdout.

## Linux IPC / UI

Daemon IPC socket defaults to `$XDG_RUNTIME_DIR/mesh-audio/control.sock`
(fallback `/tmp/mesh-audio/control.sock`). Override `--ipc-socket PATH`;
disable with `--no-ipc`.

```sh
mesh-audio-ui --socket /tmp/mesh-audio.sock
```

UI polls `STATUS`, `PEERS`, and `LOGS 200` every 500 ms; controls:
`UP`, `DOWN`, `DISCOVER`, `TAKE_LEADER`, `ACCEPT id`, `REJECT id`, `UNPAIR id`,
`SET_BT connected quality rssi [mac]`, `SET_ENDPOINT mac`, `SHUTDOWN`.
`STATUS` exposes own Device ID, Local IP, Control/Audio ports; `PEERS` exposes peer
IP/ports, role (★ gateway), latency_us median heartbeat RTT. Every IPC response ends with `END`.
Build requires `pkg-config webkitgtk-6.0`; `make build-linux` builds both binaries.

## Virtual audio and paired memory

- `--virtual-audio PREFIX`: sets prefix for native PipeWire virtual nodes
  `<PREFIX>-in` (Audio/Sink capture) and `<PREFIX>-out` (Audio/Source program).
  Created on start, retained across migration, destroyed on down/shutdown; no
  global defaults or app streams changed. `--audio-driver pulse` is legacy fallback.
- Paired/trusted IDs: Linux `--paired-file` (default `$XDG_STATE_HOME/mesh-audio/paired-<id>.list`
  or `~/.local/state/mesh-audio/paired-<id>.list`); Android SharedPreferences `pairedDevices`.
- Discovery is only at startup or explicit `DISCOVER`/Discovery; no periodic HELLO.
  Discovery broadcasts HELLO and sweeps local subnet unicast addresses (fallback
  when Wi-Fi AP blocks broadcast).
- Default Peer ID = hostname hash; override Linux `--device-id N`, Android Settings.
- HELLO name = hostname; peer lists display hostname first (ID secondary). Max 10 devices per group.
- Gateway score uses BT quality only; no location coordinates.
- New devices stay untrusted and enter pairing mode on request. Pairing is mutual:
  both sides accept (`PAIR_REQUEST -> PAIR_ACCEPT -> PAIR_CONFIRM`); reject or
  30s timeout cancels without pairing. Completion gossips membership and persists
  paired devices.
- Accept (`ACCEPT id`) accepts an incoming pair request or initiates mutual pairing;
  `TAKE_LEADER` manually claims gateway role.
