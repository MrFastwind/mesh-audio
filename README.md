# MeshAudio

Distributed local-network audio routing for Linux, Android, and Windows.

One trusted device near a Bluetooth output/headset acts as the **audio gateway**.
Other devices send their local audio to it over the LAN, and the gateway mixes
local and remote audio into the Bluetooth output. Gateway selection uses
Bluetooth link quality (EWMA), with hysteresis, dwell, cooldown, and hard
failover.

Author: [MrFastwind](https://github.com/MrFastwind)  
Source: https://github.com/MrFastwind/mesh-audio  
License: GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)
[[LICENSE](LICENSE)]  
See [DISCLAIMER.md](DISCLAIMER.md).

## Quick start

- **Linux:** `make install-linux` installs the daemon, UI, desktop launcher, and
  systemd user service. Edit `~/.config/mesh-audio/mesh-audio.env` if needed,
  then open **MeshAudio** from the desktop menu.
- **Android:** `make install-android` builds and installs the APK over `adb`.
  Or install a release APK from the releases page.
- **Windows:** build/install with the PowerShell scripts or use the packaged
  release. Start **MeshAudio** from the Start Menu.

All devices must be on the same LAN. Allow inbound UDP `47100` (control) and
TCP `47101` (audio) through the firewall on every device.

## Prerequisites

Linux build:

- Rust toolchain (`cargo`, `rustc`) and `make`
- `pkg-config` and WebKitGTK 6 development files (`pkg-config webkitgtk-6.0`)
  for `mesh-audio-ui`
- At runtime: PipeWire, BlueZ (`bluetoothctl`) for Bluetooth audio, and
  `systemd --user` for the installed service

Android build:

- JDK, Android SDK platform 36, build-tools 36.0.0, platform-tools, NDK 29
- Rust Android targets (`rustup target add aarch64-linux-android x86_64-linux-android`)
- `adb` and a connected device for `make install-android`

The Makefile auto-detects toolchains in `../../toolchains` (`sdk`, `jdk-*`,
`sdk/ndk/*`). Override with `ANDROID_HOME`, `ANDROID_NDK_HOME`, `JAVA_HOME`, or
see `.opencode/skills/mesh-audio-build/SKILL.md`. `scripts/setup-android-sdk.sh`
provisions the Android SDK/NDK on CI runners.

Windows build:

- Rust + MSVC build tools on Windows, or cross-build from Linux with `cargo-xwin`
  (`rustup target add x86_64-pc-windows-msvc`)

## Build and test

```sh
make test              # fmt + clippy + workspace tests + C ABI smoke
make build-linux       # target/release/mesh-audio-linux + mesh-audio-ui
make build-android     # Rust Android libs + JNI shim + debug APK
make build             # Linux + Android
make clean             # remove build outputs
```

Per-target commands, toolchain variables, and log locations are documented in
`.opencode/skills/mesh-audio-build/SKILL.md`. Core C ABI header:
`include/mesh_audio.h`.

## Linux installation

Install the complete user-level setup (no root needed for the install itself):

```sh
make install-linux
```

This installs:

- daemon: `~/.local/bin/mesh-audio-linux`
- UI: `~/.local/bin/mesh-audio-ui`
- desktop launcher: `~/.local/share/applications/io.github.mrfastwind.meshaudio.desktop`
- icons under `~/.local/share/icons/hicolor/.../apps/io.github.mrfastwind.meshaudio.*`
- docs/license: `~/.local/share/doc/mesh-audio/`
- config: `~/.config/mesh-audio/mesh-audio.env`
- service: `~/.config/systemd/user/mesh-audio.service`
- logs: `~/.local/state/mesh-audio/mesh-audio.log`
- paired state: `~/.local/state/mesh-audio/paired-<peer-id>.list`

`make install-linux` enables and starts the systemd user service by default. To
install files without starting it, use `ENABLE_SERVICE=0 make install-linux`.
On systems without `systemd --user`, the unit file is installed but not started.

Other install targets:

```sh
make install-gui      # UI + desktop launcher + icon
make install-daemon   # daemon + config + systemd unit (enable/start)
make install-docs     # LICENSE, README, DISCLAIMER
make uninstall-linux  # remove binaries/UI/unit; keeps config, state, and logs
```

`install-daemon` migrates paired lists and the env config from legacy `edge-bt`
directories, then removes legacy EdgeBT files.

### Configure Bluetooth on Linux

