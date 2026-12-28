#include <gtk/gtk.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

typedef struct {
    char *socket_path;
    GtkApplication *app;
    GtkWidget *window;
    GtkWidget *entry_socket;
    GtkWidget *lbl_status;
    GtkWidget *lbl_indicator;
    GtkWidget *btn_start_stop;
    GtkWidget *btn_promote;
    GtkWidget *lbl_notice;
    GtkWidget *lbl_peers;
    GtkWidget *lbl_graph;
    GtkWidget *btn_audio_route;
    GtkWidget *lbl_pair_alert;
    GtkWidget *txt_log;
    GtkWidget *entry_peer_id;
    GtkWidget *check_bt;
    GtkWidget *spin_quality;
    GtkWidget *spin_rssi;
    GtkWidget *entry_endpoint;
    GtkWidget *check_show_unpaired;
    gboolean connected;
    gboolean daemon_up;
    int routing_mode;
    gboolean routing_on;
    char *last_logs;
    char *last_pair_sig;
} AppState;

static AppState state = {0};
static char *g_socket_path = NULL;

typedef enum {
    UI_JOB_REFRESH = 1,
    UI_JOB_COMMAND = 2,
    UI_JOB_QUIT = 3
} UiJobKind;

typedef struct {
    UiJobKind kind;
    char *path;
    char *command;
} UiJob;

typedef struct {
    UiJobKind kind;
    char *path;
    char *command;
    char *status;
    char *peers;
    char *logs;
    char *error;
} UiResult;

static GAsyncQueue *g_ipc_jobs = NULL;
static GThread *g_ipc_thread = NULL;
static gint g_refresh_inflight = 0;
static gint g_stopping = 0;
static void request_refresh(void);
static void enqueue_command(const char *cmd);

static char *default_socket_path(void) {
    const char *env_socket = getenv("EDGE_BT_SOCKET");
    if (env_socket && env_socket[0]) {
        return g_strdup(env_socket);
    }
    const char *dir = getenv("XDG_RUNTIME_DIR");
    const char *base = (dir && dir[0]) ? dir : "/tmp";
    return g_strdup_printf("%s/edge-bt/control.sock", base);
}

static int write_all(int fd, const char *buf, size_t len) {
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, buf + off, len - off);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        off += (size_t)n;
    }
    return 0;
}

static int ipc_command(const char *path, const char *cmd, char **out) {
    *out = NULL;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof(addr.sun_path)) {
        close(fd);
        return -1;
    }
    strcpy(addr.sun_path, path);
    if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    struct timeval tv = {1, 0};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));

    char *line = g_strdup_printf("%s\n", cmd);
    int wr = write_all(fd, line, strlen(line));
    g_free(line);
    if (wr != 0) {
        close(fd);
        return -1;
    }

    GString *resp = g_string_new(NULL);
    char buf[4096];
    while (1) {
        ssize_t n = read(fd, buf, sizeof(buf));
        if (n > 0) {
            g_string_append_len(resp, buf, n);
            if (g_str_has_suffix(resp->str, "\nEND\n")
                || strcmp(resp->str, "END\n") == 0) {
                break;
            }
        } else if (n == 0) {
            break;
        } else {
            if (errno == EINTR) continue;
            break;
        }
    }
    close(fd);
    if (resp->len == 0) {
        g_string_free(resp, TRUE);
        return -1;
    }
    *out = g_string_free(resp, FALSE);
    return 0;
}

static char *response_value(const char *resp, const char *key) {
    if (!resp) return NULL;
    char **lines = g_strsplit(resp, "\n", -1);
    size_t klen = strlen(key);
    char *result = NULL;
    for (int i = 0; lines[i]; i++) {
        if (strncmp(lines[i], key, klen) == 0 && lines[i][klen] == ' ') {
            result = g_strdup(lines[i] + klen + 1);
            break;
        }
    }
    g_strfreev(lines);
    return result;
}

static void set_status_text(const char *text) {
    if (state.lbl_status) {
        gtk_label_set_text(GTK_LABEL(state.lbl_status), text);
    }
}

static void set_notice(const char *text) {
    if (!state.lbl_notice) return;
    gtk_label_set_text(GTK_LABEL(state.lbl_notice), text ? text : "");
    gtk_widget_set_visible(state.lbl_notice, text && text[0]);
}

static void update_indicator(void) {
    if (!state.lbl_indicator) return;
    if (!state.connected) {
        gtk_label_set_markup(GTK_LABEL(state.lbl_indicator),
            "<span foreground=\"#e01b24\">○ Offline</span>");
        return;
    }
    const char *mode = state.routing_mode == 0 ? "AUTO"
        : (state.routing_mode == 1 ? "MANUAL" : "OFF");
    const char *color = state.routing_mode == 2 ? "#f6d32d" : "#2ec27e";
    char *markup = g_strdup_printf(
        "<span foreground=\"#2ec27e\">● Online</span>  ·  "
        "<span foreground=\"%s\">Routing %s</span>", color, mode);
    gtk_label_set_markup(GTK_LABEL(state.lbl_indicator), markup);
    g_free(markup);
}

static char *peer_name(const char *line) {
    const char *marker = " name=";
    const char *start = strstr(line, marker);
    if (!start) return NULL;
    start += strlen(marker);
    return g_strdup(start);
}

