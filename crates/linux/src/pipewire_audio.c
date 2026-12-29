/* Minimal native PipeWire audio backend for MeshAudio.
 * Creates two owned virtual nodes (sink + source) and one playback stream
 * targeting the selected physical/BT sink. No PulseAudio CLI tools. */
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <spa/param/audio/raw.h>
#include <spa/pod/builder.h>

typedef void (*mesh_pw_pcm_cb)(void *user, const int16_t *samples, size_t frames);
typedef void (*mesh_pw_log_cb)(void *user, int level, const char *msg);

typedef struct Ring {
    int16_t *data;
    size_t cap;
    size_t read;
    size_t write;
    pthread_mutex_t lock;
} Ring;

static int ring_init(Ring *r, size_t cap) {
    memset(r, 0, sizeof(*r));
    r->data = calloc(cap, sizeof(int16_t));
    if (!r->data) return -1;
    r->cap = cap;
    pthread_mutex_init(&r->lock, NULL);
    return 0;
}

static void ring_clear(Ring *r) {
    pthread_mutex_lock(&r->lock);
    r->read = r->write = 0;
    pthread_mutex_unlock(&r->lock);
}

static void ring_free(Ring *r) {
    if (r->data) free(r->data);
    r->data = NULL;
    pthread_mutex_destroy(&r->lock);
}

static size_t ring_write(Ring *r, const int16_t *src, size_t n) {
    pthread_mutex_lock(&r->lock);
    size_t used = r->write - r->read;
    size_t space = r->cap > used ? r->cap - used : 0;
    if (n > space) {
        size_t skip = n - space;
        if (skip > used) skip = used;
        r->read += skip;
    }
    size_t base = r->write;
    for (size_t i = 0; i < n; i++) {
        r->data[(base + i) % r->cap] = src[i];
    }
    r->write += n;
    pthread_mutex_unlock(&r->lock);
    return n;
}

static size_t ring_read(Ring *r, int16_t *dst, size_t n) {
    pthread_mutex_lock(&r->lock);
    size_t used = r->write - r->read;
    size_t got = n < used ? n : used;
    for (size_t i = 0; i < got; i++) {
        dst[i] = r->data[(r->read + i) % r->cap];
    }
    r->read += got;
    pthread_mutex_unlock(&r->lock);
    return got;
}

typedef struct MeshPw MeshPw;
typedef struct StreamCtx {
    MeshPw *pw;
    struct pw_stream *stream;
    struct spa_hook hook;
    int kind; /* 0 = virtual-in capture, 1 = virtual-out source, 2 = bt playback */
} StreamCtx;

struct MeshPw {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    StreamCtx cap;
    StreamCtx mon;
    StreamCtx bt;
    int rate;
    int channels;
    int bt_active;
    volatile int bt_ready;
    char bt_name[256];
    Ring mon_ring;
    Ring bt_ring;
    mesh_pw_pcm_cb pcm_cb;
    void *pcm_user;
    mesh_pw_log_cb log_cb;
    void *log_user;
};

static void logmsg(MeshPw *pw, int level, const char *msg) {
    if (pw && pw->log_cb) pw->log_cb(pw->log_user, level, msg);
}

static void fill_silence(void *dst, size_t samples) {
    if (dst && samples) memset(dst, 0, samples * sizeof(int16_t));
}

