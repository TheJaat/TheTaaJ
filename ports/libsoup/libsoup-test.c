/* libsoup-test.c - libsoup 3.8.2 on TheTaaJ (webkit-1: the network
 * process's HTTP/1.1, HTTP/2, cookies and WebSockets; ports/libsoup).
 *
 * A test program has no `net` right: no TCP, not even to its own
 * machine. So every server here listens on a named AF_UNIX socket in
 * /tmp, and every session reaches it through libsoup's own
 * remote-connectable setting, whatever host its URI names.
 *
 *   1. Upstream's tests that need no network (tools/build-libsoup.sh,
 *      ports/libsoup/libsoup-tests.patch: their servers on named AF_UNIX
 *      sockets), each run with --tap: it must exit with 0, fail nothing,
 *      and pass and skip the numbers pinned here. The paths TheTaaJ
 *      cannot run are skipped by name, each with its reason.
 *   2. HTTP/1.1 against servers written here: requests and bodies,
 *      keep-alive and Connection: close, chunked bodies with extensions
 *      and trailers, redirects (each status's method rule) and their
 *      limit, cookies with the Public Suffix List (public suffixes, third
 *      parties, Secure and SameSite), gzip, deflate and Brotli decoding
 *      (and the patch's limit of 8 codings), cancellation, timeouts.
 *   3. HTTP/2 through a pass-through stream that answers ALPN "h2"
 *      (TEST ONLY: a GTlsBackend registered by this program alone, never
 *      by the library; TheTaaJ has no TLS backend for GIO yet): requests
 *      on one connection, several at once, the client's SETTINGS (the
 *      patch's header list limit of 262144), requests cancelled while
 *      the server is quiet (the patch's cancel: each ends at once, its
 *      stream reset, and the connection goes on), against a server made
 *      with nghttp2.
 *   4. WebSockets: the handshake (and a wrong accept key refused), text
 *      and binary frames both ways, a clean close.
 *   5. Hostile servers: header blocks past HTTP/1's 100 KiB and HTTP/2's
 *      262144, huge and bad chunk lengths, decompression bombs (gzip and
 *      Brotli, 64 MiB each, read as a stream and stopped part way),
 *      redirect loops, and bad WebSocket frames (masked, reserved bits,
 *      unknown opcodes, long or fragmented control frames, bad UTF-8, a
 *      payload past the limit), each answered with the right close code.
 *
 * LIBSOUP_TEST_HOST builds it on the host, against a host build of the
 * same release (no part 1). */
#define PORT_TEST "libsoup-test"
#include "port-test.h"

#include <brotli/encode.h>
#include <errno.h>
#include <fcntl.h>
#include <gio/gio.h>
#include <gio/gunixsocketaddress.h>
#include <glib.h>
#include <libsoup/soup.h>
#include <limits.h>
#include <nghttp2/nghttp2.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <zlib.h>

extern char **environ;

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

/* ---- servers on named sockets ---- */

/* One connection: its descriptor and what was read but not yet taken. */
struct conn {
    int fd;
    size_t have;
    char buf[1 << 16];
};

struct server;
typedef void (*handler_fn)(struct server *s, struct conn *c);

struct server {
    char path[108];
    int fd;
    pthread_t thread;
    handler_fn handler;
    void *arg;
    int stop;
    int connections; /* accepted so far */
    int active;      /* handlers still running */
    int requests;    /* counted by handlers */
    pthread_mutex_t lock;
    pthread_cond_t idle;
};

struct job {
    struct server *s;
    int fd;
};

static void *conn_thread(void *arg) {
    struct job *j = arg;
    struct conn *c = calloc(1, sizeof *c);
    if (c) {
        c->fd = j->fd;
        j->s->handler(j->s, c);
        free(c);
    }
    close(j->fd);
    pthread_mutex_lock(&j->s->lock);
    j->s->active--;
    pthread_cond_broadcast(&j->s->idle);
    pthread_mutex_unlock(&j->s->lock);
    free(j);
    return NULL;
}

static void *accept_thread(void *arg) {
    struct server *s = arg;
    for (;;) {
        struct pollfd p = {s->fd, POLLIN, 0};
        int ready = poll(&p, 1, 50);
        if (__atomic_load_n(&s->stop, __ATOMIC_ACQUIRE))
            break;
        if (ready <= 0)
            continue;
        int fd = accept(s->fd, NULL, NULL);
        if (fd < 0)
            continue;
        struct job *j = malloc(sizeof *j);
        pthread_t t;
        pthread_mutex_lock(&s->lock);
        s->connections++;
        s->active++;
        pthread_mutex_unlock(&s->lock);
        if (!j) {
            close(fd);
            pthread_mutex_lock(&s->lock);
            s->active--;
            pthread_mutex_unlock(&s->lock);
            continue;
        }
        j->s = s;
        j->fd = fd;
        if (pthread_create(&t, NULL, conn_thread, j) != 0) {
            close(fd);
            free(j);
            pthread_mutex_lock(&s->lock);
            s->active--;
            pthread_mutex_unlock(&s->lock);
            continue;
        }
        pthread_detach(t);
    }
    return NULL;
}

static int server_count;

static int server_start(struct server *s, handler_fn handler, void *arg) {
    memset(s, 0, sizeof *s);
    snprintf(s->path, sizeof s->path, "/tmp/soup-test-%d-%d.sock", (int)getpid(), server_count++);
    unlink(s->path);
    s->handler = handler;
    s->arg = arg;
    pthread_mutex_init(&s->lock, NULL);
    pthread_cond_init(&s->idle, NULL);
    struct sockaddr_un a;
    memset(&a, 0, sizeof a);
    a.sun_family = AF_UNIX;
    memcpy(a.sun_path, s->path, strlen(s->path) + 1);
    s->fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (s->fd < 0 || bind(s->fd, (struct sockaddr *)&a, sizeof a) != 0 || listen(s->fd, 16) != 0 ||
        pthread_create(&s->thread, NULL, accept_thread, s) != 0) {
        printf("libsoup-test: cannot start a server on %s (errno %d)\n", s->path, errno);
        if (s->fd >= 0)
            close(s->fd);
        s->fd = -1;
        return 0;
    }
    return 1;
}

/* Stops accepting and waits (at most 30 s) for every handler to end:
 * 1 if all did. */
static int server_stop(struct server *s) {
    if (s->fd < 0)
        return 0;
    __atomic_store_n(&s->stop, 1, __ATOMIC_RELEASE);
    pthread_join(s->thread, NULL);
    close(s->fd);
    unlink(s->path);
    double end = now() + 30;
    pthread_mutex_lock(&s->lock);
    while (s->active > 0 && now() < end) {
        struct timespec t;
        clock_gettime(CLOCK_REALTIME, &t);
        t.tv_nsec += 50000000;
        if (t.tv_nsec >= 1000000000) {
            t.tv_sec++;
            t.tv_nsec -= 1000000000;
        }
        pthread_cond_timedwait(&s->idle, &s->lock, &t);
    }
    int done = s->active == 0;
    pthread_mutex_unlock(&s->lock);
    return done;
}

static int server_get(struct server *s, int *field) {
    pthread_mutex_lock(&s->lock);
    int v = *field;
    pthread_mutex_unlock(&s->lock);
    return v;
}

static void server_count_request(struct server *s) {
    pthread_mutex_lock(&s->lock);
    s->requests++;
    pthread_mutex_unlock(&s->lock);
}

static int write_all(int fd, const void *data, size_t length) {
    const char *p = data;
    while (length > 0) {
        ssize_t n = send(fd, p, length, MSG_NOSIGNAL);
        if (n < 0 && errno == EINTR)
            continue;
        if (n <= 0)
            return 0;
        p += n;
        length -= (size_t)n;
    }
    return 1;
}

static int writef(int fd, const char *format, ...) {
    va_list args;
    va_start(args, format);
    char *text = g_strdup_vprintf(format, args);
    va_end(args);
    int ok = write_all(fd, text, strlen(text));
    g_free(text);
    return ok;
}

/* More bytes into the connection's buffer: 0 at the end or an error. */
static int fill(struct conn *c) {
    if (c->have == sizeof c->buf)
        return 0;
    ssize_t n;
    do
        n = recv(c->fd, c->buf + c->have, sizeof c->buf - c->have, 0);
    while (n < 0 && errno == EINTR);
    if (n <= 0)
        return 0;
    c->have += (size_t)n;
    return 1;
}

static void take(struct conn *c, size_t n) {
    memmove(c->buf, c->buf + n, c->have - n);
    c->have -= n;
}

/* Exactly N bytes into OUT (NULL: dropped): 0 if the peer ended first. */
static int read_exact(struct conn *c, void *out, size_t n) {
    char *o = out;
    while (n > 0) {
        if (c->have == 0 && !fill(c))
            return 0;
        size_t k = c->have < n ? c->have : n;
        if (o) {
            memcpy(o, c->buf, k);
            o += k;
        }
        take(c, k);
        n -= k;
    }
    return 1;
}

/* Waits for the peer to close (or 30 s), dropping what it sends. */
static void drain(struct conn *c) {
    double end = now() + 30;
    while (now() < end) {
        struct pollfd p = {c->fd, POLLIN, 0};
        if (poll(&p, 1, 100) <= 0)
            continue;
        c->have = 0;
        if (!fill(c))
            return;
    }
}

struct request {
    char method[16];
    char path[1024];
    char *head; /* the whole head, NUL-terminated (g_malloc'd) */
    char *body; /* Content-Length's bytes (g_malloc'd) */
    size_t body_length;
};

static void request_clear(struct request *r) {
    g_clear_pointer(&r->head, g_free);
    g_clear_pointer(&r->body, g_free);
}

/* Where NEEDLE first is in HAYSTACK, ASCII case ignored, or NULL. */
static const char *find_case(const char *haystack, const char *needle) {
    size_t n = strlen(needle);
    for (const char *p = haystack; *p; p++)
        if (g_ascii_strncasecmp(p, needle, n) == 0)
            return p;
    return NULL;
}

/* One HTTP/1 request (head and Content-Length body): 1, or 0 at the end
 * of the connection or on anything malformed. */
static int read_request(struct conn *c, struct request *r) {
    memset(r, 0, sizeof *r);
    char *end;
    while (!(end = g_strstr_len(c->buf, (gssize)c->have, "\r\n\r\n")))
        if (!fill(c))
            return 0;
    size_t head_length = (size_t)(end - c->buf) + 4;
    r->head = g_strndup(c->buf, head_length);
    take(c, head_length);
    if (sscanf(r->head, "%15s %1023s", r->method, r->path) != 2) {
        request_clear(r);
        return 0;
    }
    const char *length = find_case(r->head, "\r\nContent-Length:");
    if (length) {
        r->body_length = strtoul(length + 17, NULL, 10);
        if (r->body_length > (64u << 20)) {
            request_clear(r);
            return 0;
        }
        r->body = g_malloc(r->body_length + 1);
        if (!read_exact(c, r->body, r->body_length)) {
            request_clear(r);
            return 0;
        }
        r->body[r->body_length] = '\0';
    }
    return 1;
}

/* A header's value in a request head (the first one), or "". */
static void header_value(const struct request *r, const char *name, char *out, size_t size) {
    out[0] = '\0';
    char needle[128];
    snprintf(needle, sizeof needle, "\r\n%s:", name);
    const char *at = find_case(r->head, needle);
    if (!at)
        return;
    at += strlen(needle);
    while (*at == ' ')
        at++;
    size_t n = strcspn(at, "\r\n");
    if (n >= size)
        n = size - 1;
    memcpy(out, at, n);
    out[n] = '\0';
}

/* ---- sessions ---- */

static SoupSession *session_for(struct server *s, const char *first, ...) {
    GSocketAddress *address = g_unix_socket_address_new(s->path);
    va_list args;
    va_start(args, first);
    SoupSession *session;
    if (first) {
        /* The caller's properties, then remote-connectable. */
        GObjectClass *klass = g_type_class_ref(SOUP_TYPE_SESSION);
        const char *names[8];
        GValue values[8];
        memset(values, 0, sizeof values);
        int n = 0;
        for (const char *name = first; name && n < 7; name = va_arg(args, const char *)) {
            GParamSpec *spec = g_object_class_find_property(klass, name);
            g_value_init(&values[n], spec->value_type);
            if (spec->value_type == G_TYPE_UINT)
                g_value_set_uint(&values[n], va_arg(args, guint));
            else if (spec->value_type == G_TYPE_INT)
                g_value_set_int(&values[n], va_arg(args, gint));
            else
                g_value_set_object(&values[n], va_arg(args, gpointer));
            names[n++] = name;
        }
        g_value_init(&values[n], G_TYPE_SOCKET_CONNECTABLE);
        g_value_set_object(&values[n], address);
        names[n++] = "remote-connectable";
        session = (SoupSession *)g_object_new_with_properties(SOUP_TYPE_SESSION, (guint)n, names, values);
        for (int i = 0; i < n; i++)
            g_value_unset(&values[i]);
        g_type_class_unref(klass);
    } else
        session = g_object_new(SOUP_TYPE_SESSION, "remote-connectable", address, NULL);
    va_end(args);
    g_object_unref(address);
    return session;
}

/* One request, read whole: the body (NULL on an error, in *error). */
static GBytes *fetch(SoupSession *session, const char *method, const char *uri, const char *body, SoupMessage **out,
                     GError **error) {
    SoupMessage *msg = soup_message_new(method, uri);
    if (!msg)
        return NULL;
    if (body) {
        GBytes *b = g_bytes_new(body, strlen(body));
        soup_message_set_request_body_from_bytes(msg, "text/plain", b);
        g_bytes_unref(b);
    }
    GBytes *got = soup_session_send_and_read(session, msg, NULL, error);
    if (out)
        *out = msg;
    else
        g_object_unref(msg);
    return got;
}

