# edge-bt

Audio gateway routing for nearby devices. The device closest to a Bluetooth output
or headset acts as gateway; other devices stream local one-way audio to it over TCP.

## Build and test

```sh
make test
make build             # Linux daemon + GTK UI + Android debug APK
make install           # Linux binaries + adb install -r APK
make update            # rebuild and reinstall all targets
make uninstall         # remove Linux binaries + adb uninstall app
```

See `.opencode/skills/edge-bt-build/SKILL.md` for toolchain env, per-target commands, and log paths.

Core C ABI header: `include/edge_bt.h`.

## Run Linux node

```sh
./target/release/edge-bt-linux \
  --device-id 1 \
  --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01 --bt-name "Headset" \
  --bt-driver bluetoothctl \
  --control-port 47100 --audio-port 47101 \
  --audio-driver pipewire --pulse-sink @DEFAULT_SINK@ \
  --log-file /var/log/edge-bt/edge-bt.log --log-level debug
```

Use `--bt-driver noop` and `--audio-driver none` for tests. See
`edge-bt-linux --help` for peer seeds, timing, capture, IPC, paired-file, and logging options.

Virtual audio endpoints on PC (native PipeWire API, no `pactl`/`parec`/`pacat`):

```sh
edge-bt-linux --device-id 1 --audio-driver pipewire --virtual-audio edge-bt-1 \
  --control-port 47100 --audio-port 47101
```

This creates owned PipeWire nodes `<prefix>-in` (Audio/Sink, capture) and
`<prefix>-out` (Audio/Source, program listen), plus a playback stream to the
resolved `--pulse-sink`. While routing is active as candidate, existing app
streams and the default sink move to `<prefix>-in` so local system audio is
captured for uplink. When local device is gateway, the default sink, app
streams, and EdgeBT playback stream target the connected Bluetooth sink
(auto-detected under `--bt-driver auto`, or from shared `BT_INFO` after
promotion), falling back to the resolved physical/default sink. On routing OFF,
Down, or shutdown, moved streams and the default sink are restored. Nodes are removed on
Down/shutdown. `--audio-driver pulse` remains as a legacy CLI fallback for tests.

## Discovery, pairing, gateway control

- Devices discover on start or with **Discovery** (`DISCOVER`); no periodic discovery spam. Discovery uses broadcast + local subnet unicast sweep so it works when Wi-Fi blocks broadcasts.
- Default Peer ID is derived from machine hostname; override Linux with `--device-id N`, Android in Settings.
- HELLO carries hostname; peer lists show hostname first, ID secondary. Group is capped at 10 devices total.
- New devices stay untrusted and enter pairing mode on request. Pairing is mutual: both sides accept (`PAIR_REQUEST → PAIR_ACCEPT → PAIR_CONFIRM`); reject or 30s timeout cancels. Linux UI always shows pending requests regardless of Show unpaired, raises alert banner/window, and sends desktop notification.
- Gateway score uses BT link quality only; no simulated position.
- **Take gateway** (`TAKE_LEADER`) makes an eligible BT-capable member the active gateway.

## Run Linux control UI

```sh
edge-bt-linux --device-id 1 --bt-capable --bt-endpoint AA:BB:CC:DD:EE:01 --ipc-socket /tmp/edge-bt.sock
edge-bt-ui --socket /tmp/edge-bt.sock
```

Linux UI uses WebKitGTK 6 dashboard: top Start/Promote + AUTO/MANUAL/OFF segmented control; Peers panel with cards/actions + pairing ID input; interactive SVG Graph and filtered Log tabs; bottom status bar + live indicator. Build needs `webkitgtk-6.0` dev package. IPC runs on a background worker so the GTK loop stays responsive. IPC protocol: line commands, responses end with `END`.

## Android app

Built APK: `android/app/build/outputs/apk/debug/app-debug.apk`.
Install: `make install-android` (needs connected adb device).
Logs: in-app log view, `Share log`, logcat tag `EdgeBT`, and
`/sdcard/Android/data/com.edgebt.app/files/logs/edge-bt.log`.

## Linux install and systemd

```sh
make install-linux     # GUI + daemon + config + desktop + systemd user unit (needs webkitgtk-6.0 dev)
# or:
make install-gui       # edge-bt-ui + desktop launcher
make install-daemon    # edge-bt-linux + env config + systemd user service (enabled+started)
make start-daemon      # systemctl --user start edge-bt.service
make stop-daemon       # systemctl --user stop edge-bt.service
make restart-daemon    # systemctl --user restart edge-bt.service
make status-daemon     # systemctl --user status edge-bt.service
make logs-daemon       # journalctl --user -u edge-bt.service -f
make enable-daemon     # enable --now
make disable-daemon    # disable --now
make firewall-open     # sudo ufw allow 47100/udp + 47101/tcp (Linux firewall for LAN peers)
make firewall-close    # remove those UFW rules
make uninstall-linux   # remove GUI, daemon, desktop, unit (keeps config/state/logs)
```

If UFW/firewalld is active, allow inbound UDP `47100` (control) and TCP `47101`
(audio); otherwise Linux discovers Android but never receives replies/audio.

Installed paths:
- binaries: `~/.local/bin/edge-bt-linux`, `~/.local/bin/edge-bt-ui`
- desktop: `~/.local/share/applications/edge-bt-ui.desktop`
- config: `~/.config/edge-bt/edge-bt.env` (set `EDGE_BT_ARGS="..."`)
- service: `~/.config/systemd/user/edge-bt.service`
- logs: `~/.local/state/edge-bt/edge-bt.log`
- paired state: `~/.local/state/edge-bt/paired-<peer-id>.list`

`install-daemon` defaults to enabling/starting the user service (`ENABLE_SERVICE=1`).
Use `ENABLE_SERVICE=0` to install only files. `edge-bt-ui` auto-detects the
daemon IPC socket in `$XDG_RUNTIME_DIR/edge-bt/control.sock` (override
`--socket PATH` or `EDGE_BT_SOCKET`). The service uses `EDGE_BT_ARGS` from env
file, e.g. `--bt-capable --bt-endpoint AA:BB:CC:DD:EE:01`. For a daemon before
login: `loginctl enable-linger $USER`.

## Android main interface

Shows own Peer ID, local IP, control/audio ports, Start/Stop toggle, Discovery,
Show unpaired (default off), Take gateway, audio routing mode button (AUTO/MANUAL/OFF) + peer routing
graph in status, peer list with IP:ports + median latency + ★ gateway symbol, and
tappable peer rows. Tapping a peer opens a
popup: Paired → Unpair; unpaired → Pair up. Settings panel holds ports/timers,
log level, and manual peer ID actions. Logs stay in-app + rotating file.

## Docs

- `docs/api.md` - Local Manager C ABI
- `docs/protocol.md` - control/data protocol
- `docs/audio-routing.mmd` - peer->gateway->output routing graph
- `docs/packet-format.md` - byte-level packet format
- `docs/railroad/` - Mermaid railroad diagrams
- `docs/architecture.mmd`, `docs/system-actions.mmd`, `docs/election-policy.mmd`
- `.issues/` - local issue queue
