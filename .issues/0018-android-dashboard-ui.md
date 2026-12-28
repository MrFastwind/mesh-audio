Status: done
Updated: 2026-12-28

# Android dashboard UI restyle

- MainActivity replaced with WebView loading shared crates/linux-ui/ui.html asset.
- JS EdgeBridge maps refresh/commands to EdgeBtService/runners; raw status/peers
  strings exported from EngineRunner; logs from AppLogger.
- Same dark dashboard: top controls + segmented routing, peers cards/pairing,
  interactive SVG graph, filtered log tab, status bar.
- Native Android settings dialog (device/ports/BT/peers/timers/mic/playback/log)
  via action menu; Share log menu preserved.
- Makefile syncs ui.html into Android assets before native build.
- Fixed UI polling bug: JS pending flag reset in edgebtApply; gateway/status/graph
  now update continuously.