static char *peer_field(const char *line, const char *key) {
    char *needle = g_strdup_printf(" %s=", key);
    const char *start = strstr(line, needle);
    if (!start) {
        g_free(needle);
        return NULL;
    }
    start += strlen(needle);
    const char *end = start;
    while (*end && *end != ' ') end++;
    char *value = g_strndup(start, (gsize)(end - start));
    g_free(needle);
    return value;
}

static void update_pair_alert(const char *pending) {
    if (!state.lbl_pair_alert) return;
    if (!pending || !pending[0]) {
        gtk_label_set_text(GTK_LABEL(state.lbl_pair_alert), "");
        gtk_widget_set_visible(state.lbl_pair_alert, FALSE);
        if (state.last_pair_sig) {
            g_clear_pointer(&state.last_pair_sig, g_free);
        }
        return;
    }
    char *text = g_strdup_printf("PAIR REQUEST: %s — enter Peer ID and click Pair up / Accept", pending);
    gtk_label_set_text(GTK_LABEL(state.lbl_pair_alert), text);
    gtk_widget_set_visible(state.lbl_pair_alert, TRUE);
    g_free(text);
    if (!state.last_pair_sig || strcmp(state.last_pair_sig, pending) != 0) {
        g_free(state.last_pair_sig);
        state.last_pair_sig = g_strdup(pending);
        if (state.app) {
            GNotification *notification = g_notification_new("EdgeBT pairing request");
            g_notification_set_body(notification, pending);
            g_application_send_notification(G_APPLICATION(state.app),
                                            "pair-request", notification);
            g_object_unref(notification);
        }
        if (state.window) {
            gtk_window_present(GTK_WINDOW(state.window));
        }
    }
}

static void apply_peers_response(const char *resp) {
    if (!state.lbl_peers) return;
    if (!resp) {
        gtk_label_set_text(GTK_LABEL(state.lbl_peers),
                           "Peers / join requests: unavailable");
        update_pair_alert("");
        return;
    }
    gboolean show_unpaired = state.check_show_unpaired
        && gtk_check_button_get_active(GTK_CHECK_BUTTON(state.check_show_unpaired));
    GString *display = g_string_new("Peers (★ = gateway/leader):\n");
    GString *pending = g_string_new(NULL);
    char **lines = g_strsplit(resp, "\n", -1);
    int shown = 0, hidden = 0;
    for (int i = 0; lines[i]; i++) {
        if (!g_str_has_prefix(lines[i], "PEER ")) continue;
        char *trusted = peer_field(lines[i], "trusted");
        gboolean is_trusted = trusted && strcmp(trusted, "1") == 0;
        g_free(trusted);
        char *join = peer_field(lines[i], "join");
        char *pairing = peer_field(lines[i], "pairing_out");
        gboolean is_request = join && strcmp(join, "1") == 0;
        gboolean is_pairing_out = pairing && strcmp(pairing, "1") == 0;
        if (!is_trusted && !is_request && !is_pairing_out && !show_unpaired) {
            hidden++;
            g_free(join);
            g_free(pairing);
            continue;
        }
        char *id = g_strndup(lines[i] + 5, 12);
        char *cut = strchr(id, ' ');
        if (cut) *cut = '\0';
        char *name = peer_name(lines[i]);
        char *role = peer_field(lines[i], "role");
        char *ip = peer_field(lines[i], "ip");
        char *control = peer_field(lines[i], "control");
        char *audio = peer_field(lines[i], "audio");
        char *latency = peer_field(lines[i], "latency_us");
        char *quality = peer_field(lines[i], "quality");
        if (is_request) {
            if (pending->len > 0) g_string_append(pending, ", ");
            g_string_append_printf(pending, "%s (#%s)",
                                   (name && name[0]) ? name : "?",
                                   id ? id : "?");
        }
        gboolean is_gateway = role && strcmp(role, "GATEWAY") == 0;
        double ms = -1.0;
        if (latency && strcmp(latency, "4294967295") != 0) {
            ms = atof(latency) / 1000.0;
        }
        char latency_buf[32];
        if (ms >= 0.0) {
            snprintf(latency_buf, sizeof(latency_buf), "%.1fms", ms);
        } else {
            strcpy(latency_buf, "-");
        }
        g_string_append_printf(display,
            "%s%s (#%s)  %s:%s/%s  latency=%s  %s  bt=%s%%%s%s\n",
            is_gateway ? "★ " : (is_trusted ? "  " : "? "),
            (name && name[0]) ? name : "?",
            id ? id : "?",
            ip ? ip : "?", control ? control : "?", audio ? audio : "?",
            latency_buf,
            is_trusted ? "paired" : "UNPAIRED",
            quality ? quality : "?",
            is_request ? "  PAIR_REQUEST" : "",
            is_pairing_out ? "  PAIRING..." : "");
        shown++;
        g_free(id);
        g_free(name);
        g_free(role);
        g_free(ip);
        g_free(control);
        g_free(audio);
        g_free(latency);
        g_free(join);
        g_free(pairing);
        g_free(quality);
    }
    g_strfreev(lines);
    if (shown == 0) {
        g_string_append(display, "No peers shown. Press \"Search devices\".");
    }
    if (hidden > 0) {
        g_string_append_printf(display, "Hidden unpaired peers: %d (enable Show unpaired)\n",
                               hidden);
    }
    gtk_label_set_text(GTK_LABEL(state.lbl_peers), display->str);
    update_pair_alert(pending->str);
    g_string_free(pending, TRUE);
    g_string_free(display, TRUE);
}

