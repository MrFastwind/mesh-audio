# AGENTS.md

## Project objective

Route audio between nearby devices. The device closest to the Bluetooth output or connected headset acts as the audio gateway. Other devices route audio through it.

## Distributed architecture

Diagram: [docs/architecture.mmd](docs/architecture.mmd)

## Event reactions and lifecycle

Diagram: [docs/system-actions.mmd](docs/system-actions.mmd)

## Protocol requirements

- Control plane: Local Managers exchange heartbeats carrying liveness, BT link quality, signal quality, epoch, and gateway role. Heartbeat loss triggers election and failover. Discovery is explicit (startup/search), and untrusted devices require join-request acceptance.
- Data plane: efficient low-latency audio streaming to the active gateway. Include sequencing, timestamps, jitter buffering, and adaptive quality.
- Gateway switch reroutes audio streams and reconnects the Bluetooth link to the new gateway device.

Diagram: [docs/protocols.mmd](docs/protocols.mmd)

## Gateway election policy

Goal: pick the best eligible gateway while minimizing unnecessary switching.

- Eligibility: trusted/paired member, fresh heartbeat, healthy Local Manager. BT capability/link not required to serve as gateway.
- Score: smoothed BT link quality percentage (EWMA over heartbeat samples, current 0 when no BT link). No simulated position/coordinates; BT quality still ranks candidates in AUTO.
- Discovery: HELLO only at device start or explicit search (`DISCOVER` / Discovery); heartbeat goes to known peers only. Discovery sends broadcast + local subnet unicast sweep (works when AP blocks broadcast). Unknown devices show join/pair requests. Pairing is mutual: initiator sends `PAIR_REQUEST`, target enters pairing mode; both must accept (`PAIR_REQUEST → PAIR_ACCEPT → PAIR_CONFIRM`), then membership is gossiped. Reject or 30s timeout cancels without pairing. Paired/trusted IDs persist across restarts. Default Peer/Device ID = hostname hash (override with `--device-id` on Linux or Settings on Android). HELLO carries hostname display name; peer list shows hostname first (ID secondary); max 10 devices per group.
- Hysteresis: current gateway stays unless a challenger beats it by a switch margin, or incumbent BT quality drops below 30% and a strictly better candidate holds for dwell.
- Dwell: challenger must hold the margin for a dwell window before handoff.
- Cooldown: no planned switch within the cooldown window after the last switch (bypassed by low-quality threshold handoff).
- Hard failover bypasses dwell and cooldown: heartbeat timeout, BT link loss, or endpoint change triggers immediate election among eligible devices.
- Manual override: `Promote` / `TAKE_LEADER` forces any active trusted member to claim next epoch (reason manual) and switches routing mode to MANUAL. MANUAL blocks score-based switches; only promotion or hard failover changes gateway.
- Tie-break: keep incumbent. New election uses deterministic device ID ordering.
- Split-brain guard: each gateway switch increments an epoch; old gateway steps down on higher epoch.

Starting defaults, tune after measurement: 15% score margin, 3 heartbeat dwell, 30s cooldown, 3 missed heartbeats = timeout.

Diagram: [docs/election-policy.mmd](docs/election-policy.mmd)

## Core design constraint

Gateway selection is a distributed-computing problem. Gateway policy must change with device BT link quality and group membership. Keep election, approval, and failover logic explicit and testable.

Gateway scoring uses BT link quality only; position/coordinate simulation is removed. Trusted peers share BT endpoint MAC + display name (`BT_INFO`); new gateway auto-connects old gateway's headset while old gateway disconnects on stepdown. BT-capable devices use quality for proximity to endpoint.

Freeze API, protocol, and packet contracts before implementation. Update the relevant docs under `docs/`.

## Repository layout

- `crates/core/` - Rust core: packet encode/decode, election/state engine, C ABI. Keep platform-free.
- `crates/linux/` - Linux daemon/adapter: UDP control + TCP audio transport, Unix-socket IPC control server, paired-device persistence, state-aware audio pipeline with native PipeWire virtual endpoints, `bluetoothctl`/noop BT driver, legacy Pulse CLI fallback, rotating file logs.
- `crates/windows/` - Windows daemon/adapter (`mesh-audio-windows`): UDP control + TCP audio, WASAPI loopback capture + render, loopback HTTP dashboard API serving shared `ui.html`, browser launcher `mesh-audio-ui`, Windows paths/logging/paired files.
- `packaging/windows/` - PowerShell build/install/uninstall scripts and Windows README.
- `crates/linux-ui/` - WebKitGTK C shell `mesh-audio-ui` embedding `ui.html` dark dashboard; background IPC bridge to daemon. Android WebView loads same `ui.html` via JS bridge.
- `android/` - Java Android app, JNI shim `src/main/cpp/mesh_audio_jni.c`, Gradle project.
- `packaging/linux/` - systemd user unit, desktop launcher, env config templates.
- `Makefile` - build/test/install/uninstall/update + systemd daemon controls for Linux + Android.
- `.opencode/skills/mesh-audio-build/SKILL.md` - build/install skill and log locations.
- `include/mesh_audio.h` - C ABI header. Keep in sync with `crates/core/src/ffi.rs` and `docs/api.md`.
- `tests/ffi_smoke.c` + `scripts/test-ffi.sh` - C ABI smoke test.
- `docs/api.md` - Local Manager C ABI contract.
- `docs/protocol.md` - control and data plane behavior.
- `docs/packet-format.md` - byte-level packet layout and validation.
- `docs/railroad/` - Mermaid railroad diagrams (`railroad-ebnf-beta`).
- `assets/branding/` - MeshAudio icon sources (SVG + PNG).
- `LICENSE`, `DISCLAIMER.md` - AGPL-3.0-or-later license and liability disclaimer.