static void process_stream(void *data) {
    StreamCtx *ctx = (StreamCtx *)data;
    MeshPw *pw = ctx->pw;
    struct pw_stream *stream = ctx->stream;
    struct pw_buffer *b;
    while ((b = pw_stream_dequeue_buffer(stream)) != NULL) {
        struct spa_buffer *buf = b->buffer;
        void *dst = buf->datas[0].data;
        if (!dst) {
            pw_stream_queue_buffer(stream, b);
            continue;
        }
        uint32_t maxsize = buf->datas[0].maxsize;
        size_t frame_bytes = (size_t)pw->channels * sizeof(int16_t);

        if (ctx->kind == 0) {
            /* Consume the actual valid chunk view from the graph; offset/size
             * are set by PipeWire and may cover only part of the buffer. */
            uint32_t offset = buf->datas[0].chunk->offset;
            uint32_t size = buf->datas[0].chunk->size;
            if (offset > maxsize) offset = 0;
            if (size > maxsize - offset) size = maxsize - offset;
            size -= size % (uint32_t)frame_bytes;
            uint32_t frames = size / (uint32_t)frame_bytes;
            if (pw->pcm_cb && frames > 0) {
                const int16_t *src = (const int16_t *)((const uint8_t *)dst + offset);
                pw->pcm_cb(pw->pcm_user, src, frames);
            }
            pw_stream_queue_buffer(stream, b);
            continue;
        }

        uint32_t offset = buf->datas[0].chunk->offset;
        if (offset > maxsize) offset = 0;
        uint32_t avail = maxsize - offset;
        uint32_t frames = avail / (uint32_t)frame_bytes;
        uint32_t samples = frames * (uint32_t)pw->channels;
        int16_t *out = (int16_t *)((uint8_t *)dst + offset);
        buf->datas[0].chunk->offset = offset;
        buf->datas[0].chunk->stride = (int32_t)frame_bytes;
        {
            Ring *ring = ctx->kind == 1 ? &pw->mon_ring : &pw->bt_ring;
            size_t got = ring_read(ring, out, samples);
            if (got < samples) fill_silence(out + got, samples - got);
            buf->datas[0].chunk->size = samples * sizeof(int16_t);
        }
        pw_stream_queue_buffer(stream, b);
    }
}

static void state_changed(void *data, enum pw_stream_state old,
                          enum pw_stream_state state, const char *error) {
    StreamCtx *ctx = (StreamCtx *)data;
    (void)old;
    if (ctx && ctx->pw && ctx->kind == 2) {
        int ready = state == PW_STREAM_STATE_PAUSED
                 || state == PW_STREAM_STATE_STREAMING;
        __atomic_store_n(&ctx->pw->bt_ready, ready, __ATOMIC_RELAXED);
    }
    if (state == PW_STREAM_STATE_ERROR && error) {
        /* Callback is informational; errors are reported by stream state. */
        (void)error;
    }
}

static const struct pw_stream_events stream_events = {
    PW_VERSION_STREAM_EVENTS,
    .state_changed = state_changed,
    .process = process_stream,
};

static int wait_stream_ready(struct pw_stream *s, char *err, size_t errlen) {
    for (int i = 0; i < 200; i++) {
        enum pw_stream_state st = pw_stream_get_state(s, NULL);
        if (st == PW_STREAM_STATE_PAUSED || st == PW_STREAM_STATE_STREAMING) return 0;
        if (st == PW_STREAM_STATE_ERROR) {
            snprintf(err, errlen, "PipeWire stream entered error state");
            return -1;
        }
        struct timespec ts = {0, 5 * 1000 * 1000};
        nanosleep(&ts, NULL);
    }
    snprintf(err, errlen, "PipeWire stream did not become ready");
    return -1;
}