static void apply_logs_response(const char *resp) {
    if (!resp) return;
    GString *display = g_string_new(NULL);
    char **lines = g_strsplit(resp, "\n", -1);
    for (int i = 0; lines[i]; i++) {
        if (g_str_has_prefix(lines[i], "LOG ")) {
            g_string_append(display, lines[i] + 4);
            g_string_append_c(display, '\n');
        }
    }
    g_strfreev(lines);
    if (g_strcmp0(display->str, state.last_logs ? state.last_logs : "") != 0) {
        g_free(state.last_logs);
        state.last_logs = g_strdup(display->str);
        if (state.txt_log) {
            GtkTextBuffer *buffer = gtk_text_view_get_buffer(
                GTK_TEXT_VIEW(state.txt_log));
            gtk_text_buffer_set_text(buffer, display->str, -1);
            GtkTextIter end_iter;
            gtk_text_buffer_get_end_iter(buffer, &end_iter);
            gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(state.txt_log),
                                         &end_iter, 0.0, FALSE, 0.0, 0.0);
        }
    }
    g_string_free(display, TRUE);
}

static char *peer_name_or_id(const char *line, const char *id) {
    char *name = peer_name(line);
    if (name && name[0]) return name;
    g_free(name);
    return g_strdup_printf("#%s", id ? id : "?");
}

static void apply_audio_graph(const char *status_resp, const char *peers_resp) {
    if (!state.lbl_graph) return;
    char *mode_str = response_value(status_resp, "AUDIO_MODE");
    char *routing = response_value(status_resp, "AUDIO_ROUTING");
    int mode = 0;
    if (mode_str && g_ascii_strcasecmp(mode_str, "MANUAL") == 0) mode = 1;
    else if (mode_str && g_ascii_strcasecmp(mode_str, "OFF") == 0) mode = 2;
    else if (!mode_str && routing && strcmp(routing, "0") == 0) mode = 2;
    g_free(mode_str);
    g_free(routing);
    gboolean on = mode != 2;
    state.routing_mode = mode;
    state.routing_on = on;
    update_indicator();
    if (state.btn_audio_route) {
        const char *label = mode == 0 ? "Audio routing: AUTO"
            : (mode == 1 ? "Audio routing: MANUAL" : "Audio routing: OFF");
        gtk_button_set_label(GTK_BUTTON(state.btn_audio_route), label);
    }
    char *local_id = response_value(status_resp, "DEVICE_ID");
    char *local_role = response_value(status_resp, "ROLE");
    char *local_name = response_value(status_resp, "HOSTNAME");
    char *gateway = response_value(status_resp, "GATEWAY");
    if (!local_id) local_id = g_strdup("?");
    if (!gateway) gateway = g_strdup("0");
    if (!local_role) local_role = g_strdup("?");
    if (!local_name || !local_name[0]) {
        g_free(local_name);
        local_name = g_strdup_printf("#%s", local_id);
    }

    GString *g = g_string_new(NULL);
    const char *mode_name = state.routing_mode == 0 ? "AUTO"
        : (state.routing_mode == 1 ? "MANUAL" : "OFF");
    if (!on) {
        g_string_append(g, "Audio routing: OFF");
    } else if (strcmp(gateway, "0") == 0) {
        g_string_append_printf(g, "Audio routing: %s (no gateway)", mode_name);
    } else {
        gboolean local_is_gateway = strcmp(local_role, "GATEWAY") == 0
            && strcmp(local_id, gateway) == 0;
        char *gateway_name = NULL;
        if (local_is_gateway) {
            gateway_name = g_strdup(local_name);
        } else if (peers_resp) {
            char **lines = g_strsplit(peers_resp, "\n", -1);
            for (int i = 0; lines[i]; i++) {
                if (!g_str_has_prefix(lines[i], "PEER ")) continue;
                char *id = g_strndup(lines[i] + 5, 12);
                char *cut = strchr(id, ' ');
                if (cut) *cut = '\0';
                if (strcmp(id, gateway) == 0) {
                    gateway_name = peer_name_or_id(lines[i], id);
                }
                g_free(id);
                if (gateway_name) break;
            }
            g_strfreev(lines);
        }
        if (!gateway_name) gateway_name = g_strdup_printf("#%s", gateway);
        if (!local_is_gateway) {
            g_string_append_printf(g, "%s --> %s", local_name, gateway_name);
        }
        if (peers_resp) {
            char **lines = g_strsplit(peers_resp, "\n", -1);
            for (int i = 0; lines[i]; i++) {
                if (!g_str_has_prefix(lines[i], "PEER ")) continue;
                char *id = g_strndup(lines[i] + 5, 12);
                char *cut = strchr(id, ' ');
                if (cut) *cut = '\0';
                char *trusted = peer_field(lines[i], "trusted");
                gboolean is_trusted = trusted && strcmp(trusted, "1") == 0;
                g_free(trusted);
                if (is_trusted && strcmp(id, local_id) != 0
                    && strcmp(id, gateway) != 0) {
                    char *name = peer_name_or_id(lines[i], id);
                    if (g->len > 0) g_string_append_c(g, '\n');
                    g_string_append_printf(g, "%s --> %s", name, gateway_name);
                    g_free(name);
                }
                g_free(id);
            }
            g_strfreev(lines);
        }
        if (local_is_gateway && g->len == 0) {
            g_string_append_printf(g, "%s (gateway, no peers)", local_name);
        }
        g_free(gateway_name);
    }
    gtk_label_set_text(GTK_LABEL(state.lbl_graph), g->str);
    g_string_free(g, TRUE);
    g_free(local_id);
    g_free(local_role);
    g_free(local_name);
    g_free(gateway);
}

