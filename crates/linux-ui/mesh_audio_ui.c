#include <gtk/gtk.h>
#include <webkit/webkit.h>
#include <jsc/jsc.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

#include "ui_html.h"

typedef struct {
    gboolean refresh;
    char *path;
    char *command;
} UiJob;

typedef struct {
    gboolean refresh;
    char *path;
    char *status;
    char *peers;
    char *logs;
    char *response;
    gboolean ok;
} UiResult;

static WebKitWebView *g_webview = NULL;
static GAsyncQueue *g_jobs = NULL;
static GThread *g_worker = NULL;
static gint g_refresh_inflight = 0;
static gint g_stopping = 0;
static char *g_socket_path = NULL;

static char *default_socket_path(void) {
    const char *env_socket = getenv("MESH_AUDIO_SOCKET");
    if (env_socket && env_socket[0]) return g_strdup(env_socket);
    const char *dir = getenv("XDG_RUNTIME_DIR");
    const char *base = (dir && dir[0]) ? dir : "/tmp";
    return g_strdup_printf("%s/mesh-audio/control.sock", base);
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
    struct timeval tv = {5, 0};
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
            if (g_str_has_suffix(resp->str, "\nEND\n") || strcmp(resp->str, "END\n") == 0) break;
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
    if (g_str_has_suffix(resp->str, "\nEND\n")) {
        g_string_truncate(resp, resp->len - 5);
    } else if (strcmp(resp->str, "END\n") == 0) {
        g_string_truncate(resp, 0);
    }
    *out = g_string_free(resp, FALSE);
    return 0;
}

static void job_free(UiJob *job) {
    if (!job) return;
    g_free(job->path);
    g_free(job->command);
    g_free(job);
}

static void result_free(UiResult *res) {
    if (!res) return;
    g_free(res->path);
    g_free(res->status);
    g_free(res->peers);
    g_free(res->logs);
    g_free(res->response);
    g_free(res);
}

static void js_quote(GString *out, const char *s) {
    g_string_append_c(out, '"');
    if (s) {
        for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
            switch (*p) {
                case '"': g_string_append(out, "\\\""); break;
                case '\\': g_string_append(out, "\\\\"); break;
                case '\n': g_string_append(out, "\\n"); break;
                case '\r': g_string_append(out, "\\r"); break;
                case '\t': g_string_append(out, "\\t"); break;
                default:
                    if (*p < 0x20) g_string_append_printf(out, "\\u%04x", *p);
                    else g_string_append_c(out, (char)*p);
            }
        }
    }
    g_string_append_c(out, '"');
}

static gboolean ui_result_apply(gpointer data) {
    UiResult *res = data;
    if (!res) return G_SOURCE_REMOVE;
    if (g_atomic_int_get(&g_stopping) || !g_webview) {
        result_free(res);
        return G_SOURCE_REMOVE;
    }
    if (res->refresh) {
        g_atomic_int_set(&g_refresh_inflight, 0);
        GString *js = g_string_new("window.edgebtApply(");
        js_quote(js, res->status ? res->status : "");
        g_string_append_c(js, ',');
        js_quote(js, res->peers ? res->peers : "");
        g_string_append_c(js, ',');
        js_quote(js, res->logs ? res->logs : "");
        g_string_append(js, ");");
        webkit_web_view_evaluate_javascript(g_webview, js->str, -1, NULL, NULL, NULL, NULL, NULL);
        g_string_free(js, TRUE);
    } else {
        GString *js = g_string_new("window.edgebtCommandResult(");
        g_string_append(js, res->ok ? "true," : "false,");
        js_quote(js, res->response ? res->response : "");
        g_string_append(js, ");");
        webkit_web_view_evaluate_javascript(g_webview, js->str, -1, NULL, NULL, NULL, NULL, NULL);
        g_string_free(js, TRUE);
    }
    result_free(res);
    return G_SOURCE_REMOVE;
}

static gpointer ipc_worker_main(gpointer user_data) {
    (void)user_data;
    while (TRUE) {
        UiJob *job = g_async_queue_pop(g_jobs);
        if (!job) continue;
        if (!job->refresh && !job->command) {
            job_free(job);
            break;
        }
        UiResult *res = g_new0(UiResult, 1);
        res->refresh = job->refresh;
        res->path = g_strdup(job->path ? job->path : "");
        res->ok = TRUE;
        if (job->refresh) {
            if (ipc_command(job->path, "STATUS", &res->status) != 0) {
                g_clear_pointer(&res->status, g_free);
            } else {
                char *peers = NULL, *logs = NULL;
                if (ipc_command(job->path, "PEERS", &peers) != 0) g_clear_pointer(&peers, g_free);
                if (ipc_command(job->path, "LOGS 200", &logs) != 0) g_clear_pointer(&logs, g_free);
                res->peers = peers;
                res->logs = logs;
            }
        } else if (g_strcmp0(job->command, "START_DAEMON") == 0) {
            gchar *out_arg = NULL;
            gchar *err_arg = NULL;
            gint wait_status = 0;
            GError *err = NULL;
            gboolean ok = g_spawn_command_line_sync(
                "systemctl --user start mesh-audio.service",
                &out_arg, &err_arg, &wait_status, &err);
            if (ok && !g_spawn_check_wait_status(wait_status, &err)) ok = FALSE;
            if (!ok) {
                res->ok = FALSE;
                if (err_arg) g_strstrip(err_arg);
                const char *detail = err_arg && err_arg[0] ? err_arg :
                    (err && err->message ? err->message : "start daemon failed");
                res->response = g_strdup(detail);
            } else {
                res->response = g_strdup("daemon start requested");
            }
            g_free(out_arg);
            g_free(err_arg);
            g_clear_error(&err);
        } else {
            if (ipc_command(job->path, job->command, &res->response) != 0) {
                res->ok = FALSE;
                res->response = g_strdup("daemon not reachable");
            }
        }
        job_free(job);
        if (g_atomic_int_get(&g_stopping)) {
            result_free(res);
            break;
        }
        g_idle_add(ui_result_apply, res);
    }
    return NULL;
}

