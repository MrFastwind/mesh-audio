Status: done
Updated: 2026-12-28

# Audio pipeline, TCP audio plane, native PipeWire backend

Apply the one-way audio architecture: every device can source local audio or act
as gateway mixer/renderer; role changes reroute without recreating endpoints.

## Scope

- [x] Core: per-source playout queues, local+remote saturating gateway mix,
      epoch flush, explicit `audio_route_changed` callback (ABI v7).
- [x] Linux: native PipeWire backend for virtual-in/out and BT playback;
      owned nodes created on start, retained through migration, destroyed on down.
- [x] Linux: UDP control + TCP audio listener/sender with length-prefixed frames.
- [x] Pipeline state controller from `state/role/epoch`: non-gateway never renders
      local audio; no capture of output monitor; no feedback.
- [x] Pulse CLI retained only as legacy test fallback.
- [x] Android: TCP audio + state-gated capture/playback; no local render on sender.
- [x] Docs, ABI header, firewall rules, tests.

## Notes

- Fake `parec`/`pacat` integration test now transports source audio over TCP and
  asserts non-gateway device produces no playback.
- Core tests cover local+remote mixing and route events.
- PipeWire node creation/cleanup verified against live PipeWire 1.6.12, including an
  end-to-end virtual-in -> gateway mix -> virtual-out tone capture (max amplitude 8000).
