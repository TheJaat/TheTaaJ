/* gio-taaj-tls-test.c - GIO's TLS backend over taaj/tls.h (webkit-1,
 * ports/gio-taaj-tls, docs/design/gio-tls.md section 10), against the
 * servers of ports/gio-taaj-tls/gio-taaj-tls-host.py.
 *
 *   usage: gio-taaj-tls-test DIR
 *          gio-taaj-tls-test --late | --dummy        (the host test only)
 *
 * DIR holds `ports` (the servers' ports, "NAME PORT" lines), ca.der,
 * ca.pem and good.der, good.pem (the run's CA and the leaf for
 * good.taaj.test under it). good.taaj.test, refuse.taaj.test,
 * expired.taaj.test and other.taaj.test name the servers' host: on
 * TheTaaJ by /etc/hosts (10.0.2.2, this host as QEMU's machine sees it),
 * on the host by a resolver this program installs (127.0.0.1). The CA is
 * trusted from the system's directory (/etc/tls on the test's own disk).
 *
 *   1. Registration: taaj_gio_tls_register is GIO's default; the kinds
 *      that are refused (a server, DTLS, a file database, a private key,
 *      PKCS #12, a client certificate), each an error, never NULL alone.
 *   2. Certificates: DER and PEM read strictly, hostile ones refused, the
 *      PEM round trip WebKit asserts, WebKit's IPC decode; verify and
 *      verify_chain fail closed; the database finds nothing.
 *   3. The connection's properties: database and use-system-certdb in
 *      every order; hosts, ALPN lists, databases and certificates that
 *      refuse the handshake before a byte is sent, and stay refused.
 *   4. GIO's fetches from openssl s_server over TLS 1.3 and 1.2: the
 *      version and suite the server's page names, ALPN h2, the chain,
 *      notify:: handlers that call every getter.
 *   5. Refused: a name the certificate lacks, an expired certificate, an
 *      untrusted root - each also with an accept-certificate handler
 *      returning TRUE (never run) and validation-flags 0; no trust and
 *      another database refuse the good server too.
 *   6. The end of a stream: cut short without close_notify (with a
 *      Content-Length and delimited by the connection's close), never a
 *      clean end; ended by close_notify, a clean one.
 *   7. Cancellation mid-handshake (blocking and asynchronous) and
 *      mid-read; a cancelled handshake leaves the connection unusable.
 *   8. Pollable use: the handshake's last read holding application data
 *      (TLS 1.2, the server's Finished and its greeting in one segment);
 *      an implicit handshake driven by write_nonblocking alone and by
 *      read_nonblocking alone, each through its source.
 *   9. libsoup, asynchronously as WebKit: HTTP/2 over TLS 1.3 and 1.2
 *      (ALPN h2), HTTP/1.1 from a server with no ALPN; the refused
 *      certificates with its accept-certificate handler returning TRUE,
 *      and a session with no trust.
 *  10. The host test only (GIO_TAAJ_TLS_TEST_HOST): a reader thread and a
 *      writer thread, 8 MiB each way against an echo, small SO_SNDBUF;
 *      wake-ups counted on a quiet connection and while a handshake
 *      waits; close with data pending to a peer that does not read;
 *      a KeyUpdate answered while only reading; an HTTP/2 POST of 8 MiB
 *      with a small SO_SNDBUF; registration after GIO's default and with
 *      GIO_USE_TLS=dummy (separate runs: --late, --dummy). */
#define PORT_TEST "gio-taaj-tls-test"
#define GLIB_DISABLE_DEPRECATION_WARNINGS
#include "port-test.h"

#include <gio/gio.h>
#include <libsoup/soup.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>

#include "gio-taaj-tls.h"

static const char *dir;
static GHashTable *ports;
static GBytes *ca_der, *good_der;
static char *ca_pem, *good_pem;

static const char page1[] = "gio-taaj-tls-test: a page over HTTP/1.1\n";
static const char page2[] = "gio-taaj-tls-test: a page over HTTP/2\n";
static const char greeting[] = "greeting sent with the server's Finished\n";
static const char body100[] = "0123456789012345678901234567890123456789012345678901234567890123456789"
                              "012345678901234567890123456789";

static gint64 now_ms(void) {
    return g_get_monotonic_time() / 1000;
}

static int port(const char *name) {
    gpointer p = g_hash_table_lookup(ports, name);
    if (!p) {
        printf("gio-taaj-tls-test: no port for %s\n", name);
        exit(2);
    }
    return GPOINTER_TO_INT(p);
}

static char *path_of(const char *name) {
    return g_build_filename(dir, name, NULL);
}

static GBytes *file_bytes(const char *name) {
    char *path = path_of(name), *data = NULL;
    gsize length = 0;
    if (!g_file_get_contents(path, &data, &length, NULL)) {
        printf("gio-taaj-tls-test: cannot read %s\n", path);
        exit(2);
    }
    g_free(path);
    return g_bytes_new_take(data, length);
}

static gboolean bytes_equal(GByteArray *a, GBytes *b) {
    gsize length;
    const void *data = g_bytes_get_data(b, &length);
    return a && a->len == length && memcmp(a->data, data, length) == 0;
}

static gboolean error_is(const GError *error, GQuark domain, int code) {
    return error && error->domain == domain && error->code == code;
}

/* ---- the main loop ---- */

static gboolean set_flag(gpointer data) {
    *(gboolean *) data = TRUE;
    return G_SOURCE_REMOVE;
}

/* The default context iterated until *flag or `ms` pass: *flag. */
static gboolean run_until(gboolean *flag, guint ms) {
    gboolean late = FALSE;
    guint id = g_timeout_add(ms, set_flag, &late);
    while (!*flag && !late)
        g_main_context_iteration(NULL, TRUE);
    if (!late)
        g_source_remove(id);
    return *flag;
}

static gboolean source_fired(GObject *stream, gpointer data) {
    (void) stream;
    *(gboolean *) data = TRUE;
    return G_SOURCE_REMOVE;
}

/* A pollable stream's source, attached: whether it fired within `ms`. */
static gboolean wait_source(GSource *source, guint ms) {
    gboolean fired = FALSE;
    g_source_set_callback(source, (GSourceFunc) (void (*)(void)) source_fired, &fired, NULL);
    g_source_attach(source, NULL);
    run_until(&fired, ms);
    g_source_destroy(source);
    g_source_unref(source);
    return fired;
}

static gpointer cancel_later(gpointer data) {
    g_usleep(300 * 1000);
    g_cancellable_cancel(data);
    return NULL;
}

/* ---- connections ---- */

static GIOStream *tcp(const char *host, int number, GError **error) {
    GSocketClient *client = g_socket_client_new();
    GSocketConnection *conn;
    g_socket_client_set_timeout(client, 60);
    conn = g_socket_client_connect_to_host(client, host, (guint16) number, NULL, error);
    g_object_unref(client);
    return conn ? G_IO_STREAM(conn) : NULL;
}

/* A TLS connection (not yet handshaken) to the server `name` as `host`. */
static GIOStream *tls_to(const char *host, const char *name, GError **error) {
    int number = port(name);
    GIOStream *base = tcp(host, number, error), *conn;
    GSocketConnectable *identity;
    if (!base)
        return NULL;
    identity = g_network_address_new(host, (guint16) number);
    conn = G_IO_STREAM(g_tls_client_connection_new(base, identity, error));
    g_object_unref(identity);
    g_object_unref(base);
    return conn;
}

static gboolean write_all(GIOStream *conn, const char *text, GError **error) {
    return g_output_stream_write_all(g_io_stream_get_output_stream(conn), text, strlen(text), NULL, NULL, error);
}

/* Blocking reads until the end or an error (*error): what was read. */
static GByteArray *read_all(GIOStream *conn, GError **error) {
    GByteArray *all = g_byte_array_new();
    guint8 buffer[4096];
    for (;;) {
        gssize n = g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, NULL, error);
        if (n <= 0)
            break;
        g_byte_array_append(all, buffer, (guint) n);
    }
    return all;
}

static gboolean contains(GByteArray *data, const char *text) {
    gsize length = strlen(text), i;
    for (i = 0; data && i + length <= data->len; i++)
        if (memcmp(data->data + i, text, length) == 0)
            return TRUE;
    return FALSE;
}

/* ---- 1. registration and the refused kinds ---- */

static GIOStream *memory_base(void) {
    GInputStream *in = g_memory_input_stream_new();
    GOutputStream *out = g_memory_output_stream_new_resizable();
    GIOStream *base = g_simple_io_stream_new(in, out);
    g_object_unref(in);
    g_object_unref(out);
    return base;
}