static int bytes_are(GBytes *b, const char *text) {
    if (!b)
        return 0;
    gsize n;
    const char *d = g_bytes_get_data(b, &n);
    return n == strlen(text) && (n == 0 || memcmp(d, text, n) == 0);
}

/* Runs the default context until *COUNTER reaches WANT or SECONDS
 * pass: 1 if it did. */
static int run_until_count(int *counter, int want, double seconds) {
    double end = now() + seconds;
    while (*counter < want && now() < end)
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    return *counter >= want;
}

static int run_until(int *flag, double seconds) {
    return run_until_count(flag, 1, seconds);
}

/* ---- 2. HTTP/1.1 ---- */

/* /hello, /echo (the request body back), /close (Connection: close),
 * /chunked, /redirect/STATUS/N, /loop/N, /cookie/..., /check-cookie,
 * /coded/... - each request on a connection until the client ends it. */
static void http1_handler(struct server *s, struct conn *c) {
    struct request r;
    while (read_request(c, &r)) {
        server_count_request(s);
        char value[4096];
        if (strcmp(r.path, "/hello") == 0) {
            writef(c->fd, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\n%s",
                   strcmp(r.method, "HEAD") == 0 ? "" : "hello");
        } else if (strcmp(r.path, "/echo") == 0) {
            header_value(&r, "Content-Type", value, sizeof value);
            writef(c->fd, "HTTP/1.1 200 OK\r\nX-Method: %s\r\nX-Type: %s\r\nContent-Length: %zu\r\n\r\n", r.method, value,
                   r.body_length);
            if (r.body_length)
                write_all(c->fd, r.body, r.body_length);
        } else if (strcmp(r.path, "/close") == 0) {
            /* Connection: close, and the connection kept open: a client
             * that sent another request on it would be answered. */
            writef(c->fd, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok");
        } else if (strcmp(r.path, "/chunked") == 0) {
            /* Sizes of 1 to 4096, an extension, a trailer. */
            writef(c->fd, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
            for (int size = 1; size <= 4096; size *= 4) {
                char *chunk = g_malloc((size_t)size);
                for (int i = 0; i < size; i++)
                    chunk[i] = (char)('a' + (size + i) % 26);
                writef(c->fd, "%x;name=value\r\n", size);
                write_all(c->fd, chunk, (size_t)size);
                writef(c->fd, "\r\n");
                g_free(chunk);
            }
            writef(c->fd, "0\r\nX-Trailer: yes\r\n\r\n");
        } else if (strncmp(r.path, "/redirect/", 10) == 0) {
            int status = atoi(r.path + 10);
            writef(c->fd, "HTTP/1.1 %d Moved\r\nLocation: /echo\r\nContent-Length: 0\r\n\r\n", status);
        } else if (strncmp(r.path, "/loop/", 6) == 0) {
            writef(c->fd, "HTTP/1.1 302 Found\r\nLocation: /loop/%d\r\nContent-Length: 0\r\n\r\n", atoi(r.path + 6) + 1);
        } else if (strcmp(r.path, "/set-cookie") == 0) {
            /* The request's X-Cookie is the Set-Cookie value. */
            char *cookie = g_malloc(1 << 16);
            header_value(&r, "X-Cookie", cookie, 1 << 16);
            writef(c->fd, "HTTP/1.1 200 OK\r\nSet-Cookie: %s\r\nContent-Length: 0\r\n\r\n", cookie);
            g_free(cookie);
        } else if (strcmp(r.path, "/check-cookie") == 0) {
            header_value(&r, "Cookie", value, sizeof value);
            writef(c->fd, "HTTP/1.1 200 OK\r\nContent-Length: %zu\r\n\r\n%s", strlen(value), value);
        } else {
            writef(c->fd, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
        request_clear(&r);
    }
}

static void requests(void) {
    struct server s;
    check(server_start(&s, http1_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    SoupMessage *msg = NULL;
    GError *error = NULL;

    GBytes *b = fetch(session, "GET", "http://www.example.test/hello", NULL, &msg, &error);
    check(error == NULL && bytes_are(b, "hello") && soup_message_get_status(msg) == 200 &&
          soup_message_get_http_version(msg) == SOUP_HTTP_1_1);
    check(g_strcmp0(soup_message_headers_get_content_type(soup_message_get_response_headers(msg), NULL), "text/plain") == 0);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    b = fetch(session, "HEAD", "http://www.example.test/hello", NULL, &msg, &error);
    check(error == NULL && b && g_bytes_get_size(b) == 0 && soup_message_get_status(msg) == 200);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    b = fetch(session, "POST", "http://www.example.test/echo", "a body of some bytes", &msg, &error);
    check(error == NULL && bytes_are(b, "a body of some bytes"));
    check(g_strcmp0(soup_message_headers_get_one(soup_message_get_response_headers(msg), "X-Method"), "POST") == 0 &&
          g_strcmp0(soup_message_headers_get_one(soup_message_get_response_headers(msg), "X-Type"), "text/plain") == 0);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    b = fetch(session, "GET", "http://www.example.test/missing", NULL, &msg, &error);
    check(error == NULL && b && soup_message_get_status(msg) == 404);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    /* Keep-alive: GET and HEAD on one connection; the POST on a new one
     * (libsoup never sends a request that is not idempotent on an idle
     * connection it keeps, which the server may be closing); the GET
     * after it on one kept. */
    check(server_get(&s, &s.connections) == 2 && server_get(&s, &s.requests) == 4);
    /* Connection: close - the next request needs a new connection, in
     * a new session with none kept (the server leaves the closed one
     * open, so only libsoup's honouring the header makes the second). */
    SoupSession *fresh = session_for(&s, NULL);
    b = fetch(fresh, "GET", "http://www.example.test/close", NULL, NULL, &error);
    check(error == NULL && bytes_are(b, "ok"));
    g_clear_pointer(&b, g_bytes_unref);
    b = fetch(fresh, "GET", "http://www.example.test/hello", NULL, NULL, &error);
    check(error == NULL && bytes_are(b, "hello"));
    g_clear_pointer(&b, g_bytes_unref);
    check(server_get(&s, &s.connections) == 4 && server_get(&s, &s.requests) == 6);
    g_object_unref(fresh);

    /* Chunked: 1 + 4 + 16 + 64 + 256 + 1024 + 4096 bytes, each chunk
     * made as the server made it. */
    b = fetch(session, "GET", "http://www.example.test/chunked", NULL, &msg, &error);
    gsize n = 0;
    const char *d = b ? g_bytes_get_data(b, &n) : NULL;
    int right = error == NULL && n == 5461;
    size_t at = 0;
    for (int size = 1; right && size <= 4096; size *= 4)
        for (int i = 0; i < size; i++, at++)
            right &= d[at] == (char)('a' + (size + i) % 26);
    check(right);
    check(soup_message_get_status(msg) == 200);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    g_object_unref(session);
    check(server_stop(&s));
}

/* Each redirect status and what libsoup makes of it: a POST answered
 * by 301, 302 or 303 becomes a GET without the body (as browsers do);
 * by 307 or 308 it is not followed at all (libsoup follows those for
 * safe methods only, and gives the caller the redirect); a GET is
 * followed by every one. */
static void redirects(void) {
    struct server s;
    check(server_start(&s, http1_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    static const struct {
        const char *method;
        int status;
        int followed;
        const char *method_then;
    } cases[] = {
        {"POST", 301, 1, "GET"}, {"POST", 302, 1, "GET"}, {"POST", 303, 1, "GET"}, {"POST", 307, 0, NULL},
        {"POST", 308, 0, NULL},  {"GET", 301, 1, "GET"},  {"GET", 302, 1, "GET"},  {"GET", 303, 1, "GET"},
        {"GET", 307, 1, "GET"},  {"GET", 308, 1, "GET"},  {"HEAD", 303, 1, "HEAD"},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(cases); i++) {
        char uri[128];
        snprintf(uri, sizeof uri, "http://www.example.test/redirect/%d", cases[i].status);
        SoupMessage *msg = NULL;
        GError *error = NULL;
        GBytes *b = fetch(session, cases[i].method, uri, strcmp(cases[i].method, "POST") == 0 ? "posted" : NULL, &msg, &error);
        SoupMessageHeaders *headers = soup_message_get_response_headers(msg);
        if (cases[i].followed)
            check(error == NULL && soup_message_get_status(msg) == 200 && bytes_are(b, "") &&
                  g_strcmp0(soup_message_headers_get_one(headers, "X-Method"), cases[i].method_then) == 0 &&
                  g_strcmp0(g_uri_get_path(soup_message_get_uri(msg)), "/echo") == 0);
        else
            check(error == NULL && soup_message_get_status(msg) == (guint)cases[i].status &&
                  g_strcmp0(soup_message_headers_get_one(headers, "Location"), "/echo") == 0);
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
        g_clear_object(&msg);
    }
    /* A redirect not followed when the message says so. */
    SoupMessage *msg = soup_message_new("GET", "http://www.example.test/redirect/302");
    soup_message_add_flags(msg, SOUP_MESSAGE_NO_REDIRECT);
    GError *error = NULL;
    GBytes *b = soup_session_send_and_read(session, msg, NULL, &error);
    check(error == NULL && soup_message_get_status(msg) == 302 &&
          g_strcmp0(soup_message_headers_get_one(soup_message_get_response_headers(msg), "Location"), "/echo") == 0);
    g_clear_pointer(&b, g_bytes_unref);
    g_object_unref(msg);
    g_object_unref(session);
    check(server_stop(&s));
}

/* A Set-Cookie through the server, as URI asks; then what the jar holds
 * for the host. */
static int cookie_count(SoupCookieJar *jar) {
    GSList *all = soup_cookie_jar_all_cookies(jar);
    int n = (int)g_slist_length(all);
    g_slist_free_full(all, (GDestroyNotify)soup_cookie_free);
    return n;
}

static void set_cookie(SoupSession *session, const char *host, const char *cookie, const char *first_party) {
    char *uri = g_strdup_printf("http://%s/set-cookie", host);
    SoupMessage *msg = soup_message_new("GET", uri);
    soup_message_headers_replace(soup_message_get_request_headers(msg), "X-Cookie", cookie);
    if (first_party) {
        GUri *fp = g_uri_parse(first_party, SOUP_HTTP_URI_FLAGS, NULL);
        soup_message_set_first_party(msg, fp);
        g_uri_unref(fp);
    }
    GError *error = NULL;
    GBytes *b = soup_session_send_and_read(session, msg, NULL, &error);
    check(error == NULL && soup_message_get_status(msg) == 200);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    g_object_unref(msg);
    g_free(uri);
}

static void cookies(void) {
    struct server s;
    check(server_start(&s, http1_handler, NULL));
    SoupCookieJar *jar = soup_cookie_jar_new();
    SoupSession *session = session_for(&s, NULL);
    soup_session_add_feature(session, SOUP_SESSION_FEATURE(jar));

    /* A public suffix (the PSL's co.uk, and its private section's
     * github.io) is never a cookie's domain; the registrable domain is. */
    set_cookie(session, "www.example.co.uk", "a=1; Domain=co.uk", NULL);
    check(cookie_count(jar) == 0);
    set_cookie(session, "user.github.io", "b=1; Domain=github.io", NULL);
    check(cookie_count(jar) == 0);
    set_cookie(session, "www.example.co.uk", "c=1; Domain=example.co.uk", NULL);
    check(cookie_count(jar) == 1);
    /* A domain the host is not under: refused. */
    set_cookie(session, "www.example.co.uk", "d=1; Domain=other.co.uk", NULL);
    check(cookie_count(jar) == 1);
    /* Secure over http, SameSite=None without Secure, a __Host- cookie
     * over http, control characters: refused. */
    set_cookie(session, "www.example.co.uk", "e=1; Secure", NULL);
    set_cookie(session, "www.example.co.uk", "f=1; SameSite=None", NULL);
    set_cookie(session, "www.example.co.uk", "__Host-g=1; Path=/", NULL);
    check(cookie_count(jar) == 1);
    /* The cookie goes back to the domain and its subdomains, not to a
     * sibling. */
    GError *error = NULL;
    GBytes *b = fetch(session, "GET", "http://shop.example.co.uk/check-cookie", NULL, NULL, &error);
    check(error == NULL && bytes_are(b, "c=1"));
    g_clear_pointer(&b, g_bytes_unref);
    b = fetch(session, "GET", "http://www.other.co.uk/check-cookie", NULL, NULL, &error);
    check(error == NULL && bytes_are(b, ""));
    g_clear_pointer(&b, g_bytes_unref);

    /* Third parties, by registrable domain. */
    soup_cookie_jar_set_accept_policy(jar, SOUP_COOKIE_JAR_ACCEPT_NO_THIRD_PARTY);
    set_cookie(session, "ads.tracker.test", "t=1", "http://www.example.co.uk/");
    check(cookie_count(jar) == 1);
    set_cookie(session, "img.example.co.uk", "h=1", "http://www.example.co.uk/");
    check(cookie_count(jar) == 2);
    soup_cookie_jar_set_accept_policy(jar, SOUP_COOKIE_JAR_ACCEPT_NEVER);
    set_cookie(session, "www.example.co.uk", "n=1", "http://www.example.co.uk/");
    check(cookie_count(jar) == 2);

    /* Hostile cookies: 5000-byte values, thousands of attributes, no
     * name: none taken past the jar's own limits, none crash. */
    soup_cookie_jar_set_accept_policy(jar, SOUP_COOKIE_JAR_ACCEPT_ALWAYS);
    char *big = g_strnfill(5000, 'v');
    char *cookie = g_strdup_printf("big=%s", big);
    set_cookie(session, "www.example.co.uk", cookie, NULL);
    g_free(cookie);
    g_free(big);
    check(cookie_count(jar) == 2);
    GString *many = g_string_new("m=1");
    for (int i = 0; i < 300; i++)
        g_string_append_printf(many, "; Path=/%d; Domain=example.co.uk; Max-Age=%d", i, i);
    set_cookie(session, "www.example.co.uk", many->str, NULL);
    g_string_free(many, TRUE);
    check(cookie_count(jar) == 3);

    g_object_unref(session);
    g_object_unref(jar);
    check(server_stop(&s));
}

/* ---- content codings ---- */

static guchar *gzip_of(const void *data, size_t length, int window, size_t *out_length) {
    z_stream z;
    memset(&z, 0, sizeof z);
    if (deflateInit2(&z, 9, Z_DEFLATED, window, 9, Z_DEFAULT_STRATEGY) != Z_OK)
        return NULL;
    size_t cap = deflateBound(&z, (uLong)length) + 64;
    guchar *out = g_malloc(cap);
    z.next_in = (Bytef *)data;
    z.avail_in = (uInt)length;
    z.next_out = out;
    z.avail_out = (uInt)cap;
    int ok = deflate(&z, Z_FINISH) == Z_STREAM_END;
    *out_length = cap - z.avail_out;
    deflateEnd(&z);
    if (!ok) {
        g_free(out);
        return NULL;
    }
    return out;
}

/* LENGTH zero bytes, gzipped in steps (no LENGTH-byte buffer). */
static guchar *gzip_zeros(size_t length, size_t *out_length) {
    z_stream z;
    memset(&z, 0, sizeof z);
    if (deflateInit2(&z, 9, Z_DEFLATED, 31, 9, Z_DEFAULT_STRATEGY) != Z_OK)
        return NULL;
    static const Bytef zeros[1 << 16];
    size_t cap = length / 500 + 4096, have = 0;
    guchar *out = g_malloc(cap);
    int flush = Z_NO_FLUSH, status;
    do {
        if (z.avail_in == 0 && flush == Z_NO_FLUSH) {
            size_t k = length < sizeof zeros ? length : sizeof zeros;
            z.next_in = (Bytef *)zeros;
            z.avail_in = (uInt)k;
            length -= k;
            if (length == 0)
                flush = Z_FINISH;
        }
        if (cap - have < 4096) {
            cap *= 2;
            out = g_realloc(out, cap);
        }
        z.next_out = out + have;
        z.avail_out = (uInt)(cap - have);
        status = deflate(&z, flush);
        have = cap - z.avail_out;
    } while (status != Z_STREAM_END && status != Z_STREAM_ERROR);
    deflateEnd(&z);
    *out_length = have;
    return out;
}

static guchar *brotli_of(const void *data, size_t length, int quality, size_t *out_length) {
    size_t cap = BrotliEncoderMaxCompressedSize(length);
    if (cap == 0)
        cap = length + 1024;
    guchar *out = g_malloc(cap);
    *out_length = cap;
    if (!BrotliEncoderCompress(quality, BROTLI_DEFAULT_WINDOW, BROTLI_MODE_GENERIC, length, data, out_length, out)) {
        g_free(out);
        return NULL;
    }
    return out;
}

/* The coded response the server sends: its Content-Encoding and body. */
struct coded {
    const char *encoding;
    const guchar *body;
    size_t length;
    int chunked;
};

static void coded_handler(struct server *s, struct conn *c) {
    const struct coded *k = s->arg;
    struct request r;
    while (read_request(c, &r)) {
        server_count_request(s);
        if (k->chunked) {
            writef(c->fd, "HTTP/1.1 200 OK\r\nContent-Encoding: %s\r\nTransfer-Encoding: chunked\r\n\r\n", k->encoding);
            for (size_t at = 0; at < k->length;) {
                size_t n = k->length - at < 7777 ? k->length - at : 7777;
                writef(c->fd, "%zx\r\n", n);
                write_all(c->fd, k->body + at, n);
                writef(c->fd, "\r\n");
                at += n;
            }
            writef(c->fd, "0\r\n\r\n");
        } else {
            writef(c->fd, "HTTP/1.1 200 OK\r\nContent-Encoding: %s\r\nContent-Length: %zu\r\n\r\n", k->encoding, k->length);
            write_all(c->fd, k->body, k->length);
        }
        request_clear(&r);
    }
}

/* What a session reads for the coded response K. */
static GBytes *fetch_coded(const struct coded *k, GError **error) {
    struct server s;
    if (!server_start(&s, coded_handler, (void *)k))
        return NULL;
    SoupSession *session = session_for(&s, NULL);
    GBytes *b = fetch(session, "GET", "http://coded.example.test/", NULL, NULL, error);
    g_object_unref(session);
    check(server_stop(&s));
    return b;
}

static void codings(void) {
    /* A text of 200 KB that compresses, and a known short one. */
    GString *text = g_string_new(NULL);
    for (int i = 0; text->len < 200000; i++)
        g_string_append_printf(text, "line %d of the text, with some words that repeat %d\n", i, i % 17);
    size_t gz_length, zl_length, raw_length, br_length;
    guchar *gz = gzip_of(text->str, text->len, 31, &gz_length);
    guchar *zl = gzip_of(text->str, text->len, 15, &zl_length);
    guchar *raw = gzip_of(text->str, text->len, -15, &raw_length);
    guchar *br = brotli_of(text->str, text->len, 9, &br_length);
    check(gz && zl && raw && br && gz_length < text->len / 4 && br_length < gz_length);
    struct {
        const char *encoding;
        const guchar *body;
        size_t length;
    } cases[] = {
        {"gzip", gz, gz_length}, {"x-gzip", gz, gz_length}, {"deflate", zl, zl_length},
        {"deflate", raw, raw_length}, /* raw deflate, which libsoup also takes */
        {"br", br, br_length},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(cases); i++)
        for (int chunked = 0; chunked <= 1; chunked++) {
            struct coded k = {cases[i].encoding, cases[i].body, cases[i].length, chunked};
            GError *error = NULL;
            GBytes *b = fetch_coded(&k, &error);
            gsize n;
            const char *d = b ? g_bytes_get_data(b, &n) : NULL;
            int right = error == NULL && d && n == text->len && memcmp(d, text->str, n) == 0;
            if (!right)
                printf("libsoup-test: coding %s (chunked %d): %s\n", cases[i].encoding, chunked,
                       error ? error->message : "wrong bytes");
            check(right);
            g_clear_error(&error);
            g_clear_pointer(&b, g_bytes_unref);
        }
    /* Two codings, applied in the order listed: br of gzip. */
    size_t both_length;
    guchar *both = brotli_of(gz, gz_length, 5, &both_length);
    struct coded k2 = {"gzip, br", both, both_length, 0};
    GError *error = NULL;
    GBytes *b = fetch_coded(&k2, &error);
    gsize n;
    const char *d = b ? g_bytes_get_data(b, &n) : NULL;
    check(error == NULL && d && n == text->len && memcmp(d, text->str, n) == 0);
    g_clear_pointer(&b, g_bytes_unref);
    g_free(both);

    /* A coding libsoup does not know: the body as it came. So is "GZIP":
     * libsoup matches coding names by case (RFC 9110 says they are not;
     * browsers take any case; UPSTREAM's list). */
    const char *unknown[] = {"gzip, compress", "GZIP"};
    for (size_t i = 0; i < G_N_ELEMENTS(unknown); i++) {
        struct coded k3 = {unknown[i], gz, gz_length, 0};
        b = fetch_coded(&k3, &error);
        d = b ? g_bytes_get_data(b, &n) : NULL;
        check(error == NULL && d && n == gz_length && memcmp(d, gz, n) == 0);
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
    }

    /* The patch's limit (ports/libsoup/libsoup.patch): 8 codings are
     * decoded (the text gzipped 8 times), 9 are not - the body then
     * comes as it was sent, as for a coding not known. */
    for (int count = 8; count <= 9; count++) {
        guchar *body = (guchar *)g_memdup2(text->str, text->len);
        size_t length = text->len;
        GString *encoding = g_string_new(NULL);
        for (int i = 0; i < count; i++) {
            size_t l;
            guchar *next = gzip_of(body, length, 31, &l);
            g_free(body);
            body = next;
            length = l;
            g_string_append_printf(encoding, "%sgzip", i ? ", " : "");
        }
        struct coded k4 = {encoding->str, body, length, 0};
        b = fetch_coded(&k4, &error);
        d = b ? g_bytes_get_data(b, &n) : NULL;
        if (count == 8)
            check(error == NULL && d && n == text->len && memcmp(d, text->str, n) == 0);
        else
            check(error == NULL && d && n == length && memcmp(d, body, n) == 0);
        g_clear_pointer(&b, g_bytes_unref);
        g_clear_error(&error);
        g_string_free(encoding, TRUE);
        g_free(body);
    }
    /* And a header block of 16000 codings (about 96 KB, under HTTP/1's
     * 100 KiB) costs nothing: it is refused as a whole, at once (on the
     * host, unpatched: about 445 MB and 0.3 s under ASan). */
    GString *bomb = g_string_new(NULL);
    for (int i = 0; i < 16000; i++)
        g_string_append_printf(bomb, "%sgzip", i ? ", " : "");
    struct coded k5 = {bomb->str, gz, gz_length, 0};
    double started = now();
    b = fetch_coded(&k5, &error);
    double took = now() - started;
    d = b ? g_bytes_get_data(b, &n) : NULL;
    check(error == NULL && d && n == gz_length && memcmp(d, gz, n) == 0);
    printf("libsoup-test: 16000 codings: %.3f s\n", took);
    g_clear_pointer(&b, g_bytes_unref);
    g_string_free(bomb, TRUE);

    g_free(gz);
    g_free(zl);
    g_free(raw);
    g_free(br);
    g_string_free(text, TRUE);
}

/* ---- cancellation and timeouts ---- */

/* Reads the request, answers nothing, waits for the client to go. */
static void silent_handler(struct server *s, struct conn *c) {
    struct request r;
    if (read_request(c, &r)) {
        server_count_request(s);
        request_clear(&r);
    }
    drain(c);
}

static gpointer cancel_later(gpointer cancellable) {
    g_usleep(300000);
    g_cancellable_cancel(cancellable);
    return NULL;
}

static void cancel_and_timeout(void) {
    struct server s;
    check(server_start(&s, silent_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    GCancellable *cancellable = g_cancellable_new();
    GThread *t = g_thread_new("cancel", cancel_later, cancellable);
    SoupMessage *msg = soup_message_new("GET", "http://slow.example.test/");
    GError *error = NULL;
    double started = now();
    GBytes *b = soup_session_send_and_read(session, msg, cancellable, &error);
    double took = now() - started;
    check(b == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED) && took < 10);
    g_thread_join(t);
    g_clear_error(&error);
    g_object_unref(msg);
    g_object_unref(cancellable);
    g_object_unref(session);

    /* A server that never answers: the session's timeout (1 s). */
    session = session_for(&s, "timeout", 1u, NULL);
    msg = soup_message_new("GET", "http://slow.example.test/");
    started = now();
    b = soup_session_send_and_read(session, msg, NULL, &error);
    took = now() - started;
    check(b == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_TIMED_OUT) && took >= 0.9 && took < 15);
    if (!g_error_matches(error, G_IO_ERROR, G_IO_ERROR_TIMED_OUT))
        printf("libsoup-test: timeout: %s after %.1f s\n", error ? error->message : "no error", took);
    g_clear_error(&error);
    g_object_unref(msg);
    g_object_unref(session);
    check(server_stop(&s));
    check(server_get(&s, &s.requests) == 2);
}

/* ---- 3. HTTP/2 through a test-only pass-through stream ---- */

/* TEST ONLY. A GTlsClientConnection that does no TLS at all: its streams
 * are the base stream's, its handshake does nothing, and it says ALPN
 * gave "h2" when the client offered it. libsoup speaks HTTP/2 only
 * after ALPN chose it, so this is the one way to reach its HTTP/2 code
 * without a TLS backend. It is registered (TestPlainBackend, below) by
 * this program, never by the library, and only in part 3 and the
 * hostile HTTP/2 checks. */
typedef struct {
    GTlsConnection parent;
    GIOStream *base;
    char **advertised;
    char *negotiated;
    GSocketConnectable *identity;
    GTlsDatabase *database;
    GTlsInteraction *interaction;
    GTlsCertificate *certificate;
    gboolean require_close_notify;
    GTlsCertificateFlags validation;
} TestPlain;
typedef struct {
    GTlsConnectionClass parent_class;
} TestPlainClass;

enum {
    PLAIN_PROP_0,
    PLAIN_BASE_IO_STREAM,
    PLAIN_REQUIRE_CLOSE_NOTIFY,
    PLAIN_REHANDSHAKE_MODE,
    PLAIN_USE_SYSTEM_CERTDB,
    PLAIN_DATABASE,
    PLAIN_INTERACTION,
    PLAIN_CERTIFICATE,
    PLAIN_PEER_CERTIFICATE,
    PLAIN_PEER_CERTIFICATE_ERRORS,
    PLAIN_ADVERTISED_PROTOCOLS,
    PLAIN_NEGOTIATED_PROTOCOL,
    PLAIN_PROTOCOL_VERSION,
    PLAIN_CIPHERSUITE_NAME,
    PLAIN_VALIDATION_FLAGS,
    PLAIN_SERVER_IDENTITY,
    PLAIN_USE_SSL3,
    PLAIN_ACCEPTED_CAS,
};

static void test_plain_client_iface_init(GTlsClientConnectionInterface *iface) { (void)iface; }
static gboolean test_plain_initable_init(GInitable *initable, GCancellable *cancellable, GError **error) {
    (void)cancellable;
    if (((TestPlain *)initable)->base)
        return TRUE;
    g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT, "no base stream");
    return FALSE;
}
static void test_plain_initable_iface_init(GInitableIface *iface) { iface->init = test_plain_initable_init; }

static GType test_plain_get_type(void);
G_DEFINE_TYPE_WITH_CODE(TestPlain, test_plain, G_TYPE_TLS_CONNECTION,
                        G_IMPLEMENT_INTERFACE(G_TYPE_TLS_CLIENT_CONNECTION, test_plain_client_iface_init)
                            G_IMPLEMENT_INTERFACE(G_TYPE_INITABLE, test_plain_initable_iface_init))

static void test_plain_init(TestPlain *self) { (void)self; }

static void test_plain_finalize(GObject *object) {
    TestPlain *self = (TestPlain *)object;
    g_clear_object(&self->base);
    g_strfreev(self->advertised);
    g_free(self->negotiated);
    g_clear_object(&self->identity);
    g_clear_object(&self->database);
    g_clear_object(&self->interaction);
    g_clear_object(&self->certificate);
    G_OBJECT_CLASS(test_plain_parent_class)->finalize(object);
}

static void test_plain_set_property(GObject *object, guint id, const GValue *value, GParamSpec *spec) {
    TestPlain *self = (TestPlain *)object;
    switch (id) {
    case PLAIN_BASE_IO_STREAM:
        g_set_object(&self->base, g_value_get_object(value));
        break;
    case PLAIN_REQUIRE_CLOSE_NOTIFY:
        self->require_close_notify = g_value_get_boolean(value);
        break;
    case PLAIN_DATABASE:
        g_set_object(&self->database, g_value_get_object(value));
        break;
    case PLAIN_INTERACTION:
        g_set_object(&self->interaction, g_value_get_object(value));
        break;
    case PLAIN_CERTIFICATE:
        g_set_object(&self->certificate, g_value_get_object(value));
        break;
    case PLAIN_ADVERTISED_PROTOCOLS:
        g_strfreev(self->advertised);
        self->advertised = g_value_dup_boxed(value);
        break;
    case PLAIN_SERVER_IDENTITY:
        g_set_object(&self->identity, g_value_get_object(value));
        break;
    case PLAIN_VALIDATION_FLAGS:
        self->validation = g_value_get_flags(value);
        break;
    case PLAIN_REHANDSHAKE_MODE:
    case PLAIN_USE_SYSTEM_CERTDB:
    case PLAIN_USE_SSL3:
        break;
    default:
        G_OBJECT_WARN_INVALID_PROPERTY_ID(object, id, spec);
    }
}

static void test_plain_get_property(GObject *object, guint id, GValue *value, GParamSpec *spec) {
    TestPlain *self = (TestPlain *)object;
    switch (id) {
    case PLAIN_BASE_IO_STREAM:
        g_value_set_object(value, self->base);
        break;
    case PLAIN_REQUIRE_CLOSE_NOTIFY:
        g_value_set_boolean(value, self->require_close_notify);
        break;
    case PLAIN_REHANDSHAKE_MODE:
        g_value_set_enum(value, G_TLS_REHANDSHAKE_SAFELY);
        break;
    case PLAIN_USE_SYSTEM_CERTDB:
    case PLAIN_USE_SSL3:
        g_value_set_boolean(value, FALSE);
        break;
    case PLAIN_DATABASE:
        g_value_set_object(value, self->database);
        break;
    case PLAIN_INTERACTION:
        g_value_set_object(value, self->interaction);
        break;
    case PLAIN_CERTIFICATE:
        g_value_set_object(value, self->certificate);
        break;
    case PLAIN_PEER_CERTIFICATE:
        g_value_set_object(value, NULL);
        break;
    case PLAIN_PEER_CERTIFICATE_ERRORS:
        g_value_set_flags(value, 0);
        break;
    case PLAIN_ADVERTISED_PROTOCOLS:
        g_value_set_boxed(value, self->advertised);
        break;
    case PLAIN_NEGOTIATED_PROTOCOL:
        g_value_set_string(value, self->negotiated);
        break;
    case PLAIN_PROTOCOL_VERSION:
        g_value_set_enum(value, G_TLS_PROTOCOL_VERSION_UNKNOWN);
        break;
    case PLAIN_CIPHERSUITE_NAME:
        g_value_set_string(value, NULL);
        break;
    case PLAIN_VALIDATION_FLAGS:
        g_value_set_flags(value, self->validation);
        break;
    case PLAIN_SERVER_IDENTITY:
        g_value_set_object(value, self->identity);
        break;
    case PLAIN_ACCEPTED_CAS:
        g_value_set_pointer(value, NULL);
        break;
    default:
        G_OBJECT_WARN_INVALID_PROPERTY_ID(object, id, spec);
    }
}

static GInputStream *test_plain_input(GIOStream *stream) {
    return g_io_stream_get_input_stream(((TestPlain *)stream)->base);
}
static GOutputStream *test_plain_output(GIOStream *stream) {
    return g_io_stream_get_output_stream(((TestPlain *)stream)->base);
}
static gboolean test_plain_close(GIOStream *stream, GCancellable *cancellable, GError **error) {
    return g_io_stream_close(((TestPlain *)stream)->base, cancellable, error);
}

/* The "handshake": ALPN gives "h2" if the client offered it. */
static gboolean test_plain_handshake(GTlsConnection *connection, GCancellable *cancellable, GError **error) {
    TestPlain *self = (TestPlain *)connection;
    if (g_cancellable_set_error_if_cancelled(cancellable, error))
        return FALSE;
    g_clear_pointer(&self->negotiated, g_free);
    if (self->advertised && g_strv_contains((const char *const *)self->advertised, "h2"))
        self->negotiated = g_strdup("h2");
    g_object_notify(G_OBJECT(self), "negotiated-protocol");
    return TRUE;
}
static void test_plain_handshake_async(GTlsConnection *connection, int priority, GCancellable *cancellable,
                                       GAsyncReadyCallback callback, gpointer data) {
    GTask *task = g_task_new(connection, cancellable, callback, data);
    g_task_set_priority(task, priority);
    GError *error = NULL;
    if (test_plain_handshake(connection, cancellable, &error))
        g_task_return_boolean(task, TRUE);
    else
        g_task_return_error(task, error);
    g_object_unref(task);
}
static gboolean test_plain_handshake_finish(GTlsConnection *connection, GAsyncResult *result, GError **error) {
    (void)connection;
    return g_task_propagate_boolean(G_TASK(result), error);
}
static const gchar *test_plain_negotiated(GTlsConnection *connection) {
    return ((TestPlain *)connection)->negotiated;
}

static void test_plain_class_init(TestPlainClass *klass) {
    GObjectClass *object = G_OBJECT_CLASS(klass);
    GIOStreamClass *io = G_IO_STREAM_CLASS(klass);
    GTlsConnectionClass *tls = G_TLS_CONNECTION_CLASS(klass);
    object->finalize = test_plain_finalize;
    object->set_property = test_plain_set_property;
    object->get_property = test_plain_get_property;
    io->get_input_stream = test_plain_input;
    io->get_output_stream = test_plain_output;
    io->close_fn = test_plain_close;
    tls->handshake = test_plain_handshake;
    tls->handshake_async = test_plain_handshake_async;
    tls->handshake_finish = test_plain_handshake_finish;
    tls->get_negotiated_protocol = test_plain_negotiated;
    g_object_class_override_property(object, PLAIN_BASE_IO_STREAM, "base-io-stream");
    g_object_class_override_property(object, PLAIN_REQUIRE_CLOSE_NOTIFY, "require-close-notify");
    g_object_class_override_property(object, PLAIN_REHANDSHAKE_MODE, "rehandshake-mode");
    g_object_class_override_property(object, PLAIN_USE_SYSTEM_CERTDB, "use-system-certdb");
    g_object_class_override_property(object, PLAIN_DATABASE, "database");
    g_object_class_override_property(object, PLAIN_INTERACTION, "interaction");
    g_object_class_override_property(object, PLAIN_CERTIFICATE, "certificate");
    g_object_class_override_property(object, PLAIN_PEER_CERTIFICATE, "peer-certificate");
    g_object_class_override_property(object, PLAIN_PEER_CERTIFICATE_ERRORS, "peer-certificate-errors");
    g_object_class_override_property(object, PLAIN_ADVERTISED_PROTOCOLS, "advertised-protocols");
    g_object_class_override_property(object, PLAIN_NEGOTIATED_PROTOCOL, "negotiated-protocol");
    g_object_class_override_property(object, PLAIN_PROTOCOL_VERSION, "protocol-version");
    g_object_class_override_property(object, PLAIN_CIPHERSUITE_NAME, "ciphersuite-name");
    g_object_class_override_property(object, PLAIN_VALIDATION_FLAGS, "validation-flags");
    g_object_class_override_property(object, PLAIN_SERVER_IDENTITY, "server-identity");
    g_object_class_override_property(object, PLAIN_USE_SSL3, "use-ssl3");
    g_object_class_override_property(object, PLAIN_ACCEPTED_CAS, "accepted-cas");
}

/* TEST ONLY: the backend that hands out TestPlain. */
typedef struct {
    GObject parent;
} TestPlainBackend;
typedef struct {
    GObjectClass parent_class;
} TestPlainBackendClass;

static gboolean plain_backend_supports_tls(GTlsBackend *backend) {
    (void)backend;
    return TRUE;
}
static GType plain_backend_client_type(void) { return test_plain_get_type(); }
static GType plain_backend_none(void) { return G_TYPE_INVALID; }
static void test_plain_backend_iface_init(GTlsBackendInterface *iface) {
    iface->supports_tls = plain_backend_supports_tls;
    iface->get_client_connection_type = plain_backend_client_type;
    iface->get_server_connection_type = plain_backend_none;
    iface->get_certificate_type = plain_backend_none;
    iface->get_file_database_type = plain_backend_none;
}
static GType test_plain_backend_get_type(void);
G_DEFINE_TYPE_WITH_CODE(TestPlainBackend, test_plain_backend, G_TYPE_OBJECT,
                        G_IMPLEMENT_INTERFACE(G_TYPE_TLS_BACKEND, test_plain_backend_iface_init))
static void test_plain_backend_init(TestPlainBackend *self) { (void)self; }
static void test_plain_backend_class_init(TestPlainBackendClass *klass) { (void)klass; }

/* Registers the test backend before anything asks for the default. 1 if
 * it is the default then. */
static int plain_backend_registered;
static int register_plain_backend(void) {
    if (!plain_backend_registered) {
        /* Any default lookup registers GIO's extension points first. */
        (void)g_proxy_resolver_get_default();
        g_io_extension_point_implement(G_TLS_BACKEND_EXTENSION_POINT_NAME, test_plain_backend_get_type(),
                                       "libsoup-test-plain", 1000);
        plain_backend_registered = 1;
    }
    return G_TYPE_CHECK_INSTANCE_TYPE(g_tls_backend_get_default(), test_plain_backend_get_type());
}

/* An HTTP/2 server made with nghttp2, over a blocking socket. Paths:
 * /h2/hello, /h2/big (1 MiB), /h2/headers/N (a response whose header
 * list is N KiB as SETTINGS_MAX_HEADER_LIST_SIZE counts it, every field
 * on the wire), /h2/indexed/N (the same, through HPACK's table). */
struct h2_stream {
    char path[256];
    guchar *body;
    size_t length, sent;
};

struct h2_state {
    struct server *server;
    int fd;
    uint32_t client_max_header_list; /* from the client's SETTINGS */
    int got_settings;
    GPtrArray *streams; /* not yet closed: freed at the end */
    int32_t waiting_id; /* /h2/after-reset, not yet answered (0: none) */
};

static void h2_stream_free(gpointer p) {
    struct h2_stream *st = p;
    g_free(st->body);
    free(st);
}

/* What the server saw of the client's SETTINGS (the last connection). */
static uint32_t h2_seen_max_header_list;
static int h2_seen_settings;
/* The cancel checks: quiet streams open (/h2/quiet, no answer at all;
 * /h2/quiet-body, its headers and 1000 bytes, then nothing), whether one
 * has sent the rest of its first bytes and is waiting, /h2/after-reset
 * waiting, and the RST_STREAM(CANCEL) frames seen on quiet streams. */
static int h2_quiet_open, h2_quiet_body_waiting, h2_after_reset_waiting, h2_quiet_resets;
/* Requests for /h2/queued whose HEADERS reached the server. */
static int h2_queued_seen;
static pthread_mutex_t h2_lock = PTHREAD_MUTEX_INITIALIZER;

static int h2_get(int *field) {
    pthread_mutex_lock(&h2_lock);
    int v = *field;
    pthread_mutex_unlock(&h2_lock);
    return v;
}

static void h2_add(int *field, int n) {
    pthread_mutex_lock(&h2_lock);
    *field += n;
    pthread_mutex_unlock(&h2_lock);
}

static nghttp2_ssize h2_read_body(nghttp2_session *session, int32_t id, uint8_t *buf, size_t length, uint32_t *flags,
                                  nghttp2_data_source *source, void *user) {
    (void)session, (void)id, (void)user;
    struct h2_stream *st = source->ptr;
    size_t n = st->length - st->sent < length ? st->length - st->sent : length;
    memcpy(buf, st->body + st->sent, n);
    st->sent += n;
    if (st->sent == st->length)
        *flags |= NGHTTP2_DATA_FLAG_EOF;
    return (nghttp2_ssize)n;
}

/* /h2/quiet-body: 1000 bytes, then nothing until the stream is reset. */
static nghttp2_ssize h2_read_quiet_body(nghttp2_session *session, int32_t id, uint8_t *buf, size_t length,
                                        uint32_t *flags, nghttp2_data_source *source, void *user) {
    (void)session, (void)id, (void)flags, (void)user;
    struct h2_stream *st = source->ptr;
    if (st->sent == 1000) {
        h2_add(&h2_quiet_body_waiting, 1);
        return NGHTTP2_ERR_DEFERRED;
    }
    size_t n = 1000 - st->sent < length ? 1000 - st->sent : length;
    memset(buf, 'q', n);
    st->sent += n;
    return (nghttp2_ssize)n;
}

static int h2_begin_headers(nghttp2_session *session, const nghttp2_frame *frame, void *user) {
    struct h2_state *state = user;
    if (frame->hd.type == NGHTTP2_HEADERS && frame->headers.cat == NGHTTP2_HCAT_REQUEST) {
        struct h2_stream *st = calloc(1, sizeof *st);
        if (!st)
            return NGHTTP2_ERR_CALLBACK_FAILURE;
        g_ptr_array_add(state->streams, st);
        nghttp2_session_set_stream_user_data(session, frame->hd.stream_id, st);
    }
    return 0;
}

static int h2_header(nghttp2_session *session, const nghttp2_frame *frame, const uint8_t *name, size_t name_length,
                     const uint8_t *value, size_t value_length, uint8_t flags, void *user) {
    (void)flags, (void)user;
    struct h2_stream *st = nghttp2_session_get_stream_user_data(session, frame->hd.stream_id);
    if (st && name_length == 5 && memcmp(name, ":path", 5) == 0 && value_length < sizeof st->path) {
        memcpy(st->path, value, value_length);
        st->path[value_length] = '\0';
    }
    return 0;
}

static void h2_respond(nghttp2_session *session, int32_t id, struct h2_stream *st, struct h2_state *state) {
    server_count_request(state->server);
    nghttp2_data_provider2 provider = {{.ptr = st}, h2_read_body};
    if (strcmp(st->path, "/h2/quiet") == 0) {
        h2_add(&h2_quiet_open, 1); /* never answered */
    } else if (strcmp(st->path, "/h2/quiet-body") == 0) {
        h2_add(&h2_quiet_open, 1);
        nghttp2_data_provider2 quiet = {{.ptr = st}, h2_read_quiet_body};
        nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0}};
        nghttp2_submit_response2(session, id, nv, 1, &quiet);
    } else if (strcmp(st->path, "/h2/queued") == 0) {
        h2_add(&h2_queued_seen, 1); /* then answered as /h2/hello */
        st->body = (guchar *)g_strdup("hello over h2");
        st->length = strlen((char *)st->body);
        nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0}};
        nghttp2_submit_response2(session, id, nv, 1, &provider);
    } else if (strcmp(st->path, "/h2/after-reset") == 0) {
        /* Answered when a quiet stream is reset (h2_frame). */
        state->waiting_id = id;
        h2_add(&h2_after_reset_waiting, 1);
    } else if (strcmp(st->path, "/h2/hello") == 0) {
        st->body = (guchar *)g_strdup("hello over h2");
        st->length = strlen((char *)st->body);
        nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0},
                           {(uint8_t *)"content-type", (uint8_t *)"text/plain", 12, 10, 0}};
        nghttp2_submit_response2(session, id, nv, 2, &provider);
    } else if (strcmp(st->path, "/h2/big") == 0) {
        st->length = 1 << 20;
        st->body = g_malloc(st->length);
        for (size_t i = 0; i < st->length; i++)
            st->body[i] = (guchar)(i * 7 + (i >> 11));
        nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0}};
        nghttp2_submit_response2(session, id, nv, 1, &provider);
    } else if (strncmp(st->path, "/h2/headers/", 12) == 0) {
        /* N KiB of fields: each "x-fill-NNNN" with a 960-byte value is
         * 11 + 960 + 32 = 1003 bytes as the limit counts it; fields are
         * added until N * 1024 is reached or passed. */
        int kib = atoi(st->path + 12);
        size_t target = (size_t)kib * 1024, counted = 32 + 7 + 3;
        size_t count = 0, cap = target / 1003 + 3;
        nghttp2_nv *nv = calloc(cap, sizeof *nv);
        char (*names)[24] = calloc(cap, 24);
        static uint8_t fill_value[960];
        memset(fill_value, 'f', sizeof fill_value);
        nv[count++] = (nghttp2_nv){(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0};
        while (counted < target && count < cap) {
            snprintf(names[count], 24, "x-fill-%04zu", count % 10000);
            /* NO_INDEX: every field on the wire, none through the table. */
            nv[count] = (nghttp2_nv){(uint8_t *)names[count], fill_value, 11, sizeof fill_value, NGHTTP2_NV_FLAG_NO_INDEX};
            counted += 11 + sizeof fill_value + 32;
            count++;
        }
        st->body = (guchar *)g_strdup("headers");
        st->length = 7;
        nghttp2_submit_response2(session, id, nv, count, &provider);
        free(nv);
        free(names);
    } else if (strncmp(st->path, "/h2/indexed/", 12) == 0) {
        /* N KiB as the limit counts it, in one field repeated: HPACK
         * sends it once and then as an index of a byte or two, so the
         * whole block is one frame. 6 + 3000 + 32 bytes a field. */
        int kib = atoi(st->path + 12);
        size_t target = (size_t)kib * 1024, counted = 32 + 7 + 3;
        size_t count = 0, cap = target / 3038 + 3;
        nghttp2_nv *nv = calloc(cap, sizeof *nv);
        static uint8_t same_value[3000];
        memset(same_value, 'i', sizeof same_value);
        nv[count++] = (nghttp2_nv){(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0};
        while (counted < target && count < cap) {
            nv[count++] = (nghttp2_nv){(uint8_t *)"x-same", same_value, 6, sizeof same_value, 0};
            counted += 6 + sizeof same_value + 32;
        }
        st->body = (guchar *)g_strdup("headers");
        st->length = 7;
        nghttp2_submit_response2(session, id, nv, count, &provider);
        free(nv);
    } else {
        nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"404", 7, 3, 0}};
        nghttp2_submit_response2(session, id, nv, 1, NULL);
    }
}

