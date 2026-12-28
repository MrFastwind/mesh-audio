Status: done
Updated: 2026-12-28

# Android foreground service + WebKitGTK dashboard UI

- Android EdgeBtService: owns EngineRunner, START_STICKY, foreground notification
  with Play/Pause/Next/Prev/Promote actions, partial WakeLock + WifiLock, survives
  screen off/activity recreation; MainActivity binds for status/control.
- Android POST_NOTIFICATIONS/FG service permissions + manifest types.
- Remote promote protocol PROMOTE_PEER 0x11 and IPC PROMOTE id; UI peer/node
  promotion and core test.
- Linux GTK UI replaced with WebKitGTK 6 shell embedding dark dashboard HTML
  matching Gemini design: Start/Promote, AUTO/MANUAL/OFF, peer cards/actions,
  pairing form, interactive SVG graph, filtered log tab, status/indicator.
- Build embeds ui.html via scripts/embed-ui.py; Makefile requires webkitgtk-6.0.