static void refused_kinds(void) {
    GTlsBackend *backend = g_tls_backend_get_default();
    GError *error = NULL;
    GIOStream *base = memory_base();
    GObject *object;
    GTlsCertificate *cert;
    char *pem_with_key;
    static const guint8 not_pkcs12[] = {0x30, 0x03, 0x02, 0x01, 0x03};

    check(strcmp(G_OBJECT_TYPE_NAME(backend), "TaajTlsBackend") == 0);
    check(g_tls_backend_supports_tls(backend));
    check(!g_tls_backend_supports_dtls(backend));

    object = G_OBJECT(g_tls_server_connection_new(base, NULL, &error));
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    object = G_OBJECT(g_tls_file_database_new("/etc/tls/none.pem", &error));
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    object = g_initable_new(g_tls_backend_get_dtls_client_connection_type(backend), NULL, &error, "base-socket", NULL,
                            "server-identity", NULL, NULL);
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    object = g_initable_new(g_tls_backend_get_dtls_server_connection_type(backend), NULL, &error, "base-socket", NULL,
                            "certificate", NULL, NULL);
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);

    /* A certificate with a private key: GLib finds the key's block, the
     * backend refuses it (client certificates). */
    pem_with_key = g_strconcat(good_pem, "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n", NULL);
    cert = g_tls_certificate_new_from_pem(pem_with_key, -1, &error);
    check(cert == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    g_free(pem_with_key);
    cert = g_initable_new(g_tls_backend_get_certificate_type(backend), NULL, &error, "certificate-pem", good_pem,
                          "private-key-pkcs11-uri", "pkcs11:object=key", NULL);
    check(cert == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    cert = g_initable_new(g_tls_backend_get_certificate_type(backend), NULL, &error, "certificate-pem", good_pem,
                          "pkcs11-uri", "pkcs11:object=cert", NULL);
    check(cert == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    cert = g_tls_certificate_new_from_pkcs12(not_pkcs12, sizeof not_pkcs12, NULL, &error);
    check(cert == NULL && error != NULL);
    g_clear_error(&error);
    g_object_unref(base);
}

/* ---- 2. certificates ---- */

static GTlsCertificate *cert_from_der(GBytes *der, GTlsCertificate *issuer, GError **error) {
    GByteArray *bytes = g_bytes_unref_to_array(g_bytes_ref(der));
    GTlsCertificate *cert = g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, error,
                                           "certificate", bytes, "issuer", issuer, NULL);
    g_byte_array_unref(bytes);
    return cert;
}

static GTlsCertificate *cert_from_pem(const char *pem, GError **error) {
    return g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, error,
                          "certificate-pem", pem, NULL);
}

static GByteArray *der_of(GTlsCertificate *cert) {
    GByteArray *der = NULL;
    g_object_get(cert, "certificate", &der, NULL);
    return der;
}

static gboolean pem_refused(const char *pem) {
    GError *error = NULL;
    GTlsCertificate *cert = cert_from_pem(pem, &error);
    gboolean refused = cert == NULL && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE);
    g_clear_object(&cert);
    g_clear_error(&error);
    return refused;
}

static gboolean der_refused(const guint8 *bytes, gsize length) {
    GError *error = NULL;
    GBytes *der = g_bytes_new(bytes, length);
    GTlsCertificate *cert = cert_from_der(der, NULL, &error);
    gboolean refused = cert == NULL && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE);
    g_clear_object(&cert);
    g_clear_error(&error);
    g_bytes_unref(der);
    return refused;
}

/* good.pem's body (its base64 lines), for the hostile variants. */
static char *good_body(void) {
    const char *begin = strstr(good_pem, "-----BEGIN CERTIFICATE-----\n");
    const char *end = strstr(good_pem, "-----END CERTIFICATE-----");
    begin += strlen("-----BEGIN CERTIFICATE-----\n");
    return g_strndup(begin, (gsize) (end - begin));
}

static char *pem_around(const char *before, const char *body, const char *after) {
    return g_strconcat(before, "-----BEGIN CERTIFICATE-----\n", body, "-----END CERTIFICATE-----\n", after, NULL);
}

