# MeshAudio

Distributed local-network audio routing for Linux, Android, and Windows. The trusted device
closest to a Bluetooth output/headset acts as the audio gateway; other devices
stream local one-way audio to it over TCP.

Author: [MrFastwind](https://github.com/MrFastwind)  
Source: https://github.com/MrFastwind/mesh-audio  
License: GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)
[[LICENSE](LICENSE)]  
See [DISCLAIMER.md](DISCLAIMER.md).

## Build and test

```sh
make test
make build             # Linux daemon + GTK UI + Android debug APK
make install           # Linux binaries + icon + docs + adb install -r APK
make update            # rebuild and reinstall all targets
make uninstall         # remove Linux binaries + adb uninstall app
```

Windows release cross-build from Linux (MSVC target via `cargo-xwin`):

```sh
cargo install cargo-xwin --locked
make windows-check
make package-windows WINDOWS_CROSS=1
```

See `.opencode/skills/mesh-audio-build/SKILL.md` for toolchain env, per-target commands, and log paths.

Core C ABI header: `include/mesh_audio.h`.

## Run Linux node

```sh
./target/release/mesh-audio-linux \
  --device-id 1 \
  --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01 --bt-name "Headset" \
  --bt-driver bluetoothctl \
  --control-port 47100 --audio-port 47101 \
  --audio-driver pipewire --pulse-sink @DEFAULT_SINK@ \
  --log-file /var/log/mesh-audio/mesh-audio.log --log-level debug
```

Use `--bt-driver noop` and `--audio-driver none` for tests. See
`mesh-audio-linux --help` for peer seeds, timing, capture, IPC, paired-file, and logging options.

Virtual audio endpoints on PC (native PipeWire API, no `pactl`/`parec`/`pacat`):

```sh
mesh-audio-linux --device-id 1 --audio-driver pipewire --virtual-audio mesh-audio-1 \
  --control-port 47100 --audio-port 47101
```

This creates owned PipeWire nodes `<prefix>-in` (Audio/Sink, capture) and
`<prefix>-out` (Audio/Source, virtual mic/program source), plus a normal
application playback stream targeting the resolved `--pulse-sink`. While
routing is active as candidate, existing app streams and the default sink move
to `<prefix>-in` so local system audio is captured for uplink. When local
device is gateway, the default sink, app streams, and MeshAudio playback stream
target the connected Bluetooth sink (auto-detected under `--bt-driver auto`,
or from shared `BT_INFO` after promotion), falling back to the resolved
physical/default sink. Gateway playback retries default-sink changes and
recreates the playback stream if the output sink disappears or reconnects.
On routing OFF, Down, or shutdown, moved streams and the default sink are
restored. Nodes are removed on Down/shutdown. `--audio-driver pulse` remains as
a legacy CLI fallback for tests.

## Discovery, pairing, gateway control

- Devices discover on start or with **Discovery** (`DISCOVER`); no periodic discovery spam. Discovery uses broadcast + local subnet unicast sweep so it works when Wi-Fi blocks broadcasts.
- Default Peer ID is derived from machine hostname; override Linux with `--device-id N`, Android in Settings.
- HELLO carries hostname; peer lists show hostname first, ID secondary. Group is capped at 10 devices total.
- New devices stay untrusted and enter pairing mode on request. Pairing is mutual: both sides accept (`PAIR_REQUEST → PAIR_ACCEPT → PAIR_CONFIRM`); reject or 30s timeout cancels. Linux UI always shows pending requests regardless of Show unpaired, raises alert banner/window, and sends desktop notification.
- Gateway score uses BT link quality only; no simulated position.
- **Take gateway** (`TAKE_LEADER`) makes an eligible BT-capable member the active gateway.

## Run Linux control UI

```sh
mesh-audio-linux --device-id 1 --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01 --ipc-socket /tmp/mesh-audio.sock
mesh-audio-ui --socket /tmp/mesh-audio.sock
```