static int h2_frame(nghttp2_session *session, const nghttp2_frame *frame, void *user) {
    struct h2_state *state = user;
    if (frame->hd.type == NGHTTP2_SETTINGS && !(frame->hd.flags & NGHTTP2_FLAG_ACK)) {
        state->client_max_header_list = nghttp2_session_get_remote_settings(session, NGHTTP2_SETTINGS_MAX_HEADER_LIST_SIZE);
        state->got_settings = 1;
        pthread_mutex_lock(&h2_lock);
        h2_seen_max_header_list = state->client_max_header_list;
        h2_seen_settings = 1;
        pthread_mutex_unlock(&h2_lock);
    }
    if (frame->hd.type == NGHTTP2_RST_STREAM && frame->rst_stream.error_code == NGHTTP2_CANCEL) {
        struct h2_stream *st = nghttp2_session_get_stream_user_data(session, frame->hd.stream_id);
        if (st && strncmp(st->path, "/h2/quiet", 9) == 0) {
            h2_add(&h2_quiet_open, -1);
            h2_add(&h2_quiet_resets, 1);
            if (state->waiting_id) {
                struct h2_stream *waiting = nghttp2_session_get_stream_user_data(session, state->waiting_id);
                if (waiting) {
                    waiting->body = (guchar *)g_strdup("reset seen");
                    waiting->length = strlen((char *)waiting->body);
                    nghttp2_data_provider2 provider = {{.ptr = waiting}, h2_read_body};
                    nghttp2_nv nv[] = {{(uint8_t *)":status", (uint8_t *)"200", 7, 3, 0}};
                    nghttp2_submit_response2(session, state->waiting_id, nv, 1, &provider);
                }
                state->waiting_id = 0;
                h2_add(&h2_after_reset_waiting, -1);
            }
        }
    }
    if ((frame->hd.type == NGHTTP2_HEADERS || frame->hd.type == NGHTTP2_DATA) &&
        (frame->hd.flags & NGHTTP2_FLAG_END_STREAM)) {
        struct h2_stream *st = nghttp2_session_get_stream_user_data(session, frame->hd.stream_id);
        if (st)
            h2_respond(session, frame->hd.stream_id, st, state);
    }
    return 0;
}

