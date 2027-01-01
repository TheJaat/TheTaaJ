/* gio-taaj-tls.c - GIO's TLS backend over taaj/tls.h (webkit-1): the
 * design is docs/design/gio-tls.md, and its sections are named below.
 *
 * Types: TaajTlsBackend (GTlsBackend), TaajTlsClientConnection
 * (GTlsConnection, GTlsClientConnection, GInitable) with its two
 * streams, TaajTlsCertificate (GTlsCertificate, GInitable),
 * TaajTlsDatabase (GTlsDatabase) and TaajTlsRefused (what every kind
 * that is not made is: its init always fails).
 *
 * What is never here: a call that emits a signal by name (the library
 * is built and checked to reference no g_signal_emit* and to hold no
 * name of GIO's certificate-acceptance signal, section 3), a decision
 * taken from a certificate's contents (only taaj/tls.h decides), a
 * private key, a server. */
#define GLIB_DISABLE_DEPRECATION_WARNINGS
#include <string.h>

#include <gio/gio.h>
#include <taaj/tls.h>

#include "gio-taaj-tls.h"

/* The system's roots (section 5). The host test builds the library with
 * its own directory; TheTaaJ's build never sets this. */
#ifndef GIO_TAAJ_TLS_TRUST_DIR
#define GIO_TAAJ_TLS_TRUST_DIR TAAJ_TLS_TRUST_DIR
#endif

#define RECORD_BYTES 16384    /* at most this much of a write sealed per call */
#define BASE_READ_BYTES 16384 /* one non-blocking read of the base stream */

static void
wipe (void *bytes, gsize length)
{
  volatile guint8 *p = bytes;

  while (length--)
    *p++ = 0;
}

/* ------------------------------------------------------------------ */
/* A byte buffer: [start, end) of data, wiped when it grows or is freed. */

typedef struct
{
  guint8 *data;
  gsize start, end, capacity;
} Buffer;

static gsize
buffer_length (const Buffer *b)
{
  return b->end - b->start;
}

/* Room for `more` bytes after end. */
static void
buffer_reserve (Buffer *b, gsize more)
{
  gsize length = buffer_length (b);
  gsize capacity;
  guint8 *data;

  if (b->capacity - b->end >= more)
    return;
  if (b->start > 0 && b->capacity - length >= more)
    {
      memmove (b->data, b->data + b->start, length);
      wipe (b->data + length, b->end - length);
      b->start = 0;
      b->end = length;
      return;
    }
  capacity = MAX (b->capacity * 2, length + more);
  capacity = MAX (capacity, 4096);
  data = g_malloc (capacity);
  if (length)
    memcpy (data, b->data + b->start, length);
  if (b->data)
    {
      wipe (b->data, b->capacity);
      g_free (b->data);
    }
  b->data = data;
  b->capacity = capacity;
  b->start = 0;
  b->end = length;
}

/* n bytes taken from the front, wiped (plaintext a caller has read is
 * not left in the heap). */
static void
buffer_take (Buffer *b, gsize n)
{
  wipe (b->data + b->start, n);
  b->start += n;
  if (b->start == b->end)
    b->start = b->end = 0;
}

static void
buffer_free (Buffer *b)
{
  if (b->data)
    {
      wipe (b->data, b->capacity);
      g_free (b->data);
    }
  memset (b, 0, sizeof *b);
}

/* ------------------------------------------------------------------ */
/* Types */

#define TAAJ_TYPE_TLS_BACKEND (taaj_tls_backend_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsBackend, taaj_tls_backend, TAAJ, TLS_BACKEND, GObject)
#define TAAJ_TYPE_TLS_CLIENT_CONNECTION (taaj_tls_client_connection_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsClientConnection, taaj_tls_client_connection, TAAJ, TLS_CLIENT_CONNECTION, GTlsConnection)
#define TAAJ_TYPE_TLS_INPUT_STREAM (taaj_tls_input_stream_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsInputStream, taaj_tls_input_stream, TAAJ, TLS_INPUT_STREAM, GInputStream)
#define TAAJ_TYPE_TLS_OUTPUT_STREAM (taaj_tls_output_stream_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsOutputStream, taaj_tls_output_stream, TAAJ, TLS_OUTPUT_STREAM, GOutputStream)
#define TAAJ_TYPE_TLS_CERTIFICATE (taaj_tls_certificate_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsCertificate, taaj_tls_certificate, TAAJ, TLS_CERTIFICATE, GTlsCertificate)
#define TAAJ_TYPE_TLS_DATABASE (taaj_tls_database_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsDatabase, taaj_tls_database, TAAJ, TLS_DATABASE, GTlsDatabase)
#define TAAJ_TYPE_TLS_REFUSED (taaj_tls_refused_get_type ())
G_DECLARE_FINAL_TYPE (TaajTlsRefused, taaj_tls_refused, TAAJ, TLS_REFUSED, GObject)

/* The connection's streams: each a view of its connection, which it
 * only weakly holds (the connection owns them). */
struct _TaajTlsInputStream
{
  GInputStream parent_instance;
  GWeakRef conn;
};

struct _TaajTlsOutputStream
{
  GOutputStream parent_instance;
  GWeakRef conn;
};

/* ------------------------------------------------------------------ */
/* Certificates (section 4) */

struct _TaajTlsCertificate
{
  GTlsCertificate parent_instance;

  GByteArray *der;        /* once made: the certificate, DER; never changes */
  GByteArray *der_given;  /* construct-only: "certificate" */
  gchar *pem_given;       /* construct-only: "certificate-pem" */
  GTlsCertificate *issuer;
  gboolean key_given;     /* a private key or PKCS #11 URI was set to a value */
  gboolean made;
};

enum
{
  CERT_PROP_0,
  CERT_PROP_CERTIFICATE,
  CERT_PROP_CERTIFICATE_PEM,
  CERT_PROP_PRIVATE_KEY,
  CERT_PROP_PRIVATE_KEY_PEM,
  CERT_PROP_ISSUER,
  CERT_PROP_PKCS11_URI,
  CERT_PROP_PRIVATE_KEY_PKCS11_URI,
  CERT_PROP_NOT_VALID_BEFORE,
  CERT_PROP_NOT_VALID_AFTER,
  CERT_PROP_SUBJECT_NAME,
  CERT_PROP_ISSUER_NAME,
  CERT_PROP_DNS_NAMES,
  CERT_PROP_IP_ADDRESSES,
};

static void taaj_tls_certificate_initable_init (GInitableIface *iface);

G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsCertificate, taaj_tls_certificate, G_TYPE_TLS_CERTIFICATE,
                               G_IMPLEMENT_INTERFACE (G_TYPE_INITABLE, taaj_tls_certificate_initable_init))

/* One whole DER SEQUENCE: tag 0x30, a definite length in its shortest
 * form, ending exactly at the end. */
static gboolean
der_is_one_sequence (const guint8 *d, gsize n)
{
  gsize length = 0, header;

  if (n < 2 || d[0] != 0x30)
    return FALSE;
  if (d[1] < 0x80)
    {
      length = d[1];
      header = 2;
    }
  else
    {
      gsize count = d[1] & 0x7f, i;

      if (count == 0 || count > 4 || n < 2 + count || d[2] == 0)
        return FALSE;
      for (i = 0; i < count; i++)
        length = (length << 8) | d[2 + i];
      if (length < 0x80)
        return FALSE;
      header = 2 + count;
    }
  return n - header == length;
}

static gboolean
is_blank (char c)
{
  return c == ' ' || c == '\t' || c == '\r' || c == '\n';
}

static gboolean
is_base64 (char c)
{
  return g_ascii_isalnum (c) || c == '+' || c == '/' || c == '=';
}

#define PEM_BEGIN "-----BEGIN CERTIFICATE-----"
#define PEM_END "-----END CERTIFICATE-----"

/* The line at *p (its end: \n or \r\n, or the string's end): its length,
 * *p moved past it; -1 if a \r is not followed by \n. */
static gssize
pem_line (const char **p, const char **line)
{
  const char *s = *p, *e = s;

  while (*e && *e != '\n' && *e != '\r')
    e++;
  *line = s;
  if (*e == '\r')
    {
      if (e[1] != '\n')
        return -1;
      *p = e + 2;
    }
  else if (*e == '\n')
    *p = e + 1;
  else
    *p = e;
  return e - s;
}

/* Exactly one certificate block, its lines base64 checked one character
 * at a time, nothing but blanks around it; its DER one whole SEQUENCE. */
static GByteArray *
pem_to_der (const char *pem, GError **error)
{
  const char *p = pem, *line;
  GString *text;
  gssize n;
  gsize i, length, pad = 0;
  guchar *bytes;
  GByteArray *der = NULL;

  while (is_blank (*p))
    p++;
  n = pem_line (&p, &line);
  if (n != (gssize) strlen (PEM_BEGIN) || strncmp (line, PEM_BEGIN, n) != 0)
    goto bad;
  text = g_string_new (NULL);
  for (;;)
    {
      if (!*p)
        {
          g_string_free (text, TRUE);
          goto bad;
        }
      n = pem_line (&p, &line);
      if (n == (gssize) strlen (PEM_END) && strncmp (line, PEM_END, n) == 0)
        break;
      if (n <= 0)
        {
          g_string_free (text, TRUE);
          goto bad;
        }
      for (i = 0; i < (gsize) n; i++)
        if (!is_base64 (line[i]))
          {
            g_string_free (text, TRUE);
            goto bad;
          }
      g_string_append_len (text, line, n);
    }
  while (*p)
    if (!is_blank (*p++))
      {
        g_string_free (text, TRUE);
        goto bad;
      }
  /* Whole groups of four; '=' only as the last one or two. */
  length = text->len;
  for (i = 0; i < length; i++)
    if (text->str[i] == '=')
      {
        pad = length - i;
        break;
      }
  if (length == 0 || length % 4 != 0 || pad > 2)
    {
      g_string_free (text, TRUE);
      goto bad;
    }
  for (i = length - pad; i < length; i++)
    if (text->str[i] != '=')
      {
        g_string_free (text, TRUE);
        goto bad;
      }
  bytes = g_base64_decode (text->str, &length);
  g_string_free (text, TRUE);
  if (bytes && der_is_one_sequence (bytes, length))
    der = g_byte_array_new_take (bytes, length);
  else
    g_free (bytes);
  if (der)
    return der;
bad:
  g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE,
                       "not one PEM certificate (one \"" PEM_BEGIN "\" block of base64 and nothing else)");
  return NULL;
}

static gchar *
der_to_pem (const GByteArray *der)
{
  gchar *b64 = g_base64_encode (der->data, der->len);
  gsize length = strlen (b64), i;
  GString *pem = g_string_new (PEM_BEGIN "\n");

  for (i = 0; i < length; i += 64)
    {
      g_string_append_len (pem, b64 + i, MIN (64, length - i));
      g_string_append_c (pem, '\n');
    }
  g_string_append (pem, PEM_END "\n");
  g_free (b64);
  return g_string_free (pem, FALSE);
}

