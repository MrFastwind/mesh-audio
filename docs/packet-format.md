# Packet format (v1 draft)

Single packet payload format for control and audio planes. Control packets travel over UDP. Audio packets travel over TCP with a 4-byte big-endian length prefix before each packet. All multi-byte header and payload integer fields are big-endian (network byte order) unless noted. PCM sample data is little-endian (`PCM_S16LE`).

Railroad diagrams: [packet.mmd](railroad/packet.mmd), [payloads.mmd](railroad/payloads.mmd), [audio-payload.mmd](railroad/audio-payload.mmd).

## Transport limits

- Logical packet max: 1200 bytes. TCP audio record: 4-byte big-endian length + packet; reject length 0 or greater than 4096.
- Header length: fixed 32 bytes.
- Max payload: 1168 bytes.
- Max audio data: 1160 bytes after 8-byte audio payload header.
- Unknown type, bad version, bad magic, `header_len != 32`, or truncated payload: drop packet.

## Common header

| Offset | Size | Field | Value / notes |
|---:|---:|---|---|
| 0 | 4 | `magic` | ASCII `MSHA` |
| 4 | 1 | `version` | `1` |
| 5 | 1 | `type` | message type |
| 6 | 1 | `flags` | bitfield |
| 7 | 1 | `header_len` | `32` |
| 8 | 2 | `payload_len` | bytes after header |
| 10 | 2 | `reserved` | send `0`, ignore on receive |
| 12 | 4 | `sender_id` | stable nonzero device ID |
| 16 | 4 | `destination_id` | target device ID; `0xFFFFFFFF` = broadcast |
| 20 | 4 | `epoch` | gateway epoch; `0` when none |
| 24 | 4 | `sequence` | per sender, per type/stream; wraps modulo 2^32 |
| 28 | 4 | `timestamp` | audio: sample timestamp; control: monotonic ms |

Flags:

| Bit | Mask | Name | Meaning |
|---:|---:|---|---|
| 0 | `0x01` | `ACK_REQ` | peer must answer with `ACK` |
| 1 | `0x02` | `AUDIO_MARKER` | start of talkspurt/stream anchor |
| 2 | `0x04` | `AUDIO_DTX` | comfort/noise payload, may be empty |
| 3 | `0x08` | `HELLO_REPLY` | unicast `HELLO` reply; peers must not reply again |
| 4-7 | `0xF0` | reserved | send `0`, ignore |

## Message types

| Value | Type | Payload size |
|---:|---|---|
| `0x01` | `HELLO` | 9-71 |
| `0x02` | `HEARTBEAT` | 24 |
| `0x03` | `GATEWAY_CLAIM` | 8 |
| `0x04` | `GATEWAY_STEPDOWN` | 4 |
| `0x05` | `AUDIO` | 8 + audio data |
| `0x06` | `ACK` | 8 |
| `0x07` | `JOIN_REQUEST` | 0 |
| `0x08` | `MEMBER_ADMIT` | 4 |
| `0x09` | `MEMBERSHIP` | 1 + 4 * count |
| `0x0A` | `MEMBER_REMOVE` | 4 |
| `0x0B` | `PAIR_REQUEST` | 4 |
| `0x0C` | `PAIR_ACCEPT` | 4 |
| `0x0D` | `PAIR_REJECT` | 4 |
| `0x0E` | `PAIR_CONFIRM` | 4 |
| `0x0F` | `AUDIO_ROUTE` | 2 |
| `0x10` | `PLAYER_CTL` | 2 |
| `0x11` | `PROMOTE_PEER` | 4 |
| `0x12` | `BT_INFO` | 7-70 |

## Payload layouts

### HELLO (`0x01`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `version_min` | minimum supported version, `1` |
| 1 | 1 | `version_max` | maximum supported version, `1` |
| 2 | 1 | `bt_capable` | `0` or `1` |
| 3 | 2 | `control_port` | UDP control port |
| 5 | 2 | `audio_port` | TCP audio port |
| 7 | 1 | `name_len` | 1-63 |
| 8 | `name_len` | `name_utf8` | hostname/display name UTF-8 |

### HEARTBEAT (`0x02`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `state` | `mesh_state` value |
| 1 | 1 | `role` | `0` none, `1` candidate, `2` gateway |
| 2 | 1 | `bt_link_quality_pct` | 0-100 |
| 3 | 1 | `loss_pct` | 0-100 |
| 4 | 2 | `jitter_ms` | observed jitter |
| 6 | 4 | `location_age_ms` | `0xFFFFFFFF` = unknown |
| 10 | 4 | `location_x_cm` | signed centimeters |
| 14 | 4 | `location_y_cm` | signed centimeters |
| 18 | 4 | `location_z_cm` | signed centimeters |
| 22 | 1 | `bt_rssi_dbm` | signed dBm |
| 23 | 1 | `flags` | bits 7+6: routing-mode feature present; bits 0-1: `0=auto`, `1=manual`, `2=off`; other bits `0` |

### GATEWAY_CLAIM (`0x03`)