static int h2_close(nghttp2_session *session, int32_t id, uint32_t code, void *user) {
    (void)code;
    struct h2_state *state = user;
    struct h2_stream *st = nghttp2_session_get_stream_user_data(session, id);
    if (st) {
        nghttp2_session_set_stream_user_data(session, id, NULL);
        g_ptr_array_remove_fast(state->streams, st);
    }
    return 0;
}

static void h2_handler(struct server *s, struct conn *c) {
    struct h2_state state = {s, c->fd, 0, 0, g_ptr_array_new_with_free_func(h2_stream_free), 0};
    nghttp2_session_callbacks *callbacks;
    nghttp2_session *session;
    nghttp2_option *option;
    nghttp2_session_callbacks_new(&callbacks);
    nghttp2_session_callbacks_set_on_begin_headers_callback(callbacks, h2_begin_headers);
    nghttp2_session_callbacks_set_on_header_callback(callbacks, h2_header);
    nghttp2_session_callbacks_set_on_frame_recv_callback(callbacks, h2_frame);
    nghttp2_session_callbacks_set_on_stream_close_callback(callbacks, h2_close);
    nghttp2_option_new(&option);
    /* Room to send the header bombs (the default stops at 64 KiB). */
    nghttp2_option_set_max_send_header_block_length(option, 1 << 21);
    nghttp2_session_server_new2(&session, callbacks, &state, option);
    nghttp2_option_del(option);
    nghttp2_session_callbacks_del(callbacks);
    /* A server given an argument takes one stream at a time. */
    nghttp2_settings_entry settings[] = {{NGHTTP2_SETTINGS_MAX_CONCURRENT_STREAMS, s->arg ? 1 : 100}};
    nghttp2_submit_settings(session, NGHTTP2_FLAG_NONE, settings, 1);
    for (;;) {
        const uint8_t *out;
        nghttp2_ssize n;
        while ((n = nghttp2_session_mem_send2(session, &out)) > 0)
            if (!write_all(c->fd, out, (size_t)n))
                goto done;
        if (n < 0 || (!nghttp2_session_want_read(session) && !nghttp2_session_want_write(session)))
            break;
        c->have = 0;
        if (!fill(c))
            break;
        if (nghttp2_session_mem_recv2(session, (const uint8_t *)c->buf, c->have) < 0)
            break;
    }
done:
    nghttp2_session_del(session);
    g_ptr_array_unref(state.streams);
}

