/* gio-taaj-tls.h - GIO's TLS over TheTaaJ's own TLS (webkit-1,
 * docs/design/gio-tls.md): the GTlsBackend that libsoup, and through it
 * WebKit's Network process, reaches HTTPS through.
 *
 * Nothing finds the backend by itself (no GIO module is ever loaded on
 * TheTaaJ): the program registers it, first, before anything asks GIO
 * for the default TLS backend, which GIO then keeps for the life of the
 * process. Every WebKit process calls taaj_gio_tls_register first.
 *
 * The server's certificate is always checked, inside taaj/tls.h's
 * handshake: there are no certificate exceptions, and GIO's
 * certificate-acceptance signal is never emitted, so no handler
 * connected to it ever runs. */
#ifndef GIO_TAAJ_TLS_H
#define GIO_TAAJ_TLS_H

#include <glib.h>

G_BEGIN_DECLS

/* Registers the backend as GIO's TLS backend ("taaj", priority 100).
 * TRUE if g_tls_backend_get_default () is then this backend; FALSE if
 * GIO had already chosen another (the default was asked for first, or
 * GIO_USE_TLS names GIO's "dummy"): then every TLS connection fails.
 * Later calls only answer again. Thread-safe. */
gboolean taaj_gio_tls_register (void);

G_END_DECLS

#endif
