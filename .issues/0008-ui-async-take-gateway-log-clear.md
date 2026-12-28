Status: done
Updated: 2026-12-28

# UI async IPC, manual gateway hold, log clear

## Scope

- [x] GTK UI no longer calls blocking IPC from the main loop; one worker thread
      runs STATUS/PEERS/LOGS or command requests, results applied in idle callback.
- [x] Periodic refresh in flight guard prevents backlog; buttons stay responsive.
- [x] `TAKE_LEADER` manual gateway is held across planned score-based switches;
      hard failover, timeout, ineligibility, or another takeover releases it.
- [x] `CLEAR_LOGS` IPC clears in-memory recent lines, active file, and backups.
- [x] UI Clear logs button; document IPC/UI behavior.
- [x] Tests: core manual hold, two-daemon Take gateway regression, IPC log clear,
      UI compiles with `-Wall -Wextra -Werror`.
