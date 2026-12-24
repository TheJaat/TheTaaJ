/*
 * NetSurf's http: and https: fetcher for TheTaaJ (K235's step 3,
 * k235-web-1): TheTaaJ's own TCP (libc's sockets) and TLS 1.3 (libc's
 * taaj/tls.h, the tls crate's client), the answer read by libc's
 * taaj/http.h (the http crate's reader: chunks, lengths, gzip and
 * deflate undone). tools/build-netsurf.sh copies this file to
 * netsurf/content/fetchers/taaj_http.c; netsurf-taaj.patch builds and
 * registers it in place of curl's.
 *
 * Each fetch is a few steps, taken from NetSurf's fetcher poll (every
 * 10 ms while any fetch is active), never waiting there but for the
 * name's lookup and the TCP connection, which libc's connect does
 * before it returns:
 *
 *   connect    the host's address (getaddrinfo: /etc/hosts, then the
 *              name server), a TCP connection, made non-blocking; for
 *              https a TLS client for the host's name
 *   handshake  (https) bytes both ways until the TLS client is
 *              connected - the server's certificate checked up to
 *              /etc/tls's, for this host, now
 *   request    the request: GET, or POST of a form NetSurf encoded
 *   answer     what comes back, to the reader; its head to NetSurf's
 *              llcache as FETCH_HEADERs, a redirect as FETCH_REDIRECT
 *              (llcache follows it), the body as FETCH_DATA, its end
 *              as FETCH_FINISHED
 *
 * Anything that fails is FETCH_ERROR with the reason in words, which
 * NetSurf shows on its error page (about:query/fetcherror) - a
 * certificate refused too: FETCH_CERT_ERR would offer the page's
 * "proceed anyway", and there is no such thing here. Nothing turns the
 * certificate check off.
 *
 * Each fetch is one connection (Connection: close): NetSurf fetches a
 * page's parts side by side, a few per host. A body is at most
 * TAAJ_FETCH_BODY_MAX bytes (once undone). A fetch with nothing coming
 * for TAAJ_FETCH_QUIET_SECONDS fails. A multipart form (a file upload)
 * is not sent yet: refused, said so.
 *
 * Each fetch's end is said on standard output, for the boot test
 * (netsurf-web64-test) and for whoever runs NetSurf from a shell:
 *   [netsurf] fetched URL: STATUS, N bytes
 *   [netsurf] fetch of URL failed: REASON
 */

#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>
#include <sys/socket.h>

#include <taaj/http.h>
#include <taaj/tls.h>

#include <libwapcaplet/libwapcaplet.h>

#include "utils/corestrings.h"
#include "utils/log.h"
#include "utils/messages.h"
#include "utils/nsurl.h"
#include "utils/ring.h"
#include "utils/useragent.h"
#include "utils/utils.h"
#include "content/fetch.h"
#include "content/fetchers.h"
#include "content/urldb.h"

/* The largest body taken, once undone: more than any page, picture or
 * sheet this browser shows. */
#define TAAJ_FETCH_BODY_MAX (32u << 20)
/* A fetch with nothing coming for this long fails. */
#define TAAJ_FETCH_QUIET_SECONDS 30
/* At most this much read per fetch per poll, so that one big answer does
 * not hold the window up. */
#define TAAJ_FETCH_PIECE 16384
#define TAAJ_FETCH_PIECES 16

enum taaj_fetch_step {
	STEP_CONNECT,
	STEP_HANDSHAKE,
	STEP_REQUEST,
	STEP_ANSWER,
	STEP_DONE,
};

struct taaj_fetch {
	struct fetch *parent;
	nsurl *url;
	bool https;
	bool only_2xx;
	char *post;		/* the urlencoded form, or NULL */
	bool multipart;		/* a multipart form: refused */
	char **headers;		/* NetSurf's own, NULL-ended */

	enum taaj_fetch_step step;
	int fd;
	taaj_tls *tls;
	taaj_http *http;
	char *request;
	size_t request_length;
	/* Bytes to send (the request itself for http; TLS records for
	 * https), and how many have gone. */
	char *out;
	size_t out_length, out_sent, out_size;
	bool head_given;
	size_t body_given;
	time_t heard;		/* when something last came */

	bool started, aborted, locked;
	struct taaj_fetch *r_next, *r_prev;
};

/* The fetches started and not yet ended. */
static struct taaj_fetch *ring = NULL;
/* /etc/tls's certificates, read at the first https fetch. */
static taaj_tls_trust *trust = NULL;

static time_t now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec;
}

