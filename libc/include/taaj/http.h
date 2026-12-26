/* taaj/http.h - an HTTP/1.1 answer read as it comes, for C programs
 * (k235-web-1): the http crate's reader, in libc. NetSurf's http and
 * https fetcher is the first to use it: it sends its request itself, and
 * gives every byte that comes back to taaj_http_push.
 *
 * The body's framing (RFC 9112): chunked, a Content-Length, or until the
 * connection closes (then taaj_http_end says the answer is whole). A
 * 1xx answer is passed over; 204 and 304 have no body. The head may be
 * 16 KiB at most and the body `body_max` bytes; past either the answer
 * is refused as it comes.
 *
 * A body in gzip or deflate (Content-Encoding) is held until whole and
 * given undone, at most `body_max` bytes once undone; its
 * Content-Encoding and Content-Length are then not among the headers,
 * since they no longer say what the body is. Another encoding is
 * refused. An answer refused gives nothing more. */
#ifndef _TAAJ_HTTP_H
#define _TAAJ_HTTP_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct taaj_http taaj_http;

/* A reader for one answer; taaj_http_free gives it back. */
taaj_http *taaj_http_new(size_t body_max);
/* Bytes that came: 1 once the answer is whole, 0 while more is wanted,
 * -1 if it is refused (taaj_http_error says why). After 1 or -1, the
 * same again, and nothing more is read. */
int taaj_http_push(taaj_http *http, const void *bytes, size_t length);
/* The connection has closed: 1 if the answer is whole (a body that ends
 * when the connection does), -1 if it was cut short or refused. */
int taaj_http_end(taaj_http *http);
/* The status (200, 302, ...) once the head has come, else 0. */
int taaj_http_status(const taaj_http *http);
/* The head's headers, once it has come: how many, and each one's name
 * (in lower case) and value, without the spaces around it; 0, or -1 for
 * an index past the last. Valid until taaj_http_free. */
size_t taaj_http_header_count(const taaj_http *http);
int taaj_http_header(const taaj_http *http, size_t index, const char **name, const char **value);
/* The first header called `name` (any case), or NULL. */
const char *taaj_http_find(const taaj_http *http, const char *name);
/* Body bytes ready, up to `capacity`, copied to `buffer` and taken: how
 * many; 0 if none is ready now. */
size_t taaj_http_body(taaj_http *http, void *buffer, size_t capacity);
/* Why the answer was refused, in words (static), or NULL. */
const char *taaj_http_error(const taaj_http *http);
void taaj_http_free(taaj_http *http);

#ifdef __cplusplus
}
#endif

#endif