static void
taaj_tls_certificate_set_property (GObject *object, guint prop_id, const GValue *value, GParamSpec *pspec)
{
  TaajTlsCertificate *self = TAAJ_TLS_CERTIFICATE (object);
  GByteArray *bytes;
  const gchar *text;

  switch (prop_id)
    {
    case CERT_PROP_CERTIFICATE:
      bytes = g_value_get_boxed (value);
      g_clear_pointer (&self->der_given, g_byte_array_unref);
      if (bytes)
        self->der_given = g_byte_array_ref (bytes);
      break;
    case CERT_PROP_CERTIFICATE_PEM:
      g_free (self->pem_given);
      self->pem_given = g_value_dup_string (value);
      break;
    case CERT_PROP_PRIVATE_KEY:
      bytes = g_value_get_boxed (value);
      if (bytes && bytes->len > 0)
        self->key_given = TRUE;
      break;
    case CERT_PROP_PRIVATE_KEY_PEM:
    case CERT_PROP_PKCS11_URI:
    case CERT_PROP_PRIVATE_KEY_PKCS11_URI:
      text = g_value_get_string (value);
      if (text && *text)
        self->key_given = TRUE;
      break;
    case CERT_PROP_ISSUER:
      g_clear_object (&self->issuer);
      self->issuer = g_value_dup_object (value);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
}

static void
taaj_tls_certificate_get_property (GObject *object, guint prop_id, GValue *value, GParamSpec *pspec)
{
  TaajTlsCertificate *self = TAAJ_TLS_CERTIFICATE (object);

  switch (prop_id)
    {
    case CERT_PROP_CERTIFICATE:
      /* A copy: the DER a certificate holds never changes. */
      g_value_take_boxed (value, self->der ? g_byte_array_new_take (g_memdup2 (self->der->data, self->der->len),
                                                                    self->der->len)
                                           : NULL);
      break;
    case CERT_PROP_CERTIFICATE_PEM:
      g_value_take_string (value, self->der ? der_to_pem (self->der) : NULL);
      break;
    case CERT_PROP_ISSUER:
      g_value_set_object (value, self->issuer);
      break;
    case CERT_PROP_PRIVATE_KEY:
    case CERT_PROP_NOT_VALID_BEFORE:
    case CERT_PROP_NOT_VALID_AFTER:
    case CERT_PROP_DNS_NAMES:
    case CERT_PROP_IP_ADDRESSES:
      g_value_set_boxed (value, NULL);
      break;
    case CERT_PROP_PRIVATE_KEY_PEM:
    case CERT_PROP_PKCS11_URI:
    case CERT_PROP_PRIVATE_KEY_PKCS11_URI:
    case CERT_PROP_SUBJECT_NAME:
    case CERT_PROP_ISSUER_NAME:
      g_value_set_string (value, NULL);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
}

static gboolean
taaj_tls_certificate_init_fn (GInitable *initable, GCancellable *cancellable, GError **error)
{
  TaajTlsCertificate *self = TAAJ_TLS_CERTIFICATE (initable);
  GByteArray *der = NULL;

  if (self->made)
    return TRUE;
  if (self->key_given)
    {
      g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED,
                           "client certificates are not supported: a certificate cannot have a private key here");
      return FALSE;
    }
  if (self->pem_given)
    {
      der = pem_to_der (self->pem_given, error);
      if (!der)
        return FALSE;
      if (self->der_given &&
          (self->der_given->len != der->len || memcmp (self->der_given->data, der->data, der->len) != 0))
        {
          g_byte_array_unref (der);
          g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE,
                               "the certificate's DER and PEM are not the same certificate");
          return FALSE;
        }
    }
  else if (self->der_given)
    {
      if (!der_is_one_sequence (self->der_given->data, self->der_given->len))
        {
          g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE,
                               "not a certificate: not one whole DER SEQUENCE");
          return FALSE;
        }
      der = g_byte_array_new ();
      g_byte_array_append (der, self->der_given->data, self->der_given->len);
    }
  else
    {
      g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE, "no certificate was given");
      return FALSE;
    }
  self->der = der;
  g_clear_pointer (&self->der_given, g_byte_array_unref);
  g_clear_pointer (&self->pem_given, g_free);
  self->made = TRUE;
  return TRUE;
}

static void
taaj_tls_certificate_initable_init (GInitableIface *iface)
{
  iface->init = taaj_tls_certificate_init_fn;
}

/* Fails closed: nothing WebKit links asks for a certificate's
 * verification (see docs/design/gio-tls.md section 4), and the only
 * verdict a certificate ever gets is taaj_tls's, inside the handshake. */
static GTlsCertificateFlags
taaj_tls_certificate_verify (GTlsCertificate *cert, GSocketConnectable *identity, GTlsCertificate *trusted_ca)
{
  return G_TLS_CERTIFICATE_GENERIC_ERROR;
}

static void
taaj_tls_certificate_finalize (GObject *object)
{
  TaajTlsCertificate *self = TAAJ_TLS_CERTIFICATE (object);

  g_clear_pointer (&self->der, g_byte_array_unref);
  g_clear_pointer (&self->der_given, g_byte_array_unref);
  g_clear_pointer (&self->pem_given, g_free);
  g_clear_object (&self->issuer);
  G_OBJECT_CLASS (taaj_tls_certificate_parent_class)->finalize (object);
}

static void
taaj_tls_certificate_class_init (TaajTlsCertificateClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);
  GTlsCertificateClass *cert_class = G_TLS_CERTIFICATE_CLASS (klass);

  object_class->set_property = taaj_tls_certificate_set_property;
  object_class->get_property = taaj_tls_certificate_get_property;
  object_class->finalize = taaj_tls_certificate_finalize;
  cert_class->verify = taaj_tls_certificate_verify;
  /* Every property GIO's class installs, answered here; pkcs12-data and
   * password are left to GIO's class, which refuses PKCS #12 for a
   * backend that does not override them. */
  g_object_class_override_property (object_class, CERT_PROP_CERTIFICATE, "certificate");
  g_object_class_override_property (object_class, CERT_PROP_CERTIFICATE_PEM, "certificate-pem");
  g_object_class_override_property (object_class, CERT_PROP_PRIVATE_KEY, "private-key");
  g_object_class_override_property (object_class, CERT_PROP_PRIVATE_KEY_PEM, "private-key-pem");
  g_object_class_override_property (object_class, CERT_PROP_ISSUER, "issuer");
  g_object_class_override_property (object_class, CERT_PROP_PKCS11_URI, "pkcs11-uri");
  g_object_class_override_property (object_class, CERT_PROP_PRIVATE_KEY_PKCS11_URI, "private-key-pkcs11-uri");
  g_object_class_override_property (object_class, CERT_PROP_NOT_VALID_BEFORE, "not-valid-before");
  g_object_class_override_property (object_class, CERT_PROP_NOT_VALID_AFTER, "not-valid-after");
  g_object_class_override_property (object_class, CERT_PROP_SUBJECT_NAME, "subject-name");
  g_object_class_override_property (object_class, CERT_PROP_ISSUER_NAME, "issuer-name");
  g_object_class_override_property (object_class, CERT_PROP_DNS_NAMES, "dns-names");
  g_object_class_override_property (object_class, CERT_PROP_IP_ADDRESSES, "ip-addresses");
}

static void
taaj_tls_certificate_init (TaajTlsCertificate *self)
{
}

/* ------------------------------------------------------------------ */
/* The database (section 5) */

struct _TaajTlsDatabase
{
  GTlsDatabase parent_instance;

  taaj_tls_trust *trust; /* the system's roots; NULL except in the one the backend makes */
};

G_DEFINE_FINAL_TYPE (TaajTlsDatabase, taaj_tls_database, G_TYPE_TLS_DATABASE)

static TaajTlsDatabase *system_database; /* made once, kept */

static TaajTlsDatabase *
taaj_tls_system_database (void)
{
  static gsize made;

  if (g_once_init_enter (&made))
    {
      TaajTlsDatabase *db = g_object_new (TAAJ_TYPE_TLS_DATABASE, NULL);

      /* No directory, or nothing readable in it: an empty trust, which
       * refuses every certificate. */
      db->trust = taaj_tls_trust_new ();
      if (db->trust)
        taaj_tls_trust_load (db->trust, GIO_TAAJ_TLS_TRUST_DIR);
      g_atomic_pointer_set (&system_database, db);
      g_once_init_leave (&made, 1);
    }
  return system_database;
}

/* Whether `db` is the system's database (without making it). */
static gboolean
is_system_database (GTlsDatabase *db)
{
  return db != NULL && (gpointer) db == g_atomic_pointer_get (&system_database);
}

/* Fails closed: nothing WebKit links calls it (docs/design/gio-tls.md
 * section 5), and no verdict but the handshake's is given. */
static GTlsCertificateFlags
taaj_tls_database_verify_chain (GTlsDatabase *self, GTlsCertificate *chain, const gchar *purpose,
                                GSocketConnectable *identity, GTlsInteraction *interaction,
                                GTlsDatabaseVerifyFlags flags, GCancellable *cancellable, GError **error)
{
  g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED,
                       "certificate chains are checked only by the connection's own handshake");
  return G_TLS_CERTIFICATE_GENERIC_ERROR;
}

static gchar *
taaj_tls_database_create_certificate_handle (GTlsDatabase *self, GTlsCertificate *certificate)
{
  return NULL;
}

static GTlsCertificate *
taaj_tls_database_lookup_certificate_for_handle (GTlsDatabase *self, const gchar *handle, GTlsInteraction *interaction,
                                                 GTlsDatabaseLookupFlags flags, GCancellable *cancellable,
                                                 GError **error)
{
  return NULL;
}

static GTlsCertificate *
taaj_tls_database_lookup_certificate_issuer (GTlsDatabase *self, GTlsCertificate *certificate,
                                             GTlsInteraction *interaction, GTlsDatabaseLookupFlags flags,
                                             GCancellable *cancellable, GError **error)
{
  return NULL;
}

static GList *
taaj_tls_database_lookup_certificates_issued_by (GTlsDatabase *self, GByteArray *issuer_raw_dn,
                                                 GTlsInteraction *interaction, GTlsDatabaseLookupFlags flags,
                                                 GCancellable *cancellable, GError **error)
{
  return NULL;
}

static void
taaj_tls_database_finalize (GObject *object)
{
  TaajTlsDatabase *self = TAAJ_TLS_DATABASE (object);

  taaj_tls_trust_free (self->trust);
  G_OBJECT_CLASS (taaj_tls_database_parent_class)->finalize (object);
}

static void
taaj_tls_database_class_init (TaajTlsDatabaseClass *klass)
{
  GTlsDatabaseClass *db_class = G_TLS_DATABASE_CLASS (klass);

  G_OBJECT_CLASS (klass)->finalize = taaj_tls_database_finalize;
  db_class->verify_chain = taaj_tls_database_verify_chain;
  db_class->create_certificate_handle = taaj_tls_database_create_certificate_handle;
  db_class->lookup_certificate_for_handle = taaj_tls_database_lookup_certificate_for_handle;
  db_class->lookup_certificate_issuer = taaj_tls_database_lookup_certificate_issuer;
  db_class->lookup_certificates_issued_by = taaj_tls_database_lookup_certificates_issued_by;
}