The service runs with `MESH_AUDIO_ARGS` from
`~/.config/mesh-audio/mesh-audio.env`. With the default `--bt-driver auto`,
MeshAudio auto-detects a Bluetooth adapter at startup and enables Bluetooth
capability. It also selects a connected audio device, falling back to a paired
audio device, and learns its display name from `bluetoothctl`.

Normally no Bluetooth argument is needed. Pair and connect the headset in
BlueZ/your desktop first, then start/restart the service. To pin a specific
device or avoid auto-detection surprises, edit the env file:

```sh
# ~/.config/mesh-audio/mesh-audio.env
MESH_AUDIO_ARGS="--bt-capable --bt-endpoint AA:BB:CC:DD:EE:01 --bt-name Headset"
```

Apply changes with:

```sh
systemctl --user restart mesh-audio.service
```

Useful related options:

- `--bt-driver auto|bluetoothctl|noop` (`auto` is the default)
- `--bt-capable` explicitly enables gateway/Bluetooth capability
- `--bt-endpoint XX:XX:XX:XX:XX:XX` pins the Bluetooth audio device MAC
- `--bt-name NAME` sets the display name shared with peers
- `--virtual-audio PREFIX` selects the PipeWire node prefix
- `--audio-driver auto|pipewire|pulse|none` (`auto` is the default)

Auto-detection uses the currently connected device first, otherwise a paired
audio device. If you pin a headset that is not connected yet, connect it before
promoting this device to gateway.

### Service control and firewall

```sh
make start-daemon      # systemctl --user start mesh-audio.service
make stop-daemon       # systemctl --user stop mesh-audio.service
make restart-daemon    # systemctl --user restart mesh-audio.service
make status-daemon     # systemctl --user status mesh-audio.service
make logs-daemon       # journalctl --user -u mesh-audio.service -f
make enable-daemon     # systemctl --user enable --now mesh-audio.service
make disable-daemon    # systemctl --user disable --now mesh-audio.service
```

If UFW is active, allow LAN traffic:

```sh
make firewall-open     # sudo ufw allow 47100/udp + 47101/tcp
make firewall-status
make firewall-close
```

Or allow inbound UDP `47100` and TCP `47101` with your firewall manager.
Without this, Linux can discover peers but will not receive replies or audio.
For the user service to run before login: `loginctl enable-linger $USER`.

## Linux usage

1. Start the daemon (`make install-linux` already does this, or run
   `make start-daemon`).
2. Pair/connect the Bluetooth headset in BlueZ or your desktop audio settings.
3. Open **MeshAudio** from the desktop menu, or run `mesh-audio-ui`. The UI
   auto-detects `$XDG_RUNTIME_DIR/mesh-audio/control.sock`; override with
   `mesh-audio-ui --socket PATH` or `MESH_AUDIO_SOCKET`.
4. On each device, open Discovery (`DISCOVER`). Select the peer and send a
   pairing request. Both sides must accept (`PAIR_REQUEST -> PAIR_ACCEPT ->
   PAIR_CONFIRM`); reject or a 30-second timeout cancels. Paired IDs persist
   across restarts.
5. Choose audio routing mode:
   - **AUTO:** gateway is elected by Bluetooth quality, with hysteresis and
     failover.
   - **MANUAL:** automatic score-based switching is blocked; Promotes and hard
     failover still work.
   - **OFF:** capture and playback stop; moved PipeWire streams/default sink are
     restored.
6. Use **Promote** / `TAKE_LEADER` to force an eligible member to become
   gateway. The old gateway steps down when it sees the higher epoch.

The dashboard also has a Peers panel (cards, promote/unpair, pairing input),
interactive SVG Graph, filtered Log tab, Start/Promote controls, and status bar.
Incoming pair requests always alert in the Linux UI with a desktop notification.

### Run the Linux daemon manually

For a foreground test or custom setup without systemd:

```sh
./target/release/mesh-audio-linux \
  --device-id 1 \
  --audio-driver pipewire --virtual-audio mesh-audio-1 \
  --ipc-socket /tmp/mesh-audio.sock
```

Add `--bt-endpoint AA:BB:CC:DD:EE:01 --bt-name Headset` to pin a headset, or
let `--bt-driver auto` detect it. Use `--bt-driver noop --audio-driver none` for
tests. See `mesh-audio-linux --help` for ports, discovery seeds, timing,
capture, IPC, paired-file, and logging options.

Linux audio pipeline:

- `--audio-driver pipewire` uses the native PipeWire API (no `pactl`/`parec`/
  `pacat`) and creates owned nodes `<prefix>-in` (Audio/Sink capture) and
  `<prefix>-out` (Audio/Source virtual mic/program source), plus a normal
  playback stream.
