Status: done
Updated: 2026-12-28

# Audio routing playback fixes

- Linux PipeWire BT output pinned with node.dont-reconnect so switching default
  sink to virtual-in cannot relink program output into capture (feedback loop).
- Reject any edge-bt-* stale sink as explicit output target; choose physical fallback.
- Core playout limits each source to 1024 frames per render call, preventing giant
  mixed blocks after scheduling stalls.
- Android playback moved off engine thread to bounded queue (8 chunks) + writer
  thread; AudioTrack.write blocking no longer stalls TCP drain/tick.
- Android PCM debug telemetry: write count/frames/peak.
- Verified Android receives nonzero PCM and opens active A2DP AudioTrack; bounded
  queue removes blocking feedback loop.
- Android telemetry live: chunks arriving (1160 frames), but mostly zero peaks due
  C PipeWire capture reading max buffer size instead of chunk offset/size valid view.
  Capture callback now consumes chunk->offset/chunk->size; local tone test restored
  continuous nonzero output.
