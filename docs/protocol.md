# Protocol (v1 draft)

Local Manager control protocol is UDP; audio streaming is TCP. Every device can source local audio or act as the gateway that mixes and renders program audio.

Railroad diagrams: [packet.mmd](railroad/packet.mmd), [payloads.mmd](railroad/payloads.mmd), [audio-payload.mmd](railroad/audio-payload.mmd).

## Transport

- Control plane: UDP over IPv4. IPv6 fields exist in the API but are not required yet.
- Audio plane: TCP. Every device binds a TCP listener on its advertised audio port and is ready to become gateway.
- Default ports: control `47100/udp`, audio `47101/tcp`. Ports are advertised in `HELLO`.
- Discovery uses IPv4 broadcast to `255.255.255.255:47100`.
- Control packets may be broadcast or unicast. Audio packets use one TCP stream per sender per gateway epoch.
- TCP record framing: 4-byte big-endian length followed by one complete `AUDIO` logical packet. Maximum frame 4096 bytes.
- No authentication or encryption in v1. Run only on a trusted local network.

## Timers and defaults

| Constant | Default | Meaning |
|---|---:|---|
| `HEARTBEAT_MS` | 1000 | heartbeat send interval |
| `PEER_TIMEOUT_MS` | 3000 | 3 missed heartbeats = peer dead |
| `HELLO_MS` | 5000 | discovery announcement interval |
| `SWITCH_MARGIN_PCT` | 15 | challenger score margin over incumbent |
| `DWELL_MS` | 3000 | challenger must hold margin this long |
| `COOLDOWN_MS` | 30000 | no planned switch inside this window |
| `JITTER_TARGET_MS` | 40 | initial gateway jitter buffer target |
| `JITTER_MAX_MS` | 120 | drop/trim threshold for late frames |

## Control plane

### Discovery

Discovery is explicit, not continuous:

- On `mesh_up`, send a `HELLO` broadcast once; `HELLO.name` carries the local hostname/display name (`mesh_set_local_name`).
- On search request (`mesh_discover` / UI Discovery / IPC `DISCOVER`), send a `HELLO` broadcast.
- Plain `HELLO` broadcasts also send a `/24` (or interface prefix, capped) unicast sweep of local subnets so discovery works when Wi-Fi AP blocks broadcast; receivers reply unicast `HELLO` with `FLAG_HELLO_REPLY`.
- No periodic `HELLO` is sent. `HEARTBEAT` goes only to already-known peers.
- A normal `HELLO` gets a unicast `HELLO` reply with `FLAG_HELLO_REPLY`; replies are not answered, so ports are learned even if an initial broadcast is lost.
- Unknown peers are added after a valid `HELLO` or `HEARTBEAT`; they remain untrusted until accepted.

### Mutual pairing

Pairing requires both sides accepted; one-sided accept never trusts a peer.

1. `mesh_accept_device(peer)` when no incoming request initiates pairing: send `PAIR_REQUEST(session)`; local state expects peer accept.
2. Peer receives `PAIR_REQUEST`: enters pairing mode (UI shows Pending request) but still untrusted.
3. Peer accepts via `mesh_accept_device(initiator)`: sends `PAIR_ACCEPT(session)`; waits for confirm.
4. Initiator receives `PAIR_ACCEPT`: both sides accepted → trusts peer, sends membership/admit, sends `PAIR_CONFIRM(session)`.
5. Peer receives `PAIR_CONFIRM`: trusts initiator and gossips membership.
6. If either side rejects (`mesh_reject_device`) send `PAIR_REJECT` and clear both pending states; no trust. If no accept/confirm within 30s, both timeout and clear pending states; no trust. Both sides initiating simultaneously (`PAIR_REQUEST` cross) completes pairing.
7. Pairing completion is then persisted by platform adapters as paired/trusted devices.

### Group membership and pairing

