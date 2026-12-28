Status: done
Updated: 2026-12-28

# Default sink capture and restoration

Audio routing had no local source: apps stayed on the physical default sink, so
`<prefix>-in` captured silence.

- Resolve explicit output target before changing defaults (avoid virtual-in feedback).
- While routing active: set default sink to `<prefix>-in` and move existing app
  streams into it (skip EdgeBT stream).
- Gateway output writes mixed program to resolved physical sink; local apps are
  captured and re-rendered/streamed.
- Routing OFF / Down / shutdown restores moved streams and default sink only if
  still ours. Stale default from crashed run falls back to a physical sink.
- Verified live: default switched to edge-bt-test-in, Vivaldi moved, SIGTERM
  restored Vivaldi and bluez default sink.
