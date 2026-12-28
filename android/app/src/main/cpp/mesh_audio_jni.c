#include <jni.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "mesh_audio.h"

typedef struct JniCtx {
    JavaVM *vm;
    jobject callbacks;
    jmethodID on_send_packet;
    jmethodID on_bt_connect;
    jmethodID on_bt_disconnect;
    jmethodID on_write_pcm;
    jmethodID on_state_changed;
    jmethodID on_audio_route_changed;
    jmethodID on_player_command;
    jmethodID on_log;
    mesh_ctx *core;
} JniCtx;

static JNIEnv *get_env(JniCtx *ctx, int *attached) {
    JNIEnv *env = NULL;
    *attached = 0;
    jint rc = (*ctx->vm)->GetEnv(ctx->vm, (void **)&env, JNI_VERSION_1_6);
    if (rc == JNI_OK) {
        return env;
    }
    if (rc == JNI_EDETACHED) {
        if ((*ctx->vm)->AttachCurrentThread(ctx->vm, &env, NULL) != JNI_OK) {
            return NULL;
        }
        *attached = 1;
        return env;
    }
    return NULL;
}

static void release_env(JniCtx *ctx, int attached) {
    if (attached) {
        (*ctx->vm)->DetachCurrentThread(ctx->vm);
    }
}

static void clear_exception(JNIEnv *env) {
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
    }
}

static int cb_send_packet(void *user, const mesh_addr *dst, const uint8_t *packet, size_t len) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) {
        return -1;
    }
    jbyteArray jpacket = (*env)->NewByteArray(env, (jsize)len);
    jbyteArray jaddr = (*env)->NewByteArray(env, 16);
    if (jpacket && jaddr) {
        if (len > 0) {
            (*env)->SetByteArrayRegion(env, jpacket, 0, (jsize)len, (const jbyte *)packet);
        }
        (*env)->SetByteArrayRegion(env, jaddr, 0, 16, (const jbyte *)dst->addr);
        (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_send_packet,
                               jpacket, (jint)dst->family, (jint)dst->port, jaddr);
        clear_exception(env);
    }
    if (jpacket) (*env)->DeleteLocalRef(env, jpacket);
    if (jaddr) (*env)->DeleteLocalRef(env, jaddr);
    release_env(ctx, attached);
    return 0;
}

static int cb_bt_connect(void *user, const uint8_t endpoint[6]) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return -1;
    jbyteArray jep = (*env)->NewByteArray(env, 6);
    if (jep) {
        (*env)->SetByteArrayRegion(env, jep, 0, 6, (const jbyte *)endpoint);
        (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_bt_connect, jep);
        clear_exception(env);
        (*env)->DeleteLocalRef(env, jep);
    }
    release_env(ctx, attached);
    return 0;
}

static int cb_bt_disconnect(void *user) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return -1;
    (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_bt_disconnect);
    clear_exception(env);
    release_env(ctx, attached);
    return 0;
}

static int cb_write_pcm(void *user, const int16_t *samples, size_t frames,
                        uint8_t channels, uint32_t sample_rate_hz) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return -1;
    jsize count = (jsize)(frames * channels);
    jshortArray jsamples = (*env)->NewShortArray(env, count);
    if (jsamples) {
        if (count > 0) {
            (*env)->SetShortArrayRegion(env, jsamples, 0, count, (const jshort *)samples);
        }
        (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_write_pcm,
                               jsamples, (jint)frames, (jint)channels, (jint)sample_rate_hz);
        clear_exception(env);
        (*env)->DeleteLocalRef(env, jsamples);
    }
    release_env(ctx, attached);
    return 0;
}

static void cb_state_changed(void *user, mesh_state state, mesh_role role, uint32_t epoch) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return;
    (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_state_changed,
                           (jint)state, (jint)role, (jint)epoch);
    clear_exception(env);
    release_env(ctx, attached);
}

static void cb_audio_route_changed(void *user, mesh_state state, mesh_role role,
                                   uint32_t gateway_id, const mesh_addr *gateway,
                                   uint32_t epoch, uint8_t routing_mode) {
    (void)gateway;
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return;
    (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_audio_route_changed,
                           (jint)state, (jint)role, (jint)gateway_id,
                           (jint)epoch, (jint)routing_mode);
    clear_exception(env);
    release_env(ctx, attached);
}