static void request_refresh(void) {
    if (!g_jobs || g_atomic_int_get(&g_stopping)) return;
    if (!g_atomic_int_compare_and_exchange(&g_refresh_inflight, 0, 1)) return;
    UiJob *job = g_new0(UiJob, 1);
    job->refresh = TRUE;
    job->path = g_strdup(g_socket_path);
    g_async_queue_push(g_jobs, job);
}

static void enqueue_command(const char *cmd) {
    if (!g_jobs || g_atomic_int_get(&g_stopping) || !cmd || !cmd[0]) return;
    UiJob *job = g_new0(UiJob, 1);
    job->refresh = FALSE;
    job->path = g_strdup(g_socket_path);
    job->command = g_strdup(cmd);
    g_async_queue_push(g_jobs, job);
}

static void on_script_message(WebKitUserContentManager *manager, JSCValue *value, gpointer user_data) {
    (void)manager;
    (void)user_data;
    JSCValue *strv = value;
    if (!jsc_value_is_string(strv)) return;
    char *msg = jsc_value_to_string(strv);
    if (!msg) return;
    if (g_strcmp0(msg, "refresh") == 0) {
        request_refresh();
    } else if (msg[0]) {
        enqueue_command(msg);
    }
    g_free(msg);
}

static gboolean on_decide_policy(WebKitWebView *web_view, WebKitPolicyDecision *decision,
                                 WebKitPolicyDecisionType decision_type, gpointer user_data) {
    (void)web_view;
    (void)user_data;
    if (decision_type != WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION) {
        return FALSE;
    }
    WebKitNavigationAction *action = webkit_navigation_policy_decision_get_navigation_action(
        WEBKIT_NAVIGATION_POLICY_DECISION(decision));
    if (!action) return FALSE;
    WebKitURIRequest *req = webkit_navigation_action_get_request(action);
    const char *uri = req ? webkit_uri_request_get_uri(req) : NULL;
    if (uri && (g_str_has_prefix(uri, "https://") || g_str_has_prefix(uri, "http://"))) {
        g_app_info_launch_default_for_uri(uri, NULL, NULL);
        webkit_policy_decision_ignore(decision);
        return TRUE;
    }
    return FALSE;
}

static void on_activate(GtkApplication *app, gpointer user_data) {
    (void)user_data;
    GtkWidget *window = gtk_application_window_new(app);
    gtk_window_set_title(GTK_WINDOW(window), "MeshAudio Control");
    gtk_window_set_default_size(GTK_WINDOW(window), 1080, 800);

    if (!g_socket_path) g_socket_path = default_socket_path();
    if (!g_jobs) {
        g_jobs = g_async_queue_new();
        g_worker = g_thread_new("mesh-audio-ui-ipc", ipc_worker_main, NULL);
    }

    g_webview = WEBKIT_WEB_VIEW(webkit_web_view_new());
    WebKitUserContentManager *ucm = webkit_web_view_get_user_content_manager(g_webview);
    g_signal_connect(ucm, "script-message-received::edgebt",
                     G_CALLBACK(on_script_message), NULL);
    webkit_user_content_manager_register_script_message_handler(ucm, "edgebt", NULL);
    g_signal_connect(g_webview, "decide-policy", G_CALLBACK(on_decide_policy), NULL);

    gtk_window_set_child(GTK_WINDOW(window), GTK_WIDGET(g_webview));
    char *html = g_strndup((const char *)ui_html_bytes, ui_html_len);
    webkit_web_view_load_html(g_webview, html, NULL);
    g_free(html);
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
    GtkApplication *app = gtk_application_new("io.github.mrfastwind.meshaudio.Ui", G_APPLICATION_NON_UNIQUE);
    g_signal_connect(app, "activate", G_CALLBACK(on_activate), NULL);
    int status = g_application_run(G_APPLICATION(app), new_argc, new_argv);
    g_atomic_int_set(&g_stopping, 1);
    if (g_jobs) {
        UiJob *quit = g_new0(UiJob, 1);
        g_async_queue_push(g_jobs, quit);
        if (g_worker) {
            g_thread_join(g_worker);
            g_worker = NULL;
        }
        g_async_queue_unref(g_jobs);
        g_jobs = NULL;
    }
    g_object_unref(app);
    g_free(new_argv);
    g_free(g_socket_path);
    g_socket_path = NULL;
    return status;
}