struct h2_result {
    int done;
    GBytes *bytes;
    GError *error;
    SoupMessage *msg;
};

static void h2_sent(GObject *source, GAsyncResult *result, gpointer data) {
    struct h2_result *r = data;
    r->bytes = soup_session_send_and_read_finish(SOUP_SESSION(source), result, &r->error);
    r->done = 1;
}

/* One request over HTTP/2, asynchronously, as WebKit makes every one
 * (libsoup's HTTP/2 connection reads only for the way it was made:
 * synchronous and asynchronous requests do not share one): the body,
 * or NULL with *error. */
static GBytes *h2_fetch_cancellable(SoupSession *session, const char *path, SoupMessage **out, GCancellable *cancellable,
                                    GError **error) {
    char *uri = g_strdup_printf("https://h2.example.test%s", path);
    struct h2_result r = {0, NULL, NULL, soup_message_new("GET", uri)};
    g_free(uri);
    soup_session_send_and_read_async(session, r.msg, G_PRIORITY_DEFAULT, cancellable, h2_sent, &r);
    if (!run_until(&r.done, 120))
        printf("libsoup-test: HTTP/2 %s: no answer in 120 s\n", path);
    if (r.error)
        g_propagate_error(error, r.error);
    if (out)
        *out = r.msg;
    else
        g_object_unref(r.msg);
    return r.bytes;
}

static GBytes *h2_fetch(SoupSession *session, const char *path, SoupMessage **out, GError **error) {
    return h2_fetch_cancellable(session, path, out, NULL, error);
}

/* A request to PATH (/h2/quiet: no answer; /h2/quiet-body: its headers
 * and 1000 bytes, then nothing) cancelled once the server has gone
 * quiet, beside /h2/after-reset on the same connection, which the server
 * answers only when it gets RST_STREAM(CANCEL) for the quiet stream.
 * The cancelled request must end within a second, as cancelled, and the
 * other stream then complete: 1 if all did. Upstream ends neither until
 * the connection's read times out (60 s or more), and then fails both
 * with the connection (UPSTREAM, patch 4). */
static int h2_cancel_quiet(SoupSession *session, const char *path) {
    int resets = h2_get(&h2_quiet_resets), opened = h2_get(&h2_quiet_open), body = h2_get(&h2_quiet_body_waiting);
    int waiting = h2_get(&h2_after_reset_waiting);
    int in_body = strcmp(path, "/h2/quiet-body") == 0;
    char *uri = g_strdup_printf("https://h2.example.test%s", path);
    GCancellable *cancellable = g_cancellable_new();
    struct h2_result quiet = {0, NULL, NULL, soup_message_new("GET", uri)};
    struct h2_result other = {0, NULL, NULL, soup_message_new("GET", "https://h2.example.test/h2/after-reset")};
    g_free(uri);
    soup_session_send_and_read_async(session, quiet.msg, G_PRIORITY_DEFAULT, cancellable, h2_sent, &quiet);
    soup_session_send_and_read_async(session, other.msg, G_PRIORITY_DEFAULT, NULL, h2_sent, &other);
    /* Until the server holds both streams (and, in the body, has sent its
     * 1000 bytes and stopped), then a moment for the client to read them. */
    double end = now() + 30;
    while (now() < end && (h2_get(&h2_quiet_open) == opened || h2_get(&h2_after_reset_waiting) == waiting ||
                           (in_body && h2_get(&h2_quiet_body_waiting) == body)))
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    int held = h2_get(&h2_quiet_open) > opened && h2_get(&h2_after_reset_waiting) > waiting &&
               (!in_body || h2_get(&h2_quiet_body_waiting) > body);
    end = now() + 0.2;
    while (now() < end)
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    check(held && !quiet.done && !other.done);
    double cancelled = now();
    g_cancellable_cancel(cancellable);
    run_until(&quiet.done, 5);
    double took = now() - cancelled;
    check(quiet.done && took < 1.0 && quiet.bytes == NULL &&
          g_error_matches(quiet.error, G_IO_ERROR, G_IO_ERROR_CANCELLED));
    /* The other stream: answered once the server saw the reset. */
    run_until(&other.done, 5);
    check(other.done && other.error == NULL && bytes_are(other.bytes, "reset seen") &&
          soup_message_get_status(other.msg) == 200);
    check(h2_get(&h2_quiet_resets) == resets + 1);
    int ok = quiet.done && took < 1.0 && other.done && other.error == NULL && h2_get(&h2_quiet_resets) == resets + 1;
    if (!ok)
        printf("libsoup-test: HTTP/2 cancel on %s: %s after %.2f s; the other stream %s\n", path,
               quiet.done ? (quiet.error ? quiet.error->message : "no error") : "not ended", took,
               other.done ? (other.error ? other.error->message : "answered") : "not answered");
    g_clear_error(&quiet.error);
    g_clear_error(&other.error);
    g_clear_pointer(&quiet.bytes, g_bytes_unref);
    g_clear_pointer(&other.bytes, g_bytes_unref);
    g_object_unref(quiet.msg);
    g_object_unref(other.msg);
    g_object_unref(cancellable);
    return ok;
}

