# Local Manager API (v12 draft)

Language-neutral contract between the Local Manager core and platform adapters (Linux, Android via JNI). Core owns protocol, state machine, membership/trust, election policy, routing decisions, jitter queues, and gateway mixing. Platform adapters own TCP/UDP sockets, Bluetooth, audio pipeline devices, persisted paired-device storage, and signal measurement.

## Threading and lifetime

- Core is single-threaded. Caller serializes all calls per context.
- Callbacks run synchronously on the caller thread. Callbacks must not block or re-enter the core.
- `ebt_tick` must be called at least every 100 ms with a monotonic timestamp in microseconds.
- Core must not allocate or block in the audio send/receive path after warm-up.

## Common types

```c
#define EBT_ABI_VERSION 12

typedef struct ebt_ctx ebt_ctx;

typedef enum {
    EBT_LOG_ERROR = 0,
    EBT_LOG_WARN = 1,
    EBT_LOG_INFO = 2,
    EBT_LOG_DEBUG = 3,
    EBT_LOG_TRACE = 4
} ebt_log_level;

typedef enum {
    EBT_OK = 0,
    EBT_ERR_INVALID = -1,
    EBT_ERR_STATE = -2,
    EBT_ERR_NOMEM = -3,
    EBT_ERR_IO = -4,
    EBT_ERR_TIMEOUT = -5
} ebt_status;

typedef enum {
    EBT_STATE_DOWN = 0,
    EBT_STATE_STARTING = 1,
    EBT_STATE_UP = 2,
    EBT_STATE_DEGRADED = 3,
    EBT_STATE_MIGRATING = 4,
    EBT_STATE_DRAINING = 5,
    EBT_STATE_FAILED = 6
} ebt_state;

typedef enum {
    EBT_ROLE_NONE = 0,
    EBT_ROLE_CANDIDATE = 1,
    EBT_ROLE_GATEWAY = 2
} ebt_role;

typedef struct ebt_addr {
    uint8_t family;      /* 0 = none, 4 = IPv4, 6 = IPv6 */
    uint16_t port;       /* host byte order */
    uint8_t addr[16];    /* IPv4 uses first 4 bytes */
} ebt_addr;

typedef struct ebt_config {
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
} ebt_config;

typedef struct ebt_snapshot {
    ebt_state state;
    ebt_role role;
    uint32_t epoch;
    uint32_t gateway_id;         /* 0 when none */
    uint32_t peer_count;
    uint32_t trusted_count;
    uint8_t bt_connected;
    uint8_t bt_link_quality_pct;
} ebt_snapshot;

typedef struct ebt_peer_info {
    uint32_t device_id;
    uint8_t trusted;
    uint8_t join_requested;
    uint8_t bt_capable;
    uint8_t quality_pct;
    ebt_role role;
    ebt_state state;
    uint16_t control_port;
    uint16_t audio_port;
    uint8_t family;
    uint8_t pairing_out;
    uint8_t reserved[2];
    uint32_t latency_us;         /* median heartbeat RTT; 0xFFFFFFFF unknown */
    uint8_t ip[16];
    char name[64];               /* peer hostname / display name */
} ebt_peer_info;
```

## Callbacks

```c
typedef struct ebt_callbacks {
    void *user;

    /* Send one complete logical packet. Control uses UDP. Audio packets use
       adapter-owned TCP stream(s) to dst; broadcast is control-only. */
    int (*send_packet)(void *user, const ebt_addr *dst,
                       const uint8_t *packet, size_t len);

    int (*bt_connect)(void *user, const uint8_t endpoint[6]);
    int (*bt_disconnect)(void *user);

    /* Gateway mixed program output. PCM only; called from ebt_tick. */
    int (*bt_write_pcm)(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz);

    /* State/role/epoch change notification. */
    void (*state_changed)(void *user, ebt_state state,
                          ebt_role role, uint32_t epoch);

    /* Authoritative local audio route. gateway is NULL when local device is
       gateway or no gateway exists. Adapters reconfigure pipeline edges from
       this event without recreating virtual devices on role switches. */
    void (*audio_route_changed)(void *user, ebt_state state,
                                ebt_role role, uint32_t gateway_id,
                                const ebt_addr *gateway, uint32_t epoch,
                                uint8_t routing_enabled);

    /* Local player command received (gateway-originated). */
    void (*player_command)(void *user, uint8_t command);

    /* Structured log callback; optional. */
    void (*log)(void *user, ebt_log_level level,
                const char *component, const char *message);
} ebt_callbacks;
```

All callback returns are `EBT_OK` or a negative `ebt_status`.

## Lifecycle functions

```c
int ebt_create(const ebt_config *cfg, const ebt_callbacks *cb, ebt_ctx **out);
void ebt_destroy(ebt_ctx *ctx);
int ebt_up(ebt_ctx *ctx);
int ebt_down(ebt_ctx *ctx);
int ebt_tick(ebt_ctx *ctx, uint64_t now_us);
int ebt_get_snapshot(const ebt_ctx *ctx, ebt_snapshot *out);
int ebt_add_paired_device(ebt_ctx *ctx, uint32_t device_id);
int ebt_discover(ebt_ctx *ctx, uint64_t now_us);
int ebt_take_leader(ebt_ctx *ctx, uint64_t now_us);
int ebt_set_audio_routing(ebt_ctx *ctx, uint8_t enabled, uint64_t now_us);
int ebt_set_audio_routing_mode(ebt_ctx *ctx, uint8_t mode, uint64_t now_us);
int ebt_audio_routing_enabled(const ebt_ctx *ctx);
int ebt_audio_routing_mode(const ebt_ctx *ctx);
int ebt_send_player_command(ebt_ctx *ctx, uint8_t command, uint64_t now_us);
int ebt_request_promote(ebt_ctx *ctx, uint32_t device_id, uint64_t now_us);
int ebt_set_bt_device_info(ebt_ctx *ctx, const uint8_t endpoint[6], const char *name);
int ebt_accept_device(ebt_ctx *ctx, uint32_t device_id, uint64_t now_us);
int ebt_reject_device(ebt_ctx *ctx, uint32_t device_id, uint64_t now_us);
int ebt_unpair_device(ebt_ctx *ctx, uint32_t device_id, uint64_t now_us);
int ebt_set_local_name(ebt_ctx *ctx, const char *name);
int ebt_get_peers(const ebt_ctx *ctx, ebt_peer_info *out,
                  uint32_t max_peers, uint32_t *out_count);
```