static bool fetch_taaj_initialise(lwc_string *scheme)
{
	(void)scheme;
	return true;
}

static void fetch_taaj_finalise(lwc_string *scheme)
{
	(void)scheme;
	if (ring == NULL && trust != NULL) {
		taaj_tls_trust_free(trust);
		trust = NULL;
	}
}

static bool fetch_taaj_can_fetch(const nsurl *url)
{
	(void)url;
	return true;
}

/* NetSurf's callback, with the fetch marked as inside one: an abort
 * then only marks it, and the poll ends it. */
static void send_message(struct taaj_fetch *f, const fetch_msg *msg)
{
	f->locked = true;
	fetch_send_callback(msg, f->parent);
	f->locked = false;
}

/* The fetch ended: why, said to NetSurf and on standard output. */
static void fail(struct taaj_fetch *f, const char *why)
{
	fetch_msg msg;

	printf("[netsurf] fetch of %s failed: %s\n", nsurl_access(f->url), why);
	fflush(stdout);
	f->step = STEP_DONE;
	msg.type = FETCH_ERROR;
	msg.data.error = why;
	send_message(f, &msg);
}

static void *fetch_taaj_setup(struct fetch *parent, nsurl *url,
		bool only_2xx, bool downgrade_tls, const char *post_urlenc,
		const struct fetch_multipart_data *post_multipart,
		const char **headers)
{
	struct taaj_fetch *f;
	size_t n = 0, i;

	(void)downgrade_tls; /* TLS 1.3 only: there is nothing to go down to */
	f = calloc(1, sizeof(*f));
	if (f == NULL)
		return NULL;
	f->parent = parent;
	f->url = nsurl_ref(url);
	f->https = nsurl_get_scheme_type(url) == NSURL_SCHEME_HTTPS;
	f->only_2xx = only_2xx;
	f->fd = -1;
	f->multipart = post_multipart != NULL;
	if (post_urlenc != NULL && (f->post = strdup(post_urlenc)) == NULL)
		goto failed;
	while (headers != NULL && headers[n] != NULL)
		n++;
	f->headers = calloc(n + 1, sizeof(char *));
	if (f->headers == NULL)
		goto failed;
	for (i = 0; i < n; i++)
		if ((f->headers[i] = strdup(headers[i])) == NULL)
			goto failed;
	return f;

failed:
	if (f->headers != NULL)
		for (i = 0; f->headers[i] != NULL; i++)
			free(f->headers[i]);
	free(f->headers);
	free(f->post);
	nsurl_unref(f->url);
	free(f);
	return NULL;
}

static bool fetch_taaj_start(void *vf)
{
	struct taaj_fetch *f = vf;

	f->started = true;
	f->heard = now();
	RING_INSERT(ring, f);
	return true;
}

static void fetch_taaj_abort(void *vf)
{
	struct taaj_fetch *f = vf;

	if (f->started) {
		/* The poll ends it: it may be inside a callback now. */
		f->aborted = true;
	} else {
		fetch_remove_from_queues(f->parent);
		fetch_free(f->parent);
	}
}

static void fetch_taaj_free(void *vf)
{
	struct taaj_fetch *f = vf;
	size_t i;

	if (f->tls != NULL)
		taaj_tls_free(f->tls);
	if (f->http != NULL)
		taaj_http_free(f->http);
	if (f->fd >= 0)
		close(f->fd);
	for (i = 0; f->headers[i] != NULL; i++)
		free(f->headers[i]);
	free(f->headers);
	free(f->post);
	free(f->request);
	free(f->out);
	nsurl_unref(f->url);
	free(f);
}

/* `text` added to the request; false if there is no memory. */
static bool add(struct taaj_fetch *f, const char *text, size_t length)
{
	char *more = realloc(f->request, f->request_length + length + 1);
	if (more == NULL)
		return false;
	memcpy(more + f->request_length, text, length);
	f->request = more;
	f->request_length += length;
	f->request[f->request_length] = '\0';
	return true;
}

static bool add_line(struct taaj_fetch *f, const char *name, const char *value)
{
	return add(f, name, strlen(name)) && add(f, ": ", 2) &&
		add(f, value, strlen(value)) && add(f, "\r\n", 2);
}