- While routing is active as a candidate, the default sink and existing app
  streams move to `<prefix>-in` so local system audio is captured for uplink.
- When the device is gateway, the default sink, app streams, and MeshAudio
  playback stream target the connected Bluetooth sink (auto-detected, or from
  shared `BT_INFO` after promotion), falling back to the resolved physical/default
  sink. Playback retries sink changes and recreates the stream if the output
  disappears or reconnects.
- On routing OFF, Down, or shutdown, moved streams and the default sink are
  restored. Nodes are removed on Down/shutdown.
- `--audio-driver pulse` is a legacy CLI fallback for tests; `none` disables
  audio. Non-gateway devices send local audio over TCP and do not render locally.

### Linux UI and IPC notes

The UI is a WebKitGTK 6 dashboard built from `crates/linux-ui/`. Build needs
`pkg-config webkitgtk-6.0`. IPC runs on a background worker so the GTK loop
stays responsive. The IPC protocol is line-based; responses end with `END`.
Commands include `STATUS`, `PEERS`, `UP`, `DOWN`, `DISCOVER`/`SEARCH`,
`TAKE_LEADER`, `AUDIO_ROUTE`, `PLAYER`, `PROMOTE`, `ACCEPT`, `REJECT`, `UNPAIR`,
`LOGS`, `CLEAR_LOGS`, `SET_BT`, `SET_ENDPOINT`, `PING`, and `SHUTDOWN`.

## Android

Package: `io.github.mrfastwind.meshaudio`. Built APK:
`android/app/build/outputs/apk/debug/app-debug.apk`.

Build and install over `adb`:

```sh
make build-android
make install-android
```

The renamed package is a fresh install; old `com.edgebt.app` paired devices are
not migrated. Uninstall with `make uninstall-android`.

Usage:

- Open the app and use the shared dashboard (peers, pairing, discovery, graph,
  logs, Start/Promote, AUTO/MANUAL/OFF).
- Settings includes Behavior (auto-start on app open), General, Bluetooth,
  Network, Election, Audio & Logs, and About.
- Audio capture: enable **Capture microphone**, and on Android 10+ (API 29+)
  optionally **Route app media**. App-media routing uses `AudioPlaybackCapture`
  with per-session `MediaProjection` consent and mutes local `STREAM_MUSIC`
  while streaming; volume restores on stop, routing OFF, gateway role change, or
  projection stop. DRM, notifications, calls, and opt-out apps are not captured.
  Android 9 and older support only microphone capture.
- The engine runs in foreground `MeshAudioService` with partial wake + Wi-Fi
  locks, `START_STICKY`, and notification actions Play/Pause/Next/Previous/
  Promote.

Logs: in-app log view, **Share log**, logcat tag `MeshAudio`, and
`/sdcard/Android/data/io.github.mrfastwind.meshaudio/files/logs/mesh-audio.log`.

## Windows

Windows builds provide `mesh-audio-windows.exe` (Rust daemon + WASAPI loopback
capture/render + loopback HTTP dashboard API) and `mesh-audio-ui.exe` (starts
the daemon if needed and opens the default browser to `http://127.0.0.1:47102/`).

Build and install on Windows with Rust + MSVC build tools:

```powershell
powershell -ExecutionPolicy Bypass -File packaging\windows\build.ps1
# unpack dist\MeshAudio-windows-x86_64.zip, then:
powershell -ExecutionPolicy Bypass -File .\install.ps1 [-AutoStart]
```

Run from Start Menu **MeshAudio**. `-AutoStart` adds a Startup shortcut;
`uninstall.ps1` removes app/shortcuts, and `-RemoveData` also removes state.

From Linux repo tooling:

```sh
cargo install cargo-xwin --locked
make windows-check       # cargo check Windows target
make build-windows       # requires Windows linker/toolchain
make package-windows     # zip with PowerShell install/uninstall scripts + icon
make package-windows WINDOWS_CROSS=1   # cross-build MSVC release
```

Windows usage notes:

- Capture uses WASAPI loopback of the Windows default render device; gateway
  playback renders to the default output device. Pair/connect the Bluetooth
  headset in Windows Settings and select it as the default playback device.
- Bluetooth connect/disconnect is managed by Windows; the daemon uses the
  system default endpoint.
- Dashboard HTTP API binds `127.0.0.1:47102` only. Allow UDP `47100` / TCP
  `47101` in Windows Firewall for LAN peers.