static void apply_status_bundle(const char *path, const char *resp,
                                const char *peers_resp, const char *logs_resp) {
    if (!state.entry_socket) return;
    if (!resp) {
        state.connected = FALSE;
        state.daemon_up = FALSE;
        update_indicator();
        if (state.btn_start_stop) {
            gtk_button_set_label(GTK_BUTTON(state.btn_start_stop), "Start");
        }
        char *msg = g_strdup_printf("Daemon: disconnected · Socket: %s", path);
        set_status_text(msg);
        g_free(msg);
        apply_peers_response(NULL);
        if (state.lbl_graph) gtk_label_set_text(GTK_LABEL(state.lbl_graph),
                                                 "Disconnected");
        update_pair_alert("");
        return;
    }
    char *st = response_value(resp, "STATE");
    char *role = response_value(resp, "ROLE");
    char *epoch = response_value(resp, "EPOCH");
    char *gw = response_value(resp, "GATEWAY");
    char *peers = response_value(resp, "PEERS");
    char *trusted = response_value(resp, "TRUSTED");
    char *btc = response_value(resp, "BT_CONNECTED");
    char *btq = response_value(resp, "BT_QUALITY");
    char *eligible = response_value(resp, "ELIGIBLE");
    char *logf = response_value(resp, "LOG_FILE");
    char *ipc = response_value(resp, "IPC_SOCKET");
    char *device_id = response_value(resp, "DEVICE_ID");
    char *host_name = response_value(resp, "HOSTNAME");
    char *control_port = response_value(resp, "CONTROL_PORT");
    char *audio_port = response_value(resp, "AUDIO_PORT");
    char *local_ip = response_value(resp, "LOCAL_IP");
    state.connected = TRUE;
    state.daemon_up = st && strcmp(st, "DOWN") != 0 && strcmp(st, "FAILED") != 0;
    if (state.btn_start_stop) {
        gtk_button_set_label(GTK_BUTTON(state.btn_start_stop),
                             state.daemon_up ? "Stop" : "Start");
    }
    gboolean can_promote = eligible && strcmp(eligible, "1") == 0;
    if (state.btn_promote) {
        gtk_widget_set_sensitive(state.btn_promote, can_promote);
        if (can_promote) {
            gtk_widget_set_tooltip_text(state.btn_promote,
                "Promote this device to gateway (TAKE_LEADER)");
        } else {
            gtk_widget_set_tooltip_text(state.btn_promote,
                "Cannot promote: daemon must be active (not DOWN/FAILED/DRAINING)");
        }
    }
    if (!can_promote) {
        set_notice("Promote unavailable: daemon is not active");
    } else {
        set_notice("");
    }
    char *msg = g_strdup_printf(
        "ID %s (%s) · %s:%s/%s · %s/%s E%s · GW %s · BT %s %s%% · Peers %s (trusted %s)",
        device_id ? device_id : "?",
        host_name ? host_name : "?",
        local_ip ? local_ip : "?",
        control_port ? control_port : "?",
        audio_port ? audio_port : "?",
        st ? st : "?", role ? role : "?", epoch ? epoch : "?",
        gw ? gw : "?",
        (btc && strcmp(btc, "1") == 0) ? "on" : "off",
        btq ? btq : "?",
        peers ? peers : "0", trusted ? trusted : "?");
    if (state.lbl_status) {
        char *tip = g_strdup_printf("Device log: %s\nIPC socket: %s",
                                    logf ? logf : "?",
                                    ipc ? ipc : (path ? path : "?"));
        gtk_widget_set_tooltip_text(state.lbl_status, tip);
        g_free(tip);
    }
    set_status_text(msg);
    g_free(msg);
    g_free(device_id);
    g_free(host_name);
    g_free(control_port);
    g_free(audio_port);
    g_free(local_ip);
    g_free(st);
    g_free(role);
    g_free(epoch);
    g_free(gw);
    g_free(peers);
    g_free(trusted);
    g_free(btc);
    g_free(btq);
    g_free(eligible);
    g_free(logf);
    g_free(ipc);
    apply_peers_response(peers_resp);
    apply_audio_graph(resp, peers_resp);
    apply_logs_response(logs_resp);
}

static void ui_job_free(UiJob *job) {
    if (!job) return;
    g_free(job->path);
    g_free(job->command);
    g_free(job);
}

static void ui_result_free(UiResult *res) {
    if (!res) return;
    g_free(res->path);
    g_free(res->command);
    g_free(res->status);
    g_free(res->peers);
    g_free(res->logs);
    g_free(res->error);
    g_free(res);
}