static void certificates(void) {
    GError *error = NULL;
    GTlsCertificate *ca, *leaf, *again, *from_file, *ipc;
    GByteArray *der;
    char *pem, *body, *variant, *path;
    GTlsDatabase *db = g_tls_backend_get_default_database(g_tls_backend_get_default());
    GTlsDatabase *db2 = g_tls_backend_get_default_database(g_tls_backend_get_default());
    GByteArray *bytes;
    GDateTime *when = NULL;
    GPtrArray *names = NULL;
    char *subject = NULL, *key_pem = NULL;
    GByteArray *key = NULL;

    ca = cert_from_der(ca_der, NULL, &error);
    check(ca != NULL && error == NULL);
    g_clear_error(&error);
    leaf = cert_from_der(good_der, ca, &error);
    check(leaf != NULL && error == NULL);
    g_clear_error(&error);
    check(g_tls_certificate_get_issuer(leaf) == ca);
    check(g_tls_certificate_get_issuer(ca) == NULL);
    der = der_of(leaf);
    check(bytes_equal(der, good_der));
    g_byte_array_unref(der);

    /* PEM: read back 64 characters a line; made again from it, the same
     * certificate (WebKit's CertificateInfoSoup::isolatedCopy asserts it). */
    g_object_get(leaf, "certificate-pem", &pem, NULL);
    check(pem && g_str_has_prefix(pem, "-----BEGIN CERTIFICATE-----\n") && g_str_has_suffix(pem, "-----END CERTIFICATE-----\n"));
    check(pem && strlen(strchr(pem, '\n') + 1) > 65 && strchr(pem, '\n')[65] == '\n');
    again = cert_from_pem(pem, &error);
    check(again != NULL && g_tls_certificate_is_same(again, leaf));
    g_clear_error(&error);
    g_clear_object(&again);
    g_free(pem);
    /* The run's own PEM file, as openssl wrote it, by GLib's reader. */
    again = cert_from_pem(good_pem, &error);
    check(again != NULL && g_tls_certificate_is_same(again, leaf));
    g_clear_error(&error);
    g_clear_object(&again);
    path = path_of("ca.pem");
    from_file = g_tls_certificate_new_from_file(path, &error);
    check(from_file != NULL && g_tls_certificate_is_same(from_file, ca));
    g_clear_error(&error);
    g_clear_object(&from_file);
    g_free(path);

    /* WebKit's IPC decode: the DER, the issuer, and an empty PKCS #11
     * URI for "none". */
    bytes = g_bytes_unref_to_array(g_bytes_ref(good_der));
    ipc = g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, &error, "certificate",
                         bytes, "issuer", ca, "private-key-pkcs11-uri", "", "pkcs11-uri", "", "private-key", NULL, NULL);
    check(ipc != NULL && error == NULL && g_tls_certificate_is_same(ipc, leaf));
    g_clear_error(&error);
    g_clear_object(&ipc);
    /* DER and PEM both given: only if they are one certificate. */
    ipc = g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, &error, "certificate",
                         bytes, "certificate-pem", good_pem, NULL);
    check(ipc != NULL && error == NULL);
    g_clear_error(&error);
    g_clear_object(&ipc);
    ipc = g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, &error, "certificate",
                         bytes, "certificate-pem", ca_pem, NULL);
    check(ipc == NULL && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_clear_error(&error);
    g_byte_array_unref(bytes);
    ipc = g_initable_new(g_tls_backend_get_certificate_type(g_tls_backend_get_default()), NULL, &error, NULL);
    check(ipc == NULL && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_clear_error(&error);

    /* What is never read from a certificate. */
    g_object_get(leaf, "not-valid-after", &when, "dns-names", &names, "subject-name", &subject, "private-key", &key,
                 "private-key-pem", &key_pem, NULL);
    check(when == NULL && names == NULL && subject == NULL && key == NULL && key_pem == NULL);

    /* Hostile PEM: each refused. Good forms: CRLF, blank lines around. */
    body = good_body();
    variant = pem_around("\n\n", body, "\n");
    check(!pem_refused(variant));
    g_free(variant);
    {
        GString *crlf = g_string_new(NULL);
        for (const char *p = good_pem; *p; p++) {
            if (*p == '\n')
                g_string_append_c(crlf, '\r');
            g_string_append_c(crlf, *p);
        }
        check(!pem_refused(crlf->str));
        g_string_free(crlf, TRUE);
    }
    variant = pem_around("junk\n", body, "");
    check(pem_refused(variant));
    g_free(variant);
    variant = pem_around("", body, "junk\n");
    check(pem_refused(variant));
    g_free(variant);
    variant = g_strconcat(good_pem, good_pem, NULL);
    check(pem_refused(variant));
    g_free(variant);
    variant = g_strdup(good_pem);
    variant[strlen("-----BEGIN CERTIFICATE-----\n") + 10] = '*';
    check(pem_refused(variant));
    variant[strlen("-----BEGIN CERTIFICATE-----\n") + 10] = '=';
    check(pem_refused(variant));
    g_free(variant);
    variant = g_strndup(good_pem, strlen(good_pem) - strlen("-----END CERTIFICATE-----\n"));
    check(pem_refused(variant));
    g_free(variant);
    check(pem_refused("-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n"));
    check(pem_refused("-----BEGIN CERTIFICATE-----\naGVsbG8=\n-----END CERTIFICATE-----\n"));
    check(pem_refused("-----BEGIN PRIVATE KEY-----\nMAMCAQM=\n-----END PRIVATE KEY-----\n"));
    check(pem_refused("-----BEGIN CERTIFICATE----- \nMAMCAQM=\n-----END CERTIFICATE-----\n"));
    check(pem_refused("-----BEGIN CERTIFICATE-----\nMAMCAQM=\n\n-----END CERTIFICATE-----\n"));
    check(pem_refused("-----BEGIN CERTIFICATE-----\rMAMCAQM=\n-----END CERTIFICATE-----\n"));
    check(pem_refused("-----BEGIN CERTIFICATE-----\nMAMCAQ\n-----END CERTIFICATE-----\n"));
    check(pem_refused(""));
    check(!pem_refused("-----BEGIN CERTIFICATE-----\nMAMCAQM=\n-----END CERTIFICATE-----"));
    g_free(body);

    /* Hostile DER. */
    {
        static const guint8 empty[] = {0};
        static const guint8 set[] = {0x31, 0x00};
        static const guint8 indefinite[] = {0x30, 0x80, 0x00, 0x00};
        static const guint8 long_short[] = {0x30, 0x81, 0x03, 0x02, 0x01, 0x03};
        static const guint8 leading_zero[] = {0x30, 0x82, 0x00, 0x03, 0x02, 0x01, 0x03};
        static const guint8 too_long[] = {0x30, 0x05, 0x02, 0x01, 0x03};
        static const guint8 trailing[] = {0x30, 0x03, 0x02, 0x01, 0x03, 0x00};
        static const guint8 huge[] = {0x30, 0x85, 0x01, 0x00, 0x00, 0x00, 0x00};
        static const guint8 smallest[] = {0x30, 0x03, 0x02, 0x01, 0x03};
        check(der_refused(empty, 0));
        check(der_refused(set, sizeof set));
        check(der_refused(indefinite, sizeof indefinite));
        check(der_refused(long_short, sizeof long_short));
        check(der_refused(leading_zero, sizeof leading_zero));
        check(der_refused(too_long, sizeof too_long));
        check(der_refused(trailing, sizeof trailing));
        check(der_refused(huge, sizeof huge));
        check(!der_refused(smallest, sizeof smallest));
    }

    /* verify and verify_chain fail closed (nothing WebKit links calls
     * them); the database finds nothing. */
    check(g_tls_certificate_verify(leaf, NULL, ca) == G_TLS_CERTIFICATE_GENERIC_ERROR);
    {
        GSocketConnectable *identity = g_network_address_new("good.taaj.test", 443);
        check(g_tls_certificate_verify(leaf, identity, NULL) == G_TLS_CERTIFICATE_GENERIC_ERROR);
        check(g_tls_database_verify_chain(db, leaf, G_TLS_DATABASE_PURPOSE_AUTHENTICATE_SERVER, identity, NULL,
                                          G_TLS_DATABASE_VERIFY_NONE, NULL, &error) == G_TLS_CERTIFICATE_GENERIC_ERROR);
        check(error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
        g_clear_error(&error);
        g_object_unref(identity);
    }
    check(db != NULL && db == db2);
    check(g_tls_database_lookup_certificate_issuer(db, leaf, NULL, G_TLS_DATABASE_LOOKUP_NONE, NULL, &error) == NULL &&
          error == NULL);
    check(g_tls_database_create_certificate_handle(db, leaf) == NULL);
    check(g_tls_database_lookup_certificate_for_handle(db, "x", NULL, G_TLS_DATABASE_LOOKUP_NONE, NULL, &error) == NULL &&
          error == NULL);
    g_object_unref(db);
    g_object_unref(db2);
    g_object_unref(leaf);
    g_object_unref(ca);
}

/* ---- 3. the connection's properties, and refusals before a byte ---- */

/* Another database, as an application might make. */
typedef GTlsDatabase TestDatabase;
typedef GTlsDatabaseClass TestDatabaseClass;
G_DEFINE_TYPE(TestDatabase, test_database, G_TYPE_TLS_DATABASE)
static void test_database_class_init(TestDatabaseClass *klass) {
    (void) klass;
}
static void test_database_init(TestDatabase *self) {
    (void) self;
}

static GTlsConnection *memory_connection(GSocketConnectable *identity) {
    GIOStream *base = memory_base();
    GError *error = NULL;
    GTlsConnection *conn = G_TLS_CONNECTION(g_tls_client_connection_new(base, identity, &error));
    g_object_unref(base);
    if (!conn)
        printf("gio-taaj-tls-test: no connection over memory streams: %s\n", error ? error->message : "no error");
    g_clear_error(&error);
    return conn;
}

static gboolean db_is_default(GTlsConnection *conn) {
    GTlsDatabase *db = g_tls_connection_get_database(conn);
    GTlsDatabase *system = g_tls_backend_get_default_database(g_tls_backend_get_default());
    gboolean same = db == system;
    g_object_unref(system);
    return same && g_tls_connection_get_use_system_certdb(conn);
}

/* A handshake over the memory base: refused before a byte is sent, with
 * (domain, code), twice (it sticks), and then reads too. */
static gboolean refused_before_io(GTlsConnection *conn, GQuark domain, int code) {
    GError *error = NULL;
    guint8 byte;
    gboolean ok = !g_tls_connection_handshake(conn, NULL, &error) && error_is(error, domain, code);
    g_clear_error(&error);
    ok = ok && !g_tls_connection_handshake(conn, NULL, &error) && error_is(error, domain, code);
    g_clear_error(&error);
    ok = ok && g_input_stream_read(g_io_stream_get_input_stream(G_IO_STREAM(conn)), &byte, 1, NULL, &error) < 0 &&
         error_is(error, domain, code);
    g_clear_error(&error);
    return ok;
}

static void properties(void) {
    GSocketConnectable *identity = g_network_address_new("good.taaj.test", 443);
    GTlsConnection *conn = memory_connection(identity);
    GTlsDatabase *foreign = g_object_new(test_database_get_type(), NULL);
    GError *error = NULL;
    GByteArray *binding = g_byte_array_new();
    GObject *object;
    GIOStream *base;
    GInputStream *mem_in;
    GOutputStream *mem_out;
    GTlsCertificate *cert;
    static const char *const empty_name[] = {"", NULL};
    static const char *const twice[] = {"h2", "h2", NULL};
    char long_name[257];
    const char *long_list[] = {long_name, NULL};
    GSocketConnectable *v6, *bad;
    GInetAddress *loopback6;
    GTlsCertificateFlags flags;
    guint8 byte;

    check(conn != NULL);
    check(db_is_default(conn));
    check(g_tls_connection_get_require_close_notify(conn));
    check(g_tls_connection_get_peer_certificate(conn) == NULL);
    check(g_tls_connection_get_peer_certificate_errors(conn) == 0);
    check(g_tls_connection_get_negotiated_protocol(conn) == NULL);
    check(g_tls_connection_get_protocol_version(conn) == G_TLS_PROTOCOL_VERSION_UNKNOWN);
    check(g_tls_connection_get_ciphersuite_name(conn) == NULL);
    check(!g_tls_connection_get_channel_binding_data(conn, G_TLS_CHANNEL_BINDING_TLS_UNIQUE, binding, &error) &&
          error_is(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_clear_error(&error);
    /* database and use-system-certdb: one state, the last set winning. */
    g_tls_connection_set_database(conn, NULL);
    check(g_tls_connection_get_database(conn) == NULL && !g_tls_connection_get_use_system_certdb(conn));
    g_tls_connection_set_use_system_certdb(conn, TRUE);
    check(db_is_default(conn));
    g_tls_connection_set_database(conn, foreign);
    check(g_tls_connection_get_database(conn) == foreign && !g_tls_connection_get_use_system_certdb(conn));
    g_tls_connection_set_use_system_certdb(conn, FALSE);
    check(g_tls_connection_get_database(conn) == NULL);
    {
        GTlsDatabase *system = g_tls_backend_get_default_database(g_tls_backend_get_default());
        g_tls_connection_set_database(conn, system);
        g_object_unref(system);
    }
    check(db_is_default(conn));
    g_tls_client_connection_set_validation_flags(G_TLS_CLIENT_CONNECTION(conn), 0);
    flags = g_tls_client_connection_get_validation_flags(G_TLS_CLIENT_CONNECTION(conn));
    check(flags == 0);
    g_object_unref(conn);

    /* Bases refused at init. */
    object = g_initable_new(g_tls_backend_get_client_connection_type(g_tls_backend_get_default()), NULL, &error, NULL);
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT));
    g_clear_error(&error);
    mem_in = g_memory_input_stream_new();
    {
        GInputStream *data_in = G_INPUT_STREAM(g_data_input_stream_new(mem_in));
        mem_out = g_memory_output_stream_new_resizable();
        base = g_simple_io_stream_new(data_in, mem_out);
        g_object_unref(data_in);
    }
    object = G_OBJECT(g_tls_client_connection_new(base, identity, &error));
    check(object == NULL && error_is(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT));
    g_clear_error(&error);
    /* The base stays its caller's, open. */
    check(!g_io_stream_is_closed(base));
    g_object_unref(base);
    g_object_unref(mem_in);
    g_object_unref(mem_out);

    /* Refused before a byte is sent, and stays refused. */
    conn = memory_connection(NULL);
    check(refused_before_io(conn, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_object_unref(conn);
    loopback6 = g_inet_address_new_loopback(G_SOCKET_FAMILY_IPV6);
    v6 = G_SOCKET_CONNECTABLE(g_inet_socket_address_new(loopback6, 443));
    conn = memory_connection(v6);
    check(refused_before_io(conn, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_object_unref(conn);
    g_object_unref(v6);
    g_object_unref(loopback6);
    static const char *const bad_names[] = {"bad name.taaj.test", "", ".", "good.taaj.test..", "good..taaj.test"};
    for (gsize i = 0; i < G_N_ELEMENTS(bad_names); i++) {
        bad = g_network_address_new(bad_names[i], 443);
        conn = memory_connection(bad);
        check(refused_before_io(conn, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
        g_object_unref(conn);
        g_object_unref(bad);
    }
    conn = memory_connection(identity);
    g_tls_connection_set_advertised_protocols(conn, empty_name);
    check(refused_before_io(conn, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT));
    g_object_unref(conn);
    conn = memory_connection(identity);
    g_tls_connection_set_advertised_protocols(conn, twice);
    check(refused_before_io(conn, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT));
    g_object_unref(conn);
    memset(long_name, 'a', 256);
    long_name[256] = '\0';
    conn = memory_connection(identity);
    g_tls_connection_set_advertised_protocols(conn, long_list);
    check(refused_before_io(conn, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT));
    g_object_unref(conn);
    conn = memory_connection(identity);
    g_tls_connection_set_database(conn, foreign);
    check(refused_before_io(conn, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_object_unref(conn);
    conn = memory_connection(identity);
    cert = cert_from_der(good_der, NULL, NULL);
    g_tls_connection_set_certificate(conn, cert);
    check(refused_before_io(conn, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED));
    g_object_unref(cert);
    g_object_unref(conn);
    /* Closed: every operation CLOSED. */
    conn = memory_connection(identity);
    check(g_io_stream_close(G_IO_STREAM(conn), NULL, &error));
    g_clear_error(&error);
    check(g_pollable_input_stream_read_nonblocking(G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(G_IO_STREAM(conn))),
                                                   &byte, 1, NULL, &error) < 0 &&
          error_is(error, G_IO_ERROR, G_IO_ERROR_CLOSED));
    g_clear_error(&error);
    check(!g_tls_connection_handshake(conn, NULL, &error) && error_is(error, G_IO_ERROR, G_IO_ERROR_CLOSED));
    g_clear_error(&error);
    g_object_unref(conn);

    g_byte_array_unref(binding);
    g_object_unref(foreign);
    g_object_unref(identity);
}

/* ---- 4. GIO's fetches from openssl s_server ---- */

typedef struct {
    int version, suite, protocol, peer; /* notify:: counts */
    int getters;                        /* handlers that called every getter */
    int accepted;                       /* accept-certificate handlers run */
} Notes;

static void on_notify(GObject *object, GParamSpec *pspec, gpointer data) {
    Notes *notes = data;
    GTlsConnection *conn = G_TLS_CONNECTION(object);
    GTlsDatabase *db;
    GTlsCertificateFlags errors = 0;
    char *suite = NULL;
    if (strcmp(pspec->name, "protocol-version") == 0)
        notes->version++;
    else if (strcmp(pspec->name, "ciphersuite-name") == 0)
        notes->suite++;
    else if (strcmp(pspec->name, "negotiated-protocol") == 0)
        notes->protocol++;
    else if (strcmp(pspec->name, "peer-certificate") == 0)
        notes->peer++;
    else
        return;
    /* Every getter, from inside the handler (no lock is held). */
    (void) g_tls_connection_get_peer_certificate(conn);
    (void) g_tls_connection_get_protocol_version(conn);
    (void) g_tls_connection_get_negotiated_protocol(conn);
    g_free(g_tls_connection_get_ciphersuite_name(conn)); /* (transfer full) */
    db = g_tls_connection_get_database(conn);
    (void) db;
    g_object_get(object, "peer-certificate-errors", &errors, "ciphersuite-name", &suite, NULL);
    g_free(suite);
    notes->getters++;
}

static gboolean accept_anything(GTlsConnection *conn, GTlsCertificate *cert, GTlsCertificateFlags errors, gpointer data) {
    (void) conn;
    (void) cert;
    (void) errors;
    ((Notes *) data)->accepted++;
    return TRUE;
}

/* OpenSSL's names for the TLS 1.2 suites a P-256 leaf can have, as IANA's. */
static const char *iana_of(const char *openssl) {
    static const char *const names[][2] = {
        {"ECDHE-ECDSA-AES128-GCM-SHA256", "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256"},
        {"ECDHE-ECDSA-AES256-GCM-SHA384", "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384"},
        {"ECDHE-ECDSA-CHACHA20-POLY1305", "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256"},
    };
    for (gsize i = 0; i < G_N_ELEMENTS(names); i++)
        if (strcmp(openssl, names[i][0]) == 0)
            return names[i][1];
    return openssl;
}

/* The suite s_server's -www page names after "TLSvX, Cipher is ". */
static char *page_suite(GByteArray *page, const char *version) {
    char *needle = g_strdup_printf("New, %s, Cipher is ", version);
    char *text = g_strndup((const char *) page->data, page->len);
    char *at = strstr(text, needle), *end, *suite = NULL;
    if (at) {
        at += strlen(needle);
        end = at + strcspn(at, "\r\n ");
        suite = g_strndup(at, (gsize) (end - at));
    }
    g_free(needle);
    g_free(text);
    return suite;
}

static void s_server_fetch(const char *name, GTlsProtocolVersion version, const char *version_name) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", name, &error);
    static const char *const alpn[] = {"h2", "http/1.1", NULL};
    Notes notes = {0};
    GTlsCertificate *peer, *issuer;
    GByteArray *der, *page;
    char *suite, *ours;

    check(conn != NULL);
    if (!conn) {
        printf("gio-taaj-tls-test: %s: %s\n", name, error ? error->message : "?");
        g_clear_error(&error);
        return;
    }
    g_tls_connection_set_advertised_protocols(G_TLS_CONNECTION(conn), alpn);
    g_signal_connect(conn, "notify", G_CALLBACK(on_notify), &notes);
    check(g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    if (error)
        printf("gio-taaj-tls-test: %s: %s\n", name, error->message);
    g_clear_error(&error);
    check(notes.version == 1 && notes.suite == 1 && notes.protocol == 1 && notes.peer == 1 && notes.getters == 4);
    check(g_tls_connection_get_protocol_version(G_TLS_CONNECTION(conn)) == version);
    check(g_strcmp0(g_tls_connection_get_negotiated_protocol(G_TLS_CONNECTION(conn)), "h2") == 0);
    ours = g_tls_connection_get_ciphersuite_name(G_TLS_CONNECTION(conn));
    check(ours != NULL && g_str_has_prefix(ours, "TLS_"));
    /* The chain as sent: the leaf, then the CA (-cert_chain). */
    peer = g_tls_connection_get_peer_certificate(G_TLS_CONNECTION(conn));
    check(peer != NULL);
    der = peer ? der_of(peer) : NULL;
    check(bytes_equal(der, good_der));
    g_clear_pointer(&der, g_byte_array_unref);
    issuer = peer ? g_tls_certificate_get_issuer(peer) : NULL;
    der = issuer ? der_of(issuer) : NULL;
    check(bytes_equal(der, ca_der));
    g_clear_pointer(&der, g_byte_array_unref);
    check(issuer && g_tls_certificate_get_issuer(issuer) == NULL);
    check(g_tls_connection_get_peer_certificate_errors(G_TLS_CONNECTION(conn)) == 0);
    /* The page, and the suite the server says it agreed. */
    check(write_all(conn, "GET / HTTP/1.0\r\n\r\n", &error));
    g_clear_error(&error);
    page = read_all(conn, &error);
    check(page->len > 16 && memcmp(page->data, "HTTP/1.0 200 ok", 15) == 0);
    suite = page_suite(page, version_name);
    check(suite != NULL && ours && strcmp(iana_of(suite), ours) == 0);
    if (suite && ours && strcmp(iana_of(suite), ours) != 0)
        printf("gio-taaj-tls-test: %s: the server says %s, the client %s\n", name, suite, ours);
    /* s_server's end: close_notify (a clean end) or none (never clean). */
    check(error == NULL || error_is(error, G_TLS_ERROR, G_TLS_ERROR_EOF));
    g_clear_error(&error);
    g_free(suite);
    g_free(ours);
    g_byte_array_unref(page);
    check(g_io_stream_close(conn, NULL, NULL));
    g_object_unref(conn);
}

static void s_server_fetches(void) {
    s_server_fetch("s13", G_TLS_PROTOCOL_VERSION_TLS_1_3, "TLSv1.3");
    s_server_fetch("s12", G_TLS_PROTOCOL_VERSION_TLS_1_2, "TLSv1.2");
}

/* ---- 5. refused certificates and trust ---- */

/* A refused connection stays refused: a read, a non-blocking read and a
 * write each fail with BAD_CERTIFICATE. */
static gboolean stays_refused(GIOStream *conn) {
    GError *error = NULL;
    guint8 byte;
    gboolean ok = g_input_stream_read(g_io_stream_get_input_stream(conn), &byte, 1, NULL, &error) < 0 &&
                  error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE);
    g_clear_error(&error);
    ok = ok &&
         g_pollable_input_stream_read_nonblocking(G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn)), &byte, 1,
                                                  NULL, &error) < 0 &&
         error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE);
    g_clear_error(&error);
    ok = ok && g_output_stream_write(g_io_stream_get_output_stream(conn), "x", 1, NULL, &error) < 0 &&
         error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE);
    g_clear_error(&error);
    return ok;
}

/* A TLS connection to the server `name`, its TCP to good.taaj.test, its
 * server-identity `identity` (a name or an address). */
static GIOStream *tls_as(GSocketConnectable *identity, const char *name, GError **error) {
    GIOStream *base = tcp("good.taaj.test", port(name), error), *conn;
    if (!base)
        return NULL;
    conn = G_IO_STREAM(g_tls_client_connection_new(base, identity, error));
    g_object_unref(base);
    return conn;
}

/* A refused certificate met by an implicit handshake: driven by
 * read_nonblocking through its source, by a blocking read, by a write. */
static void refused_implicitly(void) {
    GError *error = NULL;
    guint8 byte;
    GIOStream *conn = tls_to("refuse.taaj.test", "refuse", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        GPollableInputStream *in = G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn));
        gssize n = -1;
        for (int rounds = 0; rounds < 200; rounds++) {
            n = g_pollable_input_stream_read_nonblocking(in, &byte, 1, NULL, &error);
            if (n >= 0 || !error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
                break;
            g_clear_error(&error);
            if (!wait_source(g_pollable_input_stream_create_source(in, NULL), 30000))
                break;
        }
        check(n < 0 && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
        g_clear_error(&error);
        check(g_tls_connection_get_peer_certificate(G_TLS_CONNECTION(conn)) == NULL && stays_refused(conn));
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
    conn = tls_to("refuse.taaj.test", "refuse", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        check(g_input_stream_read(g_io_stream_get_input_stream(conn), &byte, 1, NULL, &error) < 0 &&
              error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
        g_clear_error(&error);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
    conn = tls_to("refuse.taaj.test", "refuse", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        check(!write_all(conn, "GET / HTTP/1.1\r\n\r\n", &error) && error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
        g_clear_error(&error);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
}

/* server-identity's forms against the good leaf (good.taaj.test only):
 * an IPv4 address refused by the handshake; one trailing dot the same
 * name; another name with a trailing dot still refused. */
static void identities(void) {
    GError *error = NULL;
#ifdef GIO_TAAJ_TLS_TEST_HOST
    GInetAddress *address = g_inet_address_new_from_string("127.0.0.1");
#else
    GInetAddress *address = g_inet_address_new_from_string("10.0.2.2");
#endif
    GSocketConnectable *v4 = G_SOCKET_CONNECTABLE(g_inet_socket_address_new(address, (guint16) port("refuse")));
    GSocketConnectable *dotted = g_network_address_new("good.taaj.test.", (guint16) port("h1"));
    GSocketConnectable *other_dotted = g_network_address_new("refuse.taaj.test.", (guint16) port("refuse"));
    GIOStream *conn;
    GByteArray *page;

    /* (Refused by the certificate check, not before any byte.) */
    conn = tls_as(v4, "refuse", &error);
    check(conn && !g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error) &&
          error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE) &&
          g_str_has_prefix(error->message, "the server's certificate was refused: "));
    g_clear_error(&error);
    g_clear_object(&conn);
    conn = tls_as(other_dotted, "refuse", &error);
    check(conn && !g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error) &&
          error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    g_clear_error(&error);
    g_clear_object(&conn);
    conn = tls_as(dotted, "h1", &error);
    check(conn && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    if (error)
        printf("gio-taaj-tls-test: good.taaj.test.: %s\n", error->message);
    g_clear_error(&error);
    check(conn && write_all(conn, "GET /page HTTP/1.1\r\nHost: good.taaj.test\r\n\r\n", &error));
    g_clear_error(&error);
    page = g_byte_array_new();
    for (int rounds = 0; conn && !contains(page, page1) && rounds < 100; rounds++) {
        guint8 buffer[512];
        gssize n = g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, NULL, &error);
        if (n <= 0)
            break;
        g_byte_array_append(page, buffer, (guint) n);
    }
    check(contains(page, page1));
    g_clear_error(&error);
    g_byte_array_unref(page);
    g_clear_object(&conn);
    g_object_unref(v4);
    g_object_unref(dotted);
    g_object_unref(other_dotted);
    g_object_unref(address);
}

/* A handshake to `name` as `host` that must be refused with
 * BAD_CERTIFICATE; with `lenient`, an accept-certificate handler that
 * returns TRUE and validation-flags 0 (neither may matter). `setup`
 * changes the connection first. */
static void refused(const char *host, const char *name, gboolean lenient, void (*setup)(GTlsConnection *)) {
    GError *error = NULL;
    GIOStream *conn = tls_to(host, name, &error);
    Notes notes = {0};
    check(conn != NULL);
    if (!conn) {
        g_clear_error(&error);
        return;
    }
    if (lenient) {
        g_signal_connect(conn, "accept-certificate", G_CALLBACK(accept_anything), &notes);
        g_tls_client_connection_set_validation_flags(G_TLS_CLIENT_CONNECTION(conn), 0);
    }
    if (setup)
        setup(G_TLS_CONNECTION(conn));
    check(!g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    check(error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    check(error && g_str_has_prefix(error->message, "the server's certificate was refused: "));
    if (error && !error_is(error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE))
        printf("gio-taaj-tls-test: %s as %s: %s\n", name, host, error->message);
    g_clear_error(&error);
    check(notes.accepted == 0);
    check(g_tls_connection_get_peer_certificate(G_TLS_CONNECTION(conn)) == NULL);
    check(stays_refused(conn));
    g_io_stream_close(conn, NULL, NULL);
    g_object_unref(conn);
}

static void no_database(GTlsConnection *conn) {
    g_tls_connection_set_database(conn, NULL);
}

static void no_system_certdb(GTlsConnection *conn) {
    g_tls_connection_set_use_system_certdb(conn, FALSE);
}

static void refusals(void) {
    for (int lenient = 0; lenient < 2; lenient++) {
        refused("refuse.taaj.test", "refuse", lenient, NULL); /* the good leaf, another name */
        refused("expired.taaj.test", "expired", lenient, NULL);
        refused("other.taaj.test", "other", lenient, NULL);
    }
    refused("good.taaj.test", "refuse", FALSE, no_database);
    refused("good.taaj.test", "refuse", TRUE, no_system_certdb);
    refused_implicitly();
    identities();
}

/* ---- 6. the end of a stream ---- */

/* `name`'s response read to its end, with require-close-notify as given:
 * what came, and the end's error (NULL for a clean end). */
static GByteArray *fetch_end(const char *name, gboolean require, GError **end) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", name, &error);
    GByteArray *data;
    guint8 byte;
    if (!conn) {
        g_propagate_error(end, error);
        return NULL;
    }
    g_tls_connection_set_require_close_notify(G_TLS_CONNECTION(conn), require);
    if (!write_all(conn, "GET / HTTP/1.0\r\n\r\n", end)) {
        g_object_unref(conn);
        return NULL;
    }
    data = read_all(conn, end);
    /* What sticks: the same error again; a clean end stays 0. */
    if (*end) {
        gssize n = g_input_stream_read(g_io_stream_get_input_stream(conn), &byte, 1, NULL, &error);
        if (n >= 0 || !g_error_matches(error, (*end)->domain, (*end)->code))
            g_byte_array_set_size(data, 0);
        g_clear_error(&error);
    } else if (g_input_stream_read(g_io_stream_get_input_stream(conn), &byte, 1, NULL, &error) != 0) {
        g_byte_array_set_size(data, 0);
    }
    g_clear_error(&error);
    g_io_stream_close(conn, NULL, NULL);
    g_object_unref(conn);
    return data;
}

static void ends(void) {
    GError *end = NULL;
    GByteArray *data;

    data = fetch_end("trunc-len", TRUE, &end);
    check(data && contains(data, "Content-Length: 100") && contains(data, "\r\n\r\n01234567890123456789012345678901234567890123456789"));
    check(error_is(end, G_TLS_ERROR, G_TLS_ERROR_EOF));
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
    data = fetch_end("trunc-len", FALSE, &end);
    check(data && contains(data, "Content-Length: 100"));
    check(error_is(end, G_IO_ERROR, G_IO_ERROR_PARTIAL_INPUT));
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
    data = fetch_end("trunc-close", TRUE, &end);
    check(data && contains(data, body100));
    check(error_is(end, G_TLS_ERROR, G_TLS_ERROR_EOF));
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
    data = fetch_end("trunc-close", FALSE, &end);
    check(data && contains(data, body100));
    check(error_is(end, G_IO_ERROR, G_IO_ERROR_PARTIAL_INPUT));
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
    data = fetch_end("clean", TRUE, &end);
    check(data && contains(data, body100) && end == NULL);
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
    data = fetch_end("clean", FALSE, &end);
    check(data && contains(data, body100) && end == NULL);
    g_clear_error(&end);
    g_clear_pointer(&data, g_byte_array_unref);
}

/* ---- 7. cancellation ---- */

static void handshake_done(GObject *source, GAsyncResult *result, gpointer data) {
    GError **error = data;
    if (!g_tls_connection_handshake_finish(G_TLS_CONNECTION(source), result, error) && !*error)
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, "failed with no error");
    if (!*error)
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, "succeeded");
}

static gboolean cancel_now(gpointer data) {
    g_cancellable_cancel(data);
    return G_SOURCE_REMOVE;
}

static void cancellation(void) {
    GError *error = NULL;
    GIOStream *conn;
    GCancellable *cancel;
    GThread *thread;
    gint64 start;
    guint8 buffer[16];

    /* Mid-read, from a quiet server. */
    conn = tls_to("good.taaj.test", "quiet", &error);
    check(conn != NULL && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    g_clear_error(&error);
    cancel = g_cancellable_new();
    thread = g_thread_new("cancel", cancel_later, cancel);
    start = now_ms();
    check(conn && g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, cancel, &error) < 0);
    check(error_is(error, G_IO_ERROR, G_IO_ERROR_CANCELLED) && now_ms() - start < 10000);
    g_clear_error(&error);
    g_thread_join(thread);
    g_object_unref(cancel);
    /* A read cancelled after the handshake does not stick: reading says
     * WOULD_BLOCK (nothing came), writing still works. */
    check(conn && g_pollable_input_stream_read_nonblocking(G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn)),
                                                           buffer, sizeof buffer, NULL, &error) < 0 &&
          error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK));
    g_clear_error(&error);
    check(conn && write_all(conn, "still here\n", &error));
    g_clear_error(&error);
    if (conn) {
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }

    /* Mid-handshake, blocking, to a server that never answers. */
    conn = tls_to("good.taaj.test", "silent", &error);
    check(conn != NULL);
    g_clear_error(&error);
    cancel = g_cancellable_new();
    thread = g_thread_new("cancel", cancel_later, cancel);
    start = now_ms();
    check(conn && !g_tls_connection_handshake(G_TLS_CONNECTION(conn), cancel, &error));
    check(error_is(error, G_IO_ERROR, G_IO_ERROR_CANCELLED) && now_ms() - start < 10000);
    g_clear_error(&error);
    g_thread_join(thread);
    g_object_unref(cancel);
    /* Unusable from then on: the handshake cannot be resumed. */
    check(conn && !g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error) &&
          error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
    g_clear_error(&error);
    check(conn && g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, 1, NULL, &error) < 0 &&
          error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
    g_clear_error(&error);
    if (conn) {
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }

    /* Mid-handshake, asynchronously (as libsoup does it). */
    conn = tls_to("good.taaj.test", "silent", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        GError *result = NULL;
        cancel = g_cancellable_new();
        g_timeout_add(300, cancel_now, cancel);
        start = now_ms();
        g_tls_connection_handshake_async(G_TLS_CONNECTION(conn), G_PRIORITY_DEFAULT, cancel, handshake_done, &result);
        while (!result)
            g_main_context_iteration(NULL, TRUE);
        check(error_is(result, G_IO_ERROR, G_IO_ERROR_CANCELLED) && now_ms() - start < 10000);
        g_clear_error(&result);
        check(!g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error) &&
              error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
        g_clear_error(&error);
        g_object_unref(cancel);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
}

/* ---- 8. pollable use ---- */

/* read_nonblocking, waiting on the input source after each WOULD_BLOCK,
 * until `want` bytes came (or, with `some`, any): how many did. */
static gsize read_through_source(GIOStream *conn, guint8 *buffer, gsize want, gboolean some) {
    GPollableInputStream *in = G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn));
    gsize got = 0;
    for (int rounds = 0; got < want && !(some && got > 0) && rounds < 200; rounds++) {
        GError *error = NULL;
        gssize n = g_pollable_input_stream_read_nonblocking(in, buffer + got, want - got, NULL, &error);
        if (n > 0) {
            got += (gsize) n;
        } else if (error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK)) {
            if (!wait_source(g_pollable_input_stream_create_source(in, NULL), 30000))
                break;
        } else {
            g_clear_error(&error);
            break;
        }
        g_clear_error(&error);
    }
    return got;
}

static void pollable(void) {
    GError *error = NULL;
    GIOStream *conn;
    guint8 buffer[256];
    GPollableInputStream *in;

    /* The handshake's last read holds the greeting too (TLS 1.2): after
     * the handshake, the input source fires without anything being read
     * first, and the greeting is there. */
    conn = tls_to("good.taaj.test", "greet12", &error);
    check(conn && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    g_clear_error(&error);
    if (conn) {
        in = G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn));
#ifdef GIO_TAAJ_TLS_TEST_HOST
        /* One segment on loopback: it is already buffered. */
        check(g_pollable_input_stream_is_readable(in));
#endif
        check(wait_source(g_pollable_input_stream_create_source(in, NULL), 5000));
        check(read_through_source(conn, buffer, strlen(greeting), FALSE) == strlen(greeting) &&
              memcmp(buffer, greeting, strlen(greeting)) == 0);
        check(g_tls_connection_get_protocol_version(G_TLS_CONNECTION(conn)) == G_TLS_PROTOCOL_VERSION_TLS_1_2);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }

    /* The handshake's last read holding the Finished, the greeting and
     * then a record that fails its check: taaj_tls fails the connection
     * in that one receive, so the handshake fails (HANDSHAKE, the peer
     * certificate NULL), and the greeting that came with it is never
     * read - a read says the handshake's error. */
    conn = tls_to("good.taaj.test", "bad12", &error);
    check(conn && !g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error) &&
          error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
    g_clear_error(&error);
    if (conn) {
        check(g_tls_connection_get_peer_certificate(G_TLS_CONNECTION(conn)) == NULL);
        check(g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, NULL, &error) < 0 &&
              error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
        g_clear_error(&error);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
    /* The same driven by a read alone: no byte of the greeting. */
    conn = tls_to("good.taaj.test", "bad12", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        check(g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, NULL, &error) < 0 &&
              error_is(error, G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE));
        g_clear_error(&error);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }

    /* An implicit handshake driven by read_nonblocking alone. */
    conn = tls_to("good.taaj.test", "greet12", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        check(read_through_source(conn, buffer, strlen(greeting), FALSE) == strlen(greeting) &&
              memcmp(buffer, greeting, strlen(greeting)) == 0);
        check(g_tls_connection_get_peer_certificate(G_TLS_CONNECTION(conn)) != NULL);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }

    /* An implicit handshake driven by write_nonblocking alone, then the
     * response read the same way. */
    conn = tls_to("good.taaj.test", "h1", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        static const char request[] = "GET /page HTTP/1.1\r\nHost: good.taaj.test\r\n\r\n";
        GPollableOutputStream *out = G_POLLABLE_OUTPUT_STREAM(g_io_stream_get_output_stream(conn));
        gssize sent = -1;
        GByteArray *response = g_byte_array_new();
        for (int rounds = 0; sent < 0 && rounds < 200; rounds++) {
            sent = g_pollable_output_stream_write_nonblocking(out, request, strlen(request), NULL, &error);
            if (sent < 0 && error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK)) {
                g_clear_error(&error);
                if (!wait_source(g_pollable_output_stream_create_source(out, NULL), 30000))
                    break;
            } else if (sent < 0) {
                break;
            }
        }
        g_clear_error(&error);
        check(sent == (gssize) strlen(request));
        check(g_tls_connection_get_protocol_version(G_TLS_CONNECTION(conn)) == G_TLS_PROTOCOL_VERSION_TLS_1_3);
        for (int rounds = 0; !contains(response, page1) && rounds < 20; rounds++) {
            gsize n = read_through_source(conn, buffer, sizeof buffer, TRUE);
            if (n == 0)
                break;
            g_byte_array_append(response, buffer, (guint) n);
        }
        check(contains(response, "HTTP/1.1 200 OK") && contains(response, page1));
        g_byte_array_unref(response);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
}