## Issues and CI policy

- File user issues with structured GitHub issue forms in `.github/ISSUE_TEMPLATE/` (bug, feature, setup help); include platform/version/device role/logs.
- Skip CI for non-code-only changes: use `[skip ci]` in commit messages. `.github/workflows/ci.yml` ignores docs/README/AGENTS/LICENSE/DISCLAIMER/issue-template/branding-only paths.
- CI/release jobs use `ubuntu-24.04` Gitea/GitHub-compatible Linux runners; Android SDK setup uses `scripts/setup-android-sdk.sh`; Windows MSVC release is cross-built on Linux with `cargo-xwin` (`WINDOWS_CROSS=1`), compile-checked only (no Windows runtime tests).

## Build and test

```sh
make test
make build
make install-linux   # GUI + daemon + systemd user unit + desktop + env config
make install
make update
# Windows:
make windows-check
make build-windows      # native Windows target/linker required
make package-windows
# Linux cross-build of Windows release (cargo-xwin MSVC target):
cargo install cargo-xwin --locked
make package-windows WINDOWS_CROSS=1
```

Linux service ops: `make start-daemon|stop-daemon|restart-daemon|status-daemon|logs-daemon|enable-daemon|disable-daemon`; `make uninstall-linux` removes GUI/daemon/desktop/unit (keeps config/state/logs). `ENABLE_SERVICE=0` installs unit without starting. Unit uses `~/.config/mesh-audio/mesh-audio.env` (`MESH_AUDIO_ARGS`); UI auto-detects `$XDG_RUNTIME_DIR/mesh-audio/control.sock`.

Linux firewall: `make firewall-open` / `firewall-close` / `firewall-status` (UFW allows UDP 47100 control + TCP 47101 audio). Without inbound allow, Linux sends but never receives peer replies/audio. Discovery sweep socket is nonblocking; UI must not block on discovery.

