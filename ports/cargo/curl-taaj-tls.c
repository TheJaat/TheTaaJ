/***************************************************************************
 * curl-taaj-tls.c - curl's TLS for TheTaaJ (ports/cargo, K261,
 * k261-tls-1): a vtls backend over TheTaaJ's own TLS 1.3 client, the
 * C library's taaj/tls.h (the tls crate's client; NetSurf's fetcher is
 * its other user). tools/build-cargo.sh copies it into curl-sys's curl
 * as lib/vtls/taaj.c; cargo-taaj.patch compiles it for TheTaaJ
 * (USE_TAAJTLS) and names it in vtls.c.
 *
 * taaj/tls.h is bytes in and bytes out; this file moves the bytes
 * between it and the connection filter below (the TCP socket), as
 * curl's rustls backend does with rustls-ffi.
 *
 * The server's certificate is always checked: the chain up to a trusted
 * root, the time, and the host's name (taaj/tls.h has no call that skips
 * it). So CURLOPT_SSL_VERIFYPEER or VERIFYHOST turned off is refused
 * here rather than quietly not honoured. The roots: CURLOPT_CAINFO_BLOB
 * or CURLOPT_CAINFO (PEM certificates, or one DER certificate), else
 * CURLOPT_CAPATH (a directory of *.der files), else TheTaaJ's own,
 * TAAJ_TLS_TRUST_DIR (/etc/tls: the public web's roots and any a user
 * adds). TLS 1.3 only; no client certificates, no session resumption,
 * no ALPN (curl here has no HTTP/2), no CRLs or pinning.
 *
 * Under curl's licence (COPYING in curl-sys's curl), as the backends
 * beside it.
 ***************************************************************************/
#include "curl_setup.h"

#ifdef USE_TAAJTLS

#include <taaj/tls.h>
#include <sys/random.h>

#include "urldata.h"
#include "curl_trc.h"
#include "curlx/base64.h"
#include "curlx/dynbuf.h"
#include "curlx/fopen.h"
#include "vtls/vtls.h"
#include "vtls/vtls_int.h"

/* What one connection keeps (connssl->backend). */
struct taaj_ssl_backend_data {
  taaj_tls *tls;
  /* Plain bytes taaj_tls_write took in a send whose records could not
   * all be sent: the next send counts them as sent once they are. */
  size_t plain_out_buffered;
  /* Bytes taaj_tls_output gave that the socket has not taken yet:
   * out[out_off..out_len]. */
  unsigned char out[16384];
  size_t out_off, out_len;
  BIT(data_in_pending);  /* taaj_tls_read may have bytes */
  BIT(sent_shutdown);
};

/* A certificate, DER, into the trust. 0 if it was taken. */
static int trust_add(taaj_tls_trust *trust, const unsigned char *der,
                     size_t len)
{
  return taaj_tls_trust_add(trust, der, len) == 0 ? 0 : -1;
}

/* Every "-----BEGIN CERTIFICATE-----" block of `pem` (len bytes), or the
 * whole of it as one DER certificate if it has none: how many were
 * taken. Blocks this library cannot read are left out, as
 * taaj_tls_trust_load leaves out files. */
