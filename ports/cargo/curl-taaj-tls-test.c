/* curl-taaj-tls-test.c - curl's TLS for TheTaaJ (curl-taaj-tls.c,
 * k261-tls-1) driven through libcurl on the host, against
 * tools/cargo-https-host.py (tools/curl-taaj-tls-test.sh runs it).
 *
 *   usage: curl-taaj-tls-test PORT DIR
 *
 * DIR has ca.pem, other.pem (a CA that signed nothing here), certs/ (the
 * test CA as ca.der), empty/ (no certificate), garbage.pem, big.bin (the
 * file the server has as /crates/big/1.0.0/download). The server's leaf
 * names index.taaj.test and static.taaj.test; every name here is resolved
 * to 127.0.0.1 with CURLOPT_RESOLVE. Each case prints "ok NAME" or
 * "FAIL NAME: why"; the exit status is the number of failures. */
#include <curl/curl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>

static const char *dir;
static int port;
static int failures;
static struct curl_slist *resolve;

struct body {
    char *data;
    size_t len;
};

static size_t keep(char *p, size_t size, size_t n, void *user)
{
    struct body *b = user;
    size_t add = size * n;
    char *grown = realloc(b->data, b->len + add + 1);
    if (!grown)
        return 0;
    memcpy(grown + b->len, p, add);
    b->data = grown;
    b->len += add;
    b->data[b->len] = 0;
    return add;
}

static char *path_of(const char *name)
{
    static char buf[8][4096];
    static int at;
    char *p = buf[at++ % 8];
    snprintf(p, 4096, "%s/%s", dir, name);
    return p;
}

static char *read_all(const char *name, size_t *len)
{
    FILE *f = fopen(path_of(name), "rb");
    char *data;
    long n;
    if (!f || fseek(f, 0, SEEK_END) || (n = ftell(f)) < 0 || fseek(f, 0, SEEK_SET))
        exit(100);
    data = malloc((size_t)n + 1);
    if (!data || fread(data, 1, (size_t)n, f) != (size_t)n)
        exit(100);
    fclose(f);
    *len = (size_t)n;
    return data;
}

static void check(const char *name, int good, const char *why)
{
    if (good)
        printf("ok %s\n", name);
    else {
        printf("FAIL %s: %s\n", name, why);
        failures++;
    }
}

/* A handle for https://HOST:PORT/PATH, its body kept in *b. */
static CURL *handle(const char *host, const char *path, struct body *b, char *error)
{
    CURL *c = curl_easy_init();
    char url[512];
    snprintf(url, sizeof(url), "https://%s:%d%s", host, port, path);
    curl_easy_setopt(c, CURLOPT_URL, url);
    curl_easy_setopt(c, CURLOPT_RESOLVE, resolve);
    curl_easy_setopt(c, CURLOPT_WRITEFUNCTION, keep);
    curl_easy_setopt(c, CURLOPT_WRITEDATA, b);
    curl_easy_setopt(c, CURLOPT_ERRORBUFFER, error);
    curl_easy_setopt(c, CURLOPT_CAPATH, path_of("certs"));
    curl_easy_setopt(c, CURLOPT_TIMEOUT, 30L);
    error[0] = 0;
    return c;
}

static long status_of(CURL *c)
{
    long code = 0;
    curl_easy_getinfo(c, CURLINFO_RESPONSE_CODE, &code);
    return code;
}

/* A request that must fail with `want`, its error saying `words`. */
static void refused(const char *name, const char *host, CURLcode want, const char *words, void (*setup)(CURL *))
{
    struct body b = {0};
    char error[CURL_ERROR_SIZE], why[1024];
    CURL *c = handle(host, "/config.json", &b, error);
    CURLcode r;
    if (setup)
        setup(c);
    r = curl_easy_perform(c);
    snprintf(why, sizeof(why), "curl said %d (%s), not %d with \"%s\"", (int)r, error, (int)want, words);
    check(name, r == want && strstr(error, words) && !b.len, why);
    curl_easy_cleanup(c);
    free(b.data);
}

/* A send buffer of 4 KiB: with a server that reads slowly, sends block
 * part way. */
static int small_sndbuf(void *user, curl_socket_t fd, curlsocktype purpose)
{
    int size = 4096;
    (void)user;
    (void)purpose;
    setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &size, sizeof(size));
    return CURL_SOCKOPT_OK;
}

