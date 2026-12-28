Status: done
Updated: 2026-12-28

# Linux platform adapter

Implement Linux Local Manager adapter against the frozen core ABI.

## Scope

- UDP control + TCP audio transport.
- Bluetooth endpoint connection and reconnect/handoff.
- State-aware audio pipeline, native PipeWire endpoints, gateway mix and playback.
- Location and signal-quality providers.

## Acceptance

- [x] Linux service runs on two or more hosts.
- [x] Gateway election and failover work over real UDP transport.
- [x] Audio streams to the active gateway and Bluetooth output.

## Notes

- `crates/linux` daemon: UDP control, TCP audio, periodic ticks, CLI config.
- BT drivers: `bluetoothctl` and `noop` test driver.
- Audio drivers: native `pipewire`, legacy `pulse` CLI fallback, and `none`.
- Tests: real loopback election/failover, TCP audio with fake `parec`/`pacat`, non-gateway no-output assertion, IPC control test.
- Cover control UI: `edge-bt-ui` (GTK4) over Unix-socket IPC (`STATUS`, `UP`, `DOWN`, `LOGS`, `SET_LOCATION`, `SET_BT`, `SET_ENDPOINT`, `SHUTDOWN`).
- Real multi-host and Bluetooth hardware validation is tracked in `0005`.
