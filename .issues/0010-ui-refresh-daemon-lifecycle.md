Status: done
Updated: 2026-12-28

# UI refresh, daemon lifecycle, stable IPC socket, compact routing graph

## Scope

- [x] IPC server closes EOF clients instead of leaking file descriptors; added
      short-lived client churn test.
- [x] Default Linux IPC socket is a single stable path
      `$XDG_RUNTIME_DIR/edge-bt/control.sock` (fallback `/tmp/edge-bt/control.sock`),
      independent of device ID. UI defaults to same path and reconnects after daemon restart.
- [x] Daemon ignores SIGHUP, handles SIGINT/SIGTERM cleanly, and no longer panics on
      closed stdout/stderr pipes.
- [x] Reduced idle CPU/log churn: PipeWire virtual-in sink idles without app input;
      TCP audio queue backpressure logs at debug; old peers without heartbeat routing
      feature bit cannot disable routing.
- [x] Routing graph simplified to `peer name --> gateway name` lines in Linux and Android UIs.
- [x] Docs updated.