/* ---- 9. libsoup ---- */

typedef struct {
    GBytes *body;
    GError *error;
    gboolean done;
    int accepted;
} Fetch;

static void fetched(GObject *source, GAsyncResult *result, gpointer data) {
    Fetch *fetch = data;
    fetch->body = soup_session_send_and_read_finish(SOUP_SESSION(source), result, &fetch->error);
    fetch->done = TRUE;
}

static gboolean soup_accept_anything(SoupMessage *msg, GTlsCertificate *cert, GTlsCertificateFlags errors, gpointer data) {
    (void) msg;
    (void) cert;
    (void) errors;
    ((Fetch *) data)->accepted++;
    return TRUE;
}

static SoupMessage *soup_get(SoupSession *session, const char *host, const char *name, Fetch *fetch) {
    char *uri = g_strdup_printf("https://%s:%d/page", host, port(name));
    SoupMessage *msg = soup_message_new("GET", uri);
    g_free(uri);
    g_signal_connect(msg, "accept-certificate", G_CALLBACK(soup_accept_anything), fetch);
    soup_session_send_and_read_async(session, msg, G_PRIORITY_DEFAULT, NULL, fetched, fetch);
    run_until(&fetch->done, 120000);
    return msg;
}

static SoupSession *session_new(void) {
    return soup_session_new_with_options("timeout", 60, NULL);
}