static void with_other_ca(CURL *c) { curl_easy_setopt(c, CURLOPT_CAINFO, path_of("other.pem")); }
static void with_no_roots(CURL *c) { curl_easy_setopt(c, CURLOPT_CAPATH, path_of("empty")); }
static void with_garbage(CURL *c) { curl_easy_setopt(c, CURLOPT_CAINFO, path_of("garbage.pem")); }
static void without_peer(CURL *c) { curl_easy_setopt(c, CURLOPT_SSL_VERIFYPEER, 0L); }
static void without_host(CURL *c) { curl_easy_setopt(c, CURLOPT_SSL_VERIFYHOST, 0L); }
static void tls12_only(CURL *c) { curl_easy_setopt(c, CURLOPT_SSLVERSION, (long)(CURL_SSLVERSION_TLSv1_2 | CURL_SSLVERSION_MAX_TLSv1_2)); }

int main(int argc, char **argv)
{
    char line[256], error[CURL_ERROR_SIZE];
    struct body b = {0};
    size_t big_len, ca_len;
    char *big, *ca;
    CURL *c;
    CURLcode r;

    if (argc != 3)
        return 100;
    port = atoi(argv[1]);
    dir = argv[2];
    big = read_all("big.bin", &big_len);
    ca = read_all("ca.pem", &ca_len);
    curl_global_init(CURL_GLOBAL_DEFAULT);
    {
        const char *names[] = {"index.taaj.test", "static.taaj.test", "wrong.taaj.test"};
        for (int i = 0; i < 3; i++) {
            snprintf(line, sizeof(line), "%s:%d:127.0.0.1", names[i], port);
            resolve = curl_slist_append(resolve, line);
        }
    }

    /* The backend is ours. */
    {
        const curl_ssl_backend **list;
        curl_global_sslset(CURLSSLBACKEND_NONE, NULL, &list);
        check("backend", list[0] && !strcmp(list[0]->name, "taaj") && !list[1], "the only TLS backend is not taaj");
        check("version", strstr(curl_version(), "taaj-tls") != NULL, curl_version());
    }

    /* 1. The roots from a directory of DER files (CURLOPT_CAPATH). */
    c = handle("index.taaj.test", "/config.json", &b, error);
    r = curl_easy_perform(c);
    check("capath", r == CURLE_OK && status_of(c) == 200 && b.data && strstr(b.data, "https://static.taaj.test:"), error);
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};

    /* 2. From a PEM file (CURLOPT_CAINFO), a crate's index file. */
    c = handle("index.taaj.test", "/it/oa/itoa", &b, error);
    curl_easy_setopt(c, CURLOPT_CAINFO, path_of("ca.pem"));
    r = curl_easy_perform(c);
    check("cainfo", r == CURLE_OK && status_of(c) == 200 && b.data && strstr(b.data, "\"name\":\"itoa\""), error);
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};

    /* 3. From a blob (CURLOPT_CAINFO_BLOB). */
    {
        struct curl_blob blob = {ca, ca_len, CURL_BLOB_COPY};
        c = handle("index.taaj.test", "/config.json", &b, error);
        curl_easy_setopt(c, CURLOPT_CAINFO_BLOB, &blob);
        r = curl_easy_perform(c);
        check("blob", r == CURLE_OK && status_of(c) == 200, error);
        curl_easy_cleanup(c);
        free(b.data);
        b = (struct body){0};
    }

    /* 4. 2 MiB, twice on one connection (HTTP/1.1 keep-alive), whole. */
    c = handle("static.taaj.test", "/crates/big/1.0.0/download", &b, error);
    r = curl_easy_perform(c);
    check("big", r == CURLE_OK && b.len == big_len && !memcmp(b.data, big, big_len), error);
    free(b.data);
    b = (struct body){0};
    r = curl_easy_perform(c);
    {
        long connects = -1;
        curl_easy_getinfo(c, CURLINFO_NUM_CONNECTS, &connects);
        check("big-again", r == CURLE_OK && b.len == big_len && !memcmp(b.data, big, big_len), error);
        check("reused", connects == 0, "the second request made a new connection");
    }
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};

    /* 5. Sending: 300 KiB in a POST, its length and hash echoed. */
    {
        size_t n = 300 * 1024;
        char *send = malloc(n), want[128];
        for (size_t i = 0; i < n; i++)
            send[i] = (char)(i * 7 + (i >> 9));
        c = handle("index.taaj.test", "/echo", &b, error);
        curl_easy_setopt(c, CURLOPT_POSTFIELDS, send);
        curl_easy_setopt(c, CURLOPT_POSTFIELDSIZE, (long)n);
        r = curl_easy_perform(c);
        snprintf(want, sizeof(want), "%zu ", n);
        check("post", r == CURLE_OK && status_of(c) == 200 && b.data && !strncmp(b.data, want, strlen(want)), b.data ? b.data : error);
        if (b.data)
            printf("  post echoed: %s", b.data);
        curl_easy_cleanup(c);
        /* The same, its sends blocking: the same length and hash. */
        {
            struct body slow = {0};
            c = handle("index.taaj.test", "/echo-slow", &slow, error);
            curl_easy_setopt(c, CURLOPT_POSTFIELDS, send);
            curl_easy_setopt(c, CURLOPT_POSTFIELDSIZE, (long)n);
            curl_easy_setopt(c, CURLOPT_SOCKOPTFUNCTION, small_sndbuf);
            r = curl_easy_perform(c);
            check("post-slow", r == CURLE_OK && b.data && slow.data && !strcmp(b.data, slow.data), slow.data ? slow.data : error);
            curl_easy_cleanup(c);
            free(slow.data);
        }
        free(b.data);
        free(send);
        b = (struct body){0};
    }

    /* 5b. curl reading 1 KiB at a time: what the TLS client has already
     * opened must be handed over with no more bytes coming on the socket. */
    c = handle("static.taaj.test", "/crates/big/1.0.0/download", &b, error);
    curl_easy_setopt(c, CURLOPT_BUFFERSIZE, 1024L);
    curl_easy_setopt(c, CURLOPT_TIMEOUT, 20L);
    r = curl_easy_perform(c);
    check("small-buffer", r == CURLE_OK && b.len == big_len && !memcmp(b.data, big, big_len), error);
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};

    /* 5c. A body ended by the close: whole after close_notify; refused
     * when the TCP connection just closed (it may have been cut). */
    c = handle("index.taaj.test", "/until-close", &b, error);
    r = curl_easy_perform(c);
    check("until-close", r == CURLE_OK && b.len == 3500, error);
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};
    c = handle("index.taaj.test", "/cut-short", &b, error);
    r = curl_easy_perform(c);
    {
        char why[512];
        snprintf(why, sizeof(why), "curl said %d (%s), not %d with close_notify", (int)r, error, (int)CURLE_RECV_ERROR);
        check("cut-short", r == CURLE_RECV_ERROR && strstr(error, "close_notify"), why);
    }
    curl_easy_cleanup(c);
    free(b.data);
    b = (struct body){0};

    /* 6. Four at once through a multi handle, as cargo downloads. */
    {
        CURLM *m = curl_multi_init();
        struct body bodies[4] = {{0}};
        char errors[4][CURL_ERROR_SIZE];
        CURL *cs[4];
        int running = 1, good = 0;
        for (int i = 0; i < 4; i++) {
            cs[i] = handle(i % 2 ? "index.taaj.test" : "static.taaj.test", i % 2 ? "/ta/aj/taaj-greet" : "/crates/big/1.0.0/download", &bodies[i], errors[i]);
            curl_multi_add_handle(m, cs[i]);
        }
        while (running) {
            if (curl_multi_perform(m, &running) != CURLM_OK)
                break;
            if (running)
                curl_multi_poll(m, NULL, 0, 1000, NULL);
        }
        {
            CURLMsg *msg;
            int left;
            while ((msg = curl_multi_info_read(m, &left)))
                if (msg->msg == CURLMSG_DONE && msg->data.result == CURLE_OK)
                    good++;
        }
        for (int i = 0; i < 4; i++) {
            if (i % 2 == 0 && !(bodies[i].len == big_len && !memcmp(bodies[i].data, big, big_len)))
                good = -10;
            if (i % 2 == 1 && !(bodies[i].data && strstr(bodies[i].data, "taaj-greet")))
                good = -10;
            curl_multi_remove_handle(m, cs[i]);
            curl_easy_cleanup(cs[i]);
            free(bodies[i].data);
        }
        curl_multi_cleanup(m);
        check("multi", good == 4, "not all four transfers came whole");
    }

    /* 7. Refused. */
    refused("wrong-name", "wrong.taaj.test", CURLE_PEER_FAILED_VERIFICATION, "not for this name", NULL);
    refused("other-ca", "index.taaj.test", CURLE_PEER_FAILED_VERIFICATION, "certificate was refused", with_other_ca);
    refused("no-roots", "index.taaj.test", CURLE_SSL_CACERT_BADFILE, "no certificate this machine trusts in /", with_no_roots);
    refused("garbage", "index.taaj.test", CURLE_SSL_CACERT_BADFILE, "no certificate this machine can read", with_garbage);
    refused("no-verifypeer", "index.taaj.test", CURLE_SSL_CONNECT_ERROR, "cannot be turned off", without_peer);
    refused("no-verifyhost", "index.taaj.test", CURLE_SSL_CONNECT_ERROR, "cannot be turned off", without_host);
    refused("tls12", "index.taaj.test", CURLE_SSL_CONNECT_ERROR, "only TLS 1.3", tls12_only);

    curl_slist_free_all(resolve);
    curl_global_cleanup();
    free(big);
    free(ca);
    printf("%d failed\n", failures);
    return failures;
}