static void
taaj_tls_database_init (TaajTlsDatabase *self)
{
}

/* ------------------------------------------------------------------ */
/* What is refused (section 9): server connections, DTLS, file
 * databases. */

struct _TaajTlsRefused
{
  GObject parent_instance;
};

enum
{
  REFUSED_PROP_0,
  REFUSED_PROP_BASE_IO_STREAM,
  REFUSED_PROP_CERTIFICATE,
  REFUSED_PROP_BASE_SOCKET,
  REFUSED_PROP_SERVER_IDENTITY,
  REFUSED_PROP_ANCHORS,
};

static void taaj_tls_refused_initable_init (GInitableIface *iface);

G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsRefused, taaj_tls_refused, G_TYPE_OBJECT,
                               G_IMPLEMENT_INTERFACE (G_TYPE_INITABLE, taaj_tls_refused_initable_init))

static void
taaj_tls_refused_set_property (GObject *object, guint prop_id, const GValue *value, GParamSpec *pspec)
{
  if (prop_id == 0 || prop_id > REFUSED_PROP_ANCHORS)
    G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
}

static gboolean
taaj_tls_refused_init_fn (GInitable *initable, GCancellable *cancellable, GError **error)
{
  g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED,
                       "not supported by TheTaaJ's TLS: a TLS server, DTLS and certificate files are not made");
  return FALSE;
}

static void
taaj_tls_refused_initable_init (GInitableIface *iface)
{
  iface->init = taaj_tls_refused_init_fn;
}

static void
taaj_tls_refused_class_init (TaajTlsRefusedClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);
  GParamFlags flags = G_PARAM_WRITABLE | G_PARAM_CONSTRUCT_ONLY | G_PARAM_STATIC_STRINGS;

  object_class->set_property = taaj_tls_refused_set_property;
  g_object_class_install_property (object_class, REFUSED_PROP_BASE_IO_STREAM,
                                   g_param_spec_object ("base-io-stream", NULL, NULL, G_TYPE_IO_STREAM, flags));
  g_object_class_install_property (object_class, REFUSED_PROP_CERTIFICATE,
                                   g_param_spec_object ("certificate", NULL, NULL, G_TYPE_TLS_CERTIFICATE, flags));
  g_object_class_install_property (object_class, REFUSED_PROP_BASE_SOCKET,
                                   g_param_spec_object ("base-socket", NULL, NULL, G_TYPE_DATAGRAM_BASED, flags));
  g_object_class_install_property (object_class, REFUSED_PROP_SERVER_IDENTITY,
                                   g_param_spec_object ("server-identity", NULL, NULL, G_TYPE_SOCKET_CONNECTABLE,
                                                        flags));
  g_object_class_install_property (object_class, REFUSED_PROP_ANCHORS,
                                   g_param_spec_string ("anchors", NULL, NULL, NULL, flags));
}

static void
taaj_tls_refused_init (TaajTlsRefused *self)
{
}

/* ------------------------------------------------------------------ */
/* The client connection (sections 2, 6, 7, 8) */

typedef enum
{
  TRUST_DEFAULT, /* the default database, as GIO gives it at the handshake */
  TRUST_NONE,    /* an empty trust: every certificate refused */
  TRUST_GIVEN,   /* another database: the handshake is refused */
} TrustMode;

/* The readiness word (section 6), written under io_lock, read without. */
enum
{
  READY_IN = 1 << 0,      /* a reader will not wait: plaintext, the peer's end, a failure */
  READY_OUT = 1 << 1,     /* a writer will not wait: connected and nothing pending, or a failure */
  READY_PENDING = 1 << 2, /* ciphertext waits for the base stream */
  READY_CONNECTED = 1 << 3,
};

/* What a step waits for. */
enum
{
  NEED_IN = 1 << 0,
  NEED_OUT = 1 << 1,
};

typedef enum
{
  WANT_HANDSHAKE,
  WANT_READ,
  WANT_WRITE,
  WANT_FLUSH,
} Want;

typedef enum
{
  STEP_DONE,
  STEP_BLOCKED,
  STEP_FAILED,
} Step;

struct _TaajTlsClientConnection
{
  GTlsConnection parent_instance;

  /* Set at construction, then fixed. */
  GIOStream *base_io;
  GPollableInputStream *base_in;
  GPollableOutputStream *base_out;
  TaajTlsInputStream *input;
  TaajTlsOutputStream *output;
  gboolean initialised;

  /* state_lock: the properties, and the handshake's results as the
   * getters read them. Never held across a call out. */
  GMutex state_lock;
  GSocketConnectable *server_identity;
  TrustMode trust_mode;
  GTlsDatabase *database; /* TRUST_GIVEN's */
  GTlsCertificate *certificate;
  GTlsInteraction *interaction;
  gchar **advertised_protocols;
  gboolean require_close_notify;
  GTlsRehandshakeMode rehandshake_mode;
  GTlsCertificateFlags validation_flags;
  gboolean use_ssl3;
  /* The handshake's results: set once, when connected; never changed. */
  gchar *negotiated_protocol;
  gchar *ciphersuite_name;
  GTlsProtocolVersion protocol_version;
  GTlsCertificate *peer_certificate;

  /* io_lock: everything below, and every call on the base stream, each
   * of them non-blocking. Held for a step of work, never while waiting. */
  GMutex io_lock;
  taaj_tls *tls;
  Buffer plain;      /* what taaj_tls_read gave and no reader has taken */
  Buffer cipher;     /* what taaj_tls_output gave and the base stream has not taken */
  guint8 *scratch;   /* one base read */
  gboolean started;  /* the handshake was begun (tls made, or a fault) */
  gboolean connected;
  gboolean peer_closed;
  gboolean closed;
  gboolean got_bytes; /* anything at all came from the base stream */
  gboolean explicit_handshake;
  GError *fault;       /* sticky: every later call gets it */
  GError *write_fault; /* sticky for writes only (the TLS 1.2 key limit) */
  GError *latched;     /* a base error a sealed write swallowed: the next call gets it */
  GCancellable *progress;     /* cancelled and replaced when the state moves */
  GCancellable *progress_old; /* replaced in this hold of io_lock: cancelled after it */
  gint ready;                 /* the readiness word, atomic */
  gint notify_pending;        /* atomic: the handshake's results to notify */
};

enum
{
  PROP_0,
  PROP_BASE_IO_STREAM,
  PROP_REQUIRE_CLOSE_NOTIFY,
  PROP_REHANDSHAKE_MODE,
  PROP_USE_SYSTEM_CERTDB,
  PROP_DATABASE,
  PROP_INTERACTION,
  PROP_CERTIFICATE,
  PROP_PEER_CERTIFICATE,
  PROP_PEER_CERTIFICATE_ERRORS,
  PROP_ADVERTISED_PROTOCOLS,
  PROP_NEGOTIATED_PROTOCOL,
  PROP_PROTOCOL_VERSION,
  PROP_CIPHERSUITE_NAME,
  PROP_VALIDATION_FLAGS,
  PROP_SERVER_IDENTITY,
  PROP_USE_SSL3,
  PROP_ACCEPTED_CAS,
};

static void taaj_tls_client_connection_initable_init (GInitableIface *iface);
static void taaj_tls_client_connection_client_init (GTlsClientConnectionInterface *iface);

G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsClientConnection, taaj_tls_client_connection, G_TYPE_TLS_CONNECTION,
                               G_IMPLEMENT_INTERFACE (G_TYPE_INITABLE, taaj_tls_client_connection_initable_init)
                               G_IMPLEMENT_INTERFACE (G_TYPE_TLS_CLIENT_CONNECTION,
                                                      taaj_tls_client_connection_client_init))

typedef TaajTlsClientConnection Conn;

/* --- io_lock, the readiness word and progress --- */

static gint
ready_bits_locked (Conn *c)
{
  gint bits = 0;
  gboolean failed = c->fault || c->latched || c->closed;

  /* Not begun: a reader's or writer's call begins it, so say ready (a
   * wake with nothing for the caller is one GIO's contract allows). */
  if (!c->started)
    bits |= READY_IN | READY_OUT;
  if (buffer_length (&c->plain) > 0 || c->peer_closed || failed)
    bits |= READY_IN;
  if ((c->connected && buffer_length (&c->cipher) == 0) || failed || c->write_fault)
    bits |= READY_OUT;
  if (buffer_length (&c->cipher) > 0)
    bits |= READY_PENDING;
  if (c->connected)
    bits |= READY_CONNECTED;
  return bits;
}

/* The readiness word made current; if it moved, progress is replaced
 * (once per hold) and the old one cancelled when io_lock is let go. */
static void
publish_locked (Conn *c)
{
  gint bits = ready_bits_locked (c);

  if (bits == g_atomic_int_get (&c->ready))
    return;
  g_atomic_int_set (&c->ready, bits);
  if (!c->progress_old)
    {
      c->progress_old = c->progress;
      c->progress = g_cancellable_new ();
    }
}

static void
io_lock (Conn *c)
{
  g_mutex_lock (&c->io_lock);
}

/* Lets io_lock go, the readiness word published first; `progress`, if
 * not NULL, gets the current progress (a reference), taken after the
 * state was published, so that a waiter wakes on any change after it. */
static void
io_unlock (Conn *c, GCancellable **progress)
{
  GCancellable *old;

  publish_locked (c);
  if (progress)
    *progress = g_object_ref (c->progress);
  old = c->progress_old;
  c->progress_old = NULL;
  g_mutex_unlock (&c->io_lock);
  if (old)
    {
      g_cancellable_cancel (old);
      g_object_unref (old);
    }
}

/* The handshake's results, notified after io_lock is let go, before the
 * public call that finished the handshake returns. */
static void
emit_notifies (Conn *c)
{
  GObject *object = G_OBJECT (c);

  if (!g_atomic_int_compare_and_exchange (&c->notify_pending, 1, 0))
    return;
  g_object_ref (object);
  g_object_notify (object, "protocol-version");
  g_object_notify (object, "ciphersuite-name");
  g_object_notify (object, "negotiated-protocol");
  g_object_notify (object, "peer-certificate");
  g_object_unref (object);
}

/* --- errors --- */

static void
set_fault_locked (Conn *c, GError *error)
{
  if (c->fault)
    g_error_free (error);
  else
    c->fault = error;
}

static void
tls_fault_locked (Conn *c, gboolean after_handshake)
{
  const char *why = c->tls ? taaj_tls_error (c->tls) : NULL;
  gint code;

  if (!why)
    why = "the TLS connection failed";
  if (after_handshake)
    code = G_TLS_ERROR_MISC;
  else if (c->tls && taaj_tls_certificate_refused (c->tls))
    code = G_TLS_ERROR_BAD_CERTIFICATE;
  else
    code = G_TLS_ERROR_HANDSHAKE;
  set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, code, why));
}

static gboolean
require_close_notify (Conn *c)
{
  gboolean require;

  g_mutex_lock (&c->state_lock);
  require = c->require_close_notify;
  g_mutex_unlock (&c->state_lock);
  return require;
}

/* --- the handshake's beginning (section 2) --- */