static void cb_player_command(void *user, uint8_t command) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return;
    (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_player_command,
                           (jint)command);
    clear_exception(env);
    release_env(ctx, attached);
}

static void cb_log(void *user, mesh_log_level level, const char *component, const char *message) {
    JniCtx *ctx = (JniCtx *)user;
    int attached = 0;
    JNIEnv *env = get_env(ctx, &attached);
    if (!env) return;
    jstring jcomp = (*env)->NewStringUTF(env, component ? component : "");
    jstring jmsg = (*env)->NewStringUTF(env, message ? message : "");
    if (jcomp && jmsg) {
        (*env)->CallVoidMethod(env, ctx->callbacks, ctx->on_log,
                               (jint)level, jcomp, jmsg);
        clear_exception(env);
    }
    if (jcomp) (*env)->DeleteLocalRef(env, jcomp);
    if (jmsg) (*env)->DeleteLocalRef(env, jmsg);
    release_env(ctx, attached);
}

static void copy_byte_array(JNIEnv *env, jbyteArray src, uint8_t *dst, size_t max_len, size_t *out_len) {
    *out_len = 0;
    if (!src) return;
    jsize len = (*env)->GetArrayLength(env, src);
    if (len < 0) return;
    size_t n = (size_t)len;
    if (n > max_len) n = max_len;
    if (n > 0) {
        (*env)->GetByteArrayRegion(env, src, 0, (jsize)n, (jbyte *)dst);
    }
    *out_len = n;
}

JNIEXPORT jlong JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_create(
    JNIEnv *env, jclass clazz,
    jint device_id, jint control_port, jint audio_port, jboolean bt_capable,
    jbyteArray bt_endpoint, jint heartbeat_ms, jint peer_timeout_ms,
    jint switch_margin_pct, jint dwell_ms, jint cooldown_ms, jobject callbacks) {
    (void)clazz;
    if (!callbacks) return 0;
    JniCtx *ctx = (JniCtx *)calloc(1, sizeof(JniCtx));
    if (!ctx) return 0;
    if ((*env)->GetJavaVM(env, &ctx->vm) != JNI_OK) {
        free(ctx);
        return 0;
    }
    ctx->callbacks = (*env)->NewGlobalRef(env, callbacks);
    if (!ctx->callbacks) {
        free(ctx);
        return 0;
    }
    jclass cb_class = (*env)->GetObjectClass(env, callbacks);
    ctx->on_send_packet = (*env)->GetMethodID(env, cb_class, "onSendPacket", "([BII[B)V");
    ctx->on_bt_connect = (*env)->GetMethodID(env, cb_class, "onBtConnect", "([B)V");
    ctx->on_bt_disconnect = (*env)->GetMethodID(env, cb_class, "onBtDisconnect", "()V");
    ctx->on_write_pcm = (*env)->GetMethodID(env, cb_class, "onWritePcm", "([SIII)V");
    ctx->on_state_changed = (*env)->GetMethodID(env, cb_class, "onStateChanged", "(III)V");
    ctx->on_audio_route_changed = (*env)->GetMethodID(env, cb_class, "onAudioRouteChanged", "(IIIII)V");
    ctx->on_player_command = (*env)->GetMethodID(env, cb_class, "onPlayerCommand", "(I)V");
    ctx->on_log = (*env)->GetMethodID(env, cb_class, "onLog", "(ILjava/lang/String;Ljava/lang/String;)V");
    (*env)->DeleteLocalRef(env, cb_class);
    if (!ctx->on_send_packet || !ctx->on_bt_connect || !ctx->on_bt_disconnect ||
        !ctx->on_write_pcm || !ctx->on_state_changed ||
        !ctx->on_audio_route_changed || !ctx->on_player_command || !ctx->on_log) {
        clear_exception(env);
        (*env)->DeleteGlobalRef(env, ctx->callbacks);
        free(ctx);
        return 0;
    }

    mesh_config cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.device_id = (uint32_t)device_id;
    cfg.control_port = (uint16_t)control_port;
    cfg.audio_port = (uint16_t)audio_port;
    cfg.bt_capable = bt_capable ? 1 : 0;
    if (bt_endpoint) {
        size_t n = 0;
        copy_byte_array(env, bt_endpoint, cfg.bt_endpoint, 6, &n);
    }
    cfg.heartbeat_ms = (uint32_t)heartbeat_ms;
    cfg.peer_timeout_ms = (uint32_t)peer_timeout_ms;
    cfg.switch_margin_pct = (uint32_t)switch_margin_pct;
    cfg.dwell_ms = (uint32_t)dwell_ms;
    cfg.cooldown_ms = (uint32_t)cooldown_ms;

    mesh_callbacks cb;
    memset(&cb, 0, sizeof(cb));
    cb.user = ctx;
    cb.send_packet = cb_send_packet;
    cb.bt_connect = cb_bt_connect;
    cb.bt_disconnect = cb_bt_disconnect;
    cb.bt_write_pcm = cb_write_pcm;
    cb.state_changed = cb_state_changed;
    cb.audio_route_changed = cb_audio_route_changed;
    cb.player_command = cb_player_command;
    cb.log = cb_log;

    if (mesh_create(&cfg, &cb, &ctx->core) != MESH_OK) {
        (*env)->DeleteGlobalRef(env, ctx->callbacks);
        free(ctx);
        return 0;
    }
    return (jlong)(intptr_t)ctx;
}