- Logs/state: `%LOCALAPPDATA%\MeshAudio\` (`mesh-audio.log`, `paired-*.list`).

## How devices work together

- **Discovery:** devices announce on start or explicit Discovery (`DISCOVER`),
  never periodically. Discovery sends broadcast plus a local subnet unicast
  sweep, so it works when the AP blocks broadcast.
- **Identity:** default Peer ID comes from the machine hostname (FNV-1a hash);
  override on Linux with `--device-id N` and on Android in Settings. `HELLO`
  carries the hostname; peer lists show hostname first and ID second. A group is
  capped at 10 devices including self.
- **Pairing and trust:** new devices are untrusted and enter pairing mode on
  request. Both sides must accept; paired/trusted IDs are gossiped and persisted.
- **Gateway election:** eligible devices must be trusted/paired, have a fresh
  heartbeat and healthy Local Manager. BT capability is not required to serve
  as gateway. Score is smoothed BT link quality (EWMA; current quality `0` when
  no BT link). Ties keep the incumbent; new elections use deterministic device
  ID ordering.
- **Stability rules:** 15% score margin, 3-heartbeat dwell, 30s cooldown,
  3 missed heartbeats = timeout by default. The incumbent drops below 30%
  quality with a strictly better candidate holding through dwell to trigger a
  low-quality handoff. Hard failover bypasses dwell/cooldown on heartbeat
  timeout, BT link loss, or endpoint change.
- **Contracts:** freeze API/protocol/packet changes before implementation and
  update the docs under `docs/`.

## Troubleshooting

- **Peers do not appear or audio is one-way:** check same LAN/subnet, firewalls
  allowing UDP `47100` + TCP `47101`, and whether AP/client isolation blocks
  peer traffic. Try explicit Discovery. For unicast-only networks, test with
  `--peer ADDR:PORT`.
- **Bluetooth device not selected:** pair/connect it in BlueZ, restart the
  service, and check logs for `bt` messages. Pin it with `--bt-endpoint` and
  `--bt-name` in `~/.config/mesh-audio/mesh-audio.env` if needed.
- **Linux UI cannot connect:** verify the daemon service is running and the
  socket exists at `$XDG_RUNTIME_DIR/mesh-audio/control.sock` (or pass
  `--socket PATH` / set `MESH_AUDIO_SOCKET`).
- **Android install fails:** verify `adb devices` shows an authorized device and
  Android toolchain env is set; see build skill log locations.
- **Logs:** Linux `~/.local/state/mesh-audio/mesh-audio.log` or journalctl;
  Android app log view/Share log; Windows `%LOCALAPPDATA%\MeshAudio\mesh-audio.log`.

## Release automation and issues

GitHub/Gitea Actions workflows use `ubuntu-24.04` Linux runners:

- `.github/workflows/ci.yml`: Linux test/build, Android APK build, and Windows
  `cargo check` + MSVC cross-build with `cargo-xwin`.
- `.github/workflows/release.yml`: on tags `v*` or manual dispatch, builds
  Linux `.tar.gz`, Android APK, and Windows `.zip` and publishes the release.
  `scripts/setup-android-sdk.sh` provisions the Android SDK/NDK when needed.
- Packages: `make package-linux`; `make package-windows WINDOWS_CROSS=1`.
- Android signing optional secrets: `ANDROID_KEYSTORE_BASE64`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`;
  without them the workflow attaches a debug-signed installable APK.
- Windows cross-builds from Linux are compile/package-checked only; runtime
  audio and Bluetooth behavior is still validated on Windows.

File issues with the structured GitHub forms in `.github/ISSUE_TEMPLATE/`
(bug, feature, setup/usage help). Include platform, version, device role, and
relevant logs.

Non-code changes (README/docs, issue templates, AGENTS.md, license/disclaimer)
are skipped by CI via `paths-ignore`; include `[skip ci]` in commit messages for
docs/issue-only updates. Code, workflow, packaging, and dependency changes run
CI normally.

## Docs

- `docs/api.md` - Local Manager C ABI
- `docs/protocol.md` - control/data protocol
- `docs/audio-routing.mmd` - peer -> gateway -> output routing graph
- `docs/packet-format.md` - byte-level packet format
- `docs/railroad/` - Mermaid railroad diagrams
- `docs/architecture.mmd`, `docs/system-actions.mmd`, `docs/election-policy.mmd`
- `assets/branding/` - MeshAudio SVG/PNG icon sources
- `LICENSE`, `DISCLAIMER.md` - AGPLv3 and liability disclaimer
