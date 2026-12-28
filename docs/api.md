# Local Manager API (v12 draft)

Language-neutral contract between the Local Manager core and platform adapters (Linux, Android via JNI). Core owns protocol, state machine, membership/trust, election policy, routing decisions, jitter queues, and gateway mixing. Platform adapters own TCP/UDP sockets, Bluetooth, audio pipeline devices, persisted paired-device storage, and signal measurement.

## Threading and lifetime

- Core is single-threaded. Caller serializes all calls per context.
- Callbacks run synchronously on the caller thread. Callbacks must not block or re-enter the core.
- `mesh_tick` must be called at least every 100 ms with a monotonic timestamp in microseconds.
- Core must not allocate or block in the audio send/receive path after warm-up.

## Common types

```c
#define MESH_ABI_VERSION 12

typedef struct mesh_ctx mesh_ctx;

typedef enum {
    MESH_LOG_ERROR = 0,
    MESH_LOG_WARN = 1,
    MESH_LOG_INFO = 2,
    MESH_LOG_DEBUG = 3,
    MESH_LOG_TRACE = 4
} mesh_log_level;

typedef enum {
    MESH_OK = 0,
    MESH_ERR_INVALID = -1,
    MESH_ERR_STATE = -2,
    MESH_ERR_NOMEM = -3,
    MESH_ERR_IO = -4,
    MESH_ERR_TIMEOUT = -5
} mesh_status;

typedef enum {
    MESH_STATE_DOWN = 0,
    MESH_STATE_STARTING = 1,
    MESH_STATE_UP = 2,
    MESH_STATE_DEGRADED = 3,
    MESH_STATE_MIGRATING = 4,
    MESH_STATE_DRAINING = 5,
    MESH_STATE_FAILED = 6
} mesh_state;

typedef enum {
    MESH_ROLE_NONE = 0,
    MESH_ROLE_CANDIDATE = 1,
    MESH_ROLE_GATEWAY = 2
} mesh_role;

typedef struct mesh_addr {
    uint8_t family;      /* 0 = none, 4 = IPv4, 6 = IPv6 */
    uint16_t port;       /* host byte order */
    uint8_t addr[16];    /* IPv4 uses first 4 bytes */
} mesh_addr;

typedef struct mesh_config {
    uint32_t device_id;          /* stable, nonzero */
    uint16_t control_port;       /* default 47100 */
    uint16_t audio_port;         /* default 47101 */
    uint8_t bt_capable;          /* 0 or 1 */
    uint8_t bt_endpoint[6];      /* Bluetooth endpoint address */
    uint32_t heartbeat_ms;       /* default 1000 */
    uint32_t peer_timeout_ms;    /* default 3000 */
    uint32_t switch_margin_pct;  /* default 15 */
    uint32_t dwell_ms;           /* default 3000 */
    uint32_t cooldown_ms;        /* default 30000 */
} mesh_config;

typedef struct mesh_snapshot {
    mesh_state state;
    mesh_role role;
    uint32_t epoch;
    uint32_t gateway_id;         /* 0 when none */
    uint32_t peer_count;
    uint32_t trusted_count;
    uint8_t bt_connected;
    uint8_t bt_link_quality_pct;
} mesh_snapshot;

typedef struct mesh_peer_info {
    uint32_t device_id;
    uint8_t trusted;
    uint8_t join_requested;
    uint8_t bt_capable;
    uint8_t quality_pct;
    mesh_role role;
    mesh_state state;
    uint16_t control_port;
    uint16_t audio_port;
    uint8_t family;
    uint8_t pairing_out;
    uint8_t reserved[2];
    uint32_t latency_us;         /* median heartbeat RTT; 0xFFFFFFFF unknown */
    uint8_t ip[16];
    char name[64];               /* peer hostname / display name */
} mesh_peer_info;
```

## Callbacks