/* The request, as bytes: its line, its headers, its body. */
static const char *make_request(struct taaj_fetch *f, const char *host, const char *port)
{
	char *target = NULL, *cookie, host_line[300], length[32];
	size_t target_length, i;
	bool ok;

	if (nsurl_get(f->url, NSURL_PATH | NSURL_QUERY, &target, &target_length) != NSERROR_OK)
		return "no memory";
	if (port != NULL)
		snprintf(host_line, sizeof host_line, strchr(host, ':') ? "[%s]:%s" : "%s:%s", host, port);
	else
		snprintf(host_line, sizeof host_line, strchr(host, ':') ? "[%s]" : "%s", host);
	ok = add(f, f->post != NULL ? "POST " : "GET ", f->post != NULL ? 5 : 4) &&
		add(f, target, target_length) &&
		add(f, " HTTP/1.1\r\n", 11) &&
		add_line(f, "Host", host_line) &&
		add_line(f, "User-Agent", user_agent_string()) &&
		add_line(f, "Accept", "*/*") &&
		add_line(f, "Accept-Encoding", "gzip, deflate") &&
		add_line(f, "Connection", "close");
	free(target);
	cookie = urldb_get_cookie(f->url, true);
	if (ok && cookie != NULL)
		ok = add_line(f, "Cookie", cookie);
	free(cookie);
	/* NetSurf's own (If-None-Match, If-Modified-Since, ...), each a
	 * whole "Name: value". */
	for (i = 0; ok && f->headers[i] != NULL; i++)
		ok = add(f, f->headers[i], strlen(f->headers[i])) && add(f, "\r\n", 2);
	if (ok && f->post != NULL) {
		snprintf(length, sizeof length, "%zu", strlen(f->post));
		ok = add_line(f, "Content-Type", "application/x-www-form-urlencoded") &&
			add_line(f, "Content-Length", length);
	}
	ok = ok && add(f, "\r\n", 2);
	if (ok && f->post != NULL)
		ok = add(f, f->post, strlen(f->post));
	return ok ? NULL : "no memory";
}

/* Why the TLS connection ended, in words. */
static const char *tls_why(struct taaj_fetch *f)
{
	const char *why = taaj_tls_error(f->tls);
	return why != NULL ? why : "the TLS connection ended";
}

/* The connection: the name looked up, TCP connected and made
 * non-blocking, the TLS client made. */
static void step_connect(struct taaj_fetch *f)
{
	lwc_string *host_l, *port_l;
	char host[256], port[8];
	const char *why;
	struct addrinfo hints, *found = NULL, *a;
	int status, fd = -1;

	if (f->multipart) {
		fail(f, "a form with files (multipart) is not sent yet");
		return;
	}
	host_l = nsurl_get_component(f->url, NSURL_HOST);
	if (host_l == NULL || lwc_string_length(host_l) == 0 || lwc_string_length(host_l) >= sizeof host) {
		if (host_l != NULL)
			lwc_string_unref(host_l);
		fail(f, "no host in the address");
		return;
	}
	memcpy(host, lwc_string_data(host_l), lwc_string_length(host_l));
	host[lwc_string_length(host_l)] = '\0';
	lwc_string_unref(host_l);
	port_l = nsurl_get_component(f->url, NSURL_PORT);
	if (port_l != NULL && lwc_string_length(port_l) < sizeof port) {
		memcpy(port, lwc_string_data(port_l), lwc_string_length(port_l));
		port[lwc_string_length(port_l)] = '\0';
	} else {
		strcpy(port, f->https ? "443" : "80");
	}
	why = make_request(f, host, port_l != NULL ? port : NULL);
	if (port_l != NULL)
		lwc_string_unref(port_l);
	if (why != NULL) {
		fail(f, why);
		return;
	}

	memset(&hints, 0, sizeof hints);
	hints.ai_family = AF_UNSPEC;
	hints.ai_socktype = SOCK_STREAM;
	status = getaddrinfo(host, port, &hints, &found);
	if (status != 0) {
		fail(f, "the host's name is not known");
		return;
	}
	for (a = found; a != NULL; a = a->ai_next) {
		fd = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
		if (fd < 0)
			continue;
		if (connect(fd, a->ai_addr, a->ai_addrlen) == 0)
			break;
		close(fd);
		fd = -1;
	}
	freeaddrinfo(found);
	if (fd < 0) {
		fail(f, "the server could not be reached");
		return;
	}
	if (fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK) != 0) {
		close(fd);
		fail(f, "the connection could not be made non-blocking");
		return;
	}
	f->fd = fd;
	f->http = taaj_http_new(TAAJ_FETCH_BODY_MAX);
	if (f->http == NULL) {
		fail(f, "no memory");
		return;
	}
	if (!f->https) {
		f->step = STEP_REQUEST;
		return;
	}
	if (trust == NULL) {
		int n;
		trust = taaj_tls_trust_new();
		if (trust == NULL) {
			fail(f, "no memory");
			return;
		}
		n = taaj_tls_trust_load(trust, TAAJ_TLS_TRUST_DIR);
		printf("[netsurf] https: %d certificate(s) trusted, from %s\n", n < 0 ? 0 : n, TAAJ_TLS_TRUST_DIR);
		fflush(stdout);
	}
	f->tls = taaj_tls_client(host, trust);
	if (f->tls == NULL) {
		fail(f, "the host's name cannot be one a certificate names");
		return;
	}
	f->step = STEP_HANDSHAKE;
}