/* The host from server-identity, as taaj/tls.h takes it: NULL (and the
 * error) if there is none to check the certificate against. */
static gchar *
host_of (GSocketConnectable *identity, GError **error)
{
  gchar *host = NULL;
  gsize length, i, label = 0;
  gboolean good;

  if (G_IS_NETWORK_ADDRESS (identity))
    host = g_strdup (g_network_address_get_hostname (G_NETWORK_ADDRESS (identity)));
  else if (G_IS_NETWORK_SERVICE (identity))
    host = g_strdup (g_network_service_get_domain (G_NETWORK_SERVICE (identity)));
  else if (G_IS_INET_SOCKET_ADDRESS (identity))
    host = g_inet_address_to_string (g_inet_socket_address_get_address (G_INET_SOCKET_ADDRESS (identity)));
  length = host ? strlen (host) : 0;
  /* One trailing dot: a fully qualified name names the same host. */
  if (length > 0 && host[length - 1] == '.')
    host[--length] = '\0';
  good = length > 0 && length <= 253;
  for (i = 0; good && i <= length; i++)
    {
      char ch = host[i];

      if (ch == '.' || ch == '\0')
        {
          good = label > 0 && label <= 63;
          label = 0;
        }
      else if (g_ascii_isalnum (ch) || ch == '-' || ch == '_')
        label++;
      else
        good = FALSE;
    }
  if (!good)
    {
      g_free (host);
      g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE,
                           "no name to check the certificate against (a host name or IPv4 address is needed)");
      return NULL;
    }
  return host;
}

/* The ALPN list as taaj/tls.h takes it: each name 1 to 255 bytes, none
 * twice, the list within the extension. */
static gboolean
alpn_ok (gchar **names)
{
  gsize total = 0, i, j;

  for (i = 0; names && names[i]; i++)
    {
      gsize length = strlen (names[i]);

      if (length == 0 || length > 255)
        return FALSE;
      for (j = 0; j < i; j++)
        if (strcmp (names[i], names[j]) == 0)
          return FALSE;
      total += 1 + length;
    }
  return total <= 0xFFFF - 2;
}

/* The taaj_tls for the handshake, from one snapshot of the properties;
 * called with no lock held. NULL and the error if it cannot begin. */
static taaj_tls *
make_tls (Conn *c, GError **error)
{
  GSocketConnectable *identity;
  TrustMode mode;
  gboolean has_certificate;
  gchar **protocols;
  gchar *host = NULL;
  taaj_tls_trust *own = NULL;
  const taaj_tls_trust *trust = NULL;
  GTlsDatabase *db = NULL;
  struct taaj_tls_options options;
  taaj_tls *tls = NULL;

  g_mutex_lock (&c->state_lock);
  identity = c->server_identity ? g_object_ref (c->server_identity) : NULL;
  mode = c->trust_mode;
  has_certificate = c->certificate != NULL;
  protocols = g_strdupv (c->advertised_protocols);
  g_mutex_unlock (&c->state_lock);

  if (has_certificate)
    {
      g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "client certificates are not supported");
      goto out;
    }
  host = host_of (identity, error);
  if (!host)
    goto out;
  if (!alpn_ok (protocols))
    {
      g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT,
                           "the application protocols (ALPN) are not a list TLS can carry");
      goto out;
    }
  if (mode == TRUST_NONE)
    {
      own = taaj_tls_trust_new ();
      trust = own;
    }
  else if (mode == TRUST_DEFAULT)
    {
      db = g_tls_backend_get_default_database (g_tls_backend_get_default ());
      if (is_system_database (db))
        trust = TAAJ_TLS_DATABASE (db)->trust;
      else
        mode = TRUST_GIVEN;
    }
  if (mode == TRUST_GIVEN)
    {
      g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_BAD_CERTIFICATE,
                           "only the system's certificates are trusted (another certificate database was given)");
      goto out;
    }
  memset (&options, 0, sizeof options);
  options.size = sizeof options;
  options.min_version = TAAJ_TLS_1_2;
  options.alpn = (const char *const *) protocols;
  options.alpn_count = protocols ? g_strv_length (protocols) : 0;
  if (trust)
    tls = taaj_tls_client_options (host, trust, &options);
  if (!tls)
    g_set_error_literal (error, G_TLS_ERROR, G_TLS_ERROR_UNAVAILABLE,
                         "TLS is unavailable: no memory or no random bytes for a connection");
out:
  taaj_tls_trust_free (own);
  g_clear_object (&db);
  g_clear_object (&identity);
  g_strfreev (protocols);
  g_free (host);
  return tls;
}

static void take_output_locked (Conn *c);

/* The handshake begun, once, whoever calls first (section 2: made at
 * the handshake, since libsoup sets `database` after init). */
static void
ensure_started (Conn *c)
{
  GError *error = NULL;
  taaj_tls *tls;
  gboolean begun;

  io_lock (c);
  begun = c->started || c->closed;
  io_unlock (c, NULL);
  if (begun)
    return;
  tls = make_tls (c, &error);
  io_lock (c);
  if (!c->started && !c->closed)
    {
      c->started = TRUE;
      if (tls)
        {
          c->tls = g_steal_pointer (&tls);
          take_output_locked (c);
        }
      else
        set_fault_locked (c, g_steal_pointer (&error));
    }
  io_unlock (c, NULL);
  taaj_tls_free (tls);
  g_clear_error (&error);
}

/* --- bytes through taaj_tls (section 6) --- */

static void
take_output_locked (Conn *c)
{
  gsize pending = taaj_tls_output_pending (c->tls);

  if (pending == 0)
    return;
  buffer_reserve (&c->cipher, pending);
  c->cipher.end += taaj_tls_output (c->tls, c->cipher.data + c->cipher.end, pending);
}

static void
drain_plain_locked (Conn *c)
{
  for (;;)
    {
      gsize n;

      buffer_reserve (&c->plain, RECORD_BYTES);
      n = taaj_tls_read (c->tls, c->plain.data + c->plain.end, c->plain.capacity - c->plain.end);
      if (n == 0)
        break;
      c->plain.end += n;
    }
}

static GTlsCertificate *
certificate_from_der (const guint8 *der, gsize length, GTlsCertificate *issuer)
{
  GByteArray *bytes = g_byte_array_sized_new (length);
  GTlsCertificate *cert;

  g_byte_array_append (bytes, der, length);
  cert = g_initable_new (TAAJ_TYPE_TLS_CERTIFICATE, NULL, NULL, "certificate", bytes, "issuer", issuer, NULL);
  g_byte_array_unref (bytes);
  return cert;
}

/* The handshake's results, into the fields that never change once
 * connected. FALSE if a peer certificate could not be made. */
static gboolean
publish_handshake_locked (Conn *c)
{
  gsize count = taaj_tls_peer_certificate_count (c->tls), i;
  GTlsCertificate *chain = NULL;
  int version = taaj_tls_version (c->tls);
  GTlsProtocolVersion gversion = G_TLS_PROTOCOL_VERSION_UNKNOWN;

  /* Made from the last to the leaf: each one's issuer is the next sent. */
  for (i = count; i-- > 0;)
    {
      size_t length = 0;
      const uint8_t *der = taaj_tls_peer_certificate (c->tls, i, &length);
      GTlsCertificate *cert = der ? certificate_from_der (der, length, chain) : NULL;

      g_clear_object (&chain);
      if (!cert)
        return FALSE;
      chain = cert;
    }
  if (!chain)
    return FALSE;
  if (version == TAAJ_TLS_1_3)
    gversion = G_TLS_PROTOCOL_VERSION_TLS_1_3;
  else if (version == TAAJ_TLS_1_2)
    gversion = G_TLS_PROTOCOL_VERSION_TLS_1_2;
  g_mutex_lock (&c->state_lock);
  c->peer_certificate = chain;
  c->protocol_version = gversion;
  c->ciphersuite_name = g_strdup (taaj_tls_cipher_name (c->tls));
  c->negotiated_protocol = g_strdup (taaj_tls_alpn (c->tls));
  g_mutex_unlock (&c->state_lock);
  g_atomic_int_set (&c->notify_pending, 1);
  return TRUE;
}

/* The only way bytes from the base stream reach taaj_tls: receive, then
 * every byte of plaintext into the buffer, then the output taken. A
 * fault in a receive after the handshake is MISC, the plaintext before
 * it still given. A receive that finishes the handshake and then fails
 * (the Finished, data, a bad record) leaves taaj_tls not connected, so
 * it is the handshake's fault. A connection that never became connected
 * holds no plaintext: a handshake reported failed is never read from. */
static void
feed_locked (Conn *c, const guint8 *bytes, gsize length)
{
  int result;

  c->got_bytes = TRUE;
  result = taaj_tls_receive (c->tls, bytes, length);
  drain_plain_locked (c);
  take_output_locked (c);
  if (taaj_tls_peer_closed (c->tls))
    c->peer_closed = TRUE;
  if (!c->connected && taaj_tls_connected (c->tls))
    {
      if (publish_handshake_locked (c))
        c->connected = TRUE;
      else
        set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE,
                                                  "a certificate the server sent could not be kept"));
    }
  if (result < 0)
    tls_fault_locked (c, c->connected);
  if (!c->connected)
    {
      buffer_take (&c->plain, buffer_length (&c->plain));
      c->peer_closed = FALSE;
    }
}

/* Ciphertext to the base stream until none is left (TRUE) or the
 * stream would block or fails (FALSE, the error set). */
static gboolean
push_locked (Conn *c, GError **error)
{
  while (buffer_length (&c->cipher) > 0)
    {
      gssize n = g_pollable_output_stream_write_nonblocking (c->base_out, c->cipher.data + c->cipher.start,
                                                             buffer_length (&c->cipher), NULL, error);
      if (n < 0)
        return FALSE;
      buffer_take (&c->cipher, (gsize) n);
    }
  return TRUE;
}

/* A push whose error is kept for the next call (after bytes were sealed,
 * or in a source's dispatch). */
static void
push_latching_locked (Conn *c)
{
  GError *error = NULL;

  if (push_locked (c, &error))
    return;
  if (g_error_matches (error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK) || c->latched)
    g_error_free (error);
  else
    c->latched = error;
}

/* A push whose own error is dropped (the connection has already failed
 * or is closing: the bytes are an alert or close_notify, sent if they
 * can be); an error latched before it is kept. */
static void
push_dropping_locked (Conn *c)
{
  GError *error = NULL;

  if (!push_locked (c, &error))
    g_error_free (error);
}

/* One non-blocking read of the base stream, fed: 1 if bytes came, 0 at
 * its end, -1 and the error otherwise (WOULD_BLOCK included). */
static int
read_base_locked (Conn *c, GError **error)
{
  gssize n = g_pollable_input_stream_read_nonblocking (c->base_in, c->scratch, BASE_READ_BYTES, NULL, error);

  if (n < 0)
    return -1;
  if (n == 0)
    return 0;
  feed_locked (c, c->scratch, (gsize) n);
  return 1;
}

static Step
failed (GError **error, GError *cause)
{
  g_propagate_error (error, cause);
  return STEP_FAILED;
}