/* Against a server that takes one stream at a time: /h2/quiet holds it,
 * so a second request's HEADERS wait in nghttp2's queue. That request
 * cancelled must end at once, and its HEADERS must never be sent (the
 * patch's reset of a queued stream): 1 if all was so. */
static int h2_cancel_queued(void) {
    struct server s;
    check(server_start(&s, h2_handler, &s));
    SoupSession *session = session_for(&s, NULL);
    GError *error = NULL;
    /* The connection first, and with it the server's SETTINGS. */
    GBytes *b = h2_fetch(session, "/h2/hello", NULL, &error);
    int ok = error == NULL && bytes_are(b, "hello over h2");
    check(ok);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    int opened = h2_get(&h2_quiet_open), queued = h2_get(&h2_queued_seen), resets = h2_get(&h2_quiet_resets);
    GCancellable *holding = g_cancellable_new(), *waiting = g_cancellable_new();
    struct h2_result hold = {0, NULL, NULL, soup_message_new("GET", "https://h2.example.test/h2/quiet")};
    struct h2_result wait = {0, NULL, NULL, soup_message_new("GET", "https://h2.example.test/h2/queued")};
    soup_session_send_and_read_async(session, hold.msg, G_PRIORITY_DEFAULT, holding, h2_sent, &hold);
    double end = now() + 30;
    while (now() < end && h2_get(&h2_quiet_open) == opened)
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    soup_session_send_and_read_async(session, wait.msg, G_PRIORITY_DEFAULT, waiting, h2_sent, &wait);
    end = now() + 0.3;
    while (now() < end)
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    int held = h2_get(&h2_quiet_open) > opened && !hold.done && !wait.done && h2_get(&h2_queued_seen) == queued;
    check(held);
    double cancelled = now();
    g_cancellable_cancel(waiting);
    run_until(&wait.done, 5);
    double took = now() - cancelled;
    int ended = wait.done && took < 1.0 && g_error_matches(wait.error, G_IO_ERROR, G_IO_ERROR_CANCELLED);
    check(ended);
    /* The stream holding the slot cancelled too (its reset seen), then
     * a request on the same connection: the queued HEADERS never came. */
    g_cancellable_cancel(holding);
    run_until(&hold.done, 5);
    check(hold.done && g_error_matches(hold.error, G_IO_ERROR, G_IO_ERROR_CANCELLED));
    b = h2_fetch(session, "/h2/hello", NULL, &error);
    int after = error == NULL && bytes_are(b, "hello over h2");
    check(after);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    end = now() + 0.3;
    while (now() < end)
        if (!g_main_context_iteration(NULL, FALSE))
            g_usleep(1000);
    int never = h2_get(&h2_queued_seen) == queued && h2_get(&h2_quiet_resets) == resets + 1;
    check(never);
    check(server_get(&s, &s.connections) == 1);
    ok = ok && held && ended && after && never && server_get(&s, &s.connections) == 1;
    if (!ok) {
        printf("libsoup-test: HTTP/2 cancel of a queued request: %s after %.2f s; its HEADERS %s\n",
               wait.done ? (wait.error ? wait.error->message : "no error") : "not ended", took,
               h2_get(&h2_queued_seen) == queued ? "never sent" : "sent after the cancel");
        soup_session_abort(session);
    }
    g_clear_error(&hold.error);
    g_clear_error(&wait.error);
    g_clear_pointer(&hold.bytes, g_bytes_unref);
    g_clear_pointer(&wait.bytes, g_bytes_unref);
    g_object_unref(hold.msg);
    g_object_unref(wait.msg);
    g_object_unref(holding);
    g_object_unref(waiting);
    g_object_unref(session);
    check(server_stop(&s));
    return ok;
}