`ebt_up` enters `STARTING`, sends initial discovery `HELLO`, and reaches `UP` once an active gateway exists and local routing is ready. `ebt_discover` triggers an explicit search broadcast. `ebt_take_leader` forces any active trusted member to claim next gateway epoch and switches routing mode to MANUAL. `ebt_accept_device` performs mutual pairing handshake: accepts an incoming `PAIR_REQUEST` or initiates one; trust/membership only completes after both accept (`PAIR_ACCEPT` → `PAIR_CONFIRM`). `ebt_reject_device` cancels/rejects pairing or locally declines join request. Paired device IDs are loaded with `ebt_add_paired_device` before `ebt_up`. `ebt_down` enters `DRAINING`, stops new streams, releases links, then reaches `DOWN`. Calling `ebt_up` in any state other than `DOWN`/`FAILED` returns `EBT_ERR_STATE`.

## Input functions

```c
int ebt_recv_packet(ebt_ctx *ctx, const ebt_addr *src,
                    const uint8_t *packet, size_t len, uint64_t now_us);

int ebt_on_bt_link(ebt_ctx *ctx, uint8_t connected,
                   const uint8_t endpoint[6], int8_t rssi_dbm,
                   uint8_t quality_pct, uint64_t now_us);

int ebt_on_endpoint_changed(ebt_ctx *ctx, const uint8_t endpoint[6],
                            uint64_t now_us);

int ebt_on_location(ebt_ctx *ctx, int32_t x_cm, int32_t y_cm, int32_t z_cm,
                    uint32_t age_ms, uint64_t now_us);

int ebt_on_signal(ebt_ctx *ctx, uint32_t peer_id, int8_t rssi_dbm,
                  uint8_t quality_pct, uint64_t now_us);

int ebt_on_capture_pcm(ebt_ctx *ctx, const int16_t *samples, size_t frames,
                       uint8_t channels, uint32_t sample_rate_hz,
                       uint64_t timestamp_us);
```

## Required semantics

- `bt_capable=0` devices never become gateway and never accept `GATEWAY_CLAIM` as self.
- Gateway eligibility requires trusted membership, fresh heartbeat, and healthy active state. BT capability/link is not required to be gateway; BT quality still ranks AUTO candidates.
- Discovery `HELLO` is sent only at `ebt_up` and on `ebt_discover`; no periodic discovery broadcast.
- A discovered device is untrusted until mutual pairing completes (`ebt_accept_device` both sides) or loaded as paired (`ebt_add_paired_device`). Pairing timeout is 30s; reject or timeout cancels without trust. Trusted membership gossips to other trusted members via `MEMBER_ADMIT`/`MEMBERSHIP`.
- `ebt_on_endpoint_changed` is a hard event: trigger immediate election among eligible devices.
- `ebt_on_bt_link(connected=0)` on active gateway is a hard failover trigger.
- Gateway score = EWMA-smoothed BT link quality only. `ebt_on_location` remains API-compatible but does not affect v3 election score; no position simulation.
- `ebt_take_leader` claims next epoch for any active trusted member (BT not required), sets routing mode MANUAL, and stops planned score-based switches until AUTO is restored or another promotion occurs. BT headset quality still ranks candidates in AUTO.
- `ebt_on_capture_pcm` sends local PCM toward the active gateway on non-gateway devices. On gateway it enters the local mixer with remote streams. Playout is emitted from `ebt_tick` through `bt_write_pcm` after jitter/mixing. Non-gateway devices do not render local audio.
- Routing mode: `0=AUTO`, `1=MANUAL`, `2=OFF`. `ebt_set_audio_routing_mode` is the controller call. Non-gateway requests go to current gateway; gateway applies and relays `AUDIO_ROUTE` to trusted peers. `ebt_set_audio_routing(bool)` maps true→AUTO, false→OFF. `ebt_audio_routing_mode` returns mode; `ebt_audio_routing_enabled` returns 0 only for OFF.
- `state_changed` and `audio_route_changed` are authoritative for adapter pipeline lifecycle. `routing_mode` gates capture and playback (`OFF` stops them) without destroying owned endpoints. Endpoints survive `DEGRADED`/`MIGRATING`; `DOWN`/`FAILED` close graph and release owned resources. Epoch changes flush stale playback queues.
- Platform adapters must not block in `bt_write_pcm`; enqueue to bounded worker/ring and drop oldest audio under pressure.
- Core increments `epoch` on every gateway change; adapters must treat `state_changed` epoch as authoritative.
- `ebt_get_peers` writes up to `max_peers` entries and sets `out_count` to total known peers; call with `out=NULL, max_peers=0` to query count.
- Snapshot memory belongs to caller.