static gboolean ui_result_apply(gpointer data) {
    UiResult *res = data;
    if (!res) return G_SOURCE_REMOVE;
    if (g_atomic_int_get(&g_stopping)) {
        ui_result_free(res);
        return G_SOURCE_REMOVE;
    }
    if (res->kind == UI_JOB_REFRESH) {
        g_atomic_int_set(&g_refresh_inflight, 0);
        if (res->error) {
            state.connected = FALSE;
            state.daemon_up = FALSE;
            update_indicator();
            if (state.btn_start_stop) {
                gtk_button_set_label(GTK_BUTTON(state.btn_start_stop), "Start");
            }
            if (state.btn_promote) gtk_widget_set_sensitive(state.btn_promote, FALSE);
            set_notice("");
            char *msg = g_strdup_printf("Daemon: disconnected · Socket: %s",
                                        res->path ? res->path : "?");
            set_status_text(msg);
            g_free(msg);
            if (state.lbl_peers) {
                gtk_label_set_text(GTK_LABEL(state.lbl_peers),
                                   "Peers: daemon disconnected");
            }
            if (state.lbl_graph) {
                gtk_label_set_text(GTK_LABEL(state.lbl_graph), "Disconnected");
            }
            update_pair_alert("");
            if (state.txt_log) {
                GtkTextBuffer *buffer = gtk_text_view_get_buffer(
                    GTK_TEXT_VIEW(state.txt_log));
                gtk_text_buffer_set_text(buffer, "", 0);
            }
            g_clear_pointer(&state.last_logs, g_free);
        } else {
            apply_status_bundle(res->path, res->status, res->peers, res->logs);
        }
    } else if (res->kind == UI_JOB_COMMAND) {
        if (res->error) {
            char *msg = g_strdup_printf("Command failed: daemon not reachable at %s",
                                        res->path ? res->path : "?");
            set_status_text(msg);
            g_free(msg);
            set_notice(msg);
        } else if (res->status && g_str_has_prefix(res->status, "ERR")) {
            set_status_text(res->status);
            set_notice(res->status);
        } else {
            set_notice("");
        }
        request_refresh();
    }
    ui_result_free(res);
    return G_SOURCE_REMOVE;
}

static gpointer ipc_worker_main(gpointer user_data) {
    (void)user_data;
    while (TRUE) {
        UiJob *job = g_async_queue_pop(g_ipc_jobs);
        if (!job || job->kind == UI_JOB_QUIT) {
            ui_job_free(job);
            break;
        }
        UiResult *res = g_new0(UiResult, 1);
        res->kind = job->kind;
        res->path = g_strdup(job->path ? job->path : "");
        res->command = job->command ? g_strdup(job->command) : NULL;
        if (job->kind == UI_JOB_REFRESH) {
            if (ipc_command(job->path, "STATUS", &res->status) != 0) {
                res->error = g_strdup("daemon not reachable");
            } else {
                if (ipc_command(job->path, "PEERS", &res->peers) != 0) {
                    res->peers = NULL;
                }
                if (ipc_command(job->path, "LOGS 200", &res->logs) != 0) {
                    res->logs = NULL;
                }
            }
        } else {
            if (ipc_command(job->path, job->command, &res->status) != 0) {
                res->error = g_strdup("daemon not reachable");
            }
        }
        ui_job_free(job);
        if (g_atomic_int_get(&g_stopping)) {
            ui_result_free(res);
            break;
        }
        g_idle_add(ui_result_apply, res);
    }
    return NULL;
}

static void request_refresh(void) {
    if (!g_ipc_jobs || g_atomic_int_get(&g_stopping) || !state.entry_socket) return;
    if (!g_atomic_int_compare_and_exchange(&g_refresh_inflight, 0, 1)) return;
    const char *path = gtk_editable_get_text(GTK_EDITABLE(state.entry_socket));
    UiJob *job = g_new0(UiJob, 1);
    job->kind = UI_JOB_REFRESH;
    job->path = g_strdup(path ? path : "");
    g_async_queue_push(g_ipc_jobs, job);
}

static void enqueue_command(const char *cmd) {
    if (!g_ipc_jobs || g_atomic_int_get(&g_stopping) || !state.entry_socket) return;
    const char *path = gtk_editable_get_text(GTK_EDITABLE(state.entry_socket));
    UiJob *job = g_new0(UiJob, 1);
    job->kind = UI_JOB_COMMAND;
    job->path = g_strdup(path ? path : "");
    job->command = g_strdup(cmd);
    g_async_queue_push(g_ipc_jobs, job);
}

static void run_command(const char *cmd) {
    enqueue_command(cmd);
}

static gboolean poll_cb(gpointer user_data) {
    (void)user_data;
    request_refresh();
    return G_SOURCE_CONTINUE;
}

static void on_start_stop_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    run_command(state.daemon_up ? "DOWN" : "UP");
}

static void on_shutdown_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    run_command("SHUTDOWN");
}

static void on_search_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    run_command("DISCOVER");
}

static void on_take_leader_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    run_command("TAKE_LEADER");
}

static void on_toggle_audio_routing_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    enqueue_command("AUDIO_ROUTE TOGGLE");
}

static int entry_int(GtkWidget *entry, int def) {
    const char *text = gtk_editable_get_text(GTK_EDITABLE(entry));
    if (!text || !text[0]) return def;
    char *end = NULL;
    long v = strtol(text, &end, 10);
    if (end == text) return def;
    return (int)v;
}

static void on_accept_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    int id = entry_int(state.entry_peer_id, 0);
    if (id <= 0) {
        set_status_text("Enter a non-zero peer device ID first");
        return;
    }
    char *cmd = g_strdup_printf("ACCEPT %d", id);
    run_command(cmd);
    g_free(cmd);
}

static void on_reject_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    int id = entry_int(state.entry_peer_id, 0);
    if (id <= 0) {
        set_status_text("Enter a non-zero peer device ID first");
        return;
    }
    char *cmd = g_strdup_printf("REJECT %d", id);
    run_command(cmd);
    g_free(cmd);
}