Header `epoch` = new gateway epoch. Sender is claiming gateway role.

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 6 | `bt_endpoint` | Bluetooth endpoint address |
| 6 | 1 | `reason` | `0` election, `1` failover, `2` endpoint change, `3` manual |
| 7 | 1 | `reserved` | send `0` |

### GATEWAY_STEPDOWN (`0x04`)

Header `epoch` = epoch being released.

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `reason` | `0` yielded, `1` higher epoch, `2` shutdown, `3` BT lost |
| 1 | 1 | `reserved` | send `0` |
| 2 | 2 | `reserved` | send `0` |

### AUDIO (`0x05`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `codec` | `0` PCM_S16LE, `1` OPUS, `2` LC3 |
| 1 | 1 | `channels` | `1` mono, `2` stereo |
| 2 | 2 | `sample_rate_hz` | e.g. 48000 |
| 4 | 2 | `frame_count` | samples per channel |
| 6 | 2 | `reserved` | send `0` |
| 8 | `payload_len - 8` | `audio_data` | encoded or PCM data |

### ACK (`0x06`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `acked_type` | message type being acknowledged |
| 1 | 1 | `status` | `0` accepted, `1` rejected |
| 2 | 4 | `acked_sequence` | header `sequence` being acknowledged |
| 6 | 2 | `reserved` | send `0` |

### JOIN_REQUEST (`0x07`)

Payload is empty. A non-member asks trusted peers to be admitted to the group.

### MEMBER_ADMIT (`0x08`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 4 | `device_id` | device being admitted to the group |

Header `sender_id` must be a trusted member (or the admission target itself when the admitter first joins it).

### MEMBERSHIP (`0x09`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `member_count` | 1-64 |
| 1 | 4 * `member_count` | `member_ids` | trusted device IDs, big-endian u32 |

Used for group gossip/sync: accepted device is shared to other trusted members.

### MEMBER_REMOVE (`0x0A`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 4 | `device_id` | device unpaired/removed from group |

Header `sender_id` must be a trusted member. Heartbeat location fields are reserved/deprecated in v3; scoring uses BT link quality only.
### AUDIO_ROUTE (`0x0F`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `mode` | `0=AUTO`, `1=MANUAL`, `2=OFF` |
| 1 | 1 | `reserved` | send `0`, ignore on receive |

### PLAYER_CTL (`0x10`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | `command` | `0=play, 1=pause, 2=next, 3=previous, 4=stop, 5=toggle` |
| 1 | 1 | `reserved` | send `0`, ignore on receive |

### PROMOTE_PEER (`0x11`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 4 | `device_id` | target peer requested to promote itself |

### BT_INFO (`0x12`)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 6 | `bt_endpoint` | Bluetooth device MAC; all zero when unavailable |
| 6 | 1 | `name_len` | 0-63 |
| 7 | `name_len` | `name_utf8` | display name |

### PAIR_* (`0x0B`-`0x0E`)

All pairing messages use the same 4-byte payload:

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 4 | `session_id` | pairing session identifier from initiator |

Flow: `PAIR_REQUEST` → (target enters pairing mode) → `PAIR_ACCEPT` → `PAIR_CONFIRM`.
`PAIR_REJECT` or 30s timeout cancels without trust/membership change.
Mutual `PAIR_REQUEST` from both sides completes pairing.
Heartbeat response ACK (`ACK_REQ`) carries median RTT latency measurement; peer list exposes median of last 7 samples.

## Validation rules

- Reject `payload_len` mismatch with message type.
- Reject `HELLO` with `name_len == 0`, `name_len > 63`, or `8 + name_len != payload_len`.
- Reject `HEARTBEAT` unless `payload_len == 24`.
- Reject `AUDIO` unless `payload_len >= 8` and `payload_len <= 1168`.
- Audio TCP receiver rejects zero-length or oversized (>4096) frames and closes the connection.
- Reject `AUDIO` with `channels` outside `1..2` or `codec > 2`.
- Reject `AUDIO` when `frame_count == 0`, except `AUDIO_DTX` with empty data.
- Reject `AUDIO_ROUTE` unless `payload_len == 2` and `mode <= 2`.
- Reject `PLAYER_CTL` unless `payload_len == 2` and `command <= 5`.
- Reject `PROMOTE_PEER` unless `payload_len == 4`.
- Reject `BT_INFO` unless length is 7..70 and matches `7 + name_len`.
- Heartbeat routing mode is ignored unless both bits 7+6 are set (compatibility with older peers).
- Reject `JOIN_REQUEST` unless `payload_len == 0`.
- Reject `MEMBER_ADMIT` unless `payload_len == 4`.
- Reject `MEMBERSHIP` with `member_count` outside `1..64` or length mismatch.
- Reject `MEMBER_REMOVE` unless `payload_len == 4`.
- Reject `PAIR_REQUEST`/`PAIR_ACCEPT`/`PAIR_REJECT`/`PAIR_CONFIRM` unless `payload_len == 4`.
- Ignore reserved fields on receive; send them as zero except heartbeat flags byte.