- Each device starts trusted with itself only, plus persisted paired device IDs loaded from platform storage. Group cap is 10 devices (including self); extra admits/members are rejected/logged.
- Pairing handshake above grants trust only when both sides accept. Legacy `JOIN_REQUEST` is accepted for compatibility but not sent automatically.
- User pairs with a device on one side (initiator); other enters pairing mode and must also accept; completion gossips `MEMBER_ADMIT` + `MEMBERSHIP`.
- New device only needs acceptance by one group member (mutual pair handshake with that member); gossip shares it to the rest of the group.
- Unpair (`mesh_unpair_device`) removes a trusted member locally and broadcasts `MEMBER_REMOVE`; trusted receivers remove the member and ignore future membership snapshots for it until explicitly paired again.
- Accepted/trusted IDs are persisted by the platform adapter (Linux paired file; Android SharedPreferences) and reloaded on startup via `mesh_add_paired_device`.
- Only trusted peers are eligible for gateway election, accepted as gateway claims, or accepted as audio senders.
- Manual `take_leader` promotes any active trusted member: claims next epoch with reason `manual` and switches group routing mode to MANUAL.

### Heartbeat and metrics

Every device sends `HEARTBEAT` to all known peers every `HEARTBEAT_MS`. Heartbeat carries state, role, epoch, liveness, BT link quality, loss, and jitter. Receivers update per-peer EWMA metrics; missing 3 intervals marks peer dead. Heartbeat requests ACK; ACK RTT samples produce median peer latency (last 7 samples).

### Gateway election

Eligible gateway: trusted member, fresh heartbeat, healthy manager. BT capability and positive BT quality are not required. Score is EWMA-smoothed BT link quality percentage (current 0 when no BT link); BT quality ranks candidates in AUTO. Election uses policy hysteresis, dwell, and cooldown from `AGENTS.md`:

- Challenger must beat incumbent by `SWITCH_MARGIN_PCT`.
- Margin must hold for `DWELL_MS`.
- Planned switch waits for `COOLDOWN_MS` since previous switch.
- Hard failover bypasses dwell/cooldown: incumbent timeout, BT link loss, or endpoint change.
- Tie keeps incumbent; fresh election tie-breaks by lower `sender_id`.

### Audio routing control

Routing mode is tri-state: `0=AUTO`, `1=MANUAL`, `2=OFF`.

- `AUTO`: score-based gateway election; BT headset quality ranks candidates.
  BT capability is not required to become gateway. Non-BT devices have score 0.
- `MANUAL`: only an explicit promotion changes gateway; planned score switches stop.
  Promoting a device (`TAKE_LEADER`) claims gateway and sets group mode to MANUAL.
- `OFF`: every device stops captures, uplink sends, mixing, and playback.
- Non-gateway sends `AUDIO_ROUTE` to current gateway on mode change; gateway applies
  and relays unicast to all other trusted peers. Gateway local change relays directly.
- Trusted non-gateway receivers apply only messages from the current gateway.
- Gateway heartbeat byte 23 advertises mode when bits 7+6 are set; bits 0-1 carry
  mode (`0=auto`, `1=manual`, `2=off`). Receivers ignore old heartbeats without bits 7+6.
- OFF stops capture, TCP uplink send, jitter/mixer work, and playback without
  destroying virtual audio endpoints. Re-enable clears stale queues first.

### Remote promotion

- `PROMOTE_PEER` targets a trusted peer by ID. Any trusted device may request
  another trusted online device to promote itself.
- Target calls local promote (sets MANUAL, claims next epoch) and normal gateway
  claim/handoff propagates. Untrusted requests ignored.

### Player control

- `PLAYER_CTL` is gateway-only outbound: gateway sends to every trusted peer and
  invokes its own local player callback. Non-gateway send returns state error.
- Commands: `0=PLAY`, `1=PAUSE`, `2=NEXT`, `3=PREVIOUS`, `4=STOP`, `5=TOGGLE`.
- Receivers accept only from current gateway ID and trusted sender, then dispatch
  to local player integration (Linux `playerctl`, Android media key events).

