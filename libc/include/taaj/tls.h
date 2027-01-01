/* taaj/tls.h - a TLS client for C programs (k235-web-1): the tls
 * crate's client, in libc, the server's certificate always checked.
 * TLS 1.3; TLS 1.2 and ALPN too for a program that asks for them when
 * the client is made (struct taaj_tls_options, tls12-1). NetSurf's http
 * and https fetcher is the first to use it.
 *
 * Bytes in and bytes out: the program has its own socket, gives
 * taaj_tls_receive what came on it, and sends what taaj_tls_output
 * gives. The handshake starts at once (the ClientHello is ready to send
 * when the client is made); once taaj_tls_connected says so, write and
 * read carry the program's own bytes.
 *
 * The server's chain must lead to a certificate in the trust given, be
 * valid at the time (the clock's, in taaj_tls_client), and name the
 * host asked for (a DNS name, a wildcard's one label, or an IPv4
 * address), in TLS 1.2 as in 1.3. Anything else ends the connection
 * with an alert to the server; taaj_tls_error says why, and
 * taaj_tls_certificate_refused says whether the certificate was the
 * fault. There is no call that skips the check, and none that accepts
 * a certificate refused.
 *
 * The trust: certificates (DER), each checked as it is added; one this
 * library cannot read (a P-521 key, say) is refused and the others are
 * kept. TAAJ_TLS_TRUST_DIR is the system's: the public web's roots
 * (tools/put-roots.sh) and any a user adds, one *.der file each.
 *
 * NULL or -1 for refused. A NULL connection or trust to a call that
 * returns nothing does nothing. One thread at a time per connection. */
#ifndef _TAAJ_TLS_H
#define _TAAJ_TLS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_TLS_RANDOM 192          /* tls::CLIENT_RANDOM: random bytes a client is made with */
#define TAAJ_TLS_TRUST_DIR "/etc/tls" /* the system's trusted certificates */
#define TAAJ_TLS_1_2 0x0303           /* TLS versions: min_version's, taaj_tls_version's */
#define TAAJ_TLS_1_3 0x0304

typedef struct taaj_tls_trust taaj_tls_trust;
typedef struct taaj_tls taaj_tls;

/* What a client offers beyond TLS 1.3, given when it is made. Set every
 * byte to zero first (memset), then `size` to sizeof(struct
 * taaj_tls_options), then what is wanted: a later version may add
 * fields, and a program built before it keeps working. A size smaller
 * than this version's, or fields past it that are not zero, are
 * refused.
 *
 * min_version: 0 or TAAJ_TLS_1_3, TLS 1.3 alone; TAAJ_TLS_1_2, TLS 1.2
 * as well (1.3 is always offered, and preferred: a server that could
 * speak 1.3 cannot make this client speak 1.2). Nothing else.
 * alpn, alpn_count: the application protocols offered (ALPN, RFC 7301),
 * in the program's order ("h2", "http/1.1"): each 1 to 255 bytes, none
 * twice; copied when the client is made. alpn_count 0: none offered.
 * (Fields are only ever added at the end.) */
struct taaj_tls_options {
    size_t size;
    int min_version;
    const char *const *alpn;
    size_t alpn_count;
};

/* A trust of no certificates yet; taaj_tls_trust_free gives it back. A
 * connection keeps its own copy: the trust may be freed while
 * connections made with it live. */
taaj_tls_trust *taaj_tls_trust_new(void);
/* One certificate, DER: 0, or -1 if it is not one this library reads
 * (then it is not added). */
int taaj_tls_trust_add(taaj_tls_trust *trust, const void *der, size_t length);
/* Every regular file named *.der in `directory`, in byte order of their
 * names, each added as taaj_tls_trust_add does: how many were added
 * (files it cannot read are left out), or -1 if the directory cannot be
 * opened. */
int taaj_tls_trust_load(taaj_tls_trust *trust, const char *directory);
size_t taaj_tls_trust_count(const taaj_tls_trust *trust);
void taaj_tls_trust_free(taaj_tls_trust *trust);

/* A client for `host` (as the certificate must name it, without a port),
 * checking the server's chain up to `trust` at the clock's time, with
 * random bytes from the kernel. NULL if `host` cannot be a name a
 * certificate has, `trust` is NULL, or there were no random bytes. */