static Step
failed_copy (GError **error, const GError *cause)
{
  g_propagate_error (error, g_error_copy (cause));
  return STEP_FAILED;
}

/* The one state machine (section 6): what was wanted is there (DONE),
 * or what it waits for (BLOCKED, *needs), or an error (FAILED). */
static Step
step_locked (Conn *c, Want want, guint *needs, GError **error)
{
  GError *local = NULL;

  *needs = 0;
  if (c->closed)
    return failed (error, g_error_new_literal (G_IO_ERROR, G_IO_ERROR_CLOSED, "the connection is closed"));
  if (c->latched)
    return failed (error, g_steal_pointer (&c->latched));
  if (want == WANT_READ && buffer_length (&c->plain) > 0)
    return STEP_DONE;
  if (c->fault)
    return failed_copy (error, c->fault);
  if (want == WANT_WRITE && c->write_fault)
    return failed_copy (error, c->write_fault);
  if (!push_locked (c, &local))
    {
      if (!g_error_matches (local, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
        return failed (error, local);
      g_clear_error (&local);
    }
  while (!c->connected)
    {
      int got = read_base_locked (c, &local);

      if (got < 0)
        {
          if (!g_error_matches (local, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
            return failed (error, local);
          g_clear_error (&local);
          *needs = NEED_IN | (buffer_length (&c->cipher) > 0 ? NEED_OUT : 0);
          return STEP_BLOCKED;
        }
      if (got == 0)
        {
          if (c->got_bytes)
            set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE,
                                                      "the server closed the connection during the handshake"));
          else
            set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_NOT_TLS,
                                                      "the server closed the connection before any TLS"));
          return failed_copy (error, c->fault);
        }
      if (c->fault)
        {
          /* The alert taaj_tls made for the server, sent if it can be. */
          push_dropping_locked (c);
          return failed_copy (error, c->fault);
        }
      if (!push_locked (c, &local))
        {
          if (!g_error_matches (local, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
            return failed (error, local);
          g_clear_error (&local);
        }
    }
  switch (want)
    {
    case WANT_HANDSHAKE:
      return STEP_DONE;
    case WANT_READ:
      for (;;)
        {
          int got;

          if (buffer_length (&c->plain) > 0 || c->peer_closed)
            return STEP_DONE;
          if (c->fault)
            return failed_copy (error, c->fault);
          got = read_base_locked (c, &local);
          if (got < 0)
            {
              if (!g_error_matches (local, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK))
                return failed (error, local);
              g_clear_error (&local);
              *needs = NEED_IN | (buffer_length (&c->cipher) > 0 ? NEED_OUT : 0);
              return STEP_BLOCKED;
            }
          if (got == 0)
            {
              /* The end without close_notify: never the end of the stream
               * (section 7). */
              if (require_close_notify (c))
                set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_EOF,
                                                          "the server closed the connection without close_notify"));
              else
                set_fault_locked (c, g_error_new_literal (G_IO_ERROR, G_IO_ERROR_PARTIAL_INPUT,
                                                          "the server closed the connection without close_notify"));
              return failed_copy (error, c->fault);
            }
          /* What the bytes made for the server (a KeyUpdate's answer). */
          push_latching_locked (c);
        }
    case WANT_WRITE:
    case WANT_FLUSH:
      if (buffer_length (&c->cipher) > 0)
        {
          *needs = NEED_OUT;
          return STEP_BLOCKED;
        }
      return STEP_DONE;
    }
  g_assert_not_reached ();
}

/* --- waiting (section 6) --- */

typedef struct
{
  GSource source;
} WaitSource;

static gboolean
wait_source_dispatch (GSource *source, GSourceFunc callback, gpointer user_data)
{
  return callback ? callback (user_data) : G_SOURCE_REMOVE;
}

static GSourceFuncs wait_source_funcs = {
  NULL, NULL, wait_source_dispatch, NULL, NULL, NULL,
};

static void
add_child (GSource *parent, GSource *child)
{
  g_source_set_dummy_callback (child);
  g_source_add_child_source (parent, child);
  g_source_unref (child);
}

/* A source ready when the base stream is as `needs` says, `progress` is
 * cancelled (another thread moved the state), or `cancellable` is. */
static GSource *
wait_source_new (Conn *c, guint needs, GCancellable *progress, GCancellable *cancellable)
{
  GSource *source = g_source_new (&wait_source_funcs, sizeof (WaitSource));

  g_source_set_static_name (source, "TaajTlsWait");
  if (needs & NEED_IN)
    add_child (source, g_pollable_input_stream_create_source (c->base_in, NULL));
  if (needs & NEED_OUT)
    add_child (source, g_pollable_output_stream_create_source (c->base_out, NULL));
  add_child (source, g_cancellable_source_new (progress));
  if (cancellable)
    add_child (source, g_cancellable_source_new (cancellable));
  return source;
}

static gboolean
wait_woke (gpointer user_data)
{
  *(gboolean *) user_data = TRUE;
  return G_SOURCE_CONTINUE;
}

/* A blocking call's wait, on a context of its own; the source is
 * destroyed only after the iteration, so a GSocket child was dispatched
 * (and its timeout noticed). Takes `progress`. FALSE if cancelled. */
static gboolean
wait_blocking (Conn *c, guint needs, GCancellable *progress, GCancellable *cancellable, GError **error)
{
  GMainContext *context = g_main_context_new ();
  GSource *source = wait_source_new (c, needs, progress, cancellable);
  gboolean woke = FALSE;

  g_source_set_callback (source, wait_woke, &woke, NULL);
  g_source_attach (source, context);
  while (!woke)
    g_main_context_iteration (context, TRUE);
  g_source_destroy (source);
  g_source_unref (source);
  g_main_context_unref (context);
  g_object_unref (progress);
  return !g_cancellable_set_error_if_cancelled (cancellable, error);
}

/* A cancel before the handshake ended leaves the connection unusable:
 * bytes may have been lost (section 6). */
static void
cancelled_in_handshake (Conn *c, const GError *error)
{
  io_lock (c);
  if (!c->connected)
    set_fault_locked (c, g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_HANDSHAKE, error->message));
  io_unlock (c, NULL);
}

static gboolean
explicit_handshake_refused (Conn *c, GError **error)
{
  if (!c->explicit_handshake)
    return FALSE;
  g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_PENDING, "a handshake is in progress");
  return TRUE;
}

/* --- reads, writes, flush --- */

static gssize
conn_read (Conn *c, void *buffer, gsize count, gboolean blocking, GCancellable *cancellable, GError **error)
{
  if (count == 0)
    return 0;
  if (blocking && g_cancellable_set_error_if_cancelled (cancellable, error))
    return -1;
  ensure_started (c);
  for (;;)
    {
      GError *local = NULL;
      GCancellable *progress = NULL;
      guint needs = 0;
      Step step;
      gssize got = 0;

      io_lock (c);
      if (explicit_handshake_refused (c, error))
        {
          io_unlock (c, NULL);
          return -1;
        }
      step = step_locked (c, WANT_READ, &needs, &local);
      if (step == STEP_DONE)
        {
          got = (gssize) MIN (count, buffer_length (&c->plain));
          memcpy (buffer, c->plain.data + c->plain.start, (gsize) got);
          buffer_take (&c->plain, (gsize) got);
        }
      io_unlock (c, step == STEP_BLOCKED && blocking ? &progress : NULL);
      emit_notifies (c);
      if (step == STEP_DONE)
        return got;
      if (step == STEP_FAILED)
        {
          g_propagate_error (error, local);
          return -1;
        }
      if (!blocking)
        {
          g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK, "no bytes are ready yet");
          return -1;
        }
      if (!wait_blocking (c, needs, progress, cancellable, &local))
        {
          cancelled_in_handshake (c, local);
          g_propagate_error (error, local);
          return -1;
        }
    }
}

static gssize
conn_write (Conn *c, const void *buffer, gsize count, gboolean blocking, GCancellable *cancellable, GError **error)
{
  if (count == 0)
    return 0;
  if (blocking && g_cancellable_set_error_if_cancelled (cancellable, error))
    return -1;
  ensure_started (c);
  for (;;)
    {
      GError *local = NULL;
      GCancellable *progress = NULL;
      guint needs = 0;
      Step step;
      gssize sealed = 0;

      io_lock (c);
      if (explicit_handshake_refused (c, error))
        {
          io_unlock (c, NULL);
          return -1;
        }
      step = step_locked (c, WANT_WRITE, &needs, &local);
      if (step == STEP_DONE)
        {
          gsize n = MIN (count, RECORD_BYTES);

          if (taaj_tls_write (c->tls, buffer, n) < 0)
            {
              const char *why = taaj_tls_error (c->tls);

              /* The TLS 1.2 key limit: close_notify was made instead. */
              take_output_locked (c);
              push_dropping_locked (c);
              if (!c->write_fault)
                c->write_fault = g_error_new_literal (G_TLS_ERROR, G_TLS_ERROR_MISC,
                                                      why ? why : "a new connection is needed");
              local = g_error_copy (c->write_fault);
              step = STEP_FAILED;
            }
          else
            {
              /* Sealed: the count is returned whatever the push meets. */
              take_output_locked (c);
              push_latching_locked (c);
              sealed = (gssize) n;
            }
        }
      io_unlock (c, step == STEP_BLOCKED && blocking ? &progress : NULL);
      emit_notifies (c);
      if (step == STEP_DONE)
        return sealed;
      if (step == STEP_FAILED)
        {
          g_propagate_error (error, local);
          return -1;
        }
      if (!blocking)
        {
          g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_WOULD_BLOCK, "the connection cannot take bytes yet");
          return -1;
        }
      if (!wait_blocking (c, needs, progress, cancellable, &local))
        {
          cancelled_in_handshake (c, local);
          g_propagate_error (error, local);
          return -1;
        }
    }
}

/* Blocks until what `want` needs is there (the handshake done, nothing
 * pending). */
static gboolean
conn_drive (Conn *c, Want want, GCancellable *cancellable, GError **error)
{
  GError *cancel = NULL;

  if (g_cancellable_set_error_if_cancelled (cancellable, &cancel))
    {
      if (want == WANT_HANDSHAKE)
        cancelled_in_handshake (c, cancel);
      g_propagate_error (error, cancel);
      return FALSE;
    }
  ensure_started (c);
  for (;;)
    {
      GError *local = NULL;
      GCancellable *progress = NULL;
      guint needs = 0;
      Step step;

      io_lock (c);
      step = step_locked (c, want, &needs, &local);
      io_unlock (c, step == STEP_BLOCKED ? &progress : NULL);
      emit_notifies (c);
      if (step == STEP_DONE)
        return TRUE;
      if (step == STEP_FAILED)
        {
          g_propagate_error (error, local);
          return FALSE;
        }
      if (!wait_blocking (c, needs, progress, cancellable, &local))
        {
          cancelled_in_handshake (c, local);
          g_propagate_error (error, local);
          return FALSE;
        }
    }
}

/* --- the pollable sources (section 6) --- */

typedef struct
{
  GSource source;
  Conn *conn;
  GObject *stream;
  gboolean output;
  GSource *child_in;   /* the base stream's, while something needs input */
  GSource *child_out;  /* the base stream's, while ciphertext is pending */
  GSource *child_progress;
  GCancellable *progress; /* child_progress's */
} TlsSource;