JNIEXPORT void JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_destroy(JNIEnv *env, jclass clazz, jlong handle) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx) return;
    if (ctx->core) {
        mesh_destroy(ctx->core);
    }
    if (ctx->callbacks) {
        (*env)->DeleteGlobalRef(env, ctx->callbacks);
    }
    free(ctx);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_up(JNIEnv *env, jclass clazz, jlong handle) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core ? mesh_up(ctx->core) : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_down(JNIEnv *env, jclass clazz, jlong handle) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core ? mesh_down(ctx->core) : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_tick(JNIEnv *env, jclass clazz, jlong handle, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core ? mesh_tick(ctx->core, (uint64_t)now_us) : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_recvPacket(
    JNIEnv *env, jclass clazz, jlong handle, jbyteArray packet, jint len,
    jbyteArray addr16, jint family, jint port, jlong now_us) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core || !packet || !addr16 || len < 0 || len > 2048) {
        return MESH_ERR_INVALID;
    }
    uint8_t *buf = (uint8_t *)malloc((size_t)len);
    if (!buf) return MESH_ERR_NOMEM;
    jsize actual = (*env)->GetArrayLength(env, packet);
    if (len > actual) len = actual;
    uint8_t addr[16];
    size_t addr_len = 0;
    copy_byte_array(env, addr16, addr, 16, &addr_len);
    if (len > 0) {
        (*env)->GetByteArrayRegion(env, packet, 0, (jsize)len, (jbyte *)buf);
    }
    mesh_addr src;
    memset(&src, 0, sizeof(src));
    src.family = (uint8_t)family;
    src.port = (uint16_t)port;
    memcpy(src.addr, addr, 16);
    int rc = mesh_recv_packet(ctx->core, &src, buf, (size_t)len, (uint64_t)now_us);
    free(buf);
    return rc;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_onBtLink(
    JNIEnv *env, jclass clazz, jlong handle, jboolean connected,
    jbyteArray endpoint, jint rssi_dbm, jint quality_pct, jlong now_us) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    uint8_t ep[6] = {0};
    size_t n = 0;
    copy_byte_array(env, endpoint, ep, 6, &n);
    return mesh_on_bt_link(ctx->core, connected ? 1 : 0, ep,
                          (int8_t)rssi_dbm, (uint8_t)quality_pct, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_onEndpointChanged(
    JNIEnv *env, jclass clazz, jlong handle, jbyteArray endpoint, jlong now_us) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core || !endpoint) return MESH_ERR_INVALID;
    uint8_t ep[6] = {0};
    size_t n = 0;
    copy_byte_array(env, endpoint, ep, 6, &n);
    return mesh_on_endpoint_changed(ctx->core, ep, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_onLocation(
    JNIEnv *env, jclass clazz, jlong handle, jint x_cm, jint y_cm, jint z_cm,
    jint age_ms, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_on_location(ctx->core, x_cm, y_cm, z_cm, (uint32_t)age_ms, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_onSignal(
    JNIEnv *env, jclass clazz, jlong handle, jint peer_id, jint rssi_dbm,
    jint quality_pct, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_on_signal(ctx->core, (uint32_t)peer_id, (int8_t)rssi_dbm,
                         (uint8_t)quality_pct, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_onCapturePcm(
    JNIEnv *env, jclass clazz, jlong handle, jshortArray samples, jint frames,
    jint channels, jint sample_rate, jlong timestamp_us) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core || !samples || frames < 0 || channels <= 0) {
        return MESH_ERR_INVALID;
    }
    size_t count = (size_t)frames * (size_t)channels;
    jsize actual = (*env)->GetArrayLength(env, samples);
    if (count > (size_t)actual) count = (size_t)actual;
    int16_t *buf = (int16_t *)malloc(count * sizeof(int16_t));
    if (!buf) return MESH_ERR_NOMEM;
    if (count > 0) {
        (*env)->GetShortArrayRegion(env, samples, 0, (jsize)count, (jshort *)buf);
    }
    int rc = mesh_on_capture_pcm(ctx->core, buf, (size_t)frames, (uint8_t)channels,
                                (uint32_t)sample_rate, (uint64_t)timestamp_us);
    free(buf);
    return rc;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_setAudioRouting(
    JNIEnv *env, jclass clazz, jlong handle, jboolean enabled, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core
        ? mesh_set_audio_routing(ctx->core, enabled ? 1 : 0, (uint64_t)now_us)
        : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_setAudioRoutingMode(
    JNIEnv *env, jclass clazz, jlong handle, jint mode, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core
        ? mesh_set_audio_routing_mode(ctx->core, (uint8_t)mode, (uint64_t)now_us)
        : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_audioRoutingEnabled(
    JNIEnv *env, jclass clazz, jlong handle) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core ? mesh_audio_routing_enabled(ctx->core) : 0;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_audioRoutingMode(
    JNIEnv *env, jclass clazz, jlong handle) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core ? mesh_audio_routing_mode(ctx->core) : 0;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_sendPlayerCommand(
    JNIEnv *env, jclass clazz, jlong handle, jint command, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core
        ? mesh_send_player_command(ctx->core, (uint8_t)command, (uint64_t)now_us)
        : MESH_ERR_INVALID;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_setBtDeviceInfo(
    JNIEnv *env, jclass clazz, jlong handle, jbyteArray endpoint, jstring name) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core || !endpoint) return MESH_ERR_INVALID;
    if ((*env)->GetArrayLength(env, endpoint) < 6) return MESH_ERR_INVALID;
    uint8_t ep[6];
    (*env)->GetByteArrayRegion(env, endpoint, 0, 6, (jbyte *)ep);
    const char *cname = name ? (*env)->GetStringUTFChars(env, name, NULL) : NULL;
    int rc = mesh_set_bt_device_info(ctx->core, ep, cname ? cname : "");
    if (cname) (*env)->ReleaseStringUTFChars(env, name, cname);
    return rc;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_requestPromote(
    JNIEnv *env, jclass clazz, jlong handle, jint device_id, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    return ctx && ctx->core
        ? mesh_request_promote(ctx->core, (uint32_t)device_id, (uint64_t)now_us)
        : MESH_ERR_INVALID;
}

JNIEXPORT jintArray JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_getSnapshot(JNIEnv *env, jclass clazz, jlong handle) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    jintArray out = (*env)->NewIntArray(env, 8);
    if (!out) return NULL;
    jint values[8] = {0};
    if (ctx && ctx->core) {
        mesh_snapshot snap;
        if (mesh_get_snapshot(ctx->core, &snap) == MESH_OK) {
            values[0] = (jint)snap.state;
            values[1] = (jint)snap.role;
            values[2] = (jint)snap.epoch;
            values[3] = (jint)snap.gateway_id;
            values[4] = (jint)snap.peer_count;
            values[5] = (jint)snap.bt_connected;
            values[6] = (jint)snap.bt_link_quality_pct;
            values[7] = (jint)snap.trusted_count;
        }
    }
    (*env)->SetIntArrayRegion(env, out, 0, 8, values);
    return out;
}

JNIEXPORT jintArray JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_getPeers(JNIEnv *env, jclass clazz, jlong handle) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    mesh_peer_info peers[64];
    uint32_t total = 0;
    if (!ctx || !ctx->core) {
        return (*env)->NewIntArray(env, 0);
    }
    if (mesh_get_peers(ctx->core, peers, 64, &total) != MESH_OK) {
        return (*env)->NewIntArray(env, 0);
    }
    uint32_t count = total > 64 ? 64 : total;
    const int stride = 16;
    jintArray out = (*env)->NewIntArray(env, (jsize)(count * stride));
    if (!out) return NULL;
    jint *values = (jint *)calloc(count * stride, sizeof(jint));
    if (!values) return out;
    for (uint32_t i = 0; i < count; i++) {
        jint *p = values + i * stride;
        p[0] = (jint)peers[i].device_id;
        p[1] = (jint)peers[i].trusted;
        p[2] = (jint)peers[i].join_requested;
        p[3] = (jint)peers[i].bt_capable;
        p[4] = (jint)peers[i].quality_pct;
        p[5] = (jint)peers[i].role;
        p[6] = (jint)peers[i].state;
        p[7] = (jint)peers[i].control_port;
        p[8] = (jint)peers[i].audio_port;
        p[9] = (jint)peers[i].family;
        for (int w = 0; w < 4; w++) {
            uint32_t v = ((uint32_t)peers[i].ip[w * 4] << 24)
                       | ((uint32_t)peers[i].ip[w * 4 + 1] << 16)
                       | ((uint32_t)peers[i].ip[w * 4 + 2] << 8)
                       | (uint32_t)peers[i].ip[w * 4 + 3];
            p[10 + w] = (jint)v;
        }
        p[14] = (jint)peers[i].latency_us;
        p[15] = (jint)peers[i].pairing_out;
    }
    if (count > 0) {
        (*env)->SetIntArrayRegion(env, out, 0, (jsize)(count * stride), values);
    }
    free(values);
    return out;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_unpairDevice(
    JNIEnv *env, jclass clazz, jlong handle, jint device_id, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_unpair_device(ctx->core, (uint32_t)device_id, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_setLocalName(
    JNIEnv *env, jclass clazz, jlong handle, jstring name) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core || !name) return MESH_ERR_INVALID;
    const char *chars = (*env)->GetStringUTFChars(env, name, NULL);
    if (!chars) return MESH_ERR_NOMEM;
    int rc = mesh_set_local_name(ctx->core, chars);
    (*env)->ReleaseStringUTFChars(env, name, chars);
    return rc;
}

JNIEXPORT jobjectArray JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_getPeerNames(JNIEnv *env, jclass clazz, jlong handle) {
    (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    mesh_peer_info peers[64];
    uint32_t total = 0;
    jclass string_class = (*env)->FindClass(env, "java/lang/String");
    if (!string_class) return NULL;
    if (!ctx || !ctx->core || mesh_get_peers(ctx->core, peers, 64, &total) != MESH_OK) {
        return (*env)->NewObjectArray(env, 0, string_class, NULL);
    }
    uint32_t count = total > 64 ? 64 : total;
    jobjectArray arr = (*env)->NewObjectArray(env, (jsize)count, string_class, NULL);
    if (arr) {
        for (uint32_t i = 0; i < count; i++) {
            jstring s = (*env)->NewStringUTF(env, peers[i].name);
            if (s) {
                (*env)->SetObjectArrayElement(env, arr, (jsize)i, s);
                (*env)->DeleteLocalRef(env, s);
            }
        }
    }
    (*env)->DeleteLocalRef(env, string_class);
    return arr;
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_addPairedDevice(JNIEnv *env, jclass clazz, jlong handle, jint device_id) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_add_paired_device(ctx->core, (uint32_t)device_id);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_discover(JNIEnv *env, jclass clazz, jlong handle, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_discover(ctx->core, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_takeLeader(JNIEnv *env, jclass clazz, jlong handle, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_take_leader(ctx->core, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_acceptDevice(
    JNIEnv *env, jclass clazz, jlong handle, jint device_id, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_accept_device(ctx->core, (uint32_t)device_id, (uint64_t)now_us);
}

JNIEXPORT jint JNICALL
Java_io_github_mrfastwind_meshaudio_NativeCore_rejectDevice(
    JNIEnv *env, jclass clazz, jlong handle, jint device_id, jlong now_us) {
    (void)env; (void)clazz;
    JniCtx *ctx = (JniCtx *)(intptr_t)handle;
    if (!ctx || !ctx->core) return MESH_ERR_INVALID;
    return mesh_reject_device(ctx->core, (uint32_t)device_id, (uint64_t)now_us);
}
