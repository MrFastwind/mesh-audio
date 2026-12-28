Status: open
Updated: 2026-12-24

# Implement Opus/LC3 audio and adaptive quality

Current Linux data path uses `PCM_S16LE` frames.

## Scope

- Negotiate codec via protocol/config without breaking v1 packet layout.
- Add Opus/LC3 encode/decode in core or platform adapter.
- Use heartbeat loss/jitter metrics for adaptive bitrate and quality.