Linux UI uses WebKitGTK 6 dashboard: top Start/Promote + AUTO/MANUAL/OFF segmented control; Peers panel with cards/actions + pairing ID input; interactive SVG Graph and filtered Log tabs; bottom status bar + live indicator. Build needs `webkitgtk-6.0` dev package. IPC runs on a background worker so the GTK loop stays responsive. IPC protocol: line commands, responses end with `END`.

## Android app

Package: `io.github.mrfastwind.meshaudio`. Built APK:
`android/app/build/outputs/apk/debug/app-debug.apk`. Install:
`make install-android` (needs connected adb device). The renamed package is a
fresh install; old `com.edgebt.app` paired devices are not migrated.
About/version/AGPLv3 source link/disclaimer are in Settings and the shared dashboard About modal.
Logs: in-app log view, `Share log`, logcat tag `MeshAudio`, and
`/sdcard/Android/data/io.github.mrfastwind.meshaudio/files/logs/mesh-audio.log`.

Audio capture Settings supports **Capture microphone** and, on Android 10+
(API 29+), **Route app media**. App-media routing uses Android
`AudioPlaybackCapture` with per-session `MediaProjection` consent and mutes
local `STREAM_MUSIC` while streaming to the gateway; volume is restored on stop,
routing OFF, gateway role change, or projection stop. Capture covers media/game
audio from apps that allow playback capture; DRM, notifications, calls, and
opt-out apps are not captured. On Android 9 and older only microphone capture
is available.

## Windows

Windows build provides `mesh-audio-windows.exe` (Rust daemon + WASAPI loopback
capture/render + loopback-only HTTP dashboard API) and `mesh-audio-ui.exe`
(starts daemon if needed + opens default browser to `http://127.0.0.1:47102/`).

```powershell
# From Windows with Rust + MSVC build tools:
powershell -ExecutionPolicy Bypass -File packaging\windows\build.ps1
# unpack dist\MeshAudio-windows-x86_64.zip, then:
powershell -ExecutionPolicy Bypass -File .\install.ps1 [-AutoStart]
```

From Linux repo build tooling:

```sh
make windows-check       # cargo check Windows target
make build-windows       # requires Windows linker/toolchain
make package-windows     # zip with PowerShell install/uninstall scripts + icon
```

Windows notes:
- Audio capture uses WASAPI loopback of the default render device; gateway
  playback renders to the Windows default output device. Pair/select the
  Bluetooth headset as the Windows default playback device.
- Bluetooth connect/disconnect is managed by Windows; daemon uses the system
  default endpoint.
- Dashboard HTTP API binds `127.0.0.1:47102` only. Allow UDP `47100` / TCP `47101`
  in Windows Firewall for LAN peers.