static void soup_page(const char *name, SoupHTTPVersion http, GTlsProtocolVersion tls, const char *page) {
    SoupSession *session = session_new();
    Fetch fetch = {0};
    SoupMessage *msg = soup_get(session, "good.taaj.test", name, &fetch);
    gsize length = 0;
    const void *data = fetch.body ? g_bytes_get_data(fetch.body, &length) : NULL;
    check(fetch.done && fetch.error == NULL);
    if (fetch.error)
        printf("gio-taaj-tls-test: libsoup %s: %s\n", name, fetch.error->message);
    check(soup_message_get_status(msg) == SOUP_STATUS_OK);
    check(soup_message_get_http_version(msg) == http);
    check(soup_message_get_tls_protocol_version(msg) == tls);
    check(soup_message_get_tls_peer_certificate(msg) != NULL);
    check(data && length == strlen(page) && memcmp(data, page, length) == 0);
    check(fetch.accepted == 0);
    g_clear_error(&fetch.error);
    g_clear_pointer(&fetch.body, g_bytes_unref);
    g_object_unref(msg);
    g_object_unref(session);
}

static void soup_refused(const char *host, const char *name, gboolean no_trust) {
    SoupSession *session = session_new();
    Fetch fetch = {0};
    SoupMessage *msg;
    if (no_trust)
        soup_session_set_tls_database(session, NULL);
    msg = soup_get(session, host, name, &fetch);
    check(fetch.done && fetch.body == NULL && error_is(fetch.error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE));
    if (fetch.error && !error_is(fetch.error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE))
        printf("gio-taaj-tls-test: libsoup %s as %s: %s\n", name, host, fetch.error->message);
    check(fetch.accepted == 0);
    g_clear_error(&fetch.error);
    g_clear_pointer(&fetch.body, g_bytes_unref);
    g_object_unref(msg);
    g_object_unref(session);
}