Equivalent raw checks:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/test-ffi.sh
```

Makefile auto-detects toolchains in `../../toolchains` (`sdk`, `jdk-*`, `sdk/ndk/*`). Android build cross-compiles `mesh-audio-core` for `aarch64-linux-android` and `x86_64-linux-android`, compiles the JNI shim with NDK clang into `android/app/src/main/jniLibs/<abi>/`, then runs Gradle wrapper. Set `JAVA_HOME`, `ANDROID_HOME`, `ANDROID_NDK_HOME` to override.

Tests need no hardware. Core tests use an in-memory mock host. Linux integration tests spawn real daemon processes over loopback (UDP control + TCP audio); audio test injects fake `parec`/`pacat` scripts via `PATH`.

For local tests use `--bt-driver noop --audio-driver none --broadcast-ip 127.0.0.1`. Control is UDP; audio is TCP. `--peer ADDR:PORT` seeds broadcast fanout for loopback/unicast-only LANs.

Logging: core emits structured logs via host callback. Linux logger supports `--log-level`, `--log-file`, `--log-max-bytes` (rotating). Android app logs to external files dir `Android/data/io.github.mrfastwind.meshaudio/files/logs/mesh-audio.log`, logcat tag `MeshAudio`, and in-app log view/Share log.

Default peer/device ID derives from machine hostname (FNV-1a hash, 31-bit nonzero): Linux reads `/proc/sys/kernel/hostname`, Android uses device name/`Build.MODEL`; override with Linux `--device-id` or Android Settings field. Own ID/ports are shown in both UIs and logs. `HELLO.name` also carries the hostname/display name; peer lists show hostname first (ID secondary). Group cap: 10 devices including self; extra admits/members fail with warning.

Linux IPC: daemon listens on `$XDG_RUNTIME_DIR/mesh-audio/control.sock` (fallback `/tmp/mesh-audio/control.sock`, override `--ipc-socket PATH`, disable `--no-ipc`). Line protocol: `STATUS`, `PEERS`, `UP`, `DOWN`, `DISCOVER`/`SEARCH`, `TAKE_LEADER`, `AUDIO_ROUTE [auto|manual|off|toggle]`, `PLAYER play|pause|next|previous|stop|toggle`, `PROMOTE device_id`, `ACCEPT id`, `REJECT id`, `UNPAIR id`, `LOGS n`, `CLEAR_LOGS`, `SET_BT connected quality rssi [mac]`, `SET_ENDPOINT mac`, `PING`, `SHUTDOWN`; responses end with `END`. GTK UI performs IPC on a background thread and applies results on the GTK main thread. `STATUS` includes own device ID, hostname, control/audio ports, local IP, BT capability/quality, routing mode (`AUDIO_MODE`), and promotion eligibility (`ELIGIBLE`); `PEERS` includes peer IP, control/audio ports, median latency_us, role/trust. Discovery is explicit (startup or `DISCOVER`), not periodic; Linux enables SO_BROADCAST and Android binds IPv4 wildcard + MulticastLock + subnet unicast sweep fallback.

Linux UI: WebKitGTK 6 dark dashboard matching MeshAudio design: top Start/Promote + AUTO/MANUAL/OFF segmented control; peers panel with cards, per-peer promote/unpair and pairing input; Graph tab with interactive SVG gateway/peer graph; Log tab with level filter/clear; bottom status bar + connection/routing indicator. Build requires `webkitgtk-6.0` dev package. Incoming pairing requests raise alert banner + window present + desktop notification. Android main UI is WebView loading same dark dashboard via JS bridge; Settings (grouped sections + auto-start on app open toggle + About)/Share log/About in action menu; engine runs in foreground `MeshAudioService` with partial wake + wifi locks, START_STICKY, and persistent notification actions Play/Pause/Next/Previous/Promote; survives screen off/activity change.

Paired/trusted device IDs persist in `$XDG_STATE_HOME/mesh-audio/paired-<device_id>.list` (fallback `~/.local/state/...`, override `--paired-file PATH`). Android stores paired IDs in SharedPreferences `pairedDevices`. Newly admitted devices gossip via `MEMBER_ADMIT`/`MEMBERSHIP` and are saved.

Linux audio pipeline: `--audio-driver pipewire` uses native PipeWire API and auto-creates owned nodes `<prefix>-in` (app Audio/Sink capture) and `<prefix>-out` (program Audio/Source virtual mic/program source); `--virtual-audio NAME` sets prefix. While routing is active as candidate it takes system default sink + moves existing app streams into `<prefix>-in` so local audio is captured for uplink; when local device is gateway it moves the default sink and app streams to the connected Bluetooth sink (`bluez_output.<MAC>.*`, falling back to the resolved physical/default sink) and retargets the MeshAudio playback stream (`Stream/Output/Audio`) to the same sink so local apps and remote audio mix at the output. Gateway retries default-sink changes and recreates the playback stream on sink/stream failure; virtual output is not used for app playback. On routing OFF, Down, or shutdown it restores moved app streams and default sink. Nodes stay across Up/Degraded/Migrating and are destroyed on Down/shutdown. Linux auto-detects Bluetooth adapter/connected audio device when `--bt-capable`/`--bt-endpoint` omitted under `--bt-driver auto`. Non-gateway devices send local audio over TCP and never render locally. `--audio-driver pulse` is legacy CLI fallback for tests; `none` disables audio.

## Platform requirements

- Targets: Linux, Android, and Windows. Core, Linux daemon, and Windows daemon/launcher are Rust; Android app is Java + C JNI shim over the Rust C ABI. No cross-platform runtime. Windows UI uses shared `ui.html` over loopback HTTP in default browser; Windows Bluetooth pairing/default endpoint is managed by Windows (WASAPI loopback/render).
- Share core behavior; keep Bluetooth and audio integration platform-specific.

## Current state

Core, Linux daemon + GTK UI, and Android Java app build are implemented. Election, heartbeat timeout, stepdown, BT-loss, endpoint-change, join-request acceptance/gossip, unpair/remove, paired persistence, manual take-leader, peer median latency (heartbeat ACK RTT), gateway local+remote PCM mixing, audio routing, and gateway-originated PlayerCtl commands are tested in memory. Linux uses UDP control + TCP audio, IPC, paired persistence, PipeWire native virtual capture/output nodes and gateway playback; controller audio-route toggle stops/starts pipeline capture/output and gateway relays `AUDIO_ROUTE` to all trusted peers; legacy Pulse CLI path is tested over loopback with fakes. Android uses UDP control + TCP audio with state-gated capture and bounded background playback queue; Settings supports microphone capture and Android 10+ (API 29+) app-media routing via `MediaProjection`/`AudioPlaybackCapture` with per-session consent and `STREAM_MUSIC` source mute (exclusion of own UID; best-effort capturable usages); gateway PlayerCtl commands dispatch Linux `playerctl` and Android media key events; Linux retargets playback stream and app streams to the connected Bluetooth sink when gateway and restores streams/default sink on OFF/down. Data path uses `PCM_S16LE`, chunking, 40 ms per-source jitter, saturating gateway mix, epoch queue flush, and state-driven audio pipeline lifecycle. Hardware validation and Opus/LC3 adaptive quality remain follow-up work.