static void http2(void) {
    int registered = register_plain_backend();
    check(registered);
    if (!registered)
        return;
    struct server s;
    check(server_start(&s, h2_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    SoupMessage *msg = NULL;
    GError *error = NULL;
    GBytes *b = h2_fetch(session, "/h2/hello", &msg, &error);
    check(error == NULL && bytes_are(b, "hello over h2") && soup_message_get_status(msg) == 200 &&
          soup_message_get_http_version(msg) == SOUP_HTTP_2_0);
    if (error)
        printf("libsoup-test: HTTP/2: %s\n", error->message);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);
    /* The client's SETTINGS carried the patch's header list limit. */
    pthread_mutex_lock(&h2_lock);
    check(h2_seen_settings && h2_seen_max_header_list == 262144);
    pthread_mutex_unlock(&h2_lock);

    b = h2_fetch(session, "/h2/big", &msg, &error);
    gsize n = 0;
    const guchar *d = b ? g_bytes_get_data(b, &n) : NULL;
    int right = error == NULL && d && n == (1u << 20);
    for (size_t i = 0; right && i < n; i++)
        right = d[i] == (guchar)(i * 7 + (i >> 11));
    check(right);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    b = h2_fetch(session, "/h2/missing", &msg, &error);
    check(error == NULL && b && soup_message_get_status(msg) == 404);
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    g_clear_object(&msg);

    /* Eight at once, multiplexed on the one connection. */
    struct h2_result results[8];
    memset(results, 0, sizeof results);
    for (int i = 0; i < 8; i++) {
        results[i].msg = soup_message_new("GET", i % 2 ? "https://h2.example.test/h2/big" : "https://h2.example.test/h2/hello");
        soup_session_send_and_read_async(session, results[i].msg, G_PRIORITY_DEFAULT, NULL, h2_sent, &results[i]);
    }
    int all = 0;
    double end = now() + 120;
    while (!all && now() < end) {
        g_main_context_iteration(NULL, TRUE);
        all = 1;
        for (int i = 0; i < 8; i++)
            all &= results[i].done;
    }
    right = all;
    for (int i = 0; i < 8 && all; i++) {
        right &= results[i].error == NULL && results[i].bytes &&
                 g_bytes_get_size(results[i].bytes) == (i % 2 ? 1u << 20 : 13) &&
                 soup_message_get_http_version(results[i].msg) == SOUP_HTTP_2_0;
    }
    check(right);
    for (int i = 0; i < 8; i++) {
        g_clear_error(&results[i].error);
        g_clear_pointer(&results[i].bytes, g_bytes_unref);
        g_clear_object(&results[i].msg);
    }
    check(server_get(&s, &s.connections) == 1 && server_get(&s, &s.requests) == 11);

    /* A stream cancelled once its headers came, its body on the way: it
     * ends at once, and the connection goes on. */
    GCancellable *cancellable = g_cancellable_new();
    struct h2_result slow = {0, NULL, NULL, soup_message_new("GET", "https://h2.example.test/h2/big")};
    g_signal_connect_swapped(slow.msg, "got-headers", G_CALLBACK(g_cancellable_cancel), cancellable);
    double started = now();
    soup_session_send_and_read_async(session, slow.msg, G_PRIORITY_DEFAULT, cancellable, h2_sent, &slow);
    run_until(&slow.done, 120);
    check(slow.done && slow.bytes == NULL && g_error_matches(slow.error, G_IO_ERROR, G_IO_ERROR_CANCELLED) &&
          now() - started < 10);
    g_clear_error(&slow.error);
    g_clear_object(&slow.msg);
    g_object_unref(cancellable);
    b = h2_fetch(session, "/h2/hello", NULL, &error);
    check(error == NULL && bytes_are(b, "hello over h2"));
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    check(server_get(&s, &s.connections) == 1);

    /* Cancelled while the server is quiet (patch 4), before the headers
     * and in the body: each ends within a second, as cancelled. */
    int quiet_ok = h2_cancel_quiet(session, "/h2/quiet");
    quiet_ok &= h2_cancel_quiet(session, "/h2/quiet-body");
    b = h2_fetch(session, "/h2/hello", NULL, &error);
    check(error == NULL && bytes_are(b, "hello over h2"));
    g_clear_error(&error);
    g_clear_pointer(&b, g_bytes_unref);
    check(server_get(&s, &s.connections) == 1 && h2_get(&h2_quiet_resets) == 2);

    if (!quiet_ok)
        soup_session_abort(session); /* what is left of a failed check */
    g_object_unref(session);
    check(server_stop(&s));

    h2_cancel_queued();
}

/* ---- 4. WebSockets ---- */

/* The server's side: how it behaves after the handshake. */
enum ws_mode {
    WS_ECHO,      /* echo one text and one binary message, then close 1000 */
    WS_BAD_ACCEPT,/* a wrong Sec-WebSocket-Accept */
    WS_FRAME,     /* send ws_bad_frame, then read the client's close */
};

struct ws_case {
    enum ws_mode mode;
    const guchar *frame; /* WS_FRAME: the raw frame */
    size_t frame_length;
    int close_code; /* what the client's close frame said (-1: none) */
    int echoed;     /* WS_ECHO: messages echoed */
};

static void ws_accept_key(const char *key, char *out, size_t size) {
    GChecksum *sha = g_checksum_new(G_CHECKSUM_SHA1);
    g_checksum_update(sha, (const guchar *)key, (gssize)strlen(key));
    g_checksum_update(sha, (const guchar *)"258EAFA5-E914-47DA-95CA-C5AB0DC85B11", 36);
    guint8 digest[20];
    gsize length = sizeof digest;
    g_checksum_get_digest(sha, digest, &length);
    g_checksum_free(sha);
    char *b64 = g_base64_encode(digest, length);
    g_strlcpy(out, b64, size);
    g_free(b64);
}

/* One client frame (masked, as a client's must be): its opcode and the
 * unmasked payload (g_malloc'd); -1 if it was not well formed. */
static int ws_read_frame(struct conn *c, guchar **payload, size_t *length) {
    guchar head[2];
    if (!read_exact(c, head, 2))
        return -1;
    uint64_t n = head[1] & 0x7f;
    if (n == 126) {
        guchar e[2];
        if (!read_exact(c, e, 2))
            return -1;
        n = (uint64_t)e[0] << 8 | e[1];
    } else if (n == 127) {
        guchar e[8];
        if (!read_exact(c, e, 8))
            return -1;
        n = 0;
        for (int i = 0; i < 8; i++)
            n = n << 8 | e[i];
    }
    if (!(head[1] & 0x80) || n > (16u << 20))
        return -1;
    guchar mask[4];
    if (!read_exact(c, mask, 4))
        return -1;
    *payload = g_malloc(n + 1);
    if (!read_exact(c, *payload, n)) {
        g_free(*payload);
        return -1;
    }
    for (uint64_t i = 0; i < n; i++)
        (*payload)[i] ^= mask[i % 4];
    (*payload)[n] = 0;
    *length = n;
    return head[0] & 0x0f;
}

static void ws_send_frame(int fd, int opcode, const void *payload, size_t length) {
    guchar head[10];
    size_t h = 0;
    head[h++] = (guchar)(0x80 | opcode);
    if (length < 126)
        head[h++] = (guchar)length;
    else if (length < 65536) {
        head[h++] = 126;
        head[h++] = (guchar)(length >> 8);
        head[h++] = (guchar)length;
    } else {
        head[h++] = 127;
        for (int i = 7; i >= 0; i--)
            head[h++] = (guchar)((uint64_t)length >> (8 * i));
    }
    write_all(fd, head, h);
    write_all(fd, payload, length);
}

static void ws_handler(struct server *s, struct conn *c) {
    struct ws_case *k = s->arg;
    struct request r;
    if (!read_request(c, &r))
        return;
    server_count_request(s);
    char key[128], accept[64];
    header_value(&r, "Sec-WebSocket-Key", key, sizeof key);
    request_clear(&r);
    ws_accept_key(key, accept, sizeof accept);
    if (k->mode == WS_BAD_ACCEPT)
        accept[0] = accept[0] == 'A' ? 'B' : 'A';
    writef(c->fd, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: %s\r\n\r\n",
           accept);
    if (k->mode == WS_BAD_ACCEPT) {
        drain(c);
        return;
    }
    if (k->mode == WS_FRAME)
        write_all(c->fd, k->frame, k->frame_length);
    /* Echo data frames; at the client's close, note its code and answer. */
    for (;;) {
        guchar *payload;
        size_t length;
        int opcode = ws_read_frame(c, &payload, &length);
        if (opcode < 0)
            break;
        if (opcode == 8) {
            k->close_code = length >= 2 ? payload[0] << 8 | payload[1] : 1005;
            ws_send_frame(c->fd, 8, payload, length >= 2 ? 2 : 0);
            g_free(payload);
            break;
        }
        if (k->mode == WS_ECHO && (opcode == 1 || opcode == 2)) {
            ws_send_frame(c->fd, opcode, payload, length);
            k->echoed++;
        }
        g_free(payload);
    }
    drain(c);
}

struct ws_client {
    SoupWebsocketConnection *ws;
    GError *error;
    int connected, closed, messages;
    int error_code; /* the "error" signal's, -1 if none */
    GBytes *last;
    int last_type;
};

static void ws_connected(GObject *source, GAsyncResult *result, gpointer data) {
    struct ws_client *w = data;
    w->ws = soup_session_websocket_connect_finish(SOUP_SESSION(source), result, &w->error);
    w->connected = 1;
}
static void ws_message(SoupWebsocketConnection *ws, gint type, GBytes *message, gpointer data) {
    (void)ws;
    struct ws_client *w = data;
    w->messages++;
    if (w->last)
        g_bytes_unref(w->last);
    w->last = g_bytes_ref(message);
    w->last_type = type;
}
static void ws_error(SoupWebsocketConnection *ws, GError *error, gpointer data) {
    (void)ws;
    struct ws_client *w = data;
    if (w->error_code < 0 && error->domain == SOUP_WEBSOCKET_ERROR)
        w->error_code = error->code;
}
static void ws_closed(SoupWebsocketConnection *ws, gpointer data) {
    (void)ws;
    ((struct ws_client *)data)->closed = 1;
}

/* Connects to a server for case K; the client (w->ws NULL on a failed
 * handshake, with w->error). */
static void ws_connect(struct server *s, SoupSession *session, struct ws_client *w) {
    memset(w, 0, sizeof *w);
    w->error_code = -1;
    (void)s;
    SoupMessage *msg = soup_message_new("GET", "http://ws.example.test/socket");
    soup_session_websocket_connect_async(session, msg, NULL, NULL, G_PRIORITY_DEFAULT, NULL, ws_connected, w);
    g_object_unref(msg);
    run_until(&w->connected, 60);
    if (w->ws) {
        g_signal_connect(w->ws, "message", G_CALLBACK(ws_message), w);
        g_signal_connect(w->ws, "closed", G_CALLBACK(ws_closed), w);
        g_signal_connect(w->ws, "error", G_CALLBACK(ws_error), w);
    }
}

static void ws_done(struct ws_client *w) {
    g_clear_object(&w->ws);
    g_clear_error(&w->error);
    g_clear_pointer(&w->last, g_bytes_unref);
}

static void websockets(void) {
    struct ws_case k = {WS_ECHO, NULL, 0, -1, 0};
    struct server s;
    check(server_start(&s, ws_handler, &k));
    SoupSession *session = session_for(&s, NULL);
    struct ws_client w;
    ws_connect(&s, session, &w);
    check(w.ws && w.error == NULL && soup_websocket_connection_get_state(w.ws) == SOUP_WEBSOCKET_STATE_OPEN);
    if (w.ws) {
        soup_websocket_connection_send_text(w.ws, "a text message");
        run_until_count(&w.messages, 1, 60);
        check(w.messages == 1 && w.last_type == SOUP_WEBSOCKET_DATA_TEXT && bytes_are(w.last, "a text message"));
        /* 100 000 bytes of binary: a 64-bit length frame each way. */
        guchar *big = g_malloc(100000);
        for (int i = 0; i < 100000; i++)
            big[i] = (guchar)(i * 13);
        soup_websocket_connection_send_binary(w.ws, big, 100000);
        run_until_count(&w.messages, 2, 60);
        gsize n = 0;
        const guchar *d = w.last ? g_bytes_get_data(w.last, &n) : NULL;
        check(w.messages == 2 && w.last_type == SOUP_WEBSOCKET_DATA_BINARY && d && n == 100000 && memcmp(d, big, n) == 0);
        g_free(big);
        soup_websocket_connection_close(w.ws, SOUP_WEBSOCKET_CLOSE_NORMAL, "done");
        run_until(&w.closed, 60);
        check(w.closed && soup_websocket_connection_get_close_code(w.ws) == SOUP_WEBSOCKET_CLOSE_NORMAL);
    }
    ws_done(&w);
    g_object_unref(session);
    check(server_stop(&s));
    check(k.echoed == 2 && k.close_code == 1000);

    /* A wrong accept key: the handshake is refused. */
    struct ws_case bad = {WS_BAD_ACCEPT, NULL, 0, -1, 0};
    check(server_start(&s, ws_handler, &bad));
    session = session_for(&s, NULL);
    ws_connect(&s, session, &w);
    check(w.ws == NULL && g_error_matches(w.error, SOUP_WEBSOCKET_ERROR, SOUP_WEBSOCKET_ERROR_BAD_HANDSHAKE));
    ws_done(&w);
    g_object_unref(session);
    check(server_stop(&s));
}

/* ---- 5. hostile servers ---- */

/* A response head of HEADER_BYTES in fields of 1000 bytes, then "ok". */
static void header_bomb_handler(struct server *s, struct conn *c) {
    size_t total = *(size_t *)s->arg;
    struct request r;
    if (!read_request(c, &r))
        return;
    request_clear(&r);
    server_count_request(s);
    writef(c->fd, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n");
    char line[1001];
    memset(line, 'v', sizeof line);
    memcpy(line, "X-Fill: ", 8);
    line[998] = '\r';
    line[999] = '\n';
    for (size_t sent = 0; sent + 1000 <= total; sent += 1000)
        if (!write_all(c->fd, line, 1000))
            return;
    writef(c->fd, "\r\nok");
    drain(c);
}

/* A chunked response whose chunk length line is BAD. */
static void bad_chunk_handler(struct server *s, struct conn *c) {
    const char *bad = s->arg;
    struct request r;
    if (!read_request(c, &r))
        return;
    request_clear(&r);
    writef(c->fd, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n%s\r\nsome data", bad);
    shutdown(c->fd, SHUT_WR);
    drain(c);
}

/* A chunked response whose body is exactly the argument. */
static void chunked_body_handler(struct server *s, struct conn *c) {
    struct request r;
    if (!read_request(c, &r))
        return;
    request_clear(&r);
    writef(c->fd, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n%s", (const char *)s->arg);
    drain(c);
}

static void http1_hostile(void) {
    /* Header blocks: 90 000 bytes pass, past 100 KiB is refused. */
    size_t sizes[] = {90000, 103000, 4000000};
    for (size_t i = 0; i < G_N_ELEMENTS(sizes); i++) {
        struct server s;
        check(server_start(&s, header_bomb_handler, &sizes[i]));
        SoupSession *session = session_for(&s, NULL);
        GError *error = NULL;
        GBytes *b = fetch(session, "GET", "http://bomb.example.test/", NULL, NULL, &error);
        if (sizes[i] < 100 * 1024)
            check(error == NULL && bytes_are(b, "ok"));
        else
            check(b == NULL && g_error_matches(error, G_IO_ERROR, G_IO_ERROR_PARTIAL_INPUT));
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
        g_object_unref(session);
        check(server_stop(&s));
    }
    /* Chunk lengths: past 63 bits, a sign, a space, not hex, a line past
     * 128 bytes, and 2^63 - 1 with the connection then ended. */
    static const struct {
        const char *line;
        GIOErrorEnum code;
    } chunks[] = {
        {"FFFFFFFFFFFFFFFFFFFFFFFF", G_IO_ERROR_MESSAGE_TOO_LARGE},
        {"8000000000000000", G_IO_ERROR_MESSAGE_TOO_LARGE},
        {"-1", G_IO_ERROR_INVALID_ARGUMENT},
        {" 5", G_IO_ERROR_INVALID_ARGUMENT},
        {"+5", G_IO_ERROR_INVALID_ARGUMENT},
        {"5 ", G_IO_ERROR_INVALID_ARGUMENT},
        {"zz", G_IO_ERROR_INVALID_ARGUMENT},
        {"1111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111"
         "11111111111111111111111111111111111111111",
         G_IO_ERROR_PARTIAL_INPUT},
        {"7FFFFFFFFFFFFFFF", G_IO_ERROR_PARTIAL_INPUT},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(chunks); i++) {
        struct server s;
        check(server_start(&s, bad_chunk_handler, (void *)chunks[i].line));
        SoupSession *session = session_for(&s, NULL);
        GError *error = NULL;
        GBytes *b = fetch(session, "GET", "http://chunks.example.test/", NULL, NULL, &error);
        int right = b == NULL && g_error_matches(error, G_IO_ERROR, chunks[i].code);
        if (!right)
            printf("libsoup-test: chunk length \"%.20s\": %s\n", chunks[i].line, error ? error->message : "no error");
        check(right);
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
        g_object_unref(session);
        check(server_stop(&s));
    }
    /* A chunk length with "0x" before it is taken (strtoull's base 16
     * reads the prefix; RFC 9112 allows hex digits alone): upstream's,
     * on UPSTREAM's list; pinned so that a fix shows. */
    {
        struct server s;
        check(server_start(&s, chunked_body_handler, "2\r\nok\r\n0x2\r\nOK\r\n0\r\n\r\n"));
        SoupSession *session = session_for(&s, NULL);
        GError *error = NULL;
        GBytes *b = fetch(session, "GET", "http://chunks.example.test/", NULL, NULL, &error);
        check(error == NULL && bytes_are(b, "okOK"));
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
        g_object_unref(session);
        check(server_stop(&s));
    }
    /* A redirect loop: given up after 20 redirects, the 21st request's
     * answer refused. */
    struct server s;
    check(server_start(&s, http1_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    GError *error = NULL;
    GBytes *b = fetch(session, "GET", "http://loop.example.test/loop/0", NULL, NULL, &error);
    check(b == NULL && g_error_matches(error, SOUP_SESSION_ERROR, SOUP_SESSION_ERROR_TOO_MANY_REDIRECTS));
    g_clear_error(&error);
    g_object_unref(session);
    check(server_stop(&s));
    check(server_get(&s, &s.requests) == 21);
}

/* A 64 MiB bomb read as a stream (the way a caller bounds its memory),
 * 64 KiB at a time: every byte counted and zero; then the same bomb
 * stopped after its first 1 MiB, closed at once. */
static void bombs(void) {
    const size_t size = 64u << 20;
    size_t gz_length, br_length;
    guchar *gz = gzip_zeros(size, &gz_length);
    guchar *zeros = g_malloc0(size);
    guchar *br = brotli_of(zeros, size, 1, &br_length);
    g_free(zeros);
    check(gz && br && gz_length < size / 500 && br_length < size / 500);
    struct coded cases[] = {{"gzip", gz, gz_length, 0}, {"br", br, br_length, 1}};
    for (size_t i = 0; i < G_N_ELEMENTS(cases); i++) {
        struct server s;
        check(server_start(&s, coded_handler, &cases[i]));
        SoupSession *session = session_for(&s, NULL);
        for (int partial = 0; partial <= 1; partial++) {
            SoupMessage *msg = soup_message_new("GET", "http://bomb.example.test/");
            GError *error = NULL;
            GInputStream *in = soup_session_send(session, msg, NULL, &error);
            check(in != NULL && error == NULL);
            static guchar buf[1 << 16];
            size_t total = 0;
            int zero = 1;
            while (in) {
                gssize n = g_input_stream_read(in, buf, sizeof buf, NULL, &error);
                if (n <= 0)
                    break;
                for (gssize j = 0; j < n; j++)
                    zero &= buf[j] == 0;
                total += (size_t)n;
                if (partial && total >= (1u << 20))
                    break;
            }
            if (partial)
                check(error == NULL && zero && total >= (1u << 20) && total < size);
            else
                check(error == NULL && zero && total == size);
            if (in) {
                double started = now();
                g_input_stream_close(in, NULL, NULL);
                check(now() - started < 10);
                g_object_unref(in);
            }
            g_clear_error(&error);
            g_object_unref(msg);
        }
        g_object_unref(session);
        check(server_stop(&s));
    }
    g_free(gz);
    g_free(br);
}

/* HTTP/2's header blocks. Through HPACK's table (one frame): 250 KiB as
 * the limit counts it passes, 300 KiB is refused - the patch's
 * SETTINGS_MAX_HEADER_LIST_SIZE of 262144; without it nghttp2 takes any.
 * On the wire: 100 KiB passes (a HEADERS frame and 6 CONTINUATIONs);
 * 300 KiB needs 19 frames, past nghttp2's 8 CONTINUATIONs, which ends
 * the connection - and the request fails at once (the patch's io_read:
 * upstream leaves it waiting for ever). */
static void http2_hostile(void) {
    if (!register_plain_backend()) {
        check(0);
        return;
    }
    static const struct {
        const char *path;
        int passes;
    } cases[] = {
        {"/h2/indexed/250", 1},
        {"/h2/indexed/300", 0},
        {"/h2/headers/100", 1},
        {"/h2/headers/300", 0},
        {"/h2/hello", 1}, /* and a new connection after that one */
    };
    struct server s;
    check(server_start(&s, h2_handler, NULL));
    SoupSession *session = session_for(&s, NULL);
    for (size_t i = 0; i < G_N_ELEMENTS(cases); i++) {
        SoupMessage *msg = NULL;
        GError *error = NULL;
        double started = now();
        GBytes *b = h2_fetch(session, cases[i].path, &msg, &error);
        if (cases[i].passes)
            check(error == NULL && b && soup_message_get_status(msg) == 200 && soup_message_get_http_version(msg) == SOUP_HTTP_2_0);
        else
            check(b == NULL && error != NULL && now() - started < 30);
        if (error)
            printf("libsoup-test: HTTP/2 %s: %s\n", cases[i].path, error->message);
        g_clear_error(&error);
        g_clear_pointer(&b, g_bytes_unref);
        g_clear_object(&msg);
    }
    g_object_unref(session);
    check(server_stop(&s));
}

/* Bad frames from a WebSocket server, and the close code the client
 * answers each with. */
static void websocket_hostile(void) {
    static const guchar masked[] = {0x81, 0x85, 1, 2, 3, 4, 'h' ^ 1, 'e' ^ 2, 'l' ^ 3, 'l' ^ 4, 'o' ^ 1};
    static const guchar reserved[] = {0xc1, 0x02, 'h', 'i'};
    static const guchar opcode[] = {0x83, 0x02, 'h', 'i'};
    static const guchar fragmented_ping[] = {0x09, 0x00};
    static const guchar bad_utf8[] = {0x81, 0x04, 0xff, 0xfe, 0xc0, 0x80};
    /* 2^62 bytes announced, and 200 000 (past the 128 KiB default). */
    static const guchar huge[] = {0x82, 0x7f, 0x40, 0, 0, 0, 0, 0, 0, 0};
    static const guchar big[] = {0x82, 0x7f, 0, 0, 0, 0, 0, 0x03, 0x0d, 0x40};
    guchar long_ping[4 + 126]; /* FIN and ping, length 126 in 16 bits, the payload */
    long_ping[0] = 0x89;
    long_ping[1] = 126;
    long_ping[2] = 0;
    long_ping[3] = 126;
    memset(long_ping + 4, 'p', 126);
    /* CODE is the client's error and its close frame's; a payload past
     * the limit is closed at once, with no close frame (-1). */
    static const struct {
        const char *what;
        const guchar *frame;
        size_t length;
        int code, sent;
    } cases[] = {
        {"a masked frame from the server", masked, sizeof masked, 1002, 1002},
        {"reserved bits", reserved, sizeof reserved, 1002, 1002},
        {"an unknown opcode", opcode, sizeof opcode, 1002, 1002},
        {"a fragmented ping", fragmented_ping, sizeof fragmented_ping, 1002, 1002},
        {"text that is not UTF-8", bad_utf8, sizeof bad_utf8, 1007, 1007},
        {"a 2^62-byte payload", huge, sizeof huge, 1009, -1},
        {"a 200 000-byte payload", big, sizeof big, 1009, -1},
        {"a ping of 126 bytes", NULL, 0, 1002, 1002},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(cases); i++) {
        struct ws_case k = {WS_FRAME, cases[i].frame ? cases[i].frame : long_ping,
                            cases[i].frame ? cases[i].length : sizeof long_ping, -1, 0};
        struct server s;
        check(server_start(&s, ws_handler, &k));
        SoupSession *session = session_for(&s, NULL);
        struct ws_client w;
        ws_connect(&s, session, &w);
        check(w.ws != NULL);
        if (w.ws)
            run_until(&w.closed, 60);
        int error_code = w.error_code;
        ws_done(&w);
        g_object_unref(session);
        check(server_stop(&s));
        int right = error_code == cases[i].code && k.close_code == cases[i].sent;
        if (!right)
            printf("libsoup-test: WebSocket, %s: error %d, close frame %d; %d and %d expected\n", cases[i].what, error_code,
                   k.close_code, cases[i].code, cases[i].sent);
        check(right);
    }
}

#ifndef LIBSOUP_TEST_HOST
/* ---- 1. upstream's tests ---- */

struct upstream {
    const char *name;
    int passed, skipped;
    /* Test paths TheTaaJ cannot run, skipped by name. */
    const char *skip[32];
};

/* Why each skip (the reasons by name):
 *   CURL      runs curl, which the test disk has not
 *   TLS       needs an HTTPS test server: TheTaaJ has no TLS backend for
 *             GIO yet (HTTPS is untested until it has)
 *   TCP       the test makes its own TCP listener or connection, outside
 *             test-utils (a test program has no `net`)
 *   MEMORY    holds more than the boot's 512 MB machine has: 1.5 GiB
 *             (http2-body-stream's two 512 MiB buffers and a copy) or
 *             2 GiB (logger's log of one response body)
 * Not run: http2-test (HTTP/2 only through TLS ALPN; part 3 reaches it
 * with the pass-through stream), websocket-test (its servers are its
 * own TCP listeners; part 4 and 5 cover the client), redirect-test (its
 * two servers live for the whole program, and every session goes to the
 * last; part 2 covers redirects), server-auth-test
 * (curl in every path), ssl-test (TLS in every path),
 * proxy-auth-cache-test (proxies: the patch's connectable gives no
 * GProxyAddress, so no request goes through a proxy, and two of its
 * three paths run two servers at once; run as it is, its credential-leak
 * checks would pass with nothing checked),
 * server-mem-limit-test (its main sets RLIMIT_DATA to 2 GiB and asserts
 * that it worked; TheTaaJ's setrlimit only lowers the space's memory
 * limit, EPERM, and the machine has 512 MB), auth-test,
 * connection-test and proxy-test (Apache). */
static const struct upstream upstream_programs[] = {
    {"cache-test", 8, 0, {NULL}},
    {"chunk-io-test", 1, 0, {NULL}},
    {"coding-test", 19, 7, {NULL}},
    {"context-test", 2, 0, {NULL}},
    {"continue-test", 12, 0, {NULL}},
    {"cookies-test", 33, 0, {NULL}},
    {"date-test", 87, 0, {NULL}},
    {"decompressor-test", 4, 0, {NULL}},
    {"digest-algorithms-test", 10, 0, {NULL}},
    {"digest-nonce-replay-test", 1, 0, {NULL}},
    {"forms-test", 3, 3, {"/forms/hello/curl", "/forms/md5/curl", NULL}}, /* CURL */
    {"header-parsing-test", 12, 0, {NULL}},
    {"hsts-test", 6, 27, {/* TLS */
                          "/hsts/case-insensitive-header", "/hsts/basic", "/hsts/expire", "/hsts/delete", "/hsts/replace",
                          "/hsts/update", "/hsts/set_and_delete", "/hsts/no_hsts_header", "/hsts/persistency",
                          "/hsts/subdomains", "/hsts/superdomain", "/hsts/multiple-headers", "/hsts/redirect-to-insecure",
                          "/hsts/upgraded-sts-header", "/hsts/tls-errors", "/hsts/missing-values", "/hsts/invalid-values",
                          "/hsts/invalid-max-age", "/hsts/extra-values", "/hsts/duplicated-directives",
                          "/hsts/case-insensitive-directives", "/hsts/optional-quotations", "/hsts/huge-max-age",
                          "/hsts/ip-address", "/hsts/utf8-address", "/hsts/session-policy", "/hsts/cancel-on-enforced",
                          NULL}},
    {"hsts-db-test", 1, 7, {/* TLS */
                            "/hsts-db/basic", "/hsts-db/subdomains", "/hsts-db/large-max-age", "/hsts-db/host-case",
                            "/hsts-db/century", "/hsts-db/huge-max-age", "/hsts-db/huge-expiry", NULL}},
    {"http2-body-stream-test", 4, 1, {"/body_stream/large_data", NULL}}, /* MEMORY */
    {"logger-test", 6, 1, {"/logger/long-invalid-body-length", NULL}}, /* MEMORY */
    {"misc-test", 20, 0, {NULL}},
    {"multipart-test", 12, 0, {NULL}},
    {"multithread-test", 8, 13, {NULL}},
    {"no-ssl-test", 1, 0, {NULL}},
    {"ntlm-test", 14, 8, {NULL}},
    {"range-test", 4, 0, {NULL}},
    {"request-body-test", 18, 0, {NULL}},
    {"samesite-test", 16, 0, {NULL}},
    {"server-test", 11, 11, {"/server/ipv6", "/server/early-response-expect-continue", "/server/bad-host-header", /* TCP */
                             "/server/chunked", "/server/multiple-content-length",                                   /* TCP */
                             "/server/multi/port", "/server/multi/family",                                           /* TCP */
                             "/server/import/gsocket", "/server/import/fd", NULL}},                                  /* TCP */
    {"session-test", 7, 0, {NULL}},
    {"sniffing-test", 38, 0, {NULL}},
    {"streaming-test", 4, 0, {NULL}},
    {"timeout-test", 2, 2, {NULL}},
    {"tld-test", 2, 0, {NULL}},
    {"unix-socket-test", 1, 0, {NULL}},
    {"uri-parsing-test", 5, 0, {NULL}},
};

/* How long one upstream program may take (emulated AArch64 is about ten
 * times slower than x86-64 with KVM). */
#if defined(__aarch64__)
#define UPSTREAM_SECONDS 1200
#else
#define UPSTREAM_SECONDS 240
#endif

/* Runs upstream/NAME by its absolute path, as Meson runs it, with
 * G_TEST_SRCDIR and G_TEST_BUILDDIR naming that directory (upstream's
 * tests find their files there), ARGS after it, its output in OUT; its
 * exit code, or -1 if it did not start or exit. */
static int run_program(const char *name, char *const *args_in, const char *out) {
    static char home[PATH_MAX];
    if (!home[0] && !getcwd(home, sizeof home))
        return -1;
    char path[PATH_MAX + 128], dir_path[PATH_MAX + 64];
    snprintf(dir_path, sizeof dir_path, "%s/upstream", strcmp(home, "/") == 0 ? "" : home);
    snprintf(path, sizeof path, "%s/%s", dir_path, name);
    char *args[80];
    int n = 0;
    args[n++] = path;
    for (int i = 0; args_in[i] && n < 79; i++)
        args[n++] = args_in[i];
    args[n] = NULL;
    char src_var[PATH_MAX + 80], build_var[PATH_MAX + 80];
    snprintf(src_var, sizeof src_var, "G_TEST_SRCDIR=%s", dir_path);
    snprintf(build_var, sizeof build_var, "G_TEST_BUILDDIR=%s", dir_path);
    char *env[64];
    int e = 0;
    for (char **v = environ; *v && e < 60; v++)
        if (strncmp(*v, "G_TEST_SRCDIR=", 14) != 0 && strncmp(*v, "G_TEST_BUILDDIR=", 16) != 0)
            env[e++] = *v;
    env[e++] = src_var;
    env[e++] = build_var;
    env[e] = NULL;
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, out, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    for (int waited = 0;; waited++) {
        pid_t ended = waitpid(child, &status, WNOHANG);
        if (ended == child)
            break;
        if (ended != 0 || waited >= UPSTREAM_SECONDS * 10) {
            kill(child, SIGKILL);
            waitpid(child, &status, 0);
            printf("libsoup-test: upstream %s stopped after %d s\n", name, UPSTREAM_SECONDS);
            return -1;
        }
        usleep(100000);
    }
    if (!WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

/* Counts OUT's TAP results: "ok" (a "# SKIP" one skipped), "not ok" (a
 * "# TODO" one skipped). */
static void count_tap(const char *out, int *passed, int *skipped, int *failed) {
    *passed = *skipped = *failed = 0;
    FILE *f = fopen(out, "r");
    if (!f)
        return;
    char line[4096];
    while (fgets(line, sizeof line, f)) {
        if (strncmp(line, "not ok", 6) == 0) {
            if (strstr(line, "# TODO"))
                (*skipped)++;
            else
                (*failed)++;
        } else if (strncmp(line, "ok ", 3) == 0) {
            if (strstr(line, "# SKIP"))
                (*skipped)++;
            else
                (*passed)++;
        }
    }
    fclose(f);
}

/* The first lines of OUT that say why it failed. */
static void show_failure(const char *out) {
    FILE *f = fopen(out, "r");
    if (!f)
        return;
    char line[1024];
    int shown = 0;
    while (fgets(line, sizeof line, f) && shown < 8)
        if (strstr(line, "ERROR") || strstr(line, "CRITICAL") || strstr(line, "Bail out") ||
            strncmp(line, "not ok", 6) == 0) {
            line[strcspn(line, "\n")] = '\0';
            printf("  | %s\n", line);
            shown++;
        }
    fclose(f);
}

static void upstream(void) {
    check(mkdir("out", 0755) == 0 || errno == EEXIST);
    int all_passed = 0, all_skipped = 0;
    for (size_t i = 0; i < G_N_ELEMENTS(upstream_programs); i++) {
        const struct upstream *u = &upstream_programs[i];
        char *args[2 + 2 * G_N_ELEMENTS(u->skip)];
        int n = 0;
        args[n++] = "--tap";
        for (int k = 0; u->skip[k]; k++) {
            args[n++] = "-s";
            args[n++] = (char *)u->skip[k];
        }
        args[n] = NULL;
        char out[160];
        snprintf(out, sizeof out, "out/%s.tap", u->name);
        double started = now();
        int code = run_program(u->name, args, out);
        int passed, skipped, failed;
        count_tap(out, &passed, &skipped, &failed);
        all_passed += passed;
        all_skipped += skipped;
        printf("libsoup-test: upstream %s: exit %d, %d passed, %d skipped, %d failed (%.1f s)\n", u->name, code, passed,
               skipped, failed, now() - started);
        int right = code == 0 && failed == 0 && passed == u->passed && skipped == u->skipped;
        check(right);
        if (!right) {
            printf("libsoup-test: upstream %s: %d passed and %d skipped were expected\n", u->name, u->passed, u->skipped);
            show_failure(out);
        }
    }
    printf("libsoup-test: upstream: %d passed, %d skipped\n", all_passed, all_skipped);
}
#endif

int main(int argc, char **argv) {
    port_start();
    signal(SIGPIPE, SIG_IGN);
    printf("libsoup-test: libsoup %u.%u.%u\n", soup_get_major_version(), soup_get_minor_version(), soup_get_micro_version());
    check(soup_get_major_version() == 3 && soup_get_minor_version() == 8 && soup_get_micro_version() == 2);
#ifndef LIBSOUP_TEST_HOST
    upstream();
#endif
    struct {
        const char *name;
        void (*run)(void);
    } parts[] = {
        {"requests", requests},
        {"redirects", redirects},
        {"cookies", cookies},
        {"codings", codings},
        {"cancel and timeout", cancel_and_timeout},
        {"http2", http2},
        {"websockets", websockets},
        {"http1 hostile", http1_hostile},
        {"bombs", bombs},
        {"http2 hostile", http2_hostile},
        {"websocket hostile", websocket_hostile},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(parts); i++) {
        /* Parts named on the command line alone, if any are. */
        int wanted = argc < 2;
        for (int a = 1; a < argc; a++)
            wanted |= strcmp(argv[a], parts[i].name) == 0;
        if (!wanted)
            continue;
        int before = port_checks, failed = port_failed;
        double started = now();
        parts[i].run();
        printf("libsoup-test: %s: %d checks, %d failed, %.1f s\n", parts[i].name, port_checks - before,
               port_failed - failed, now() - started);
    }
    return port_done();
}