```c
typedef struct mesh_callbacks {
    void *user;

    /* Send one complete logical packet. Control uses UDP. Audio packets use
       adapter-owned TCP stream(s) to dst; broadcast is control-only. */
    int (*send_packet)(void *user, const mesh_addr *dst,
                       const uint8_t *packet, size_t len);

    int (*bt_connect)(void *user, const uint8_t endpoint[6]);
    int (*bt_disconnect)(void *user);

    /* Gateway mixed program output. PCM only; called from mesh_tick. */
    int (*bt_write_pcm)(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz);

    /* State/role/epoch change notification. */
    void (*state_changed)(void *user, mesh_state state,
                          mesh_role role, uint32_t epoch);

    /* Authoritative local audio route. gateway is NULL when local device is
       gateway or no gateway exists. Adapters reconfigure pipeline edges from
       this event without recreating virtual devices on role switches. */
    void (*audio_route_changed)(void *user, mesh_state state,
                                mesh_role role, uint32_t gateway_id,
                                const mesh_addr *gateway, uint32_t epoch,
                                uint8_t routing_enabled);

    /* Local player command received (gateway-originated). */
    void (*player_command)(void *user, uint8_t command);

    /* Structured log callback; optional. */
    void (*log)(void *user, mesh_log_level level,
                const char *component, const char *message);
} mesh_callbacks;
```

All callback returns are `MESH_OK` or a negative `mesh_status`.

## Lifecycle functions

```c
int mesh_create(const mesh_config *cfg, const mesh_callbacks *cb, mesh_ctx **out);
void mesh_destroy(mesh_ctx *ctx);
int mesh_up(mesh_ctx *ctx);
int mesh_down(mesh_ctx *ctx);
int mesh_tick(mesh_ctx *ctx, uint64_t now_us);
int mesh_get_snapshot(const mesh_ctx *ctx, mesh_snapshot *out);
int mesh_add_paired_device(mesh_ctx *ctx, uint32_t device_id);
int mesh_discover(mesh_ctx *ctx, uint64_t now_us);
int mesh_take_leader(mesh_ctx *ctx, uint64_t now_us);
int mesh_set_audio_routing(mesh_ctx *ctx, uint8_t enabled, uint64_t now_us);
int mesh_set_audio_routing_mode(mesh_ctx *ctx, uint8_t mode, uint64_t now_us);
int mesh_audio_routing_enabled(const mesh_ctx *ctx);
int mesh_audio_routing_mode(const mesh_ctx *ctx);
int mesh_send_player_command(mesh_ctx *ctx, uint8_t command, uint64_t now_us);
int mesh_request_promote(mesh_ctx *ctx, uint32_t device_id, uint64_t now_us);
int mesh_set_bt_device_info(mesh_ctx *ctx, const uint8_t endpoint[6], const char *name);
int mesh_accept_device(mesh_ctx *ctx, uint32_t device_id, uint64_t now_us);
int mesh_reject_device(mesh_ctx *ctx, uint32_t device_id, uint64_t now_us);
int mesh_unpair_device(mesh_ctx *ctx, uint32_t device_id, uint64_t now_us);
int mesh_set_local_name(mesh_ctx *ctx, const char *name);
int mesh_get_peers(const mesh_ctx *ctx, mesh_peer_info *out,
                  uint32_t max_peers, uint32_t *out_count);
```

`mesh_up` enters `STARTING`, sends initial discovery `HELLO`, and reaches `UP` once an active gateway exists and local routing is ready. `mesh_discover` triggers an explicit search broadcast. `mesh_take_leader` forces any active trusted member to claim next gateway epoch and switches routing mode to MANUAL. `mesh_accept_device` performs mutual pairing handshake: accepts an incoming `PAIR_REQUEST` or initiates one; trust/membership only completes after both accept (`PAIR_ACCEPT` → `PAIR_CONFIRM`). `mesh_reject_device` cancels/rejects pairing or locally declines join request. Paired device IDs are loaded with `mesh_add_paired_device` before `mesh_up`. `mesh_down` enters `DRAINING`, stops new streams, releases links, then reaches `DOWN`. Calling `mesh_up` in any state other than `DOWN`/`FAILED` returns `MESH_ERR_STATE`.