/* What there is to send, sent as far as the socket takes it now: false
 * if the connection has failed. */
static bool flush(struct taaj_fetch *f)
{
	for (;;) {
		ssize_t n;

		if (f->out_sent == f->out_length && f->tls != NULL) {
			size_t pending = taaj_tls_output_pending(f->tls);
			if (pending == 0)
				return true;
			if (pending > f->out_size) {
				char *more = realloc(f->out, pending);
				if (more == NULL)
					return false;
				f->out = more;
				f->out_size = pending;
			}
			f->out_length = taaj_tls_output(f->tls, f->out, f->out_size);
			f->out_sent = 0;
		}
		if (f->out_sent == f->out_length)
			return true;
		n = send(f->fd, f->out + f->out_sent, f->out_length - f->out_sent, MSG_NOSIGNAL);
		if (n < 0)
			return errno == EAGAIN || errno == EWOULDBLOCK;
		f->out_sent += n;
	}
}

/* The answer's head, given to NetSurf: false if the fetch ended there
 * (a redirect, not modified, not 2xx when only that would do). */
static bool give_head(struct taaj_fetch *f)
{
	fetch_msg msg;
	char line[4096];
	const char *name, *value, *location;
	size_t i, count = taaj_http_header_count(f->http);
	int status = taaj_http_status(f->http);

	f->head_given = true;
	fetch_set_http_code(f->parent, status);
	for (i = 0; i < count && !f->aborted; i++) {
		int n;
		if (taaj_http_header(f->http, i, &name, &value) != 0)
			continue;
		if (strcasecmp(name, "set-cookie") == 0)
			fetch_set_cookie(f->parent, value);
		/* As curl gives them: "Name: value", a C string. */
		n = snprintf(line, sizeof line, "%s: %s", name, value);
		if (n < 0 || (size_t)n >= sizeof line)
			continue;
		msg.type = FETCH_HEADER;
		msg.data.header_or_data.buf = (const uint8_t *)line;
		msg.data.header_or_data.len = n;
		send_message(f, &msg);
	}
	if (f->aborted)
		return false;
	location = taaj_http_find(f->http, "location");
	if (status >= 300 && status < 400 && status != 304 && location != NULL) {
		printf("[netsurf] fetched %s: %d, to %s\n", nsurl_access(f->url), status, location);
		fflush(stdout);
		f->step = STEP_DONE;
		msg.type = FETCH_REDIRECT;
		msg.data.redirect = location;
		send_message(f, &msg);
		return false;
	}
	if (status == 304 && f->post == NULL) {
		f->step = STEP_DONE;
		msg.type = FETCH_NOTMODIFIED;
		send_message(f, &msg);
		return false;
	}
	if (f->only_2xx && (status < 200 || status > 299)) {
		fail(f, messages_get("Not2xx"));
		return false;
	}
	return true;
}

/* What the reader has, given to NetSurf; the end said if it is whole
 * (1) or refused (-1). */
static void give(struct taaj_fetch *f, int state)
{
	fetch_msg msg;
	char piece[TAAJ_FETCH_PIECE];
	size_t n;

	if (!f->head_given && taaj_http_status(f->http) != 0 && !give_head(f))
		return;
	while (f->head_given && !f->aborted && (n = taaj_http_body(f->http, piece, sizeof piece)) > 0) {
		f->body_given += n;
		msg.type = FETCH_DATA;
		msg.data.header_or_data.buf = (const uint8_t *)piece;
		msg.data.header_or_data.len = n;
		send_message(f, &msg);
	}
	if (f->aborted || f->step == STEP_DONE)
		return;
	if (state < 0) {
		fail(f, taaj_http_error(f->http));
	} else if (state > 0) {
		printf("[netsurf] fetched %s: %d, %zu bytes\n", nsurl_access(f->url), taaj_http_status(f->http), f->body_given);
		fflush(stdout);
		f->step = STEP_DONE;
		msg.type = FETCH_FINISHED;
		send_message(f, &msg);
	}
}

