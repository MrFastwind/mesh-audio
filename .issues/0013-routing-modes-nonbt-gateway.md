Status: done
Updated: 2026-12-28

# Audio routing modes and BT-independent gateway

- Routing mode is tri-state: AUTO / MANUAL / OFF.
- Gateway eligibility no longer requires BT capability or positive BT quality;
  active trusted devices can gateway. AUTO score still uses headset BT quality
  (current 0 when absent) to choose best device; non-BT candidate has score 0.
- Promoting (`TAKE_LEADER`) switches group mode to MANUAL and claims gateway.
  MANUAL blocks planned score switches; AUTO restores dynamic selection.
- OFF stops capture/uplink/mix/playback while keeping virtual endpoints.
- Protocol AUDIO_ROUTE payload mode byte + heartbeat mode bits with feature flag.
- Linux/Android UIs show AUTO/MANUAL/OFF; Linux top-right button cycles modes.
- FFI ABI v9 adds mode getters/setters; legacy bool calls map true->AUTO,false->OFF.