static int make_stream(MeshPw *pw, StreamCtx *ctx, int kind, const char *name,
                       const char *description, const char *media_class,
                       enum pw_direction direction, int virtual_node,
                       int inactive, const char *target, char *err, size_t errlen) {
    struct pw_properties *props = pw_properties_new(NULL, NULL);
    if (!props) {
        snprintf(err, errlen, "PipeWire properties allocation failed");
        return -1;
    }
    pw_properties_set(props, PW_KEY_APP_NAME, "mesh-audio-linux");
    {
        char owner[32];
        snprintf(owner, sizeof(owner), "%ld", (long)getpid());
        pw_properties_set(props, "mesh-audio.owner", owner);
    }
    pw_properties_set(props, PW_KEY_MEDIA_TYPE, "Audio");
    pw_properties_set(props, PW_KEY_MEDIA_CATEGORY,
                      kind == 2 ? "Playback" : "Capture");
    pw_properties_set(props, PW_KEY_MEDIA_CLASS, media_class);
    pw_properties_set(props, PW_KEY_NODE_NAME, name);
    pw_properties_set(props, PW_KEY_NODE_DESCRIPTION, description);
    pw_properties_set(props, PW_KEY_AUDIO_RATE, NULL);
    char rate[32], chans[16];
    snprintf(rate, sizeof(rate), "%d", pw->rate);
    snprintf(chans, sizeof(chans), "%d", pw->channels);
    pw_properties_set(props, PW_KEY_AUDIO_RATE, rate);
    pw_properties_set(props, PW_KEY_AUDIO_CHANNELS, chans);
    pw_properties_set(props, "audio.format", "S16LE");
    pw_properties_set(props, "audio.position",
                      pw->channels == 1 ? "[ MONO ]" : "[ FL, FR ]");
    if (virtual_node) {
        pw_properties_set(props, PW_KEY_NODE_VIRTUAL, "true");
        pw_properties_set(props, PW_KEY_NODE_PAUSE_ON_IDLE, "false");
        /* Source must keep producing silence for listeners; sink idles when no app feeds it. */
        if (kind == 1) pw_properties_set(props, PW_KEY_NODE_ALWAYS_PROCESS, "true");
    }
    if (target && target[0] && strcmp(target, "@DEFAULT_SINK@") != 0) {
        pw_properties_set(props, PW_KEY_TARGET_OBJECT, target);
        /* Keep playback pinned to physical target when default sink changes to virtual-in. */
        pw_properties_set(props, PW_KEY_NODE_DONT_RECONNECT, "true");
    }

    ctx->pw = pw;
    ctx->kind = kind;
    ctx->stream = pw_stream_new(pw->core, name, props);
    if (!ctx->stream) {
        snprintf(err, errlen, "pw_stream_new failed for %s", name);
        return -1;
    }
    pw_stream_add_listener(ctx->stream, &ctx->hook, &stream_events, ctx);

    uint8_t pod_buf[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
    struct spa_audio_info_raw info;
    memset(&info, 0, sizeof(info));
    info.format = SPA_AUDIO_FORMAT_S16_LE;
    info.rate = (uint32_t)pw->rate;
    info.channels = (uint32_t)pw->channels;
    if (pw->channels == 1) {
        info.position[0] = SPA_AUDIO_CHANNEL_MONO;
    } else {
        info.position[0] = SPA_AUDIO_CHANNEL_FL;
        info.position[1] = SPA_AUDIO_CHANNEL_FR;
    }
    const struct spa_pod *params[1];
    params[0] = spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &info);
    if (!params[0]) {
        snprintf(err, errlen, "failed to build audio format for %s", name);
        return -1;
    }
    enum pw_stream_flags flags = PW_STREAM_FLAG_MAP_BUFFERS;
    if (!virtual_node) flags |= PW_STREAM_FLAG_AUTOCONNECT;
    if (inactive) flags |= PW_STREAM_FLAG_INACTIVE;
    int res = pw_stream_connect(ctx->stream, direction, PW_ID_ANY, flags, params, 1);
    if (res < 0) {
        snprintf(err, errlen, "pw_stream_connect failed for %s: %s", name, strerror(-res));
        return -1;
    }
    return 0;
}

static void destroy_stream(StreamCtx *ctx) {
    if (ctx->stream) {
        pw_stream_destroy(ctx->stream);
        ctx->stream = NULL;
    }
}

void mesh_pw_set_pcm_callback(void *handle, mesh_pw_pcm_cb cb, void *user) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return;
    pw->pcm_cb = cb;
    pw->pcm_user = user;
}

