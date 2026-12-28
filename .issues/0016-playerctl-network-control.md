Status: done
Updated: 2026-12-28

# PlayerCtl gateway-to-device media commands

- Protocol PLAYER_CTL 0x10: command byte play/pause/next/previous/stop/toggle.
- Core gateway-only `send_player_command`; sends trusted peers and local callback;
  receives only from current gateway; FFI ABI v10 callback/function.
- Linux host executes `playerctl` action locally and on remote command.
- Android JNI callback dispatches media key event to active media session.
- IPC `PLAYER ...`; tests core propagation + gateway-only guard + IPC command.
