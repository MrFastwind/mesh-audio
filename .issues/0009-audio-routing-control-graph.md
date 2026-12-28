Status: done
Updated: 2026-12-28

# Controller audio routing toggle, gateway relay, peer routing graph

## Scope

- [x] Protocol `AUDIO_ROUTE` (0x0F) payload; heartbeat bit advertises gateway state.
- [x] Core `set_audio_routing` / `audio_routing_enabled`; non-gateway asks gateway,
      gateway applies and relays to trusted peers; FFI ABI v8 callbacks/functions.
- [x] Audio framework `set_routing_enabled`; gates capture/uplink/output, flushes
      queues, keeps owned virtual endpoints alive.
- [x] Linux IPC `AUDIO_ROUTE [on|off|toggle]`, STATUS `AUDIO_ROUTING`; Linux UI
      toggle button + text routing graph between peers/gateway/output.
- [x] Android JNI route callback, EngineRunner routing gate, UI toggle button +
      routing graph in status.
- [x] Docs/diagram/tests: core relay, IPC toggle, two-daemon gateway relay,
      UI/Android compile, FFI smoke.