static int trust_add_pem(taaj_tls_trust *trust, const char *pem, size_t len)
{
  static const char begin[] = "-----BEGIN CERTIFICATE-----";
  static const char end[] = "-----END CERTIFICATE-----";
  const char *p = pem;
  const char *stop = pem + len;
  int taken = 0;
  bool any = FALSE;

  for(;;) {
    const char *b = NULL, *e = NULL, *q;
    struct dynbuf text;
    unsigned char *der = NULL;
    size_t der_len = 0;

    for(q = p; q + sizeof(begin) - 1 <= stop; q++) {
      if(!memcmp(q, begin, sizeof(begin) - 1)) {
        b = q + sizeof(begin) - 1;
        break;
      }
    }
    if(!b)
      break;
    for(q = b; q + sizeof(end) - 1 <= stop; q++) {
      if(!memcmp(q, end, sizeof(end) - 1)) {
        e = q;
        break;
      }
    }
    if(!e)
      break;
    any = TRUE;
    /* The base64 between, without its line ends and spaces. */
    curlx_dyn_init(&text, 64 * 1024);
    for(q = b; q < e; q++) {
      if(*q == '\r' || *q == '\n' || *q == ' ' || *q == '\t')
        continue;
      if(curlx_dyn_addn(&text, q, 1))
        break;
    }
    if(curlx_dyn_len(&text) &&
       !curlx_base64_decode(curlx_dyn_ptr(&text), &der, &der_len)) {
      if(!trust_add(trust, der, der_len))
        taken++;
      curlx_free(der);
    }
    curlx_dyn_free(&text);
    p = e + sizeof(end) - 1;
  }
  if(!any && len && !trust_add(trust, (const unsigned char *)pem, len))
    taken++;
  return taken;
}

/* A file's bytes into `out`. 0 if it was read whole. */
static int read_file(const char *name, struct dynbuf *out)
{
  FILE *f = curlx_fopen(name, FOPEN_READTEXT);
  if(!f)
    return -1;
  for(;;) {
    char buf[4096];
    size_t n = fread(buf, 1, sizeof(buf), f);
    if(n && curlx_dyn_addn(out, buf, n)) {
      curlx_fclose(f);
      return -1;
    }
    if(n < sizeof(buf))
      break;
  }
  if(ferror(f)) {
    curlx_fclose(f);
    return -1;
  }
  return curlx_fclose(f) == 0 ? 0 : -1;
}

/* The roots this connection's server must lead to, as the file's head
 * says. NULL after failf. */
static taaj_tls_trust *make_trust(struct Curl_cfilter *cf,
                                  struct Curl_easy *data, CURLcode *err)
{
  const struct ssl_primary_config *conn_config =
    Curl_ssl_cf_get_primary_config(cf);
  const struct curl_blob *blob = conn_config->ca_info_blob;
  taaj_tls_trust *trust = taaj_tls_trust_new();
  int taken;

  *err = CURLE_SSL_CACERT_BADFILE;
  if(!trust) {
    *err = CURLE_OUT_OF_MEMORY;
    return NULL;
  }
  if(blob) {
    taken = trust_add_pem(trust, blob->data, blob->len);
    if(taken < 1) {
      failf(data, "TLS: no certificate this machine can read in the "
            "CA blob");
      goto fail;
    }
    infof(data, "TLS: %d certificate(s) trusted, from the CA blob", taken);
  }
  else if(conn_config->CAfile) {
    struct dynbuf file;
    curlx_dyn_init(&file, 64 * 1024 * 1024);
    if(read_file(conn_config->CAfile, &file)) {
      curlx_dyn_free(&file);
      failf(data, "TLS: cannot read the CA file %s", conn_config->CAfile);
      goto fail;
    }
    taken = trust_add_pem(trust, curlx_dyn_ptr(&file), curlx_dyn_len(&file));
    curlx_dyn_free(&file);
    if(taken < 1) {
      failf(data, "TLS: no certificate this machine can read in %s",
            conn_config->CAfile);
      goto fail;
    }
    infof(data, "TLS: %d certificate(s) trusted, from %s", taken,
          conn_config->CAfile);
  }
  else {
    const char *dir = conn_config->CApath ? conn_config->CApath :
      TAAJ_TLS_TRUST_DIR;
    taken = taaj_tls_trust_load(trust, dir);
    if(taken < 1) {
      failf(data, "TLS: no certificate this machine trusts in %s", dir);
      goto fail;
    }
    infof(data, "TLS: %d certificate(s) trusted, from %s", taken, dir);
  }
  *err = CURLE_OK;
  return trust;
fail:
  taaj_tls_trust_free(trust);
  return NULL;
}