## Input functions

```c
int mesh_recv_packet(mesh_ctx *ctx, const mesh_addr *src,
                    const uint8_t *packet, size_t len, uint64_t now_us);

int mesh_on_bt_link(mesh_ctx *ctx, uint8_t connected,
                   const uint8_t endpoint[6], int8_t rssi_dbm,
                   uint8_t quality_pct, uint64_t now_us);

int mesh_on_endpoint_changed(mesh_ctx *ctx, const uint8_t endpoint[6],
                            uint64_t now_us);

int mesh_on_location(mesh_ctx *ctx, int32_t x_cm, int32_t y_cm, int32_t z_cm,
                    uint32_t age_ms, uint64_t now_us);

int mesh_on_signal(mesh_ctx *ctx, uint32_t peer_id, int8_t rssi_dbm,
                  uint8_t quality_pct, uint64_t now_us);

int mesh_on_capture_pcm(mesh_ctx *ctx, const int16_t *samples, size_t frames,
                       uint8_t channels, uint32_t sample_rate_hz,
                       uint64_t timestamp_us);
```

## Required semantics

- `bt_capable=0` devices never become gateway and never accept `GATEWAY_CLAIM` as self.
- Gateway eligibility requires trusted membership, fresh heartbeat, and healthy active state. BT capability/link is not required to be gateway; BT quality still ranks AUTO candidates.
- Discovery `HELLO` is sent only at `mesh_up` and on `mesh_discover`; no periodic discovery broadcast.
- A discovered device is untrusted until mutual pairing completes (`mesh_accept_device` both sides) or loaded as paired (`mesh_add_paired_device`). Pairing timeout is 30s; reject or timeout cancels without trust. Trusted membership gossips to other trusted members via `MEMBER_ADMIT`/`MEMBERSHIP`.
- `mesh_on_endpoint_changed` is a hard event: trigger immediate election among eligible devices.
- `mesh_on_bt_link(connected=0)` on active gateway is a hard failover trigger.
- Gateway score = EWMA-smoothed BT link quality only. `mesh_on_location` remains API-compatible but does not affect v3 election score; no position simulation.
- `mesh_take_leader` claims next epoch for any active trusted member (BT not required), sets routing mode MANUAL, and stops planned score-based switches until AUTO is restored or another promotion occurs. BT headset quality still ranks candidates in AUTO.
- `mesh_on_capture_pcm` sends local PCM toward the active gateway on non-gateway devices. On gateway it enters the local mixer with remote streams. Playout is emitted from `mesh_tick` through `bt_write_pcm` after jitter/mixing. Non-gateway devices do not render local audio.
- Routing mode: `0=AUTO`, `1=MANUAL`, `2=OFF`. `mesh_set_audio_routing_mode` is the controller call. Non-gateway requests go to current gateway; gateway applies and relays `AUDIO_ROUTE` to trusted peers. `mesh_set_audio_routing(bool)` maps true→AUTO, false→OFF. `mesh_audio_routing_mode` returns mode; `mesh_audio_routing_enabled` returns 0 only for OFF.
- `state_changed` and `audio_route_changed` are authoritative for adapter pipeline lifecycle. `routing_mode` gates capture and playback (`OFF` stops them) without destroying owned endpoints. Endpoints survive `DEGRADED`/`MIGRATING`; `DOWN`/`FAILED` close graph and release owned resources. Epoch changes flush stale playback queues.
- Platform adapters must not block in `bt_write_pcm`; enqueue to bounded worker/ring and drop oldest audio under pressure.
- Core increments `epoch` on every gateway change; adapters must treat `state_changed` epoch as authoritative.
- `mesh_get_peers` writes up to `max_peers` entries and sets `out_count` to total known peers; call with `out=NULL, max_peers=0` to query count.
- Snapshot memory belongs to caller.