static gboolean
tls_source_ready (TlsSource *s)
{
  gint bits = g_atomic_int_get (&s->conn->ready);

  return (bits & (s->output ? READY_OUT : READY_IN)) != 0;
}

static gboolean
tls_source_prepare (GSource *source, gint *timeout)
{
  *timeout = -1;
  return tls_source_ready ((TlsSource *) source);
}

static gboolean
tls_source_check (GSource *source)
{
  return tls_source_ready ((TlsSource *) source);
}

/* The children made current, under io_lock. */
static void
tls_source_rebuild_locked (TlsSource *s)
{
  Conn *c = s->conn;
  gboolean live = c->started && !c->closed && !c->fault && !c->latched;
  gboolean want_in, want_out = live && buffer_length (&c->cipher) > 0;
  GSource *child;

  if (s->output)
    want_in = live && !c->connected;
  else
    want_in = live && (!c->connected || (buffer_length (&c->plain) == 0 && !c->peer_closed));
  if (want_in && !s->child_in)
    {
      child = g_pollable_input_stream_create_source (c->base_in, NULL);
      s->child_in = child;
      add_child (&s->source, child);
    }
  else if (!want_in && s->child_in)
    {
      g_source_remove_child_source (&s->source, s->child_in);
      s->child_in = NULL;
    }
  if (want_out && !s->child_out)
    {
      child = g_pollable_output_stream_create_source (c->base_out, NULL);
      s->child_out = child;
      add_child (&s->source, child);
    }
  else if (!want_out && s->child_out)
    {
      g_source_remove_child_source (&s->source, s->child_out);
      s->child_out = NULL;
    }
  if (s->progress != c->progress)
    {
      if (s->child_progress)
        g_source_remove_child_source (&s->source, s->child_progress);
      g_clear_object (&s->progress);
      s->progress = g_object_ref (c->progress);
      child = g_cancellable_source_new (s->progress);
      s->child_progress = child;
      add_child (&s->source, child);
    }
}

static gboolean
tls_source_dispatch (GSource *source, GSourceFunc callback, gpointer user_data)
{
  TlsSource *s = (TlsSource *) source;
  Conn *c = s->conn;

  io_lock (c);
  /* A tail left pending goes out even if the caller never writes again. */
  if (c->started && !c->closed && !c->fault && buffer_length (&c->cipher) > 0)
    push_latching_locked (c);
  publish_locked (c);
  tls_source_rebuild_locked (s);
  io_unlock (c, NULL);
  /* Always called back, whichever child woke it: a wake with nothing
   * for the caller is one GIO's contract allows (the call steps and
   * says WOULD_BLOCK). */
  if (!callback)
    return G_SOURCE_REMOVE;
  return ((GPollableSourceFunc) (void (*) (void)) callback) (s->stream, user_data);
}

static void
tls_source_finalize (GSource *source)
{
  TlsSource *s = (TlsSource *) source;

  g_clear_object (&s->progress);
  g_clear_object (&s->stream);
  g_clear_object (&s->conn);
}

static gboolean
tls_source_closure_callback (GObject *stream, gpointer data)
{
  GClosure *closure = data;
  GValue param = G_VALUE_INIT;
  GValue result_value = G_VALUE_INIT;
  gboolean result;

  g_value_init (&result_value, G_TYPE_BOOLEAN);
  g_value_init (&param, G_TYPE_OBJECT);
  g_value_set_object (&param, stream);
  g_closure_invoke (closure, &result_value, 1, &param, NULL);
  result = g_value_get_boolean (&result_value);
  g_value_unset (&result_value);
  g_value_unset (&param);
  return result;
}

static GSourceFuncs tls_source_funcs = {
  tls_source_prepare,
  tls_source_check,
  tls_source_dispatch,
  tls_source_finalize,
  (GSourceFunc) (void (*) (void)) tls_source_closure_callback,
  NULL,
};

static GSource *
tls_source_new (Conn *c, GObject *stream, gboolean output, GCancellable *cancellable)
{
  GSource *source = g_source_new (&tls_source_funcs, sizeof (TlsSource));
  TlsSource *s = (TlsSource *) source;

  g_source_set_static_name (source, output ? "TaajTlsOutputSource" : "TaajTlsInputSource");
  s->conn = g_object_ref (c);
  s->stream = g_object_ref (stream);
  s->output = output;
  if (cancellable)
    add_child (source, g_cancellable_source_new (cancellable));
  io_lock (c);
  publish_locked (c);
  tls_source_rebuild_locked (s);
  io_unlock (c, NULL);
  return source;
}

/* --- the asynchronous handshake (section 6) --- */

static void handshake_async_step (GTask *task);

static gboolean
handshake_async_woke (gpointer user_data)
{
  handshake_async_step (g_object_ref (G_TASK (user_data)));
  return G_SOURCE_REMOVE;
}

static void
handshake_async_end (Conn *c)
{
  io_lock (c);
  c->explicit_handshake = FALSE;
  io_unlock (c, NULL);
}

/* One step from the caller's context; takes a reference to `task`. */
static void
handshake_async_step (GTask *task)
{
  Conn *c = g_task_get_source_object (task);
  GCancellable *cancellable = g_task_get_cancellable (task);
  GCancellable *progress = NULL;
  GError *error = NULL;
  guint needs = 0;
  Step step;

  if (g_cancellable_set_error_if_cancelled (cancellable, &error))
    {
      cancelled_in_handshake (c, error);
      handshake_async_end (c);
      g_task_return_error (task, error);
      g_object_unref (task);
      return;
    }
  io_lock (c);
  step = step_locked (c, WANT_HANDSHAKE, &needs, &error);
  io_unlock (c, step == STEP_BLOCKED ? &progress : NULL);
  emit_notifies (c);
  if (step == STEP_BLOCKED)
    {
      GSource *source = wait_source_new (c, needs, progress, cancellable);

      g_object_unref (progress);
      g_source_set_priority (source, g_task_get_priority (task));
      g_source_set_callback (source, handshake_async_woke, task, g_object_unref);
      g_source_attach (source, g_task_get_context (task));
      g_source_unref (source);
      return;
    }
  handshake_async_end (c);
  if (step == STEP_DONE)
    g_task_return_boolean (task, TRUE);
  else
    g_task_return_error (task, error);
  g_object_unref (task);
}

/* --- GTlsConnection --- */

static gboolean
taaj_tls_client_connection_handshake (GTlsConnection *connection, GCancellable *cancellable, GError **error)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (connection);
  gboolean ok;

  io_lock (c);
  if (explicit_handshake_refused (c, error))
    {
      io_unlock (c, NULL);
      return FALSE;
    }
  c->explicit_handshake = TRUE;
  io_unlock (c, NULL);
  ok = conn_drive (c, WANT_HANDSHAKE, cancellable, error);
  io_lock (c);
  c->explicit_handshake = FALSE;
  io_unlock (c, NULL);
  return ok;
}

static void
taaj_tls_client_connection_handshake_async (GTlsConnection *connection, int io_priority, GCancellable *cancellable,
                                            GAsyncReadyCallback callback, gpointer user_data)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (connection);
  GTask *task = g_task_new (connection, cancellable, callback, user_data);
  GError *error = NULL;

  g_task_set_source_tag (task, taaj_tls_client_connection_handshake_async);
  g_task_set_priority (task, io_priority);
  io_lock (c);
  if (explicit_handshake_refused (c, &error))
    {
      io_unlock (c, NULL);
      g_task_return_error (task, error);
      g_object_unref (task);
      return;
    }
  c->explicit_handshake = TRUE;
  io_unlock (c, NULL);
  ensure_started (c);
  handshake_async_step (task);
}

static gboolean
taaj_tls_client_connection_handshake_finish (GTlsConnection *connection, GAsyncResult *result, GError **error)
{
  g_return_val_if_fail (g_task_is_valid (result, connection), FALSE);
  return g_task_propagate_boolean (G_TASK (result), error);
}

static gboolean
taaj_tls_client_connection_get_binding_data (GTlsConnection *connection, GTlsChannelBindingType type,
                                             GByteArray *data, GError **error)
{
  g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "channel binding is not supported");
  return FALSE;
}

static const gchar *
taaj_tls_client_connection_get_negotiated_protocol (GTlsConnection *connection)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (connection);
  const gchar *protocol;

  /* Set once, when connected, and kept until the connection is freed. */
  g_mutex_lock (&c->state_lock);
  protocol = c->negotiated_protocol;
  g_mutex_unlock (&c->state_lock);
  return protocol;
}

/* --- GIOStream --- */

static GInputStream *
taaj_tls_client_connection_get_input_stream (GIOStream *stream)
{
  return G_INPUT_STREAM (TAAJ_TLS_CLIENT_CONNECTION (stream)->input);
}

static GOutputStream *
taaj_tls_client_connection_get_output_stream (GIOStream *stream)
{
  return G_OUTPUT_STREAM (TAAJ_TLS_CLIENT_CONNECTION (stream)->output);
}

/* close_notify if connected, one non-blocking push, the base stream
 * closed, always; nothing waits (section 7). A connection whose init
 * failed (GIOStream's dispose closes it too) has nothing of its own, and
 * the base stream it was given stays its caller's, open. */
static gboolean
taaj_tls_client_connection_close (GIOStream *stream, GCancellable *cancellable, GError **error)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (stream);
  gboolean ok;

  if (!c->initialised)
    return TRUE;
  io_lock (c);
  if (!c->closed)
    {
      if (c->tls && c->connected && !c->fault)
        {
          taaj_tls_close (c->tls);
          take_output_locked (c);
        }
      if (c->started)
        {
          push_dropping_locked (c);
        }
      c->closed = TRUE;
    }
  io_unlock (c, NULL);
  ok = g_io_stream_close (c->base_io, cancellable, error);
  if (c->input)
    g_input_stream_close (G_INPUT_STREAM (c->input), NULL, NULL);
  if (c->output)
    g_output_stream_close (G_OUTPUT_STREAM (c->output), NULL, NULL);
  return ok;
}

/* --- GInitable, GTlsClientConnection --- */

static gboolean
taaj_tls_client_connection_init_fn (GInitable *initable, GCancellable *cancellable, GError **error)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (initable);
  GInputStream *in;
  GOutputStream *out;

  if (c->initialised)
    return TRUE;
  if (!c->base_io)
    {
      g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT, "no base-io-stream was given");
      return FALSE;
    }
  in = g_io_stream_get_input_stream (c->base_io);
  out = g_io_stream_get_output_stream (c->base_io);
  if (!G_IS_POLLABLE_INPUT_STREAM (in) || !g_pollable_input_stream_can_poll (G_POLLABLE_INPUT_STREAM (in)) ||
      !G_IS_POLLABLE_OUTPUT_STREAM (out) || !g_pollable_output_stream_can_poll (G_POLLABLE_OUTPUT_STREAM (out)))
    {
      g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT,
                           "the base-io-stream's streams are not pollable");
      return FALSE;
    }
  c->base_in = G_POLLABLE_INPUT_STREAM (in);
  c->base_out = G_POLLABLE_OUTPUT_STREAM (out);
  c->input = g_object_new (TAAJ_TYPE_TLS_INPUT_STREAM, NULL);
  c->output = g_object_new (TAAJ_TYPE_TLS_OUTPUT_STREAM, NULL);
  g_weak_ref_set (&c->input->conn, c);
  g_weak_ref_set (&c->output->conn, c);
  c->scratch = g_malloc (BASE_READ_BYTES);
  c->initialised = TRUE;
  return TRUE;
}