/* A connection ended with a fault: say why, and with which code. */
static CURLcode tls_fault(struct Curl_easy *data, const taaj_tls *tls,
                          CURLcode otherwise)
{
  const char *why = taaj_tls_error(tls);
  failf(data, "TLS: %s", why ? why : "the connection failed");
  return taaj_tls_certificate_refused(tls) ?
    CURLE_PEER_FAILED_VERIFICATION : otherwise;
}

/* What taaj_tls_output has, sent to the filter below, until there is no
 * more (CURLE_OK) or the socket would block (CURLE_AGAIN). taaj_tls_output
 * takes what it copies, so bytes taken but not yet sent wait in the
 * backend's own buffer and go first next time: a record is never cut. */
static CURLcode flush_out(struct Curl_cfilter *cf, struct Curl_easy *data,
                          struct taaj_ssl_backend_data *backend)
{
  size_t sent;
  CURLcode result;

  for(;;) {
    if(backend->out_off == backend->out_len) {
      backend->out_off = 0;
      backend->out_len = taaj_tls_output(backend->tls, backend->out,
                                         sizeof(backend->out));
      if(!backend->out_len)
        return CURLE_OK;
    }
    result = Curl_conn_cf_send(cf->next, data,
                               backend->out + backend->out_off,
                               backend->out_len - backend->out_off, FALSE,
                               &sent);
    if(result)
      return result;
    if(!sent) {
      failf(data, "TLS: the connection took no bytes");
      return CURLE_SEND_ERROR;
    }
    backend->out_off += sent;
  }
}

/* Bytes from the filter below given to the client. CURLE_AGAIN when none
 * came; *eof when the connection was closed under it. */
static CURLcode recv_more(struct Curl_cfilter *cf, struct Curl_easy *data,
                          taaj_tls *tls, bool *eof)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  char buf[16384];
  size_t nread = 0;
  CURLcode result;

  *eof = FALSE;
  result = Curl_conn_cf_recv(cf->next, data, buf, sizeof(buf), &nread);
  if(result)
    return result;
  if(!nread) {
    *eof = TRUE;
    connssl->peer_closed = TRUE;
    return CURLE_OK;
  }
  if(taaj_tls_receive(tls, buf, nread))
    return tls_fault(data, tls, CURLE_RECV_ERROR);
  backend->data_in_pending = TRUE;
  return CURLE_OK;
}

static CURLcode taaj_recv(struct Curl_cfilter *cf, struct Curl_easy *data,
                          char *buf, size_t len, size_t *pnread)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  taaj_tls *tls = backend->tls;
  CURLcode result = CURLE_OK;
  bool eof = FALSE;

  *pnread = 0;
  while(*pnread < len) {
    size_t n = taaj_tls_read(tls, buf + *pnread, len - *pnread);
    if(n) {
      *pnread += n;
      continue;
    }
    backend->data_in_pending = FALSE;
    if(taaj_tls_peer_closed(tls)) {
      eof = TRUE;
      break;
    }
    if(taaj_tls_error(tls))
      return tls_fault(data, tls, CURLE_RECV_ERROR);
    result = recv_more(cf, data, tls, &eof);
    /* What the client answered (a key update, an alert) goes out. */
    if(!result || result == CURLE_AGAIN) {
      CURLcode r2 = flush_out(cf, data, backend);
      /* (Blocked: what is left waits in the buffer for the next send.) */
      if(r2 && r2 != CURLE_AGAIN)
        return r2;
    }
    if(result == CURLE_AGAIN) {
      result = CURLE_OK;
      break;
    }
    if(result)
      return result;
    if(eof) {
      if(!*pnread && !taaj_tls_peer_closed(tls)) {
        failf(data, "TLS: the server closed the connection without "
              "close_notify");
        return CURLE_RECV_ERROR;
      }
      break;
    }
  }
  if(!*pnread && !eof)
    return CURLE_AGAIN;
  CURL_TRC_CF(data, cf, "taaj_recv(len=%zu) -> %d, %zu", len, (int)result,
              *pnread);
  return CURLE_OK;
}

