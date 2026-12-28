#ifndef EDGE_BT_H
#define EDGE_BT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define MESH_ABI_VERSION 12

typedef struct mesh_ctx mesh_ctx;

typedef enum mesh_log_level {
    MESH_LOG_ERROR = 0,
    MESH_LOG_WARN = 1,
    MESH_LOG_INFO = 2,
    MESH_LOG_DEBUG = 3,
    MESH_LOG_TRACE = 4
} mesh_log_level;

typedef enum mesh_status {
    MESH_OK = 0,
    MESH_ERR_INVALID = -1,
    MESH_ERR_STATE = -2,
    MESH_ERR_NOMEM = -3,
    MESH_ERR_IO = -4,
    MESH_ERR_TIMEOUT = -5
} mesh_status;

typedef enum mesh_state {
    MESH_STATE_DOWN = 0,
    MESH_STATE_STARTING = 1,
    MESH_STATE_UP = 2,
    MESH_STATE_DEGRADED = 3,
    MESH_STATE_MIGRATING = 4,
    MESH_STATE_DRAINING = 5,
    MESH_STATE_FAILED = 6
} mesh_state;

typedef enum mesh_role {
    MESH_ROLE_NONE = 0,
    MESH_ROLE_CANDIDATE = 1,
    MESH_ROLE_GATEWAY = 2
} mesh_role;

typedef enum mesh_player_command {
    MESH_PLAYER_PLAY = 0,
    MESH_PLAYER_PAUSE = 1,
    MESH_PLAYER_NEXT = 2,
    MESH_PLAYER_PREVIOUS = 3,
    MESH_PLAYER_STOP = 4,
    MESH_PLAYER_TOGGLE = 5
} mesh_player_command;

typedef struct mesh_addr {
    uint8_t family;      /* 0 = none, 4 = IPv4, 6 = IPv6 */
    uint16_t port;       /* host byte order */
    uint8_t addr[16];    /* IPv4 uses first 4 bytes */
} mesh_addr;

typedef struct mesh_config {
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
} mesh_config;

typedef struct mesh_callbacks {
    void *user;
    int (*send_packet)(void *user, const mesh_addr *dst,
                       const uint8_t *packet, size_t len);
    int (*bt_connect)(void *user, const uint8_t endpoint[6]);
    int (*bt_disconnect)(void *user);
    int (*bt_write_pcm)(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz);
    void (*state_changed)(void *user, mesh_state state,
                          mesh_role role, uint32_t epoch);
    /* Route decision for local audio. gateway is NULL when local device is
       gateway or no gateway exists. */
    void (*audio_route_changed)(void *user, mesh_state state, mesh_role role,
                                uint32_t gateway_id, const mesh_addr *gateway,
                                uint32_t epoch, uint8_t routing_mode);
    void (*player_command)(void *user, uint8_t command);
    void (*log)(void *user, mesh_log_level level,
                const char *component, const char *message);
} mesh_callbacks;

typedef struct mesh_snapshot {
    mesh_state state;
    mesh_role role;
    uint32_t epoch;
    uint32_t gateway_id;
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
    uint32_t latency_us;
    uint8_t ip[16];
    char name[64];
} mesh_peer_info;

int mesh_create(const mesh_config *cfg, const mesh_callbacks *cb, mesh_ctx **out);
void mesh_destroy(mesh_ctx *ctx);
int mesh_up(mesh_ctx *ctx);
int mesh_down(mesh_ctx *ctx);
int mesh_tick(mesh_ctx *ctx, uint64_t now_us);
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

#ifdef __cplusplus
}
#endif

#endif