static void
taaj_tls_client_connection_initable_init (GInitableIface *iface)
{
  iface->init = taaj_tls_client_connection_init_fn;
}

static void
taaj_tls_client_connection_copy_session_state (GTlsClientConnection *conn, GTlsClientConnection *source)
{
  /* No session is ever resumed. */
}

static void
taaj_tls_client_connection_client_init (GTlsClientConnectionInterface *iface)
{
  iface->copy_session_state = taaj_tls_client_connection_copy_session_state;
}

/* --- properties --- */

static void
taaj_tls_client_connection_set_property (GObject *object, guint prop_id, const GValue *value, GParamSpec *pspec)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (object);
  GTlsDatabase *db;
  /* What a property held, let go after state_lock: its last unref may
   * run code that calls this connection's getters. */
  gpointer old = NULL;

  g_mutex_lock (&c->state_lock);
  switch (prop_id)
    {
    case PROP_BASE_IO_STREAM:
      old = g_steal_pointer (&c->base_io);
      c->base_io = g_value_dup_object (value);
      break;
    case PROP_REQUIRE_CLOSE_NOTIFY:
      c->require_close_notify = g_value_get_boolean (value);
      break;
    case PROP_REHANDSHAKE_MODE:
      c->rehandshake_mode = g_value_get_enum (value);
      break;
    case PROP_USE_SYSTEM_CERTDB:
      old = g_steal_pointer (&c->database);
      c->trust_mode = g_value_get_boolean (value) ? TRUST_DEFAULT : TRUST_NONE;
      break;
    case PROP_DATABASE:
      db = g_value_get_object (value);
      old = g_steal_pointer (&c->database);
      if (!db)
        c->trust_mode = TRUST_NONE;
      else if (is_system_database (db))
        c->trust_mode = TRUST_DEFAULT;
      else
        {
          c->trust_mode = TRUST_GIVEN;
          c->database = g_object_ref (db);
        }
      break;
    case PROP_INTERACTION:
      old = g_steal_pointer (&c->interaction);
      c->interaction = g_value_dup_object (value);
      break;
    case PROP_CERTIFICATE:
      old = g_steal_pointer (&c->certificate);
      c->certificate = g_value_dup_object (value);
      break;
    case PROP_ADVERTISED_PROTOCOLS:
      g_strfreev (c->advertised_protocols);
      c->advertised_protocols = g_value_dup_boxed (value);
      break;
    case PROP_VALIDATION_FLAGS:
      c->validation_flags = g_value_get_flags (value);
      break;
    case PROP_SERVER_IDENTITY:
      old = g_steal_pointer (&c->server_identity);
      c->server_identity = g_value_dup_object (value);
      break;
    case PROP_USE_SSL3:
      c->use_ssl3 = g_value_get_boolean (value);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
  g_mutex_unlock (&c->state_lock);
  if (old)
    g_object_unref (old);
}

static void
taaj_tls_client_connection_get_property (GObject *object, guint prop_id, GValue *value, GParamSpec *pspec)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (object);
  TrustMode mode;

  if (prop_id == PROP_DATABASE)
    {
      GTlsDatabase *db = NULL;

      g_mutex_lock (&c->state_lock);
      mode = c->trust_mode;
      if (mode == TRUST_GIVEN)
        db = g_object_ref (c->database);
      g_mutex_unlock (&c->state_lock);
      /* The default as GIO gives it, asked with no lock held. */
      if (mode == TRUST_DEFAULT)
        db = g_tls_backend_get_default_database (g_tls_backend_get_default ());
      g_value_take_object (value, db);
      return;
    }
  g_mutex_lock (&c->state_lock);
  switch (prop_id)
    {
    case PROP_BASE_IO_STREAM:
      g_value_set_object (value, c->base_io);
      break;
    case PROP_REQUIRE_CLOSE_NOTIFY:
      g_value_set_boolean (value, c->require_close_notify);
      break;
    case PROP_REHANDSHAKE_MODE:
      g_value_set_enum (value, c->rehandshake_mode);
      break;
    case PROP_USE_SYSTEM_CERTDB:
      g_value_set_boolean (value, c->trust_mode == TRUST_DEFAULT);
      break;
    case PROP_INTERACTION:
      g_value_set_object (value, c->interaction);
      break;
    case PROP_CERTIFICATE:
      g_value_set_object (value, c->certificate);
      break;
    case PROP_PEER_CERTIFICATE:
      g_value_set_object (value, c->peer_certificate);
      break;
    case PROP_PEER_CERTIFICATE_ERRORS:
      g_value_set_flags (value, 0);
      break;
    case PROP_ADVERTISED_PROTOCOLS:
      g_value_set_boxed (value, c->advertised_protocols);
      break;
    case PROP_NEGOTIATED_PROTOCOL:
      g_value_set_string (value, c->negotiated_protocol);
      break;
    case PROP_PROTOCOL_VERSION:
      g_value_set_enum (value, c->protocol_version);
      break;
    case PROP_CIPHERSUITE_NAME:
      g_value_set_string (value, c->ciphersuite_name);
      break;
    case PROP_VALIDATION_FLAGS:
      g_value_set_flags (value, c->validation_flags);
      break;
    case PROP_SERVER_IDENTITY:
      g_value_set_object (value, c->server_identity);
      break;
    case PROP_USE_SSL3:
      g_value_set_boolean (value, c->use_ssl3);
      break;
    case PROP_ACCEPTED_CAS:
      g_value_set_pointer (value, NULL);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
    }
  g_mutex_unlock (&c->state_lock);
}

/* --- life --- */

static void
taaj_tls_client_connection_dispose (GObject *object)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (object);

  /* GIOStream's dispose closes the connection (close_fn above). */
  G_OBJECT_CLASS (taaj_tls_client_connection_parent_class)->dispose (object);
  g_clear_object (&c->input);
  g_clear_object (&c->output);
}

static void
taaj_tls_client_connection_finalize (GObject *object)
{
  Conn *c = TAAJ_TLS_CLIENT_CONNECTION (object);

  taaj_tls_free (c->tls);
  buffer_free (&c->plain);
  buffer_free (&c->cipher);
  g_free (c->scratch);
  g_clear_error (&c->fault);
  g_clear_error (&c->write_fault);
  g_clear_error (&c->latched);
  g_clear_object (&c->progress);
  g_clear_object (&c->base_io);
  g_clear_object (&c->server_identity);
  g_clear_object (&c->database);
  g_clear_object (&c->certificate);
  g_clear_object (&c->interaction);
  g_clear_object (&c->peer_certificate);
  g_strfreev (c->advertised_protocols);
  g_free (c->negotiated_protocol);
  g_free (c->ciphersuite_name);
  g_mutex_clear (&c->state_lock);
  g_mutex_clear (&c->io_lock);
  G_OBJECT_CLASS (taaj_tls_client_connection_parent_class)->finalize (object);
}

static void
taaj_tls_client_connection_class_init (TaajTlsClientConnectionClass *klass)
{
  GObjectClass *object_class = G_OBJECT_CLASS (klass);
  GIOStreamClass *stream_class = G_IO_STREAM_CLASS (klass);
  GTlsConnectionClass *tls_class = G_TLS_CONNECTION_CLASS (klass);

  object_class->set_property = taaj_tls_client_connection_set_property;
  object_class->get_property = taaj_tls_client_connection_get_property;
  object_class->dispose = taaj_tls_client_connection_dispose;
  object_class->finalize = taaj_tls_client_connection_finalize;
  stream_class->get_input_stream = taaj_tls_client_connection_get_input_stream;
  stream_class->get_output_stream = taaj_tls_client_connection_get_output_stream;
  stream_class->close_fn = taaj_tls_client_connection_close;
  tls_class->handshake = taaj_tls_client_connection_handshake;
  tls_class->handshake_async = taaj_tls_client_connection_handshake_async;
  tls_class->handshake_finish = taaj_tls_client_connection_handshake_finish;
  tls_class->get_binding_data = taaj_tls_client_connection_get_binding_data;
  tls_class->get_negotiated_protocol = taaj_tls_client_connection_get_negotiated_protocol;

  g_object_class_override_property (object_class, PROP_BASE_IO_STREAM, "base-io-stream");
  g_object_class_override_property (object_class, PROP_REQUIRE_CLOSE_NOTIFY, "require-close-notify");
  g_object_class_override_property (object_class, PROP_REHANDSHAKE_MODE, "rehandshake-mode");
  g_object_class_override_property (object_class, PROP_USE_SYSTEM_CERTDB, "use-system-certdb");
  g_object_class_override_property (object_class, PROP_DATABASE, "database");
  g_object_class_override_property (object_class, PROP_INTERACTION, "interaction");
  g_object_class_override_property (object_class, PROP_CERTIFICATE, "certificate");
  g_object_class_override_property (object_class, PROP_PEER_CERTIFICATE, "peer-certificate");
  g_object_class_override_property (object_class, PROP_PEER_CERTIFICATE_ERRORS, "peer-certificate-errors");
  g_object_class_override_property (object_class, PROP_ADVERTISED_PROTOCOLS, "advertised-protocols");
  g_object_class_override_property (object_class, PROP_NEGOTIATED_PROTOCOL, "negotiated-protocol");
  g_object_class_override_property (object_class, PROP_PROTOCOL_VERSION, "protocol-version");
  g_object_class_override_property (object_class, PROP_CIPHERSUITE_NAME, "ciphersuite-name");
  g_object_class_override_property (object_class, PROP_VALIDATION_FLAGS, "validation-flags");
  g_object_class_override_property (object_class, PROP_SERVER_IDENTITY, "server-identity");
  g_object_class_override_property (object_class, PROP_USE_SSL3, "use-ssl3");
  g_object_class_override_property (object_class, PROP_ACCEPTED_CAS, "accepted-cas");
}

static void
taaj_tls_client_connection_init (TaajTlsClientConnection *c)
{
  g_mutex_init (&c->state_lock);
  g_mutex_init (&c->io_lock);
  c->trust_mode = TRUST_DEFAULT;
  c->require_close_notify = TRUE;
  c->protocol_version = G_TLS_PROTOCOL_VERSION_UNKNOWN;
  c->progress = g_cancellable_new ();
  c->ready = READY_IN | READY_OUT;
}

/* ------------------------------------------------------------------ */
/* The streams */

static void taaj_tls_input_stream_pollable_init (GPollableInputStreamInterface *iface);
static void taaj_tls_output_stream_pollable_init (GPollableOutputStreamInterface *iface);

