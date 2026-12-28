---
name: edge-bt-build
description: >
  Use when building, testing, installing, updating, or uninstalling EdgeBT
  targets: native Rust core, Linux daemon, and Android APK. Covers Makefile
  targets, toolchain env vars, and log locations for non-debug Android runs.
---

# EdgeBT build and install

Use the repo `Makefile` from repo root. It builds native Rust core, Linux
daemon, Rust Android static libs, JNI shim, and Android APK.

## Commands

```sh
make build            # Linux daemon + GTK UI + Android debug APK
make build-linux      # target/release/edge-bt-linux + target/release/edge-bt-ui
make build-android    # Rust Android libs + JNI .so + APK
make test             # fmt + clippy + workspace tests + C ABI smoke
make install-linux    # GUI + daemon + desktop + env config + systemd user unit
make install-gui      # edge-bt-ui + desktop launcher
make install-daemon   # edge-bt-linux + env config + systemd user service
make start-daemon     # systemctl --user start edge-bt.service
make stop-daemon      # systemctl --user stop edge-bt.service
make restart-daemon   # systemctl --user restart edge-bt.service
make status-daemon    # systemctl --user status edge-bt.service
make logs-daemon      # journalctl --user -u edge-bt.service -f
make enable-daemon    # enable --now
make disable-daemon   # disable --now
make firewall-open    # sudo ufw allow 47100/udp + 47101/tcp (required if UFW active)
make firewall-status  # show UFW status
make install-android  # adb install -r to connected device
make uninstall-linux  # remove GUI/daemon/desktop/unit, keep config/state/logs
make uninstall        # remove Linux install + adb uninstall app
make update           # rebuild and reinstall all targets
make clean            # remove cargo target + Gradle/jniLibs outputs
```

Options: `BUILD_TYPE=debug|release`, `PREFIX=~/.local`, `ENABLE_SERVICE=1|0`,
`ANDROID_ABIS="arm64-v8a x86_64"`. APK output:
`android/app/build/outputs/apk/<type>/app-<type>.apk`.
Linux paths: config `~/.config/edge-bt/edge-bt.env` (`EDGE_BT_ARGS`), service
`~/.config/systemd/user/edge-bt.service`, log `~/.local/state/edge-bt/edge-bt.log`,
desktop `~/.local/share/applications/edge-bt-ui.desktop`. UI auto-detects
`$XDG_RUNTIME_DIR/edge-bt/control.sock` (override `--socket` or `EDGE_BT_SOCKET`).
WebKitGTK 6 dev package (`pkg-config webkitgtk-6.0`) is required for `edge-bt-ui`.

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

## Android testing without debugger

- App logs to external app files dir:
  `/sdcard/Android/data/com.edgebt.app/files/logs/edge-bt.log`
  (rotates at 1 MiB, keeps 3 backups). Same content goes to logcat tag `EdgeBT`
  and in-app log view.
- Use in-app `Share log` button to export/copy last 1000 lines.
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
edge-bt-linux --log-file /var/log/edge-bt/edge-bt.log --log-level debug \
  --device-id 1 --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01
```

`--log-max-bytes N` changes rotation threshold (default 2 MiB, 3 backups).
State events still print `EVENT state=... role=... epoch=...` on stdout.

## Linux IPC / UI

Daemon IPC socket defaults to `$XDG_RUNTIME_DIR/edge-bt/control.sock`
(fallback `/tmp/edge-bt/control.sock`). Override `--ipc-socket PATH`;
disable with `--no-ipc`.

```sh
edge-bt-ui --socket /tmp/edge-bt.sock
```

UI polls `STATUS`, `PEERS`, and `LOGS 200` every 500 ms; controls:
`UP`, `DOWN`, `DISCOVER`, `TAKE_LEADER`, `ACCEPT id`, `REJECT id`, `UNPAIR id`,
`SET_BT connected quality rssi [mac]`, `SET_ENDPOINT mac`, `SHUTDOWN`.
`STATUS` exposes own Device ID, Local IP, Control/Audio ports; `PEERS` exposes peer
IP/ports, role (★ gateway), latency_us median heartbeat RTT. Show unpaired is a
checkbox default off. Every IPC response ends with `END`.
Build requires `pkg-config webkitgtk-6.0`; `make build-linux` builds both binaries.

## Virtual audio and paired memory

- `--virtual-audio PREFIX`: sets prefix for native PipeWire virtual nodes
  `<PREFIX>-in` (Audio/Sink capture) and `<PREFIX>-out` (Audio/Source program).
  Created on start, retained across migration, destroyed on down/shutdown; no
  global defaults or app streams changed. `--audio-driver pulse` is legacy fallback.
- Paired/trusted IDs: Linux `--paired-file` (default `$XDG_STATE_HOME/edge-bt/paired-<id>.list`
  or `~/.local/state/edge-bt/paired-<id>.list`); Android SharedPreferences `pairedDevices`.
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