taaj_tls *taaj_tls_client(const char *host, const taaj_tls_trust *trust);
/* The same with the time (seconds since 1970) and the TAAJ_TLS_RANDOM
 * random bytes given: for tests, which need both fixed. The bytes must
 * be random for a real connection. */
taaj_tls *taaj_tls_client_with(const char *host, const taaj_tls_trust *trust, int64_t now, const uint8_t random[TAAJ_TLS_RANDOM]);
/* taaj_tls_client and taaj_tls_client_with with options: NULL options
 * are none (the same client as theirs). NULL also if the options are
 * not ones allowed (above). */
taaj_tls *taaj_tls_client_options(const char *host, const taaj_tls_trust *trust, const struct taaj_tls_options *options);
taaj_tls *taaj_tls_client_options_with(const char *host, const taaj_tls_trust *trust, const struct taaj_tls_options *options, int64_t now,
                                       const uint8_t random[TAAJ_TLS_RANDOM]);

/* Bytes that came from the server: 0, or -1 if the connection has
 * ended with a fault (now or before) - taaj_tls_error says why. Send what
 * taaj_tls_output then has: it may hold an alert to the server. */
int taaj_tls_receive(taaj_tls *tls, const void *bytes, size_t length);
/* Bytes to send to the server, up to `capacity` of them, copied to
 * `buffer` and taken: how many; 0 when there are none. */
size_t taaj_tls_output(taaj_tls *tls, void *buffer, size_t capacity);
/* How many bytes there are to send. */
size_t taaj_tls_output_pending(taaj_tls *tls);
/* 1 once the handshake is done and the certificate accepted, else 0. */
int taaj_tls_connected(const taaj_tls *tls);
/* Bytes the server sent, up to `capacity`: how many; 0 if none is
 * waiting now. */
size_t taaj_tls_read(taaj_tls *tls, void *buffer, size_t capacity);
/* Bytes for the server, sealed into records for taaj_tls_output: 0, or
 * -1 before the handshake is done, after taaj_tls_close, or once ended.
 * A TLS 1.2 connection with an AES-GCM suite whose key has sealed all it
 * safely may (about 2^34 AES blocks: 1.2 cannot change keys) sends
 * close_notify instead and refuses this and every later write;
 * taaj_tls_error then says a new connection is needed, and reading goes
 * on until the server closes. */
int taaj_tls_write(taaj_tls *tls, const void *bytes, size_t length);
/* 1 once the server has said close_notify: nothing more will come. */
int taaj_tls_peer_closed(const taaj_tls *tls);
/* close_notify, for taaj_tls_output: nothing more will be written. */
void taaj_tls_close(taaj_tls *tls);
/* Why the connection ended with a fault, or else why it stopped writing
 * (the TLS 1.2 key above), in words, or NULL while neither; each string
 * valid until taaj_tls_free, even once a fault is said in the place of
 * the key's. A certificate refused starts "the server's certificate was
 * refused: ". */
const char *taaj_tls_error(const taaj_tls *tls);
/* 1 if it ended because the server's certificate was refused (not
 * trusted, not for this host, not valid now, not of a kind read). */
int taaj_tls_certificate_refused(const taaj_tls *tls);

/* What the handshake agreed, once taaj_tls_connected has said 1; the
 * same from then on until taaj_tls_free (a connection closed or ended
 * since included). Before: 0, NULL. Strings and bytes handed out are
 * valid until taaj_tls_free. */
/* TAAJ_TLS_1_2 or TAAJ_TLS_1_3. */
int taaj_tls_version(const taaj_tls *tls);
/* The cipher suite's IANA name ("TLS_AES_128_GCM_SHA256",
 * "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256"). */
const char *taaj_tls_cipher_name(const taaj_tls *tls);
/* The application protocol the server chose from those offered, or NULL
 * if it chose none (or none were offered). */
const char *taaj_tls_alpn(const taaj_tls *tls);
/* The server's certificates, DER, the leaf first, as it sent them: a
 * chain that was checked and accepted (it may hold certificates the
 * check did not need). Read-only. taaj_tls_peer_certificate: the one at
 * `index`, its length at *length; NULL and *length 0 past the last, or
 * before. NULL if `length` is NULL. */
size_t taaj_tls_peer_certificate_count(const taaj_tls *tls);
const uint8_t *taaj_tls_peer_certificate(const taaj_tls *tls, size_t index, size_t *length);

void taaj_tls_free(taaj_tls *tls);

#ifdef __cplusplus
}
#endif

#endif