### Bluetooth quality handoff and device sharing

- `BT_INFO` (`0x12`) shares endpoint MAC + optional display name between trusted
  peers on link change and once per newly trusted peer.
- New gateway selects old gateway's shared BT endpoint before its own configured
  endpoint, updates `GATEWAY_CLAIM.bt_endpoint`, connects that device, and old
  gateway disconnects on accepting higher epoch.
- AUTO switching uses EWMA BT quality with margin/dwell/cooldown. If incumbent
  current BT quality falls below `BT_LOW_QUALITY_PCT=30`, any strictly better
  candidate qualifies after dwell with margin and cooldown bypassed.
- MANUAL still blocks planned quality switches; hard failover remains active.

### Claim and handoff

1. Winner increments epoch (`new_epoch = current_epoch + 1`), sends `GATEWAY_CLAIM` with `epoch=new_epoch`, endpoint, and reason.
2. Receivers accept higher epoch immediately; same-epoch conflict resolves to lower `sender_id`.
3. Old gateway receives higher epoch, sends `GATEWAY_STEPDOWN` with old epoch, stops accepting audio.
4. New gateway connects/reconnects Bluetooth endpoint, then announces role `gateway` in `HEARTBEAT`.
5. Sources switch audio destination to new gateway ID/address on accepted claim.

If `ACK_REQ` is set on `GATEWAY_CLAIM`, each peer answers with `ACK` echoing `sequence`. Claim is idempotent; retry on heartbeat ticks until handoff completes or peer times out.

## Data plane

### Audio frames and sources

- One-way audio only: sources stream PCM to the gateway; the gateway renders the mixed program locally.
- Every device exposes local audio input. Non-gateway devices stream local PCM to the active gateway over TCP.
- Platform capture: Linux captures system/application output; Windows captures WASAPI loopback; Android captures microphone, or on API 29+ captures app media via `MediaProjection` + `AudioPlaybackCapture` (best effort, same profile, capturable usages only) and mutes local `STREAM_MUSIC` while streaming from a non-gateway source.
- Gateway local capture does not go over the network. It enters the gateway mixer directly with remote sender streams.
- Non-gateway devices do not render local or remote audio locally.
- Source captures PCM in `PCM_S16LE`, fixed configured rate and mono/stereo channel count. Sender stream header `sequence` increments per chunk. Header `timestamp` is source sample time modulo 2^32.
- `AUDIO_MARKER` marks talkspurt start. `AUDIO_DTX` allows empty payload during silence.
- TCP provides reliable byte transport. Sequence gaps indicate local queue drops or reconnect; sender queues are bounded and drop oldest audio under backpressure.
- Gateway accepts audio only from trusted senders for the current epoch. Old-epoch streams are rejected and connections close on handoff.
- Gateway keeps per-source jitter queues with `JITTER_TARGET_MS` delay, caps queued chunks per source, and mixes local capture plus remote sources sample-wise with saturation.
- Mixed program goes to the gateway playback output (connected Bluetooth sink, falling back to the physical/default output) and the gateway virtual source endpoint. On Linux the gateway playback is a normal PipeWire application stream; the virtual output source is reserved for mic/program routing.
- On gateway/epoch change, stale jitter queues and playback queues are flushed before the new program starts.

### Adaptive quality

- Gateway reports `loss_pct` and `jitter_ms` in `HEARTBEAT`.
- Opus/LC3 and adaptive bitrate remain follow-up work.
- Late frames past `JITTER_MAX_MS` are dropped. `AUDIO_DTX` frames refresh state without consuming payload.

### Failover

- On heartbeat timeout or BT loss, remaining devices run immediate election.
- If new gateway wins, it claims next epoch and sources reconnect TCP to the new gateway after claim.
- During `MIGRATING`, endpoints stay open; old epoch queues flush and old gateway stops rendering. New gateway activates mixer/output on new epoch.
- Audio buffered for stale epoch is dropped after handoff.
