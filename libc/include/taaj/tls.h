/* taaj/tls.h - a TLS 1.3 client for C programs (k235-web-1): the tls
 * crate's client, in libc, the server's certificate always checked.
 * NetSurf's http and https fetcher is the first to use it.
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
 * address). Anything else ends the connection with an alert to the
 * server; taaj_tls_error says why, and taaj_tls_certificate_refused
 * says whether the certificate was the fault. There is no call that
 * skips the check.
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

typedef struct taaj_tls_trust taaj_tls_trust;
typedef struct taaj_tls taaj_tls;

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
 * -1 before the handshake is done, after taaj_tls_close, or once ended. */
int taaj_tls_write(taaj_tls *tls, const void *bytes, size_t length);
/* 1 once the server has said close_notify: nothing more will come. */
int taaj_tls_peer_closed(const taaj_tls *tls);
/* close_notify, for taaj_tls_output: nothing more will be written. */
void taaj_tls_close(taaj_tls *tls);
/* Why the connection ended with a fault, in words, or NULL while it has
 * not; valid until taaj_tls_free. A certificate refused starts "the
 * server's certificate was refused: ". */
const char *taaj_tls_error(const taaj_tls *tls);
/* 1 if it ended because the server's certificate was refused (not
 * trusted, not for this host, not valid now, not of a kind read). */
int taaj_tls_certificate_refused(const taaj_tls *tls);
void taaj_tls_free(taaj_tls *tls);

#ifdef __cplusplus
}
#endif

#endif