static CURLcode taaj_send(struct Curl_cfilter *cf, struct Curl_easy *data,
                          const void *mem, size_t len, size_t *pnwritten)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  taaj_tls *tls = backend->tls;
  const unsigned char *buf = mem;
  CURLcode result;

  *pnwritten = 0;
  /* A send that blocked before: its bytes are in the client already. */
  if(backend->plain_out_buffered) {
    size_t had = backend->plain_out_buffered;
    result = flush_out(cf, data, backend);
    if(result)
      return result;
    backend->plain_out_buffered = 0;
    if(len > had) {
      buf += had;
      len -= had;
    }
    else
      len = 0;
    *pnwritten += had;
  }
  if(len) {
    if(taaj_tls_write(tls, buf, len))
      return tls_fault(data, tls, CURLE_SEND_ERROR);
    result = flush_out(cf, data, backend);
    if(result == CURLE_AGAIN) {
      backend->plain_out_buffered = len;
      return *pnwritten ? CURLE_OK : CURLE_AGAIN;
    }
    if(result)
      return result;
    *pnwritten += len;
  }
  return CURLE_OK;
}

static CURLcode taaj_connect(struct Curl_cfilter *cf, struct Curl_easy *data,
                             bool *done)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  const struct ssl_primary_config *conn_config =
    Curl_ssl_cf_get_primary_config(cf);
  CURLcode result;
  bool eof;

  *done = FALSE;
  if(!backend->tls) {
    taaj_tls_trust *trust;
    const char *host = connssl->peer.origin->hostname;
    if(!conn_config->verifypeer || !conn_config->verifyhost) {
      failf(data, "TLS: the server's certificate is always checked on "
            "TheTaaJ; it cannot be turned off");
      return CURLE_SSL_CONNECT_ERROR;
    }
    if(conn_config->version_max &&
       conn_config->version_max != CURL_SSLVERSION_MAX_DEFAULT &&
       conn_config->version_max < CURL_SSLVERSION_MAX_TLSv1_3) {
      failf(data, "TLS: only TLS 1.3 is spoken here");
      return CURLE_SSL_CONNECT_ERROR;
    }
    trust = make_trust(cf, data, &result);
    if(!trust)
      return result;
    backend->tls = taaj_tls_client(host, trust);
    taaj_tls_trust_free(trust);
    if(!backend->tls) {
      failf(data, "TLS: no client for %s", host);
      return CURLE_SSL_CONNECT_ERROR;
    }
    connssl->state = ssl_connection_negotiating;
    connssl->connecting_state = ssl_connect_2;
  }

  for(;;) {
    connssl->io_need = CURL_SSL_IO_NEED_NONE;
    result = flush_out(cf, data, backend);
    if(result == CURLE_AGAIN) {
      connssl->io_need = CURL_SSL_IO_NEED_SEND;
      return CURLE_OK;
    }
    if(result)
      return result;
    if(taaj_tls_connected(backend->tls))
      break;
    result = recv_more(cf, data, backend->tls, &eof);
    if(result == CURLE_AGAIN) {
      connssl->io_need = CURL_SSL_IO_NEED_RECV;
      return CURLE_OK;
    }
    if(result) {
      /* An alert the client sent with its fault goes to the server. */
      (void)flush_out(cf, data, backend);
      return result == CURLE_RECV_ERROR ? CURLE_SSL_CONNECT_ERROR : result;
    }
    if(eof) {
      failf(data, "TLS: the server closed the connection in the handshake");
      return CURLE_SSL_CONNECT_ERROR;
    }
  }
  /* curl here asks for no ALPN: HTTP/1.1. */
  result = Curl_alpn_set_negotiated(cf, data, connssl, NULL, 0);
  if(result)
    return result;
  infof(data, "TLS: TLS 1.3 to %s, its certificate checked",
        connssl->peer.origin->hostname);
  connssl->state = ssl_connection_complete;
  connssl->connecting_state = ssl_connect_done;
  *done = TRUE;
  return CURLE_OK;
}