static void on_unpair_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    int id = entry_int(state.entry_peer_id, 0);
    if (id <= 0) {
        set_status_text("Enter a non-zero peer device ID first");
        return;
    }
    char *cmd = g_strdup_printf("UNPAIR %d", id);
    run_command(cmd);
    g_free(cmd);
}

static void on_show_unpaired_toggled(GtkCheckButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    request_refresh();
}

static void on_clear_logs_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    enqueue_command("CLEAR_LOGS");
}

static void on_set_bt_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    int connected = gtk_check_button_get_active(
        GTK_CHECK_BUTTON(state.check_bt)) ? 1 : 0;
    int quality = (int)gtk_spin_button_get_value(
        GTK_SPIN_BUTTON(state.spin_quality));
    int rssi = (int)gtk_spin_button_get_value(
        GTK_SPIN_BUTTON(state.spin_rssi));
    const char *mac = gtk_editable_get_text(GTK_EDITABLE(state.entry_endpoint));
    char *cmd;
    if (mac && mac[0]) {
        cmd = g_strdup_printf("SET_BT %d %d %d %s", connected, quality, rssi, mac);
    } else {
        cmd = g_strdup_printf("SET_BT %d %d %d", connected, quality, rssi);
    }
    run_command(cmd);
    g_free(cmd);
}

static void on_endpoint_clicked(GtkButton *button, gpointer user_data) {
    (void)button;
    (void)user_data;
    const char *mac = gtk_editable_get_text(GTK_EDITABLE(state.entry_endpoint));
    if (!mac || !mac[0]) {
        set_status_text("Endpoint MAC required for change endpoint");
        return;
    }
    char *cmd = g_strdup_printf("SET_ENDPOINT %s", mac);
    run_command(cmd);
    g_free(cmd);
}

static GtkWidget *make_entry(const char *text, int width_chars) {
    GtkWidget *entry = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    gtk_editable_set_width_chars(GTK_EDITABLE(entry), width_chars);
    return entry;
}

static GtkWidget *make_scrolled(GtkWidget *child) {
    GtkWidget *scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll),
                                   GTK_POLICY_AUTOMATIC, GTK_POLICY_AUTOMATIC);
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_widget_set_hexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), child);
    return scroll;
}