static void libsoup(void) {
    soup_page("h2-13", SOUP_HTTP_2_0, G_TLS_PROTOCOL_VERSION_TLS_1_3, page2);
    soup_page("h2-12", SOUP_HTTP_2_0, G_TLS_PROTOCOL_VERSION_TLS_1_2, page2);
    soup_page("h1", SOUP_HTTP_1_1, G_TLS_PROTOCOL_VERSION_TLS_1_3, page1);
    soup_refused("refuse.taaj.test", "refuse", FALSE);
    soup_refused("expired.taaj.test", "expired", FALSE);
    soup_refused("other.taaj.test", "other", FALSE);
    soup_refused("good.taaj.test", "refuse", TRUE);
}

#ifdef GIO_TAAJ_TLS_TEST_HOST
/* ---- 10. the host test's own cases ---- */

#define EIGHT_MIB (8u << 20)

static guint8 pattern_at(gsize i) {
    return (guint8) (i * 31 + (i >> 13));
}

typedef struct {
    GIOStream *conn;
    gsize done;
    gboolean ok;
} Side;

static gpointer writer(gpointer data) {
    Side *side = data;
    guint8 chunk[7000];
    GOutputStream *out = g_io_stream_get_output_stream(side->conn);
    side->ok = TRUE;
    while (side->done < EIGHT_MIB && side->ok) {
        gsize n = MIN(sizeof chunk, EIGHT_MIB - side->done), wrote = 0;
        for (gsize i = 0; i < n; i++)
            chunk[i] = pattern_at(side->done + i);
        side->ok = g_output_stream_write_all(out, chunk, n, &wrote, NULL, NULL);
        side->done += wrote;
    }
    return NULL;
}