static bool taaj_data_pending(struct Curl_cfilter *cf,
                              const struct Curl_easy *data)
{
  const struct ssl_connect_data *connssl = cf->ctx;
  const struct taaj_ssl_backend_data *backend = connssl->backend;
  (void)data;
  return backend && backend->tls && backend->data_in_pending;
}

static CURLcode taaj_shutdown(struct Curl_cfilter *cf, struct Curl_easy *data,
                              bool send_shutdown, bool *done)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  CURLcode result = CURLE_OK;
  char buf[1024];
  size_t nread;
  int i;

  if(!backend->tls || cf->shutdown) {
    *done = TRUE;
    return CURLE_OK;
  }
  connssl->io_need = CURL_SSL_IO_NEED_NONE;
  *done = FALSE;
  if(!backend->sent_shutdown) {
    backend->sent_shutdown = TRUE;
    if(send_shutdown)
      taaj_tls_close(backend->tls);
  }
  result = flush_out(cf, data, backend);
  if(result == CURLE_AGAIN) {
    connssl->io_need = CURL_SSL_IO_NEED_SEND;
    return CURLE_OK;
  }
  if(!result) {
    for(i = 0; i < 10; i++) {
      result = taaj_recv(cf, data, buf, sizeof(buf), &nread);
      if(result || !nread)
        break;
    }
    if(result == CURLE_AGAIN) {
      connssl->io_need = CURL_SSL_IO_NEED_RECV;
      result = CURLE_OK;
    }
    else if(!result && !nread)
      *done = TRUE;
  }
  cf->shutdown = (result || *done);
  return result;
}

static void taaj_close(struct Curl_cfilter *cf, struct Curl_easy *data)
{
  struct ssl_connect_data *connssl = cf->ctx;
  struct taaj_ssl_backend_data *backend = connssl->backend;
  (void)data;
  if(backend && backend->tls) {
    taaj_tls_free(backend->tls);
    backend->tls = NULL;
  }
}

static void *taaj_get_internals(struct ssl_connect_data *connssl,
                                CURLINFO info)
{
  struct taaj_ssl_backend_data *backend = connssl->backend;
  (void)info;
  return backend->tls;
}

static size_t taaj_version(char *buffer, size_t size)
{
  return curl_msnprintf(buffer, size, "taaj-tls");
}

static CURLcode taaj_random(struct Curl_easy *data, unsigned char *entropy,
                            size_t length)
{
  (void)data;
  while(length) {
    ssize_t n = getrandom(entropy, length > 256 ? 256 : length, 0);
    if(n <= 0)
      return CURLE_FAILED_INIT;
    entropy += n;
    length -= (size_t)n;
  }
  return CURLE_OK;
}

const struct Curl_ssl Curl_ssl_taaj = {
  { CURLSSLBACKEND_NONE, "taaj" },
  SSLSUPP_CAINFO_BLOB |            /* supports */
  SSLSUPP_CA_PATH,
  sizeof(struct taaj_ssl_backend_data),

  NULL,                            /* init */
  NULL,                            /* cleanup */
  taaj_version,                    /* version */
  taaj_shutdown,                   /* shutdown */
  taaj_data_pending,               /* data_pending */
  taaj_random,                     /* random */
  NULL,                            /* cert_status_request */
  taaj_connect,                    /* connect */
  Curl_ssl_adjust_pollset,         /* adjust_pollset */
  taaj_get_internals,              /* get_internals */
  taaj_close,                      /* close_one */
  NULL,                            /* close_all */
  NULL,                            /* set_engine */
  NULL,                            /* set_engine_default */
  NULL,                            /* engines_list */
  NULL,                            /* sha256sum */
  taaj_recv,                       /* recv decrypted data */
  taaj_send,                       /* send data to encrypt */
  NULL,                            /* get_channel_binding */
};

#endif /* USE_TAAJTLS */
