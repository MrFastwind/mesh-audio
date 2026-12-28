#ifndef EDGE_BT_H
#define EDGE_BT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define EBT_ABI_VERSION 12

typedef struct ebt_ctx ebt_ctx;

typedef enum ebt_log_level {
    EBT_LOG_ERROR = 0,
    EBT_LOG_WARN = 1,
    EBT_LOG_INFO = 2,
    EBT_LOG_DEBUG = 3,
    EBT_LOG_TRACE = 4
} ebt_log_level;

typedef enum ebt_status {
    EBT_OK = 0,
    EBT_ERR_INVALID = -1,
    EBT_ERR_STATE = -2,
    EBT_ERR_NOMEM = -3,
    EBT_ERR_IO = -4,
    EBT_ERR_TIMEOUT = -5
} ebt_status;

typedef enum ebt_state {
    EBT_STATE_DOWN = 0,
    EBT_STATE_STARTING = 1,
    EBT_STATE_UP = 2,
    EBT_STATE_DEGRADED = 3,
    EBT_STATE_MIGRATING = 4,
    EBT_STATE_DRAINING = 5,
    EBT_STATE_FAILED = 6
} ebt_state;

typedef enum ebt_role {
    EBT_ROLE_NONE = 0,
    EBT_ROLE_CANDIDATE = 1,
    EBT_ROLE_GATEWAY = 2
} ebt_role;

typedef enum ebt_player_command {
    EBT_PLAYER_PLAY = 0,
    EBT_PLAYER_PAUSE = 1,
    EBT_PLAYER_NEXT = 2,
    EBT_PLAYER_PREVIOUS = 3,
    EBT_PLAYER_STOP = 4,
    EBT_PLAYER_TOGGLE = 5
} ebt_player_command;

typedef struct ebt_addr {
    uint8_t family;      /* 0 = none, 4 = IPv4, 6 = IPv6 */
    uint16_t port;       /* host byte order */
    uint8_t addr[16];    /* IPv4 uses first 4 bytes */
} ebt_addr;

typedef struct ebt_config {
    uint32_t device_id;
    uint16_t control_port;
    uint16_t audio_port;
    uint8_t bt_capable;
    uint8_t bt_endpoint[6];
    uint32_t heartbeat_ms;
    uint32_t peer_timeout_ms;
    uint32_t switch_margin_pct;
    uint32_t dwell_ms;
    uint32_t cooldown_ms;
} ebt_config;

typedef struct ebt_callbacks {
    void *user;
    int (*send_packet)(void *user, const ebt_addr *dst,
                       const uint8_t *packet, size_t len);
    int (*bt_connect)(void *user, const uint8_t endpoint[6]);
    int (*bt_disconnect)(void *user);
    int (*bt_write_pcm)(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz);
    void (*state_changed)(void *user, ebt_state state,
                          ebt_role role, uint32_t epoch);
    /* Route decision for local audio. gateway is NULL when local device is
       gateway or no gateway exists. */
    void (*audio_route_changed)(void *user, ebt_state state, ebt_role role,
                                uint32_t gateway_id, const ebt_addr *gateway,
                                uint32_t epoch, uint8_t routing_mode);
    void (*player_command)(void *user, uint8_t command);
    void (*log)(void *user, ebt_log_level level,
                const char *component, const char *message);
} ebt_callbacks;

typedef struct ebt_snapshot {
    ebt_state state;
    ebt_role role;
    uint32_t epoch;
    uint32_t gateway_id;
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
    uint32_t latency_us;
    uint8_t ip[16];
    char name[64];
} ebt_peer_info;

int ebt_create(const ebt_config *cfg, const ebt_callbacks *cb, ebt_ctx **out);
void ebt_destroy(ebt_ctx *ctx);
int ebt_up(ebt_ctx *ctx);
int ebt_down(ebt_ctx *ctx);
int ebt_tick(ebt_ctx *ctx, uint64_t now_us);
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

#ifdef __cplusplus
}
#endif

#endif