static gpointer reader(gpointer data) {
    Side *side = data;
    guint8 chunk[5000];
    GInputStream *in = g_io_stream_get_input_stream(side->conn);
    side->ok = TRUE;
    while (side->done < EIGHT_MIB && side->ok) {
        gssize n = g_input_stream_read(in, chunk, sizeof chunk, NULL, NULL);
        if (n <= 0) {
            side->ok = FALSE;
            break;
        }
        for (gssize i = 0; i < n; i++)
            if (chunk[i] != pattern_at(side->done + (gsize) i))
                side->ok = FALSE;
        side->done += (gsize) n;
    }
    return NULL;
}

static void small_sndbuf(GIOStream *conn) {
    GIOStream *base = NULL;
    g_object_get(conn, "base-io-stream", &base, NULL);
    g_socket_set_option(g_socket_connection_get_socket(G_SOCKET_CONNECTION(base)), SOL_SOCKET, SO_SNDBUF, 4096, NULL);
    g_object_unref(base);
}

static void threads_both_ways(void) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", "echo", &error);
    Side write_side = {conn, 0, FALSE}, read_side = {conn, 0, FALSE};
    GThread *w, *r;
    check(conn != NULL);
    g_clear_error(&error);
    if (!conn)
        return;
    small_sndbuf(conn);
    w = g_thread_new("writer", writer, &write_side);
    r = g_thread_new("reader", reader, &read_side);
    g_thread_join(w);
    g_thread_join(r);
    check(write_side.ok && write_side.done == EIGHT_MIB);
    check(read_side.ok && read_side.done == EIGHT_MIB);
    g_io_stream_close(conn, NULL, NULL);
    g_object_unref(conn);
}

/* A wake, answered as libsoup answers one: a read, which must say
 * WOULD_BLOCK (nothing comes from these servers). */
static gboolean count_wake(GObject *stream, gpointer data) {
    guint8 byte;
    GError *error = NULL;
    if (g_pollable_input_stream_read_nonblocking(G_POLLABLE_INPUT_STREAM(stream), &byte, 1, NULL, &error) >= 0 ||
        !error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
        (*(int *) data) += 1000;
    g_clear_error(&error);
    (*(int *) data)++;
    return G_SOURCE_CONTINUE;
}

/* A persistent input source (G_SOURCE_CONTINUE, as libsoup's) on a quiet
 * connection for one second: how many times it woke. */
static int wakes_in_a_second(GIOStream *conn) {
    GPollableInputStream *in = G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn));
    GSource *source = g_pollable_input_stream_create_source(in, NULL);
    int wakes = 0;
    gboolean never = FALSE;
    g_source_set_callback(source, (GSourceFunc) (void (*)(void)) count_wake, &wakes, NULL);
    g_source_attach(source, NULL);
    run_until(&never, 1000);
    g_source_destroy(source);
    g_source_unref(source);
    return wakes;
}