void mesh_pw_set_log_callback(void *handle, mesh_pw_log_cb cb, void *user) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return;
    pw->log_cb = cb;
    pw->log_user = user;
}

void *mesh_pw_new(int rate, int channels, const char *node_prefix,
                 char *err, size_t errlen) {
    if (rate <= 0 || (channels != 1 && channels != 2)) {
        snprintf(err, errlen, "invalid PipeWire audio format");
        return NULL;
    }
    pw_init(NULL, NULL);
    MeshPw *pw = calloc(1, sizeof(MeshPw));
    if (!pw) {
        snprintf(err, errlen, "out of memory");
        return NULL;
    }
    pw->rate = rate;
    pw->channels = channels;
    if (ring_init(&pw->mon_ring, (size_t)rate * channels) != 0 ||
        ring_init(&pw->bt_ring, (size_t)rate * channels) != 0) {
        snprintf(err, errlen, "ring allocation failed");
        ring_free(&pw->mon_ring);
        ring_free(&pw->bt_ring);
        free(pw);
        return NULL;
    }
    pw->loop = pw_thread_loop_new("mesh-audio-pipewire", NULL);
    if (!pw->loop) {
        snprintf(err, errlen, "pw_thread_loop_new failed");
        goto fail;
    }
    pw_thread_loop_lock(pw->loop);
    pw->context = pw_context_new(pw_thread_loop_get_loop(pw->loop), NULL, 0);
    if (!pw->context) {
        pw_thread_loop_unlock(pw->loop);
        snprintf(err, errlen, "pw_context_new failed");
        goto fail;
    }
    pw->core = pw_context_connect(pw->context, NULL, 0);
    pw_thread_loop_unlock(pw->loop);
    if (!pw->core) {
        snprintf(err, errlen, "pw_context_connect failed");
        goto fail;
    }
    if (pw_thread_loop_start(pw->loop) != 0) {
        snprintf(err, errlen, "pw_thread_loop_start failed");
        goto fail;
    }
    (void)node_prefix;
    return pw;
fail:
    if (pw->loop) pw_thread_loop_destroy(pw->loop);
    if (pw->context) pw_context_destroy(pw->context);
    ring_free(&pw->mon_ring);
    ring_free(&pw->bt_ring);
    free(pw);
    return NULL;
}

int mesh_pw_create_graph(void *handle, const char *node_prefix,
                        const char *bt_target, char *err, size_t errlen) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return -1;
    char in_name[256], in_desc[256], out_name[256], out_desc[256];
    snprintf(in_name, sizeof(in_name), "%s-in", node_prefix);
    snprintf(in_desc, sizeof(in_desc), "MeshAudio Virtual Input");
    snprintf(out_name, sizeof(out_name), "%s-out", node_prefix);
    snprintf(out_desc, sizeof(out_desc), "MeshAudio Virtual Output");
    snprintf(pw->bt_name, sizeof(pw->bt_name), "%s-bt", node_prefix);

    pw_thread_loop_lock(pw->loop);
    int rc = 0;
    if (make_stream(pw, &pw->cap, 0, in_name, in_desc, "Audio/Sink",
                    PW_DIRECTION_INPUT, 1, 0, NULL, err, errlen) != 0) rc = -1;
    if (!rc && make_stream(pw, &pw->mon, 1, out_name, out_desc, "Audio/Source",
                           PW_DIRECTION_OUTPUT, 1, 0, NULL, err, errlen) != 0) rc = -1;
    if (!rc && make_stream(pw, &pw->bt, 2, pw->bt_name, "MeshAudio Playback",
                           "Stream/Output/Audio", PW_DIRECTION_OUTPUT, 0, 1,
                           bt_target, err, errlen) != 0) rc = -1;
    pw_thread_loop_unlock(pw->loop);
    if (rc != 0) {
        pw_thread_loop_lock(pw->loop);
        destroy_stream(&pw->cap);
        destroy_stream(&pw->mon);
        destroy_stream(&pw->bt);
        pw_thread_loop_unlock(pw->loop);
        return -1;
    }
    if (wait_stream_ready(pw->cap.stream, err, errlen) != 0 ||
        wait_stream_ready(pw->mon.stream, err, errlen) != 0) {
        pw_thread_loop_lock(pw->loop);
        destroy_stream(&pw->cap);
        destroy_stream(&pw->mon);
        destroy_stream(&pw->bt);
        pw_thread_loop_unlock(pw->loop);
        return -1;
    }
    logmsg(pw, 2, "pipewire graph created");
    return 0;
}