static void on_activate(GtkApplication *app, gpointer user_data) {
    (void)user_data;
    state.app = app;
    GtkWidget *window = gtk_application_window_new(app);
    gtk_window_set_title(GTK_WINDOW(window), "EdgeBT Control");
    gtk_window_set_default_size(GTK_WINDOW(window), 520, 680);
    state.window = window;

    GtkWidget *root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_widget_set_margin_top(root, 10);
    gtk_widget_set_margin_bottom(root, 10);
    gtk_widget_set_margin_start(root, 10);
    gtk_widget_set_margin_end(root, 10);
    gtk_window_set_child(GTK_WINDOW(window), root);

    /* Top actions: Start, Promote */
    GtkWidget *top_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(root), top_row);
    state.btn_start_stop = gtk_button_new_with_label("Start");
    state.btn_promote = gtk_button_new_with_label("Promote");
    gtk_widget_set_tooltip_text(state.btn_promote,
        "Promote this device: sets MANUAL routing and claims gateway (TAKE_LEADER)");
    gtk_widget_set_sensitive(state.btn_promote, FALSE);
    g_signal_connect(state.btn_start_stop, "clicked",
                     G_CALLBACK(on_start_stop_clicked), NULL);
    g_signal_connect(state.btn_promote, "clicked",
                     G_CALLBACK(on_take_leader_clicked), NULL);
    state.btn_audio_route = gtk_button_new_with_label("Audio routing: AUTO");
    gtk_widget_set_tooltip_text(state.btn_audio_route,
        "AUTO: score-based gateway selection\nMANUAL: only promotion changes gateway\nOFF: disconnected from audio routing");
    g_signal_connect(state.btn_audio_route, "clicked",
                     G_CALLBACK(on_toggle_audio_routing_clicked), NULL);
    gtk_box_append(GTK_BOX(top_row), state.btn_start_stop);
    gtk_box_append(GTK_BOX(top_row), state.btn_promote);
    GtkWidget *top_spacer = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_hexpand(top_spacer, TRUE);
    gtk_box_append(GTK_BOX(top_row), top_spacer);
    gtk_box_append(GTK_BOX(top_row), state.btn_audio_route);

    state.lbl_notice = gtk_label_new("");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_notice), 0.0f);
    gtk_label_set_wrap(GTK_LABEL(state.lbl_notice), TRUE);
    gtk_widget_add_css_class(state.lbl_notice, "error");
    gtk_widget_set_visible(state.lbl_notice, FALSE);
    gtk_box_append(GTK_BOX(root), state.lbl_notice);

    /* Peers section */
    GtkWidget *peers_frame = gtk_frame_new("Peers");
    gtk_box_append(GTK_BOX(root), peers_frame);
    GtkWidget *peers_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
    gtk_widget_set_margin_top(peers_box, 6);
    gtk_widget_set_margin_bottom(peers_box, 6);
    gtk_widget_set_margin_start(peers_box, 6);
    gtk_widget_set_margin_end(peers_box, 6);
    gtk_frame_set_child(GTK_FRAME(peers_frame), peers_box);

    GtkWidget *peers_tools = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(peers_box), peers_tools);
    state.check_show_unpaired = gtk_check_button_new_with_label("Show unpaired");
    gtk_check_button_set_active(GTK_CHECK_BUTTON(state.check_show_unpaired), FALSE);
    g_signal_connect(state.check_show_unpaired, "toggled",
                     G_CALLBACK(on_show_unpaired_toggled), NULL);
    gtk_box_append(GTK_BOX(peers_tools), state.check_show_unpaired);
    GtkWidget *btn_search = gtk_button_new_with_label("Search");
    g_signal_connect(btn_search, "clicked", G_CALLBACK(on_search_clicked), NULL);
    gtk_box_append(GTK_BOX(peers_tools), btn_search);

    state.lbl_pair_alert = gtk_label_new("");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_pair_alert), 0.0f);
    gtk_label_set_wrap(GTK_LABEL(state.lbl_pair_alert), TRUE);
    gtk_widget_add_css_class(state.lbl_pair_alert, "error");
    gtk_widget_set_visible(state.lbl_pair_alert, FALSE);
    gtk_box_append(GTK_BOX(peers_box), state.lbl_pair_alert);

    state.lbl_peers = gtk_label_new("No peers discovered");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_peers), 0.0f);
    gtk_label_set_yalign(GTK_LABEL(state.lbl_peers), 0.0f);
    gtk_label_set_selectable(GTK_LABEL(state.lbl_peers), TRUE);
    gtk_label_set_wrap(GTK_LABEL(state.lbl_peers), TRUE);
    gtk_label_set_wrap_mode(GTK_LABEL(state.lbl_peers), PANGO_WRAP_WORD_CHAR);
    gtk_widget_set_hexpand(state.lbl_peers, TRUE);
    GtkWidget *peers_scroll = make_scrolled(state.lbl_peers);
    gtk_widget_set_size_request(peers_scroll, -1, 130);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(peers_scroll),
                                   GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_box_append(GTK_BOX(peers_box), peers_scroll);

    GtkWidget *peer_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(peers_box), peer_row);
    gtk_box_append(GTK_BOX(peer_row), gtk_label_new("Peer ID"));
    state.entry_peer_id = make_entry("", 8);
    gtk_box_append(GTK_BOX(peer_row), state.entry_peer_id);
    GtkWidget *btn_accept = gtk_button_new_with_label("Pair up / Accept");
    GtkWidget *btn_reject = gtk_button_new_with_label("Reject");
    GtkWidget *btn_unpair = gtk_button_new_with_label("Unpair");
    g_signal_connect(btn_accept, "clicked", G_CALLBACK(on_accept_clicked), NULL);
    g_signal_connect(btn_reject, "clicked", G_CALLBACK(on_reject_clicked), NULL);
    g_signal_connect(btn_unpair, "clicked", G_CALLBACK(on_unpair_clicked), NULL);
    gtk_box_append(GTK_BOX(peer_row), btn_accept);
    gtk_box_append(GTK_BOX(peer_row), btn_reject);
    gtk_box_append(GTK_BOX(peer_row), btn_unpair);

    /* Advanced controls kept collapsed to match compact layout. */
    GtkWidget *advanced = gtk_expander_new("Advanced / BT / IPC");
    gtk_expander_set_expanded(GTK_EXPANDER(advanced), FALSE);
    gtk_box_append(GTK_BOX(peers_box), advanced);
    GtkWidget *advanced_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
    gtk_expander_set_child(GTK_EXPANDER(advanced), advanced_box);

    GtkWidget *socket_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(advanced_box), socket_row);
    gtk_box_append(GTK_BOX(socket_row), gtk_label_new("IPC socket"));
    state.socket_path = g_socket_path ? g_strdup(g_socket_path)
                                      : default_socket_path();
    state.entry_socket = make_entry(state.socket_path, 36);
    gtk_widget_set_hexpand(state.entry_socket, TRUE);
    gtk_box_append(GTK_BOX(socket_row), state.entry_socket);

    GtkWidget *bt_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(advanced_box), bt_row);
    state.check_bt = gtk_check_button_new_with_label("BT connected");
    gtk_check_button_set_active(GTK_CHECK_BUTTON(state.check_bt), TRUE);
    gtk_box_append(GTK_BOX(bt_row), state.check_bt);
    gtk_box_append(GTK_BOX(bt_row), gtk_label_new("quality"));
    state.spin_quality = gtk_spin_button_new_with_range(0, 100, 1);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(state.spin_quality), 100);
    gtk_box_append(GTK_BOX(bt_row), state.spin_quality);
    gtk_box_append(GTK_BOX(bt_row), gtk_label_new("rssi"));
    state.spin_rssi = gtk_spin_button_new_with_range(-120, 0, 1);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(state.spin_rssi), -50);
    gtk_box_append(GTK_BOX(bt_row), state.spin_rssi);
    gtk_box_append(GTK_BOX(bt_row), gtk_label_new("endpoint"));
    state.entry_endpoint = make_entry("AA:BB:CC:DD:EE:01", 18);
    gtk_box_append(GTK_BOX(bt_row), state.entry_endpoint);
    GtkWidget *btn_bt = gtk_button_new_with_label("Set BT link");
    g_signal_connect(btn_bt, "clicked", G_CALLBACK(on_set_bt_clicked), NULL);
    gtk_box_append(GTK_BOX(bt_row), btn_bt);
    GtkWidget *btn_ep = gtk_button_new_with_label("Change endpoint");
    g_signal_connect(btn_ep, "clicked", G_CALLBACK(on_endpoint_clicked), NULL);
    gtk_box_append(GTK_BOX(bt_row), btn_ep);

    GtkWidget *shutdown_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(advanced_box), shutdown_row);
    GtkWidget *btn_shutdown = gtk_button_new_with_label("Shutdown daemon");
    g_signal_connect(btn_shutdown, "clicked",
                     G_CALLBACK(on_shutdown_clicked), NULL);
    gtk_box_append(GTK_BOX(shutdown_row), btn_shutdown);

    /* Tabs area: Graph | Log */
    GtkWidget *notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(notebook, TRUE);
    gtk_box_append(GTK_BOX(root), notebook);

    state.lbl_graph = gtk_label_new("Audio routing: unknown");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_graph), 0.0f);
    gtk_label_set_yalign(GTK_LABEL(state.lbl_graph), 0.0f);
    gtk_label_set_selectable(GTK_LABEL(state.lbl_graph), TRUE);
    gtk_label_set_wrap(GTK_LABEL(state.lbl_graph), TRUE);
    gtk_widget_set_hexpand(state.lbl_graph, TRUE);
    gtk_widget_set_vexpand(state.lbl_graph, TRUE);
    gtk_widget_add_css_class(state.lbl_graph, "monospace");
    GtkWidget *graph_scroll = make_scrolled(state.lbl_graph);
    gtk_widget_set_margin_top(state.lbl_graph, 8);
    gtk_widget_set_margin_start(state.lbl_graph, 8);
    gtk_widget_set_margin_end(state.lbl_graph, 8);
    gtk_notebook_append_page(GTK_NOTEBOOK(notebook), graph_scroll,
                             gtk_label_new("Graph"));

    GtkWidget *log_page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
    gtk_widget_set_margin_top(log_page, 4);
    gtk_widget_set_margin_start(log_page, 4);
    gtk_widget_set_margin_end(log_page, 4);
    gtk_widget_set_margin_bottom(log_page, 4);
    GtkWidget *log_actions = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_box_append(GTK_BOX(log_page), log_actions);
    GtkWidget *btn_clear_logs = gtk_button_new_with_label("Clear logs");
    g_signal_connect(btn_clear_logs, "clicked",
                     G_CALLBACK(on_clear_logs_clicked), NULL);
    gtk_box_append(GTK_BOX(log_actions), btn_clear_logs);

    state.txt_log = gtk_text_view_new();
    gtk_text_view_set_editable(GTK_TEXT_VIEW(state.txt_log), FALSE);
    gtk_text_view_set_monospace(GTK_TEXT_VIEW(state.txt_log), TRUE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(state.txt_log),
                                GTK_WRAP_WORD_CHAR);
    GtkWidget *log_scroll = make_scrolled(state.txt_log);
    gtk_box_append(GTK_BOX(log_page), log_scroll);
    gtk_notebook_append_page(GTK_NOTEBOOK(notebook), log_page,
                             gtk_label_new("Log"));

    /* Bottom status bar + indicator */
    GtkWidget *status_row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(root), status_row);
    state.lbl_status = gtk_label_new("Daemon: disconnected");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_status), 0.0f);
    gtk_label_set_selectable(GTK_LABEL(state.lbl_status), TRUE);
    gtk_label_set_ellipsize(GTK_LABEL(state.lbl_status), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(state.lbl_status, TRUE);
    gtk_box_append(GTK_BOX(status_row), state.lbl_status);
    state.lbl_indicator = gtk_label_new("");
    gtk_label_set_xalign(GTK_LABEL(state.lbl_indicator), 1.0f);
    gtk_box_append(GTK_BOX(status_row), state.lbl_indicator);
    update_indicator();

    if (!g_ipc_jobs) {
        g_ipc_jobs = g_async_queue_new();
        g_ipc_thread = g_thread_new("edge-bt-ui-ipc", ipc_worker_main, NULL);
    }
    g_timeout_add(500, poll_cb, NULL);
    request_refresh();
    gtk_window_present(GTK_WINDOW(window));
}