- Logs/state: `%LOCALAPPDATA%\MeshAudio\` (`mesh-audio.log`, `paired-*.list`).
- Installer creates Start Menu shortcut; `-AutoStart` adds Startup shortcut;
  `uninstall.ps1` removes app/shortcuts, optional `-RemoveData`.


## Linux install and systemd

```sh
make install-linux     # GUI + daemon + config + desktop + systemd user unit (needs webkitgtk-6.0 dev)
# or:
make install-gui       # mesh-audio-ui + desktop launcher + icon
make install-daemon    # mesh-audio-linux + env config + systemd user service (enabled+started)
make install-docs      # LICENSE, README, DISCLAIMER under share/doc/mesh-audio
make start-daemon      # systemctl --user start mesh-audio.service
make stop-daemon       # systemctl --user stop mesh-audio.service
make restart-daemon    # systemctl --user restart mesh-audio.service
make status-daemon     # systemctl --user status mesh-audio.service
make logs-daemon       # journalctl --user -u mesh-audio.service -f
make enable-daemon     # enable --now
make disable-daemon    # disable --now
make firewall-open     # sudo ufw allow 47100/udp + 47101/tcp (Linux firewall for LAN peers)
make firewall-close    # remove those UFW rules
make uninstall-linux   # remove GUI, daemon, desktop, unit (keeps config/state/logs)
```

If UFW/firewalld is active, allow inbound UDP `47100` (control) and TCP `47101`
(audio); otherwise Linux discovers Android but never receives replies/audio.

Installed paths:
- binaries: `~/.local/bin/mesh-audio-linux`, `~/.local/bin/mesh-audio-ui`
- desktop: `~/.local/share/applications/io.github.mrfastwind.meshaudio.desktop`
- icons: `~/.local/share/icons/hicolor/{scalable,512x512}/apps/io.github.mrfastwind.meshaudio.*`
- docs/license: `~/.local/share/doc/mesh-audio/`
- config: `~/.config/mesh-audio/mesh-audio.env` (set `MESH_AUDIO_ARGS="..."`)
- service: `~/.config/systemd/user/mesh-audio.service`
- logs: `~/.local/state/mesh-audio/mesh-audio.log`
- paired state: `~/.local/state/mesh-audio/paired-<peer-id>.list`

`install-daemon` migrates paired lists and the env config from legacy `edge-bt`
directories, then removes the legacy EdgeBT service/desktop/binaries.

`install-daemon` defaults to enabling/starting the user service (`ENABLE_SERVICE=1`).
Use `ENABLE_SERVICE=0` to install only files. `mesh-audio-ui` auto-detects the
daemon IPC socket in `$XDG_RUNTIME_DIR/mesh-audio/control.sock` (override
`--socket PATH` or `MESH_AUDIO_SOCKET`). The service uses `MESH_AUDIO_ARGS` from env
file, e.g. `--bt-capable --bt-endpoint AA:BB:CC:DD:EE:01`. For a daemon before
login: `loginctl enable-linger $USER`.

## Android main interface

WebView dashboard shared with Linux: Start/Promote, AUTO/MANUAL/OFF routing,
peers panel with detail/actions (Promote/Pair/Accept/Reject/Unpair/Discovery),
interactive SVG graph, filtered log tab, status bar, and About modal. Settings
menu has grouped sections (Behavior with auto-start on app open, General,
Bluetooth, Network, Election, Audio & Logs, About) plus Share log. Engine runs in
foreground `MeshAudioService` with notification controls (Pause/Resume, Next,
Prev, Promote), wake/Wi-Fi locks, and logs to rotating app log + logcat `MeshAudio`.

## Release automation

GitHub/Gitea Actions workflows (all jobs use `ubuntu-24.04` Linux runners):
- `.github/workflows/ci.yml` runs on `main` pushes/PRs: Linux test/build,
  Android APK build, and Windows `cargo check` + MSVC cross-build with
  `cargo-xwin` (no Windows runner required).
- `.github/workflows/release.yml` runs on tags `v*` or manual dispatch: builds
  Linux `.tar.gz`, Android APK, and Windows `.zip` on one Linux runner and
  publishes the release. `scripts/setup-android-sdk.sh` provisions the Android
  SDK/NDK when the runner lacks it.
- Linux package: `make package-linux`; Windows package:
  `make package-windows WINDOWS_CROSS=1`.
- Android signing optional GitHub/Gitea secrets: `ANDROID_KEYSTORE_BASE64`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`;
  without them workflow attaches a debug-signed installable APK.
- Windows cross-build from Linux is compile/package-checked only; runtime audio
  and Bluetooth behavior is still validated on Windows.

## Filing issues and CI policy

Use the structured GitHub issue forms (`.github/ISSUE_TEMPLATE/`):
bug report, feature request, or setup/usage help. Include platform, version,
device role, and relevant logs.

Non-code changes (README/docs, issue templates, AGENTS.md, license/disclaimer)
are skipped by CI via `paths-ignore`; include `[skip ci]` in commit messages for
docs/issue-only updates. Code, workflow, packaging, and dependency changes run
CI normally.

## Docs

- `docs/api.md` - Local Manager C ABI
- `docs/protocol.md` - control/data protocol
- `docs/audio-routing.mmd` - peer->gateway->output routing graph
- `docs/packet-format.md` - byte-level packet format
- `docs/railroad/` - Mermaid railroad diagrams
- `docs/architecture.mmd`, `docs/system-actions.mmd`, `docs/election-policy.mmd`
- `assets/branding/` - MeshAudio SVG/PNG icon sources
- `LICENSE`, `DISCLAIMER.md` - AGPLv3 and liability disclaimer