G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsInputStream, taaj_tls_input_stream, G_TYPE_INPUT_STREAM,
                               G_IMPLEMENT_INTERFACE (G_TYPE_POLLABLE_INPUT_STREAM,
                                                      taaj_tls_input_stream_pollable_init))
G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsOutputStream, taaj_tls_output_stream, G_TYPE_OUTPUT_STREAM,
                               G_IMPLEMENT_INTERFACE (G_TYPE_POLLABLE_OUTPUT_STREAM,
                                                      taaj_tls_output_stream_pollable_init))

static Conn *
stream_conn (GWeakRef *ref, GError **error)
{
  Conn *c = g_weak_ref_get (ref);

  if (!c)
    g_set_error_literal (error, G_IO_ERROR, G_IO_ERROR_CLOSED, "the connection is closed");
  return c;
}

static gssize
taaj_tls_input_stream_read (GInputStream *stream, void *buffer, gsize count, GCancellable *cancellable,
                            GError **error)
{
  Conn *c = stream_conn (&TAAJ_TLS_INPUT_STREAM (stream)->conn, error);
  gssize n;

  if (!c)
    return -1;
  n = conn_read (c, buffer, count, TRUE, cancellable, error);
  g_object_unref (c);
  return n;
}

static gboolean
taaj_tls_input_stream_close (GInputStream *stream, GCancellable *cancellable, GError **error)
{
  /* Only this stream is marked closed (by GIO); the connection closes
   * with g_io_stream_close (section 7). */
  return TRUE;
}

static gboolean
taaj_tls_input_stream_can_poll (GPollableInputStream *pollable)
{
  return TRUE;
}

static gboolean
taaj_tls_input_stream_is_readable (GPollableInputStream *pollable)
{
  Conn *c = g_weak_ref_get (&TAAJ_TLS_INPUT_STREAM (pollable)->conn);
  gboolean ready;

  if (!c)
    return TRUE;
  ready = (g_atomic_int_get (&c->ready) & READY_IN) != 0;
  g_object_unref (c);
  return ready;
}

static GSource *
taaj_tls_input_stream_create_source (GPollableInputStream *pollable, GCancellable *cancellable)
{
  Conn *c = g_weak_ref_get (&TAAJ_TLS_INPUT_STREAM (pollable)->conn);
  GSource *source, *ready;

  if (!c)
    {
      /* No connection: ready at once, and the read says CLOSED. */
      ready = g_timeout_source_new (0);
      source = g_pollable_source_new_full (pollable, ready, cancellable);
      g_source_unref (ready);
      return source;
    }
  source = tls_source_new (c, G_OBJECT (pollable), FALSE, cancellable);
  g_object_unref (c);
  return source;
}

static gssize
taaj_tls_input_stream_read_nonblocking (GPollableInputStream *pollable, void *buffer, gsize count, GError **error)
{
  Conn *c = stream_conn (&TAAJ_TLS_INPUT_STREAM (pollable)->conn, error);
  gssize n;

  if (!c)
    return -1;
  n = conn_read (c, buffer, count, FALSE, NULL, error);
  g_object_unref (c);
  return n;
}

static void
taaj_tls_input_stream_finalize (GObject *object)
{
  g_weak_ref_clear (&TAAJ_TLS_INPUT_STREAM (object)->conn);
  G_OBJECT_CLASS (taaj_tls_input_stream_parent_class)->finalize (object);
}

static void
taaj_tls_input_stream_class_init (TaajTlsInputStreamClass *klass)
{
  GInputStreamClass *input_class = G_INPUT_STREAM_CLASS (klass);

  G_OBJECT_CLASS (klass)->finalize = taaj_tls_input_stream_finalize;
  input_class->read_fn = taaj_tls_input_stream_read;
  input_class->close_fn = taaj_tls_input_stream_close;
}

static void
taaj_tls_input_stream_pollable_init (GPollableInputStreamInterface *iface)
{
  iface->can_poll = taaj_tls_input_stream_can_poll;
  iface->is_readable = taaj_tls_input_stream_is_readable;
  iface->create_source = taaj_tls_input_stream_create_source;
  iface->read_nonblocking = taaj_tls_input_stream_read_nonblocking;
}

static void
taaj_tls_input_stream_init (TaajTlsInputStream *self)
{
  g_weak_ref_init (&self->conn, NULL);
}

static gssize
taaj_tls_output_stream_write (GOutputStream *stream, const void *buffer, gsize count, GCancellable *cancellable,
                              GError **error)
{
  Conn *c = stream_conn (&TAAJ_TLS_OUTPUT_STREAM (stream)->conn, error);
  gssize n;

  if (!c)
    return -1;
  n = conn_write (c, buffer, count, TRUE, cancellable, error);
  g_object_unref (c);
  return n;
}

static gboolean
taaj_tls_output_stream_flush (GOutputStream *stream, GCancellable *cancellable, GError **error)
{
  Conn *c;
  gboolean ok;

  /* GIO flushes a stream it closes; closing this stream only marks it
   * closed and never waits (section 7). */
  if (g_output_stream_is_closing (stream))
    return TRUE;
  c = stream_conn (&TAAJ_TLS_OUTPUT_STREAM (stream)->conn, error);
  if (!c)
    return FALSE;
  ok = conn_drive (c, WANT_FLUSH, cancellable, error);
  g_object_unref (c);
  return ok;
}

static gboolean
taaj_tls_output_stream_close (GOutputStream *stream, GCancellable *cancellable, GError **error)
{
  return TRUE;
}

static gboolean
taaj_tls_output_stream_can_poll (GPollableOutputStream *pollable)
{
  return TRUE;
}

static gboolean
taaj_tls_output_stream_is_writable (GPollableOutputStream *pollable)
{
  Conn *c = g_weak_ref_get (&TAAJ_TLS_OUTPUT_STREAM (pollable)->conn);
  gboolean ready;

  if (!c)
    return TRUE;
  ready = (g_atomic_int_get (&c->ready) & READY_OUT) != 0;
  g_object_unref (c);
  return ready;
}

static GSource *
taaj_tls_output_stream_create_source (GPollableOutputStream *pollable, GCancellable *cancellable)
{
  Conn *c = g_weak_ref_get (&TAAJ_TLS_OUTPUT_STREAM (pollable)->conn);
  GSource *source, *ready;

  if (!c)
    {
      ready = g_timeout_source_new (0);
      source = g_pollable_source_new_full (pollable, ready, cancellable);
      g_source_unref (ready);
      return source;
    }
  source = tls_source_new (c, G_OBJECT (pollable), TRUE, cancellable);
  g_object_unref (c);
  return source;
}

static gssize
taaj_tls_output_stream_write_nonblocking (GPollableOutputStream *pollable, const void *buffer, gsize count,
                                          GError **error)
{
  Conn *c = stream_conn (&TAAJ_TLS_OUTPUT_STREAM (pollable)->conn, error);
  gssize n;

  if (!c)
    return -1;
  n = conn_write (c, buffer, count, FALSE, NULL, error);
  g_object_unref (c);
  return n;
}

static void
taaj_tls_output_stream_finalize (GObject *object)
{
  g_weak_ref_clear (&TAAJ_TLS_OUTPUT_STREAM (object)->conn);
  G_OBJECT_CLASS (taaj_tls_output_stream_parent_class)->finalize (object);
}

static void
taaj_tls_output_stream_class_init (TaajTlsOutputStreamClass *klass)
{
  GOutputStreamClass *output_class = G_OUTPUT_STREAM_CLASS (klass);

  G_OBJECT_CLASS (klass)->finalize = taaj_tls_output_stream_finalize;
  output_class->write_fn = taaj_tls_output_stream_write;
  output_class->flush = taaj_tls_output_stream_flush;
  output_class->close_fn = taaj_tls_output_stream_close;
}

static void
taaj_tls_output_stream_pollable_init (GPollableOutputStreamInterface *iface)
{
  iface->can_poll = taaj_tls_output_stream_can_poll;
  iface->is_writable = taaj_tls_output_stream_is_writable;
  iface->create_source = taaj_tls_output_stream_create_source;
  iface->write_nonblocking = taaj_tls_output_stream_write_nonblocking;
}

static void
taaj_tls_output_stream_init (TaajTlsOutputStream *self)
{
  g_weak_ref_init (&self->conn, NULL);
}

/* ------------------------------------------------------------------ */
/* The backend (section 1) */

struct _TaajTlsBackend
{
  GObject parent_instance;
};

static void taaj_tls_backend_iface_init (GTlsBackendInterface *iface);

G_DEFINE_FINAL_TYPE_WITH_CODE (TaajTlsBackend, taaj_tls_backend, G_TYPE_OBJECT,
                               G_IMPLEMENT_INTERFACE (G_TYPE_TLS_BACKEND, taaj_tls_backend_iface_init))

static gboolean
taaj_tls_backend_supports_tls (GTlsBackend *backend)
{
  return TRUE;
}

static gboolean
taaj_tls_backend_supports_dtls (GTlsBackend *backend)
{
  return FALSE;
}

static GTlsDatabase *
taaj_tls_backend_get_default_database (GTlsBackend *backend)
{
  return g_object_ref (G_TLS_DATABASE (taaj_tls_system_database ()));
}

static GType
taaj_tls_backend_certificate_type (void)
{
  return TAAJ_TYPE_TLS_CERTIFICATE;
}

static GType
taaj_tls_backend_client_connection_type (void)
{
  return TAAJ_TYPE_TLS_CLIENT_CONNECTION;
}

static GType
taaj_tls_backend_refused_type (void)
{
  return TAAJ_TYPE_TLS_REFUSED;
}

static void
taaj_tls_backend_iface_init (GTlsBackendInterface *iface)
{
  iface->supports_tls = taaj_tls_backend_supports_tls;
  iface->supports_dtls = taaj_tls_backend_supports_dtls;
  iface->get_default_database = taaj_tls_backend_get_default_database;
  iface->get_certificate_type = taaj_tls_backend_certificate_type;
  iface->get_client_connection_type = taaj_tls_backend_client_connection_type;
  iface->get_server_connection_type = taaj_tls_backend_refused_type;
  iface->get_file_database_type = taaj_tls_backend_refused_type;
  iface->get_dtls_client_connection_type = taaj_tls_backend_refused_type;
  iface->get_dtls_server_connection_type = taaj_tls_backend_refused_type;
}

static void
taaj_tls_backend_class_init (TaajTlsBackendClass *klass)
{
}

static void
taaj_tls_backend_init (TaajTlsBackend *self)
{
}

gboolean
taaj_gio_tls_register (void)
{
  static gsize registered;

  if (g_once_init_enter (&registered))
    {
      /* GIO registers its points only inside the first default lookup;
       * implementing an unregistered point fails. */
      GIOExtensionPoint *point = g_io_extension_point_register (G_TLS_BACKEND_EXTENSION_POINT_NAME);

      g_io_extension_point_set_required_type (point, G_TYPE_TLS_BACKEND);
      g_io_extension_point_implement (G_TLS_BACKEND_EXTENSION_POINT_NAME, TAAJ_TYPE_TLS_BACKEND, "taaj", 100);
      g_once_init_leave (&registered, 1);
    }
  return TAAJ_IS_TLS_BACKEND (g_tls_backend_get_default ());
}
