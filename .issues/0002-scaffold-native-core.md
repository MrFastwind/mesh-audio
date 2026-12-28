Status: done
Updated: 2026-12-24

# Scaffold native Local Manager core

Implement the compiled core after `0001` freezes the contracts.

## Scope

- Native core library implementing heartbeat, election, epoch handling, and state machine.
- C ABI from `docs/api.md`.
- Packet encode/decode from `docs/packet-format.md`.
- Unit tests for election hysteresis, dwell, cooldown, and hard failover.

## Acceptance

- [x] Core builds on Linux.
- [x] Core exposes the frozen C ABI.
- [x] Unit tests cover gateway election and failover rules.
- [x] No platform Bluetooth/audio calls inside core.

## Notes

- Rust crate `crates/core` with `staticlib`, `cdylib`, and `rlib` outputs.
- C header at `include/edge_bt.h`, smoke test via `./scripts/test-ffi.sh`.
- Audio data plane uses `PCM_S16LE` with chunking and 40 ms gateway jitter buffer.