/* Bytes that came, read as far as there are any now: to the TLS client
 * and from it, or straight, to the reader. */
static void receive(struct taaj_fetch *f)
{
	char piece[TAAJ_FETCH_PIECE];
	int pieces;

	for (pieces = 0; pieces < TAAJ_FETCH_PIECES && f->step != STEP_DONE && !f->aborted; pieces++) {
		ssize_t n = recv(f->fd, piece, sizeof piece, 0);
		int state = 0;

		if (n < 0) {
			if (errno != EAGAIN && errno != EWOULDBLOCK)
				fail(f, "the connection failed");
			return;
		}
		f->heard = now();
		if (n == 0) {
			/* The server closed: the end of an answer that ends so,
			 * or one cut short. */
			if (f->tls != NULL && !taaj_tls_connected(f->tls)) {
				fail(f, "the server closed the connection during the TLS handshake");
				return;
			}
			give(f, taaj_http_end(f->http));
			if (f->step != STEP_DONE && !f->aborted)
				fail(f, "the connection ended before the answer did");
			return;
		}
		if (f->tls != NULL) {
			char plain[TAAJ_FETCH_PIECE];
			size_t got;

			if (taaj_tls_receive(f->tls, piece, n) != 0) {
				/* The alert to the server, if it will take it. */
				flush(f);
				fail(f, tls_why(f));
				return;
			}
			if (f->step == STEP_HANDSHAKE) {
				if (taaj_tls_connected(f->tls))
					f->step = STEP_REQUEST;
				return;
			}
			while (state == 0 && (got = taaj_tls_read(f->tls, plain, sizeof plain)) > 0)
				state = taaj_http_push(f->http, plain, got);
		} else {
			state = taaj_http_push(f->http, piece, n);
		}
		give(f, state);
	}
}

/* One fetch, as far as it can go now without waiting. */
static void step(struct taaj_fetch *f)
{
	if (f->step == STEP_CONNECT) {
		step_connect(f);
		if (f->step == STEP_DONE)
			return;
	}
	if (f->step == STEP_HANDSHAKE) {
		if (!flush(f)) {
			fail(f, "the connection failed");
			return;
		}
		receive(f);
		if (f->step != STEP_REQUEST)
			goto quiet;
	}
	if (f->step == STEP_REQUEST) {
		if (f->tls != NULL) {
			if (taaj_tls_write(f->tls, f->request, f->request_length) != 0) {
				fail(f, tls_why(f));
				return;
			}
		} else {
			f->out = f->request;
			f->out_length = f->out_size = f->request_length;
			f->out_sent = 0;
			f->request = NULL;
		}
		f->step = STEP_ANSWER;
	}
	if (f->step == STEP_ANSWER) {
		if (!flush(f)) {
			fail(f, "the connection failed");
			return;
		}
		receive(f);
	}
quiet:
	if (f->step != STEP_DONE && !f->aborted && now() - f->heard > TAAJ_FETCH_QUIET_SECONDS)
		fail(f, "no answer for 30 seconds");
}

static void fetch_taaj_poll(lwc_string *scheme)
{
	struct taaj_fetch *f, *kept = NULL;

	(void)scheme;
	while (ring != NULL) {
		f = ring;
		RING_REMOVE(ring, f);
		if (f->locked) {
			/* Inside a callback: polled again from it. Next time. */
			RING_INSERT(kept, f);
			continue;
		}
		if (!f->aborted)
			step(f);
		if (f->aborted || f->step == STEP_DONE) {
			fetch_remove_from_queues(f->parent);
			fetch_free(f->parent);
		} else {
			RING_INSERT(kept, f);
		}
	}
	ring = kept;
}

/* Registered by fetch.c's fetcher_init (netsurf-taaj.patch), for both
 * schemes. */
nserror fetch_taaj_register(void);

nserror fetch_taaj_register(void)
{
	const struct fetcher_operation_table ops = {
		.initialise = fetch_taaj_initialise,
		.acceptable = fetch_taaj_can_fetch,
		.setup = fetch_taaj_setup,
		.start = fetch_taaj_start,
		.abort = fetch_taaj_abort,
		.free = fetch_taaj_free,
		.poll = fetch_taaj_poll,
		.finalise = fetch_taaj_finalise,
	};
	nserror error;

	error = fetcher_add(lwc_string_ref(corestring_lwc_http), &ops);
	if (error != NSERROR_OK)
		return error;
	return fetcher_add(lwc_string_ref(corestring_lwc_https), &ops);
}
