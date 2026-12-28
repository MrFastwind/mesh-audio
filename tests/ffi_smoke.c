#include <assert.h>
#include <stdio.h>
#include <string.h>

#include "edge_bt.h"

static int send_calls = 0;
static int connects = 0;
static int disconnects = 0;
static int pcm_writes = 0;

static int send_packet(void *user, const ebt_addr *dst, const uint8_t *packet, size_t len) {
    (void)user;
    (void)dst;
    (void)packet;
    (void)len;
    send_calls++;
    return 0;
}

static int bt_connect_fn(void *user, const uint8_t endpoint[6]) {
    (void)user;
    (void)endpoint;
    connects++;
    return 0;
}

static int bt_disconnect_fn(void *user) {
    (void)user;
    disconnects++;
    return 0;
}

static int bt_write_pcm(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz) {
    (void)user;
    (void)samples;
    (void)frames;
    (void)channels;
    (void)sample_rate_hz;
    pcm_writes++;
    return 0;
}

static void state_changed(void *user, ebt_state state, ebt_role role, uint32_t epoch) {
    (void)user;
    (void)state;
    (void)role;
    (void)epoch;
}

int main(void) {
    ebt_config cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.device_id = 7;
    cfg.bt_capable = 1;
    cfg.bt_endpoint[0] = 1;
    cfg.heartbeat_ms = 100;
    cfg.peer_timeout_ms = 300;
    cfg.switch_margin_pct = 15;
    cfg.dwell_ms = 100;
    cfg.cooldown_ms = 200;

    ebt_callbacks cb;
    memset(&cb, 0, sizeof(cb));
    cb.send_packet = send_packet;
    cb.bt_connect = bt_connect_fn;
    cb.bt_disconnect = bt_disconnect_fn;
    cb.bt_write_pcm = bt_write_pcm;
    cb.state_changed = state_changed;

    ebt_ctx *ctx = NULL;
    assert(ebt_create(&cfg, &cb, &ctx) == EBT_OK);
    assert(ctx != NULL);
    assert(ebt_up(ctx) == EBT_OK);
    uint8_t endpoint[6] = {1, 2, 3, 4, 5, 6};
    assert(ebt_on_bt_link(ctx, 1, endpoint, -50, 100, 0) == EBT_OK);
    assert(ebt_on_location(ctx, 0, 0, 0, 0, 0) == EBT_OK);
    assert(ebt_tick(ctx, 0) == EBT_OK);
    assert(ebt_tick(ctx, 100000) == EBT_OK);

    ebt_snapshot snap;
    assert(ebt_get_snapshot(ctx, &snap) == EBT_OK);
    assert(snap.state == EBT_STATE_UP);
    assert(snap.role == EBT_ROLE_GATEWAY);
    assert(snap.gateway_id == 7);
    assert(snap.epoch == 1);
    assert(connects >= 1);
    assert(send_calls >= 1);

    assert(ebt_audio_routing_enabled(ctx) == 1);
    assert(ebt_audio_routing_mode(ctx) == 0);
    assert(ebt_set_audio_routing(ctx, 0, 100001) == EBT_OK);
    assert(ebt_audio_routing_enabled(ctx) == 0);
    assert(ebt_audio_routing_mode(ctx) == 2);
    assert(ebt_set_audio_routing(ctx, 1, 100002) == EBT_OK);
    assert(ebt_audio_routing_enabled(ctx) == 1);
    assert(ebt_set_audio_routing_mode(ctx, 1, 100002) == EBT_OK);
    assert(ebt_audio_routing_mode(ctx) == 1);
    assert(ebt_set_audio_routing_mode(ctx, 0, 100002) == EBT_OK);
    assert(ebt_send_player_command(ctx, EBT_PLAYER_NEXT, 100002) == EBT_OK);

    int16_t pcm[4] = {1, -1, 2, -2};
    assert(ebt_on_capture_pcm(ctx, pcm, 2, 2, 48000, 1000) == EBT_OK);
    assert(ebt_tick(ctx, 100003) == EBT_OK);
    assert(pcm_writes == 1);
    assert(ebt_down(ctx) == EBT_OK);
    assert(ebt_tick(ctx, 100001) == EBT_OK);
    ebt_destroy(ctx);
    printf("ffi smoke ok: send=%d connect=%d disconnect=%d pcm=%d\n",
           send_calls, connects, disconnects, pcm_writes);
    return 0;
}