int main(int argc, char **argv) {
    char **new_argv = g_new0(char *, (gsize)argc + 1);
    int new_argc = 0;
    new_argv[new_argc++] = argv[0];
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--socket") == 0) {
            if (i + 1 >= argc) {
                fprintf(stderr, "error: --socket requires a path\n");
                return 2;
            }
            g_free(g_socket_path);
            g_socket_path = g_strdup(argv[++i]);
            continue;
        }
        new_argv[new_argc++] = argv[i];
    }
    GtkApplication *app = gtk_application_new("com.edgebt.Ui",
                                              G_APPLICATION_NON_UNIQUE);
    g_signal_connect(app, "activate", G_CALLBACK(on_activate), NULL);
    int status = g_application_run(G_APPLICATION(app), new_argc, new_argv);
    g_atomic_int_set(&g_stopping, 1);
    if (g_ipc_jobs) {
        UiJob *quit = g_new0(UiJob, 1);
        quit->kind = UI_JOB_QUIT;
        g_async_queue_push(g_ipc_jobs, quit);
        if (g_ipc_thread) {
            g_thread_join(g_ipc_thread);
            g_ipc_thread = NULL;
        }
        g_async_queue_unref(g_ipc_jobs);
        g_ipc_jobs = NULL;
    }
    g_object_unref(app);
    g_free(new_argv);
    g_free(g_socket_path);
    g_free(state.socket_path);
    g_free(state.last_logs);
    g_free(state.last_pair_sig);
    return status;
}