void mesh_pw_destroy_graph(void *handle) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw || !pw->loop) return;
    pw_thread_loop_lock(pw->loop);
    destroy_stream(&pw->cap);
    destroy_stream(&pw->mon);
    destroy_stream(&pw->bt);
    pw_thread_loop_unlock(pw->loop);
    ring_clear(&pw->mon_ring);
    ring_clear(&pw->bt_ring);
    pw->bt_active = 0;
}

int mesh_pw_set_bt_target(void *handle, const char *target,
                         char *err, size_t errlen) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw || !pw->loop || !pw->core) {
        snprintf(err, errlen, "pipewire backend not initialized");
        return -1;
    }
    if (!pw->bt_name[0]) {
        snprintf(err, errlen, "pipewire playback stream not created");
        return -1;
    }
    pw_thread_loop_lock(pw->loop);
    int was_active = pw->bt_active;
    __atomic_store_n(&pw->bt_ready, 0, __ATOMIC_RELAXED);
    destroy_stream(&pw->bt);
    int rc = make_stream(pw, &pw->bt, 2, pw->bt_name, "MeshAudio Playback",
                         "Stream/Output/Audio", PW_DIRECTION_OUTPUT, 0, 1,
                         target, err, errlen);
    if (rc == 0) {
        if (was_active) pw_stream_set_active(pw->bt.stream, true);
        ring_clear(&pw->bt_ring);
    }
    pw_thread_loop_unlock(pw->loop);
    if (rc == 0) logmsg(pw, 2, "pipewire playback target updated");
    return rc;
}

int mesh_pw_bt_ready(void *handle) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return 0;
    return __atomic_load_n(&pw->bt_ready, __ATOMIC_RELAXED);
}

void mesh_pw_set_bt_active(void *handle, int active) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw || !pw->bt.stream) return;
    pw_thread_loop_lock(pw->loop);
    if (active) {
        ring_clear(&pw->bt_ring);
        pw_stream_set_active(pw->bt.stream, true);
    } else {
        pw_stream_set_active(pw->bt.stream, false);
        ring_clear(&pw->bt_ring);
    }
    pw->bt_active = active ? 1 : 0;
    pw_thread_loop_unlock(pw->loop);
}

int mesh_pw_write_monitor(void *handle, const int16_t *samples, size_t count) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw || !samples) return -1;
    return (int)ring_write(&pw->mon_ring, samples, count);
}

int mesh_pw_write_bt(void *handle, const int16_t *samples, size_t count) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw || !samples) return -1;
    if (!pw->bt_active) return 0;
    return (int)ring_write(&pw->bt_ring, samples, count);
}

void mesh_pw_flush(void *handle) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return;
    ring_clear(&pw->mon_ring);
    ring_clear(&pw->bt_ring);
}

void mesh_pw_destroy(void *handle) {
    MeshPw *pw = (MeshPw *)handle;
    if (!pw) return;
    if (pw->loop) {
        mesh_pw_destroy_graph(pw);
        pw_thread_loop_stop(pw->loop);
        if (pw->core) pw_core_disconnect(pw->core);
        if (pw->context) pw_context_destroy(pw->context);
        pw_thread_loop_destroy(pw->loop);
    }
    ring_free(&pw->mon_ring);
    ring_free(&pw->bt_ring);
    free(pw);
}