static void wake_counts(void) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", "quiet", &error);
    guint8 byte;
    check(conn && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    g_clear_error(&error);
    if (conn) {
        /* TLS 1.3's session tickets may still come in: a wake or two. */
        int wakes = wakes_in_a_second(conn);
        check(wakes <= 2);
        if (wakes)
            printf("gio-taaj-tls-test: %d wakes on a quiet connection\n", wakes);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
    /* While the handshake waits for a server that never answers: the
     * first call begins it (a read, WOULD_BLOCK), then the source. */
    conn = tls_to("good.taaj.test", "silent", &error);
    check(conn != NULL);
    g_clear_error(&error);
    if (conn) {
        int wakes;
        check(g_pollable_input_stream_read_nonblocking(G_POLLABLE_INPUT_STREAM(g_io_stream_get_input_stream(conn)), &byte,
                                                       1, NULL, &error) < 0 &&
              error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK));
        g_clear_error(&error);
        wakes = wakes_in_a_second(conn);
        check(wakes <= 2);
        if (wakes > 2)
            printf("gio-taaj-tls-test: %d wakes while the handshake waits\n", wakes);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
}

static void close_pending(void) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", "sink", &error);
    static guint8 chunk[65536];
    gsize sealed = 0;
    gboolean blocked = FALSE;
    gint64 start;
    check(conn && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    g_clear_error(&error);
    if (!conn)
        return;
    small_sndbuf(conn);
    /* Written until nothing more is taken (WOULD_BLOCK: a record is
     * pending, the base stream full): the peer never reads. */
    for (int rounds = 0; rounds < 4096 && sealed < (64u << 20); rounds++) {
        gssize n = g_pollable_output_stream_write_nonblocking(G_POLLABLE_OUTPUT_STREAM(g_io_stream_get_output_stream(conn)),
                                                              chunk, sizeof chunk, NULL, &error);
        if (n < 0) {
            blocked = error_is(error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK);
            g_clear_error(&error);
            break;
        }
        sealed += (gsize) n;
    }
    check(sealed > 0 && blocked);
    start = now_ms();
    g_io_stream_close(conn, NULL, NULL);
    check(now_ms() - start < 1000);
    g_object_unref(conn);
}

static void keyupdate(void) {
    GError *error = NULL;
    GIOStream *conn = tls_to("good.taaj.test", "keyupdate", &error);
    GByteArray *got = g_byte_array_new();
    guint8 buffer[256];
    check(conn && g_tls_connection_handshake(G_TLS_CONNECTION(conn), NULL, &error));
    g_clear_error(&error);
    if (conn) {
        /* Only reading: the KeyUpdate's answer goes out all the same. */
        for (int rounds = 0; !contains(got, "after-update\n") && rounds < 100; rounds++) {
            gssize n = g_input_stream_read(g_io_stream_get_input_stream(conn), buffer, sizeof buffer, NULL, &error);
            if (n <= 0)
                break;
            g_byte_array_append(got, buffer, (guint) n);
        }
        g_clear_error(&error);
        check(contains(got, "after-update\n"));
        check(write_all(conn, "done after the update\n", &error));
        g_clear_error(&error);
        check(g_output_stream_flush(g_io_stream_get_output_stream(conn), NULL, &error));
        g_clear_error(&error);
        g_usleep(500 * 1000);
        g_io_stream_close(conn, NULL, NULL);
        g_object_unref(conn);
    }
    g_byte_array_unref(got);
}

static void on_network_event(SoupMessage *msg, GSocketClientEvent event, GIOStream *connection, gpointer data) {
    (void) msg;
    (void) data;
    if (event == G_SOCKET_CLIENT_CONNECTED && G_IS_SOCKET_CONNECTION(connection))
        g_socket_set_option(g_socket_connection_get_socket(G_SOCKET_CONNECTION(connection)), SOL_SOCKET, SO_SNDBUF, 4096,
                            NULL);
}

static void soup_post(void) {
    SoupSession *session = session_new();
    Fetch fetch = {0};
    char *uri = g_strdup_printf("https://good.taaj.test:%d/post", port("h2-12"));
    SoupMessage *msg = soup_message_new("POST", uri);
    guint8 *data = g_malloc(EIGHT_MIB);
    GBytes *body;
    gsize length = 0;
    const void *answer;
    for (gsize i = 0; i < EIGHT_MIB; i++)
        data[i] = pattern_at(i);
    body = g_bytes_new_take(data, EIGHT_MIB);
    soup_message_set_request_body_from_bytes(msg, "application/octet-stream", body);
    g_signal_connect(msg, "network-event", G_CALLBACK(on_network_event), NULL);
    soup_session_send_and_read_async(session, msg, G_PRIORITY_DEFAULT, NULL, fetched, &fetch);
    run_until(&fetch.done, 120000);
    answer = fetch.body ? g_bytes_get_data(fetch.body, &length) : NULL;
    check(fetch.error == NULL && soup_message_get_http_version(msg) == SOUP_HTTP_2_0);
    check(answer && length == 7 && memcmp(answer, "8388608", 7) == 0);
    g_clear_error(&fetch.error);
    g_clear_pointer(&fetch.body, g_bytes_unref);
    g_bytes_unref(body);
    g_free(uri);
    g_object_unref(msg);
    g_object_unref(session);
}

/* A resolver for *.taaj.test: this host. */
typedef GResolver TestResolver;
typedef GResolverClass TestResolverClass;
G_DEFINE_TYPE(TestResolver, test_resolver, G_TYPE_RESOLVER)

static GList *test_lookup(GResolver *resolver, const char *host, GResolverNameLookupFlags flags, GCancellable *cancel,
                          GError **error) {
    (void) resolver;
    (void) cancel;
    if (g_str_has_suffix(host, ".taaj.test") && !(flags & G_RESOLVER_NAME_LOOKUP_FLAGS_IPV6_ONLY))
        return g_list_append(NULL, g_inet_address_new_from_string("127.0.0.1"));
    g_set_error(error, G_RESOLVER_ERROR, G_RESOLVER_ERROR_NOT_FOUND, "no address for %s here", host);
    return NULL;
}

static GList *test_by_name(GResolver *resolver, const char *host, GCancellable *cancel, GError **error) {
    return test_lookup(resolver, host, G_RESOLVER_NAME_LOOKUP_FLAGS_DEFAULT, cancel, error);
}

static void test_by_name_flags_async(GResolver *resolver, const char *host, GResolverNameLookupFlags flags,
                                     GCancellable *cancel, GAsyncReadyCallback callback, gpointer data) {
    GTask *task = g_task_new(resolver, cancel, callback, data);
    GError *error = NULL;
    GList *list = test_lookup(resolver, host, flags, cancel, &error);
    if (list)
        g_task_return_pointer(task, list, (GDestroyNotify) g_resolver_free_addresses);
    else
        g_task_return_error(task, error);
    g_object_unref(task);
}

static void test_by_name_async(GResolver *resolver, const char *host, GCancellable *cancel, GAsyncReadyCallback callback,
                               gpointer data) {
    test_by_name_flags_async(resolver, host, G_RESOLVER_NAME_LOOKUP_FLAGS_DEFAULT, cancel, callback, data);
}

static GList *test_by_name_finish(GResolver *resolver, GAsyncResult *result, GError **error) {
    (void) resolver;
    return g_task_propagate_pointer(G_TASK(result), error);
}

static void test_resolver_class_init(TestResolverClass *klass) {
    klass->lookup_by_name = test_by_name;
    klass->lookup_by_name_async = test_by_name_async;
    klass->lookup_by_name_finish = test_by_name_finish;
    klass->lookup_by_name_with_flags = test_lookup;
    klass->lookup_by_name_with_flags_async = test_by_name_flags_async;
    klass->lookup_by_name_with_flags_finish = test_by_name_finish;
}

static void test_resolver_init(TestResolver *self) {
    (void) self;
}
#endif

static void read_ports(void) {
    char *path = path_of("ports"), *text = NULL;
    char **lines;
    ports = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    if (!g_file_get_contents(path, &text, NULL, NULL)) {
        printf("gio-taaj-tls-test: cannot read %s\n", path);
        exit(2);
    }
    lines = g_strsplit(text, "\n", -1);
    for (char **line = lines; *line; line++) {
        char name[64];
        int number;
        if (sscanf(*line, "%63s %d", name, &number) == 2)
            g_hash_table_insert(ports, g_strdup(name), GINT_TO_POINTER(number));
    }
    g_strfreev(lines);
    g_free(text);
    g_free(path);
}

int main(int argc, char **argv) {
    port_start();
#ifdef GIO_TAAJ_TLS_TEST_HOST
    /* Registration after GIO chose its default, and with GIO_USE_TLS
     * naming GIO's dummy: FALSE, and TLS then fails (separate runs: GIO
     * keeps its default for the life of the process). */
    if (argc == 2 && (strcmp(argv[1], "--late") == 0 || strcmp(argv[1], "--dummy") == 0)) {
        GError *error = NULL;
        GIOStream *base = memory_base();
        GSocketConnectable *identity = g_network_address_new("good.taaj.test", 443);
        GIOStream *conn;
        if (strcmp(argv[1], "--late") == 0)
            check(strcmp(G_OBJECT_TYPE_NAME(g_tls_backend_get_default()), "TaajTlsBackend") != 0);
        check(!taaj_gio_tls_register());
        check(!taaj_gio_tls_register());
        conn = G_IO_STREAM(g_tls_client_connection_new(base, identity, &error));
        check(conn == NULL && error_is(error, G_TLS_ERROR, G_TLS_ERROR_UNAVAILABLE));
        g_clear_error(&error);
        g_object_unref(identity);
        g_object_unref(base);
        return port_done();
    }
#endif
    check(taaj_gio_tls_register());
    check(taaj_gio_tls_register());
    if (argc != 2) {
        printf("usage: gio-taaj-tls-test DIR\n");
        return 2;
    }
    dir = argv[1];
#ifdef GIO_TAAJ_TLS_TEST_HOST
    {
        GResolver *resolver = g_object_new(test_resolver_get_type(), NULL);
        g_resolver_set_default(resolver);
        g_object_unref(resolver);
    }
#endif
    read_ports();
    ca_der = file_bytes("ca.der");
    good_der = file_bytes("good.der");
    {
        GBytes *pem = file_bytes("ca.pem");
        ca_pem = g_strndup(g_bytes_get_data(pem, NULL), g_bytes_get_size(pem));
        g_bytes_unref(pem);
        pem = file_bytes("good.pem");
        good_pem = g_strndup(g_bytes_get_data(pem, NULL), g_bytes_get_size(pem));
        g_bytes_unref(pem);
    }
    struct {
        const char *name;
        void (*run)(void);
    } parts[] = {
        {"refused kinds", refused_kinds},
        {"certificates", certificates},
        {"properties", properties},
        {"s_server", s_server_fetches},
        {"refusals", refusals},
        {"ends", ends},
        {"cancellation", cancellation},
        {"pollable", pollable},
        {"libsoup", libsoup},
#ifdef GIO_TAAJ_TLS_TEST_HOST
        {"threads", threads_both_ways},
        {"wakes", wake_counts},
        {"close pending", close_pending},
        {"keyupdate", keyupdate},
        {"post", soup_post},
#endif
    };
    for (gsize i = 0; i < G_N_ELEMENTS(parts); i++) {
        gint64 start = now_ms();
        int before = port_checks;
        parts[i].run();
        printf("gio-taaj-tls-test: %s: %d checks, %lld ms\n", parts[i].name, port_checks - before,
               (long long) (now_ms() - start));
    }
    g_bytes_unref(ca_der);
    g_bytes_unref(good_der);
    g_free(ca_pem);
    g_free(good_pem);
    g_hash_table_unref(ports);
    return port_done();
}
