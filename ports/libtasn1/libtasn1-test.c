/* libtasn1-test.c - libtasn1's boot test on TheTaaJ (webkit-1;
 * ports/libtasn1).
 *
 * 1. The build: the release, its version check, its error names.
 * 2. WebKit's definitions: the array PAL's tasn1/Utilities.cpp builds
 *    its tree from (copied here as it is there) is exactly what this
 *    release's parser makes of PAL's WebCrypto.asn (testdata/), and
 *    both trees are built.
 * 3. Known answers: every DER key in Project Wycheproof's ECDSA, EdDSA
 *    and RSA files (testdata/keys.txt, made by ports/libtasn1/keys.py):
 *    SubjectPublicKeyInfo of P-256, P-384, P-521, Ed25519 and RSA, and
 *    RSA's PrivateKeyInfo (PKCS #8), decoded as WebKit decodes them
 *    (strict DER), every number read back as the file gives it, and
 *    each made again from those numbers, byte for byte; in both trees.
 *    RFC 8410's Ed25519 keys, RFC 9500's EC private keys (RFC 5915's
 *    ECPrivateKey) and those keys as PKCS #8 (made by OpenSSL 3.5.5's
 *    `pkcs8 -topk8`) the same way.
 * 4. Upstream's tests: its C tests (built for TheTaaJ) each run on its
 *    own and required to exit 0, then what its shell tests check,
 *    through the library calls its tools would make (the tools are not
 *    built: ports/libtasn1/UPSTREAM).
 * 5. Hostile DER: what strict decoding refuses and takes (the patch's
 *    three refusals among them), every key cut short at every length,
 *    every byte of some keys changed five ways, lengths that overflow or
 *    lie (long forms up to 2^64, indefinite, not minimal, past the end),
 *    nesting 100 000 deep, a SET OF with 100 000 members, a trailing
 *    byte, and 3000 keys changed at random (a fixed generator: the
 *    counts are pinned); whatever strict decoding accepts must encode
 *    again to the same bytes, or to DER that does. The library's simple
 *    DER readers on random bytes.
 * 6. Threads: four at once decoding and encoding every key against the
 *    one definitions tree, as a WebKit process shares its one tree. */
#define PORT_TEST "libtasn1-test"
#include "port-test.h"

#include <errno.h>
#include <fcntl.h>
#include <libtasn1.h>
#include <pthread.h>
#include <spawn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* Pinned from the host's run of this program on the same release (the
 * keys are Wycheproof's, the changes this program's own); checked on
 * both machines. */
#define PINNED_EC_KEYS 320
#define PINNED_ED25519_KEYS 85
#define PINNED_RSA_KEYS 3
#define PINNED_PKCS8_KEYS 2
#define PINNED_BYTES_ACCEPTED 19886
#define PINNED_BYTES_DIFFER 5
#define PINNED_FUZZ_ACCEPTED 912
#define PINNED_FUZZ_REFUSED 2088
#define PINNED_FUZZ_DIFFER 0
/* Changed keys per run: 3000 in the boots (pinned); the host's fuzzing
 * run gives many more (-DHOSTILE_ROUNDS=...). */
#ifndef HOSTILE_ROUNDS
#define HOSTILE_ROUNDS 3000
#endif

/* ---- helpers ---- */

static unsigned char *unhex(const char *hex, int *length) {
    size_t n = strlen(hex);
    *length = 0;
    if (n % 2)
        return NULL;
    unsigned char *bytes = malloc(n / 2 + 1);
    if (!bytes)
        return NULL;
    for (size_t i = 0; i < n / 2; i++) {
        unsigned value = 0;
        for (int j = 0; j < 2; j++) {
            char c = hex[2 * i + (size_t)j];
            unsigned digit;
            if (c >= '0' && c <= '9')
                digit = (unsigned)(c - '0');
            else if (c >= 'a' && c <= 'f')
                digit = (unsigned)(c - 'a' + 10);
            else {
                free(bytes);
                return NULL;
            }
            value = value * 16 + digit;
        }
        bytes[i] = (unsigned char)value;
    }
    *length = (int)(n / 2);
    return bytes;
}

/* A whole file (malloc'd, one byte more than its size), or NULL. */
static unsigned char *read_file(const char *path, int *length) {
    *length = 0;
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t size = 0, room = 4096;
    unsigned char *data = malloc(room);
    while (data) {
        size += fread(data + size, 1, room - size, f);
        if (size < room)
            break;
        unsigned char *bigger = room < 0x40000000 ? realloc(data, room * 2) : NULL;
        if (!bigger) {
            free(data);
            data = NULL;
            break;
        }
        data = bigger;
        room *= 2;
    }
    int failed = ferror(f);
    fclose(f);
    if (!data || failed) {
        free(data);
        return NULL;
    }
    *length = (int)size;
    return data;
}

static int write_file(const char *path, const void *data, size_t length) {
    FILE *f = fopen(path, "wb");
    if (!f)
        return 0;
    int ok = fwrite(data, 1, length, f) == length;
    return fclose(f) == 0 && ok;
}

static int same(const unsigned char *a, int a_length, const unsigned char *b, int b_length) {
    return a && b && a_length == b_length && memcmp(a, b, (size_t)a_length) == 0;
}

static int contains(const unsigned char *data, int length, const char *text) {
    size_t n = strlen(text);
    for (int i = 0; data && (size_t)(length - i) >= n && i < length; i++)
        if (memcmp(data + i, text, n) == 0)
            return 1;
    return 0;
}

/* ---- WebKit's definitions (PAL/pal/crypto/tasn1/Utilities.cpp, WPE
 * 2.54.6; "Generated with `asn1Parser WebCrypto.asn`"), copied as they
 * are, nullptr written NULL. ---- */

static const asn1_static_node webkit_asn1[] = {
    { "WebCrypto", 536872976, NULL },
    { NULL, 1073741836, NULL },
    { "SubjectPublicKeyInfo", 1610612741, NULL },
    { "algorithm", 1073741826, "AlgorithmIdentifier"},
    { "subjectPublicKey", 6, NULL },
    { "AlgorithmIdentifier", 1610612741, NULL },
    { "algorithm", 1073741836, NULL },
    { "parameters", 541081613, NULL },
    { "algorithm", 1, NULL },
    { "PrivateKeyInfo", 1610612741, NULL },
    { "version", 1073741826, "Version"},
    { "privateKeyAlgorithm", 1073741826, "PrivateKeyAlgorithmIdentifier"},
    { "privateKey", 1073741826, "PrivateKey"},
    { "attributes", 536895490, "Attributes"},
    { NULL, 4104, "0"},
    { "Version", 1073741827, NULL },
    { "PrivateKeyAlgorithmIdentifier", 1073741826, "AlgorithmIdentifier"},
    { "PrivateKey", 1073741831, NULL },
    { "CurvePrivateKey", 1073741831, NULL },
    { "Attributes", 1610612751, NULL },
    { NULL, 2, "Attribute"},
    { "Attribute", 1610612741, NULL },
    { "type", 1073741836, NULL },
    { "values", 2, "AttributeSetValue"},
    { "AttributeSetValue", 1610612751, NULL },
    { NULL, 13, NULL },
    { "ECParameters", 1610612754, NULL },
    { "namedCurve", 12, NULL },
    { "ECPrivateKey", 1610612741, NULL },
    { "version", 1073741827, NULL },
    { "privateKey", 1073741831, NULL },
    { "parameters", 1610637314, "ECParameters"},
    { NULL, 2056, "0"},
    { "publicKey", 536895494, NULL },
    { NULL, 2056, "1"},
    { "RSAPublicKey", 1610612741, NULL },
    { "modulus", 1073741827, NULL },
    { "publicExponent", 3, NULL },
    { "RSAPrivateKey", 1610612741, NULL },
    { "version", 1073741826, "Version"},
    { "modulus", 1073741827, NULL },
    { "publicExponent", 1073741827, NULL },
    { "privateExponent", 1073741827, NULL },
    { "prime1", 1073741827, NULL },
    { "prime2", 1073741827, NULL },
    { "exponent1", 1073741827, NULL },
    { "exponent2", 1073741827, NULL },
    { "coefficient", 1073741827, NULL },
    { "otherPrimeInfos", 16386, "OtherPrimeInfos"},
    { "OtherPrimeInfos", 1612709899, NULL },
    { "MAX", 1074266122, "1"},
    { NULL, 2, "OtherPrimeInfo"},
    { "OtherPrimeInfo", 536870917, NULL },
    { "prime", 1073741827, NULL },
    { "exponent", 1073741827, NULL },
    { "coefficient", 3, NULL },
    { NULL, 0, NULL }
};

/* The two trees: the array's (WebKit's) and the parser's. */
static asn1_node array_tree, parsed_tree;

/* ---- WebKit's calls (Utilities.cpp), in C ---- */

/* decodeStructure: the element made, then strict DER, the whole input
 * used; on a decoding failure the library has deleted *ROOT. */
static int decode(asn1_node tree, const char *type, const unsigned char *der, int length, asn1_node *root) {
    *root = NULL;
    if (asn1_create_element(tree, type, root) != ASN1_SUCCESS)
        return 0;
    int size = length;
    if (asn1_der_decoding2(root, der, &size, ASN1_DECODE_FLAG_STRICT_DER, NULL) != ASN1_SUCCESS)
        return 0;
    return size == length;
}

/* elementData: the value's size asked first (ASN1_MEM_ERROR), a BIT
 * STRING's given in bits; NULL for anything else. An empty value gives
 * a one-byte buffer and *LENGTH 0 (WebKit gives nullopt there, as the
 * size question then answers ASN1_SUCCESS: this helper tells them
 * apart). */
static unsigned char *element(asn1_node root, const char *name, int *length) {
    int size = 0;
    unsigned type = 0;
    *length = 0;
    int result = asn1_read_value_type(root, name, NULL, &size, &type);
    if (result == ASN1_SUCCESS && size == 0)
        return malloc(1);
    if (result != ASN1_MEM_ERROR)
        return NULL;
    int bits = type == ASN1_ETYPE_BIT_STRING;
    if (bits) {
        if (size % 8)
            return NULL;
        size /= 8;
    }
    unsigned char *data = malloc((size_t)size + 1);
    if (!data)
        return NULL;
    int room = size;
    if (asn1_read_value(root, name, data, &room) != ASN1_SUCCESS || room != (bits ? size * 8 : size)) {
        free(data);
        return NULL;
    }
    *length = size;
    return data;
}

/* An OBJECT IDENTIFIER's dotted text, or "" if not there. */
static const char *oid(asn1_node root, const char *name, char *text, int room) {
    int size = room;
    if (asn1_read_value(root, name, text, &size) != ASN1_SUCCESS)
        text[0] = 0;
    return text;
}

/* encodedData: the size asked first, then the bytes. */
static unsigned char *encoded(asn1_node root, const char *name, int *length) {
    int size = 0;
    *length = 0;
    if (asn1_der_coding(root, name, NULL, &size, NULL) != ASN1_MEM_ERROR)
        return NULL;
    unsigned char *data = malloc((size_t)size + 1);
    if (!data)
        return NULL;
    if (asn1_der_coding(root, name, data, &size, NULL) != ASN1_SUCCESS) {
        free(data);
        return NULL;
    }
    *length = size;
    return data;
}

/* The element named NAME holds exactly EXPECTED. */
static int element_is(asn1_node root, const char *name, const unsigned char *expected, int expected_length) {
    int length;
    unsigned char *value = element(root, name, &length);
    int ok = same(value, length, expected, expected_length);
    free(value);
    return ok;
}

/* An OPTIONAL element NAME is not there. */
static int absent(asn1_node root, const char *name) {
    int size = 0;
    unsigned type;
    return asn1_read_value_type(root, name, NULL, &size, &type) == ASN1_ELEMENT_NOT_FOUND;
}

/* ---- 1. the build ---- */

static void build(void) {
    check(strcmp(asn1_check_version(NULL), "4.21.0") == 0);
    check(strcmp(ASN1_VERSION, "4.21.0") == 0);
    check(asn1_check_version("4.21.0") != NULL);
    check(asn1_check_version("4.20.99") != NULL);
    check(asn1_check_version("4.22.0") == NULL);
    check(asn1_check_version("5") == NULL);
    check(strcmp(asn1_strerror(ASN1_SUCCESS), "SUCCESS") == 0);
    check(strcmp(asn1_strerror(ASN1_DER_ERROR), "DER_ERROR") == 0);
    check(asn1_strerror(-12345) == NULL);
}

/* ---- 2. WebKit's definitions ---- */

/* The parser's C file (asn1_parser2array) read back: each line
 * `  { NAME, TYPE, VALUE },` - a name or value quoted, or NULL. Fails
 * on anything else between the opening and closing lines. */
struct entry {
    char name[64];
    int has_name;
    unsigned long type;
    char value[64];
    int has_value;
};

static int quoted_or_null(const char **p, char *out, size_t room, int *has) {
    while (**p == ' ')
        (*p)++;
    if (strncmp(*p, "NULL", 4) == 0) {
        *p += 4;
        *has = 0;
        out[0] = 0;
        return 1;
    }
    if (**p != '"')
        return 0;
    (*p)++;
    size_t n = 0;
    while (**p && **p != '"') {
        if (n + 1 >= room)
            return 0;
        out[n++] = *(*p)++;
    }
    if (**p != '"')
        return 0;
    (*p)++;
    out[n] = 0;
    *has = 1;
    return 1;
}

static int parse_entries(const char *path, struct entry *entries, int room, int *count) {
    FILE *f = fopen(path, "r");
    if (!f)
        return 0;
    char line[256];
    int inside = 0, done = 0, ok = 1;
    *count = 0;
    while (ok && fgets(line, sizeof line, f)) {
        if (!inside) {
            if (strstr(line, "asn1_static_node") && strstr(line, "[] = {"))
                inside = 1;
            continue;
        }
        if (strcmp(line, "};\n") == 0) {
            done = 1;
            break;
        }
        const char *p = line;
        if (strncmp(p, "  {", 3) != 0 || *count >= room) {
            ok = 0;
            break;
        }
        p += 3;
        struct entry *e = &entries[*count];
        char *end;
        if (!quoted_or_null(&p, e->name, sizeof e->name, &e->has_name) || *p++ != ',') {
            ok = 0;
            break;
        }
        e->type = strtoul(p, &end, 10);
        p = end;
        if (*p++ != ',' || !quoted_or_null(&p, e->value, sizeof e->value, &e->has_value)) {
            ok = 0;
            break;
        }
        while (*p == ' ')
            p++;
        if (strcmp(p, "},\n") != 0 && strcmp(p, "}\n") != 0) {
            ok = 0;
            break;
        }
        (*count)++;
    }
    fclose(f);
    return ok && inside && done;
}

static void definitions(void) {
    char error[ASN1_MAX_ERROR_DESCRIPTION_SIZE];
    check(asn1_array2tree(webkit_asn1, &array_tree, error) == ASN1_SUCCESS);
    check(asn1_parser2tree("WebCrypto.asn", &parsed_tree, error) == ASN1_SUCCESS);
    /* The parser's array for WebCrypto.asn is WebKit's, entry by entry. */
    check(asn1_parser2array("WebCrypto.asn", "webcrypto-tab.c", NULL, error) == ASN1_SUCCESS);
    static struct entry entries[128];
    int count = 0;
    check(parse_entries("webcrypto-tab.c", entries, 128, &count));
    int n = (int)(sizeof webkit_asn1 / sizeof webkit_asn1[0]);
    check(count == n);
    int differ = 0;
    for (int i = 0; i < n && i < count; i++) {
        const asn1_static_node *w = &webkit_asn1[i];
        const struct entry *e = &entries[i];
        if ((w->name != NULL) != e->has_name || (w->name && strcmp(w->name, e->name) != 0) || w->type != e->type ||
            (w->value != NULL) != e->has_value || (w->value && strcmp(w->value, e->value) != 0)) {
            printf("libtasn1-test: entry %d differs: %s %u / %s %lu\n", i, w->name ? w->name : "NULL", w->type,
                e->has_name ? e->name : "NULL", e->type);
            differ++;
        }
    }
    check(differ == 0);
    /* The vector is named for the file, as asn1Parser names it. */
    int length;
    unsigned char *text = read_file("webcrypto-tab.c", &length);
    check(contains(text, length, "const asn1_static_node WebCrypto_asn1_tab[] = {"));
    free(text);
    unlink("webcrypto-tab.c");
    /* An element not in the definitions is refused. */
    asn1_node root = NULL;
    check(asn1_create_element(array_tree, "WebCrypto.NoSuchThing", &root) == ASN1_ELEMENT_NOT_FOUND && root == NULL);
    check(asn1_create_element(array_tree, "WebCrypto.SubjectPublicKeyInfo", &root) == ASN1_SUCCESS);
    check(asn1_delete_structure(&root) == ASN1_SUCCESS && root == NULL);
}

/* ---- 3. known answers ---- */

#define OID_EC "1.2.840.10045.2.1"
#define OID_ED25519 "1.3.101.112"
#define OID_RSA "1.2.840.113549.1.1.1"

static const char *curve_oid(const char *curve) {
    if (strcmp(curve, "p256") == 0)
        return "1.2.840.10045.3.1.7";
    if (strcmp(curve, "p384") == 0)
        return "1.3.132.0.34";
    if (strcmp(curve, "p521") == 0)
        return "1.3.132.0.35";
    return "";
}

static const unsigned char der_null[] = {0x05, 0x00};

/* An SPKI made from its parts, as WebKit exports one: the algorithm,
 * its parameters' DER (or none), the key's bytes. */
static unsigned char *make_spki(asn1_node tree, const char *algorithm, const unsigned char *parameters, int parameters_length,
    const unsigned char *key, int key_length, int *length) {
    asn1_node root = NULL;
    *length = 0;
    unsigned char *der = NULL;
    if (asn1_create_element(tree, "WebCrypto.SubjectPublicKeyInfo", &root) == ASN1_SUCCESS &&
        asn1_write_value(root, "algorithm.algorithm", algorithm, 1) == ASN1_SUCCESS &&
        asn1_write_value(root, "algorithm.parameters", parameters, parameters ? parameters_length : 0) == ASN1_SUCCESS &&
        asn1_write_value(root, "subjectPublicKey", key, key_length * 8) == ASN1_SUCCESS)
        der = encoded(root, "", length);
    asn1_delete_structure(&root);
    return der;
}

/* A curve's OID as ECParameters' DER. */
static unsigned char *make_ec_parameters(asn1_node tree, const char *curve_oid_text, int *length) {
    asn1_node root = NULL;
    unsigned char *der = NULL;
    *length = 0;
    if (asn1_create_element(tree, "WebCrypto.ECParameters", &root) == ASN1_SUCCESS &&
        asn1_write_value(root, "", "namedCurve", 1) == ASN1_SUCCESS &&
        asn1_write_value(root, "namedCurve", curve_oid_text, 1) == ASN1_SUCCESS)
        der = encoded(root, "", length);
    asn1_delete_structure(&root);
    return der;
}

/* The curve named by parameters' DER, or "". */
static const char *read_ec_parameters(asn1_node tree, const unsigned char *der, int length, char *text, int room) {
    asn1_node root;
    text[0] = 0;
    if (decode(tree, "WebCrypto.ECParameters", der, length, &root))
        oid(root, "namedCurve", text, room);
    asn1_delete_structure(&root);
    return text;
}

/* An SPKI checked against its parts, then made again from them. */
static int known_spki(asn1_node tree, const unsigned char *der, int der_length, const char *algorithm, const char *curve,
    const unsigned char *key, int key_length) {
    asn1_node root;
    int ok = decode(tree, "WebCrypto.SubjectPublicKeyInfo", der, der_length, &root);
    char text[128];
    ok = ok && strcmp(oid(root, "algorithm.algorithm", text, sizeof text), algorithm) == 0;
    int parameters_length = 0;
    unsigned char *parameters = NULL;
    if (ok && curve) {
        parameters = element(root, "algorithm.parameters", &parameters_length);
        ok = parameters && strcmp(read_ec_parameters(tree, parameters, parameters_length, text, sizeof text), curve_oid(curve)) == 0;
        int made_length;
        unsigned char *made = make_ec_parameters(tree, curve_oid(curve), &made_length);
        ok = ok && same(made, made_length, parameters, parameters_length);
        free(made);
    } else if (ok && strcmp(algorithm, OID_RSA) == 0) {
        parameters = element(root, "algorithm.parameters", &parameters_length);
        ok = same(parameters, parameters_length, der_null, 2);
    } else if (ok) {
        /* Ed25519: no parameters at all (RFC 8410). */
        ok = absent(root, "algorithm.parameters");
    }
    ok = ok && element_is(root, "subjectPublicKey", key, key_length);
    asn1_delete_structure(&root);
    int made_length;
    unsigned char *made = make_spki(tree, algorithm, parameters, parameters_length, key, key_length, &made_length);
    ok = ok && same(made, made_length, der, der_length);
    free(made);
    free(parameters);
    return ok;
}

struct rsa_numbers {
    unsigned char *n[8];
    int length[8];
};

static const char *const rsa_public_names[] = {"modulus", "publicExponent"};
static const char *const rsa_private_names[] = {"modulus", "publicExponent", "privateExponent", "prime1", "prime2",
    "exponent1", "exponent2", "coefficient"};

/* RSAPublicKey or RSAPrivateKey made from COUNT numbers (2 or 8). */
static unsigned char *make_rsa(asn1_node tree, const struct rsa_numbers *numbers, int count, int *length) {
    asn1_node root = NULL;
    unsigned char *der = NULL;
    *length = 0;
    int ok = asn1_create_element(tree, count == 2 ? "WebCrypto.RSAPublicKey" : "WebCrypto.RSAPrivateKey", &root) == ASN1_SUCCESS;
    if (ok && count == 8) {
        unsigned char zero = 0;
        ok = asn1_write_value(root, "version", &zero, 1) == ASN1_SUCCESS &&
             asn1_write_value(root, "otherPrimeInfos", NULL, 0) == ASN1_SUCCESS;
    }
    for (int i = 0; ok && i < count; i++)
        ok = asn1_write_value(root, count == 2 ? rsa_public_names[i] : rsa_private_names[i], numbers->n[i], numbers->length[i]) ==
             ASN1_SUCCESS;
    if (ok)
        der = encoded(root, "", length);
    asn1_delete_structure(&root);
    return der;
}

static int rsa_read(asn1_node tree, const char *type, const unsigned char *der, int length, const struct rsa_numbers *numbers,
    int count) {
    asn1_node root;
    static const unsigned char zero[] = {0};
    int ok = decode(tree, type, der, length, &root);
    if (ok && count == 8)
        ok = element_is(root, "version", zero, 1) && absent(root, "otherPrimeInfos");
    for (int i = 0; ok && i < count; i++)
        ok = element_is(root, count == 2 ? rsa_public_names[i] : rsa_private_names[i], numbers->n[i], numbers->length[i]);
    asn1_delete_structure(&root);
    int made_length;
    unsigned char *made = make_rsa(tree, numbers, count, &made_length);
    ok = ok && same(made, made_length, der, length);
    free(made);
    return ok;
}

/* A PrivateKeyInfo made from its parts: version 0, the algorithm, its
 * parameters' DER (or none), the private key's DER, no attributes. */
static unsigned char *make_pkcs8(asn1_node tree, const char *algorithm, const unsigned char *parameters, int parameters_length,
    const unsigned char *key, int key_length, int *length) {
    asn1_node root = NULL;
    unsigned char *der = NULL;
    unsigned char zero = 0;
    *length = 0;
    if (asn1_create_element(tree, "WebCrypto.PrivateKeyInfo", &root) == ASN1_SUCCESS &&
        asn1_write_value(root, "version", &zero, 1) == ASN1_SUCCESS &&
        asn1_write_value(root, "privateKeyAlgorithm.algorithm", algorithm, 1) == ASN1_SUCCESS &&
        asn1_write_value(root, "privateKeyAlgorithm.parameters", parameters, parameters ? parameters_length : 0) == ASN1_SUCCESS &&
        asn1_write_value(root, "privateKey", key, key_length) == ASN1_SUCCESS &&
        asn1_write_value(root, "attributes", NULL, 0) == ASN1_SUCCESS)
        der = encoded(root, "", length);
    asn1_delete_structure(&root);
    return der;
}

/* A PrivateKeyInfo's parts checked: version 0, ALGORITHM, parameters
 * (EXPECTED_PARAMETERS, or none), no attributes; the private key's
 * bytes given back (malloc'd), or NULL. */
static unsigned char *read_pkcs8(asn1_node tree, const unsigned char *der, int length, const char *algorithm,
    const unsigned char *expected_parameters, int expected_parameters_length, int *key_length) {
    asn1_node root;
    static const unsigned char zero[] = {0};
    unsigned char *key = NULL;
    char text[128];
    *key_length = 0;
    int ok = decode(tree, "WebCrypto.PrivateKeyInfo", der, length, &root) && element_is(root, "version", zero, 1) &&
             strcmp(oid(root, "privateKeyAlgorithm.algorithm", text, sizeof text), algorithm) == 0;
    if (ok && expected_parameters)
        ok = element_is(root, "privateKeyAlgorithm.parameters", expected_parameters, expected_parameters_length);
    else if (ok)
        ok = absent(root, "privateKeyAlgorithm.parameters");
    ok = ok && absent(root, "attributes");
    if (ok)
        key = element(root, "privateKey", key_length);
    asn1_delete_structure(&root);
    return key;
}

static int known_pkcs8_rsa(asn1_node tree, const unsigned char *der, int length, const struct rsa_numbers *numbers) {
    int key_length;
    unsigned char *key = read_pkcs8(tree, der, length, OID_RSA, der_null, 2, &key_length);
    int ok = key && rsa_read(tree, "WebCrypto.RSAPrivateKey", key, key_length, numbers, 8);
    int made_length;
    unsigned char *made = make_pkcs8(tree, OID_RSA, der_null, 2, key, key_length, &made_length);
    ok = ok && same(made, made_length, der, length);
    free(made);
    free(key);
    return ok;
}

/* The keys, kept for the later parts: each DER and WebKit's element
 * for it. */
#define MAX_KEYS 512
static struct key {
    unsigned char *der;
    int length;
    const char *type;
} keys[MAX_KEYS];
static int key_count;

static void keep_key(unsigned char *der, int length, const char *type) {
    if (der && key_count < MAX_KEYS) {
        keys[key_count].der = der;
        keys[key_count].length = length;
        keys[key_count].type = type;
        key_count++;
    } else
        free(der);
}

static void known_keys(void) {
    FILE *f = fopen("keys.txt", "r");
    check(f != NULL);
    if (!f)
        return;
    static char line[16384];
    int ec = 0, ed = 0, rsa = 0, pkcs8 = 0, lines = 0, bad = 0, end = -1;
    while (fgets(line, sizeof line, f)) {
        size_t n = strlen(line);
        if (n == 0 || line[n - 1] != '\n') {
            bad++;
            break;
        }
        line[n - 1] = 0;
        if (strncmp(line, "end ", 4) == 0) {
            end = atoi(line + 4);
            break;
        }
        lines++;
        char *field[12];
        int fields = 0;
        for (char *p = strtok(line, " "); p && fields < 12; p = strtok(NULL, " "))
            field[fields++] = p;
        int ok = 0;
        if (fields == 5 && strcmp(field[0], "spki") == 0 && strcmp(field[1], "ec") == 0) {
            int der_length, point_length;
            unsigned char *der = unhex(field[3], &der_length), *point = unhex(field[4], &point_length);
            ok = der && point && known_spki(array_tree, der, der_length, OID_EC, field[2], point, point_length) &&
                 known_spki(parsed_tree, der, der_length, OID_EC, field[2], point, point_length);
            ec += ok;
            free(point);
            keep_key(der, der_length, "WebCrypto.SubjectPublicKeyInfo");
        } else if (fields == 4 && strcmp(field[0], "spki") == 0 && strcmp(field[1], "ed25519") == 0) {
            int der_length, key_length;
            unsigned char *der = unhex(field[2], &der_length), *key = unhex(field[3], &key_length);
            ok = der && key && key_length == 32 && known_spki(array_tree, der, der_length, OID_ED25519, NULL, key, key_length) &&
                 known_spki(parsed_tree, der, der_length, OID_ED25519, NULL, key, key_length);
            ed += ok;
            free(key);
            keep_key(der, der_length, "WebCrypto.SubjectPublicKeyInfo");
        } else if (fields == 6 && strcmp(field[0], "spki") == 0 && strcmp(field[1], "rsa") == 0) {
            int der_length, inner_length;
            unsigned char *der = unhex(field[2], &der_length), *inner = unhex(field[3], &inner_length);
            struct rsa_numbers numbers;
            numbers.n[0] = unhex(field[4], &numbers.length[0]);
            numbers.n[1] = unhex(field[5], &numbers.length[1]);
            ok = der && inner && numbers.n[0] && numbers.n[1] &&
                 known_spki(array_tree, der, der_length, OID_RSA, NULL, inner, inner_length) &&
                 known_spki(parsed_tree, der, der_length, OID_RSA, NULL, inner, inner_length) &&
                 rsa_read(array_tree, "WebCrypto.RSAPublicKey", inner, inner_length, &numbers, 2) &&
                 rsa_read(parsed_tree, "WebCrypto.RSAPublicKey", inner, inner_length, &numbers, 2);
            rsa += ok;
            free(numbers.n[0]);
            free(numbers.n[1]);
            keep_key(der, der_length, "WebCrypto.SubjectPublicKeyInfo");
            keep_key(inner, inner_length, "WebCrypto.RSAPublicKey");
        } else if (fields == 11 && strcmp(field[0], "pkcs8") == 0 && strcmp(field[1], "rsa") == 0) {
            int der_length;
            unsigned char *der = unhex(field[2], &der_length);
            struct rsa_numbers numbers;
            int all = 1;
            for (int i = 0; i < 8; i++) {
                numbers.n[i] = unhex(field[3 + i], &numbers.length[i]);
                all = all && numbers.n[i];
            }
            ok = der && all && known_pkcs8_rsa(array_tree, der, der_length, &numbers) &&
                 known_pkcs8_rsa(parsed_tree, der, der_length, &numbers);
            pkcs8 += ok;
            int inner_length = 0;
            unsigned char *inner = all ? make_rsa(array_tree, &numbers, 8, &inner_length) : NULL;
            for (int i = 0; i < 8; i++)
                free(numbers.n[i]);
            keep_key(der, der_length, "WebCrypto.PrivateKeyInfo");
            keep_key(inner, inner_length, "WebCrypto.RSAPrivateKey");
        }
        if (!ok) {
            bad++;
            printf("libtasn1-test: key %d (%s %s) failed\n", lines, fields > 0 ? field[0] : "?", fields > 1 ? field[1] : "?");
        }
    }
    fclose(f);
    printf("libtasn1-test: keys: %d EC, %d Ed25519, %d RSA, %d PKCS #8 RSA\n", ec, ed, rsa, pkcs8);
    check(end == lines);
    check(bad == 0);
    check(ec == PINNED_EC_KEYS);
    check(ed == PINNED_ED25519_KEYS);
    check(rsa == PINNED_RSA_KEYS);
    check(pkcs8 == PINNED_PKCS8_KEYS);
}

/* RFC 8410, sections 4 and 10.3: an Ed25519 SPKI and PKCS #8 key. */
static const char rfc8410_spki[] = "302a300506032b657003210019bf44096984cdfe8541bac167dc3b96c85086aa30b6b6cb0c5c38ad703166e1";
static const char rfc8410_public[] = "19bf44096984cdfe8541bac167dc3b96c85086aa30b6b6cb0c5c38ad703166e1";
static const char rfc8410_pkcs8[] = "302e020100300506032b657004220420d4ee72dbf913584ad5b6d8f1f769f8ad3afe7c28cbf1d4fbe097a88f44755842";
static const char rfc8410_private[] = "d4ee72dbf913584ad5b6d8f1f769f8ad3afe7c28cbf1d4fbe097a88f44755842";
/* The same private key with an attribute and the public key ([1], RFC
 * 5958's OneAsymmetricKey, version 1): not WebKit's PrivateKeyInfo,
 * which has no [1], so refused. */
static const char rfc8410_pkcs8_v2[] =
    "3072020101300506032b657004220420d4ee72dbf913584ad5b6d8f1f769f8ad3afe7c28cbf1d4fbe097a88f44755842a01f301d060a2a864886f70d"
    "01090914310f0c0d437572646c652043686169727381210019bf44096984cdfe8541bac167dc3b96c85086aa30b6b6cb0c5c38ad703166e1";

/* RFC 9500, section 2.3: testECCP256, testECCP384, testECCP521 as
 * RFC 5915's ECPrivateKey (d, the curve, the public point), and as PKCS
 * #8 (OpenSSL 3.5.5, `openssl pkcs8 -topk8 -nocrypt`: the curve moves to
 * the algorithm's parameters, and the inner key has none). */
static const struct {
    const char *curve, *d, *qx, *qy, *sec1, *pkcs8;
} rfc9500[] = {
    {"p256", "e6cb5bdd80aa45ae9c95e8c15476679ffec953c16851e711e743939589c64fc1",
        "422548f88fb782ffb5eca3744452c72a1e558fbd6f73be5e48e93232cc45c5b1",
        "6c4cd10c4cb8d5b8a17139e94882c8992572993425f41419ab7e90a42a494272",
        "30770201010420e6cb5bdd80aa45ae9c95e8c15476679ffec953c16851e711e743939589c64fc1a00a06082a8648ce3d030107a144034200044225"
        "48f88fb782ffb5eca3744452c72a1e558fbd6f73be5e48e93232cc45c5b16c4cd10c4cb8d5b8a17139e94882c8992572993425f41419ab7e90a42a"
        "494272",
        "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b0201010420e6cb5bdd80aa45ae9c95e8c15476679ffec953c16851e7"
        "11e743939589c64fc1a14403420004422548f88fb782ffb5eca3744452c72a1e558fbd6f73be5e48e93232cc45c5b16c4cd10c4cb8d5b8a17139e9"
        "4882c8992572993425f41419ab7e90a42a494272"},
    {"p384", "e2563328dfabf68188606b91324281c1d58a4456431b09d510b35fecc9f307ca1822846fa2671371a9a81bac0e35749d",
        "5b0901b88523296eb919d50ffa1a9cb374bc4d409586282bfeca11b1d95adbb54734af570bf82b7228cf226bcf4c25dd",
        "bcfe3b1a3ad39430eff763e1d68d2e151d91720b7795b58da6b34639613a8fb9b5a8da48c6747117f9919e8424f37ec8",
        "3081a40201010430e2563328dfabf68188606b91324281c1d58a4456431b09d510b35fecc9f307ca1822846fa2671371a9a81bac0e35749da00706"
        "052b81040022a164036200045b0901b88523296eb919d50ffa1a9cb374bc4d409586282bfeca11b1d95adbb54734af570bf82b7228cf226bcf4c25"
        "ddbcfe3b1a3ad39430eff763e1d68d2e151d91720b7795b58da6b34639613a8fb9b5a8da48c6747117f9919e8424f37ec8",
        "3081b6020100301006072a8648ce3d020106052b8104002204819e30819b0201010430e2563328dfabf68188606b91324281c1d58a4456431b09d5"
        "10b35fecc9f307ca1822846fa2671371a9a81bac0e35749da164036200045b0901b88523296eb919d50ffa1a9cb374bc4d409586282bfeca11b1d9"
        "5adbb54734af570bf82b7228cf226bcf4c25ddbcfe3b1a3ad39430eff763e1d68d2e151d91720b7795b58da6b34639613a8fb9b5a8da48c674711"
        "7f9919e8424f37ec8"},
    {"p521",
        "01d924dcca0a887f8d99767a37d874e637a12ccb477d6e08665356694d68b7655e5069638fde7b45c854013dc77a35b18655b84c966a60220d40f9"
        "1ed9f5145802ea",
        "01d0fd7257a84c747f562575c07385dbebf2f52bea58083db82fdd1531d8aae3cc875ff02ff7fa2da260d8eb62d6d2f5d649278e321736a0628cbb"
        "b30308b6e618db",
        "00f62ad204c6460359bc818ab8961bf0f0fc0ec5aae8a428173ce56f00de9b157c1e5c82c64f562fcadefc4a4c28f6d342cf3ef616fc82d33b7285"
        "c921f2bf36fdd8",
        "3081dc020101044201d924dcca0a887f8d99767a37d874e637a12ccb477d6e08665356694d68b7655e5069638fde7b45c854013dc77a35b18655b8"
        "4c966a60220d40f91ed9f5145802eaa00706052b81040023a18189038186000401d0fd7257a84c747f562575c07385dbebf2f52bea58083db82fdd"
        "1531d8aae3cc875ff02ff7fa2da260d8eb62d6d2f5d649278e321736a0628cbbb30308b6e618db00f62ad204c6460359bc818ab8961bf0f0fc0ec5"
        "aae8a428173ce56f00de9b157c1e5c82c64f562fcadefc4a4c28f6d342cf3ef616fc82d33b7285c921f2bf36fdd8",
        "3081ee020100301006072a8648ce3d020106052b810400230481d63081d3020101044201d924dcca0a887f8d99767a37d874e637a12ccb477d6e08"
        "665356694d68b7655e5069638fde7b45c854013dc77a35b18655b84c966a60220d40f91ed9f5145802eaa18189038186000401d0fd7257a84c747f"
        "562575c07385dbebf2f52bea58083db82fdd1531d8aae3cc875ff02ff7fa2da260d8eb62d6d2f5d649278e321736a0628cbbb30308b6e618db00f6"
        "2ad204c6460359bc818ab8961bf0f0fc0ec5aae8a428173ce56f00de9b157c1e5c82c64f562fcadefc4a4c28f6d342cf3ef616fc82d33b7285c921"
        "f2bf36fdd8"},
};

/* An ECPrivateKey made from d, the curve (or none) and the point. */
static unsigned char *make_ec_private(asn1_node tree, const unsigned char *d, int d_length, const char *curve_oid_text,
    const unsigned char *point, int point_length, int *length) {
    asn1_node root = NULL;
    unsigned char *der = NULL;
    unsigned char one = 1;
    *length = 0;
    int ok = asn1_create_element(tree, "WebCrypto.ECPrivateKey", &root) == ASN1_SUCCESS &&
             asn1_write_value(root, "version", &one, 1) == ASN1_SUCCESS &&
             asn1_write_value(root, "privateKey", d, d_length) == ASN1_SUCCESS &&
             asn1_write_value(root, "publicKey", point, point_length * 8) == ASN1_SUCCESS;
    if (ok && curve_oid_text)
        ok = asn1_write_value(root, "parameters", "namedCurve", 1) == ASN1_SUCCESS &&
             asn1_write_value(root, "parameters.namedCurve", curve_oid_text, 1) == ASN1_SUCCESS;
    else if (ok)
        ok = asn1_write_value(root, "parameters", NULL, 0) == ASN1_SUCCESS;
    if (ok)
        der = encoded(root, "", length);
    asn1_delete_structure(&root);
    return der;
}

static int known_ec_private(asn1_node tree, const unsigned char *der, int length, const unsigned char *d, int d_length,
    const char *curve_oid_text, const unsigned char *point, int point_length) {
    asn1_node root;
    static const unsigned char one[] = {1};
    char text[128];
    int ok = decode(tree, "WebCrypto.ECPrivateKey", der, length, &root) && element_is(root, "version", one, 1) &&
             element_is(root, "privateKey", d, d_length) && element_is(root, "publicKey", point, point_length);
    if (ok && curve_oid_text)
        ok = strcmp(oid(root, "parameters.namedCurve", text, sizeof text), curve_oid_text) == 0;
    else if (ok)
        ok = absent(root, "parameters");
    asn1_delete_structure(&root);
    int made_length;
    unsigned char *made = make_ec_private(tree, d, d_length, curve_oid_text, point, point_length, &made_length);
    ok = ok && same(made, made_length, der, length);
    free(made);
    return ok;
}

/* The RFCs' keys in TREE; with KEEP, kept for the later parts. */
static void known_rfc(asn1_node tree, int keep) {
    int der_length, key_length;
    unsigned char *der = unhex(rfc8410_spki, &der_length), *key = unhex(rfc8410_public, &key_length);
    check(der && key && known_spki(tree, der, der_length, OID_ED25519, NULL, key, key_length));
    free(der);
    free(key);
    /* PKCS #8 Ed25519: the private key is a CurvePrivateKey (an OCTET
     * STRING in the OCTET STRING), read as WebKit reads it. */
    der = unhex(rfc8410_pkcs8, &der_length);
    key = unhex(rfc8410_private, &key_length);
    int inner_length = 0;
    unsigned char *inner = der ? read_pkcs8(tree, der, der_length, OID_ED25519, NULL, 0, &inner_length) : NULL;
    asn1_node root = NULL;
    check(inner && decode(tree, "WebCrypto.CurvePrivateKey", inner, inner_length, &root) && element_is(root, "", key, key_length));
    asn1_delete_structure(&root);
    int made_length = 0;
    unsigned char *made = inner ? make_pkcs8(tree, OID_ED25519, NULL, 0, inner, inner_length, &made_length) : NULL;
    check(same(made, made_length, der, der_length));
    free(made);
    free(inner);
    free(key);
    if (keep)
        keep_key(der, der_length, "WebCrypto.PrivateKeyInfo");
    else
        free(der);
    der = unhex(rfc8410_pkcs8_v2, &der_length);
    check(der && !decode(tree, "WebCrypto.PrivateKeyInfo", der, der_length, &root) && root == NULL);
    free(der);
    for (size_t i = 0; i < sizeof rfc9500 / sizeof rfc9500[0]; i++) {
        int d_length, qx_length, qy_length, sec1_length, pkcs8_length;
        unsigned char *d = unhex(rfc9500[i].d, &d_length), *qx = unhex(rfc9500[i].qx, &qx_length),
                      *qy = unhex(rfc9500[i].qy, &qy_length), *sec1 = unhex(rfc9500[i].sec1, &sec1_length),
                      *pkcs8 = unhex(rfc9500[i].pkcs8, &pkcs8_length);
        int point_length = 1 + qx_length + qy_length;
        unsigned char *point = malloc((size_t)point_length);
        if (!check(d && qx && qy && sec1 && pkcs8 && point && qx_length == qy_length)) {
            free(d), free(qx), free(qy), free(sec1), free(pkcs8), free(point);
            continue;
        }
        point[0] = 4;
        memcpy(point + 1, qx, (size_t)qx_length);
        memcpy(point + 1 + qx_length, qy, (size_t)qy_length);
        const char *curve = curve_oid(rfc9500[i].curve);
        check(known_ec_private(tree, sec1, sec1_length, d, d_length, curve, point, point_length));
        /* The PKCS #8: id-ecPublicKey, the curve as parameters, the
         * inner ECPrivateKey without them. */
        int parameters_length;
        unsigned char *parameters = make_ec_parameters(tree, curve, &parameters_length);
        inner = parameters ? read_pkcs8(tree, pkcs8, pkcs8_length, OID_EC, parameters, parameters_length, &inner_length) : NULL;
        check(inner && known_ec_private(tree, inner, inner_length, d, d_length, NULL, point, point_length));
        made = inner ? make_pkcs8(tree, OID_EC, parameters, parameters_length, inner, inner_length, &made_length) : NULL;
        check(same(made, made_length, pkcs8, pkcs8_length));
        if (keep) {
            keep_key(sec1, sec1_length, "WebCrypto.ECPrivateKey");
            keep_key(pkcs8, pkcs8_length, "WebCrypto.PrivateKeyInfo");
        } else
            free(sec1), free(pkcs8);
        free(made);
        free(inner);
        free(parameters);
        free(d), free(qx), free(qy), free(point);
    }
}

/* ---- 4. upstream's tests ---- */

#ifndef LIBTASN1_TEST_HOST
static const char *const upstream_tests[] = {"Test_parser", "Test_tree", "Test_encoding", "Test_indefinite", "Test_errors",
    "Test_simple", "Test_overflow", "Test_strings", "Test_choice", "Test_encdec", "copynode", "coding-decoding2", "strict-der",
    "Test_choice_ocsp", "ocsp-basic-response", "octet-string", "coding-long-oid", "object-id-decoding", "spc_pe_image_data",
    "setof", "CVE-2018-1000654", "reproducers", "object-id-encoding", "version"};

/* TEST run with TESTS_ENVIRONMENT's files (tests/Makefile.am), its
 * output in upstream.out: its exit status, or -1 if it did not start or
 * did not exit. */
static int run(const char *test) {
    char path[64];
    snprintf(path, sizeof path, "./%s", test);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    char *args[] = {(char *)test, NULL};
    char *env[] = {"srcdir=.", "ASN1PARSER=./Test_parser.asn", "ASN1TREE=./Test_tree.asn", "ASN1CHOICE=./choice.asn",
        "ASN1CODINGDECODING2=./coding-decoding2.asn", "ASN1PKIX=./pkix.asn", "ASN1SETOF=./setof.asn", "ASN1CRLDER=./crl.der",
        "ASN1INDEF=./TestIndef.p12", "ASN1INDEF2=./TestIndef2.p12", "ASN1INDEF3=./TestIndef3.der",
        "ASN1ENCODING=./Test_encoding.asn", "ASN1CHOICE_OCSP=./pkix.asn", "ASN1CHOICE_OCSP_DATA=./ocsp.der",
        "ASN1_RESPONSE_OCSP_DATA=./ocsp-basic-response.der", "ASN1_MSCAT=./mscat.asn",
        "ASN1_SPC_PE_IMAGE_DATA=./spc_pe_image_data.der", NULL};
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

static void show_output(void) {
    FILE *f = fopen("upstream.out", "r");
    if (!f)
        return;
    char line[256];
    int lines = 0;
    while (fgets(line, sizeof line, f) && lines++ < 40)
        printf("  | %s", line);
    fclose(f);
}
#endif

/* asn1Decoding's work (src/asn1Decoding.c): DEFINITIONS parsed, TYPE
 * made, FILE decoded - with FLAGS by asn1_der_decoding2, or with none by
 * asn1_der_decoding, as the tool does. 1 if it all succeeds (the tool's
 * exit 0). */
static int tool_decode(const char *definitions_file, const char *file, const char *type, unsigned flags) {
    asn1_node definitions = NULL, structure = NULL;
    char error[ASN1_MAX_ERROR_DESCRIPTION_SIZE];
    if (asn1_parser2tree(definitions_file, &definitions, error) != ASN1_SUCCESS)
        return 0;
    int length, ok = 0;
    unsigned char *der = read_file(file, &length);
    if (der && asn1_create_element(definitions, type, &structure) == ASN1_SUCCESS) {
        int size = length;
        ok = (flags ? asn1_der_decoding2(&structure, der, &size, flags, error)
                    : asn1_der_decoding(&structure, der, length, error)) == ASN1_SUCCESS;
    }
    free(der);
    asn1_delete_structure(&structure);
    asn1_delete_structure(&definitions);
    return ok;
}

/* asn1Coding's work (src/asn1Coding.c): DEFINITIONS parsed, then the
 * assignment file's words in pairs - the first pair's second word the
 * type made, each later pair a value written (the name '' as empty,
 * the value (NULL) as none) - then encoded. The encoding (malloc'd) if
 * it all succeeds, as the tool writes it, else NULL. */
static unsigned char *tool_code(const char *definitions_file, const char *assignments, int *length) {
    asn1_node definitions = NULL, structure = NULL;
    char error[ASN1_MAX_ERROR_DESCRIPTION_SIZE];
    *length = 0;
    if (asn1_parser2tree(definitions_file, &definitions, error) != ASN1_SUCCESS)
        return NULL;
    FILE *f = fopen(assignments, "r");
    unsigned char *der = NULL;
    int ok = f != NULL;
    static char name[1024], value[1024];
    while (ok) {
        if (fscanf(f, "%1023s", name) == EOF)
            break;
        if (strcmp(name, "''") == 0)
            name[0] = 0;
        if (fscanf(f, "%1023s", value) == EOF) {
            ok = 0;
            break;
        }
        int result;
        if (structure == NULL)
            result = asn1_create_element(definitions, value, &structure);
        else if (strcmp(value, "(NULL)") == 0)
            result = asn1_write_value(structure, name, NULL, 0);
        else
            result = asn1_write_value(structure, name, value, 0);
        ok = result == ASN1_SUCCESS;
    }
    if (f)
        fclose(f);
    if (ok)
        der = encoded(structure, "", length);
    asn1_delete_structure(&structure);
    asn1_delete_structure(&definitions);
    return der;
}

static const char dss_definitions[] = "PKIX1 { }\n\nDEFINITIONS IMPLICIT TAGS ::=\n\nBEGIN\n\nDss-Sig-Value ::= SEQUENCE {\n"
                                      "     r       INTEGER,\n     s       INTEGER\n}\n\nEND\n";

/* What upstream's shell tests check of the library (the .sh files in tests/), each
 * through the calls its tool makes; the tools' own command lines
 * (--help, --version, unknown options, -b's timing) are the tools',
 * which are not built. */
static void upstream_shell(void) {
    char error[ASN1_MAX_ERROR_DESCRIPTION_SIZE];
    /* decoding.sh */
    check(!tool_decode("pkix.asn", "TestCertOctetOverflow.der", "PKIX1.Certificate", 0));
    check(!tool_decode("pkix.asn", "cert-invalid-time.der", "PKIX1.Certificate", ASN1_DECODE_FLAG_STRICT_DER));
    check(tool_decode("pkix.asn", "cert-invalid-time.der", "PKIX1.Certificate",
        ASN1_DECODE_FLAG_STRICT_DER | ASN1_DECODE_FLAG_ALLOW_INCORRECT_TIME));
    check(!tool_decode("pkix.asn", "cert-invalid-time.der", "PKIX1.CErtificate",
        ASN1_DECODE_FLAG_STRICT_DER | ASN1_DECODE_FLAG_ALLOW_INCORRECT_TIME));
    asn1_node tree = NULL;
    check(asn1_parser2tree("missing.asn", &tree, error) == ASN1_FILE_NOT_FOUND && tree == NULL);
    check(write_file("blank.der", "", 0) && write_file("blank.asn", "", 0));
    check(!tool_decode("pkix.asn", "blank.der", "PKIX1.Certificate", 0));
    check(!tool_decode("blank.asn", "cert-invalid-time.der", "PKIX1.Certificate", 0));
    check(!tool_decode("pkix.asn", "missing.der", "PKIX1.Certificate", 0));
    unlink("blank.der");
    unlink("blank.asn");
    /* decoding-invalid-x509.sh and decoding-invalid-pkcs7.sh: each of
     * the corpora refused. */
    int refused = 0;
    for (int i = 0; i < 36; i++) {
        char path[64];
        snprintf(path, sizeof path, "invalid-x509/id-%06d.der", i);
        refused += !tool_decode("pkix.asn", path, "PKIX1.Certificate", ASN1_DECODE_FLAG_STRICT_DER);
    }
    check(refused == 36);
    refused = 0;
    for (int i = 1; i <= 3; i++) {
        char path[64];
        snprintf(path, sizeof path, "invalid-pkcs7/id-%06d.der", i);
        refused += !tool_decode("pkix.asn", path, "PKIX1.pkcs-7-ContentInfo", 0);
    }
    check(refused == 3);
    /* crlf.sh: a certificate with the bytes LF, CR and 0xff, read whole. */
    check(tool_decode("examples/pkix.asn", "crlf.cer", "PKIX1Implicit88.Certificate", 0));
    /* coding.sh */
    check(write_file("dss.asn", dss_definitions, sizeof dss_definitions - 1));
    int length, expected_length;
    check(tool_code("dss.asn", "invalid-assignments1.txt", &length) == NULL);
    check(tool_code("dss.asn", "invalid-assignments2.txt", &length) == NULL);
    check(tool_code("missingfile.asn", "invalid-assignments1.txt", &length) == NULL);
    static const char assignments[] = "dp PKIX1.Dss-Sig-Value\n\nr 65\ns 66\n";
    check(write_file("dss.txt", assignments, sizeof assignments - 1));
    unsigned char *expected = read_file("assignments.asn.out", &expected_length);
    unsigned char *der = tool_code("dss.asn", "dss.txt", &length);
    check(same(der, length, expected, expected_length));
    free(der);
    free(expected);
    check(tool_code("Test_oid_invalid.asn", "invalid-oid-assignments.txt", &length) == NULL);
    static const char with_null[] = "dp PKIX1.Dss-Sig-Value\n\nr 65\ns (NULL)\n";
    check(write_file("dss.txt", with_null, sizeof with_null - 1));
    check(tool_code("dss.asn", "dss.txt", &length) == NULL);
    check(tool_code("dss.asn", "missing_assignment_file.txt", &length) == NULL);
    static const char empty_name[] = "dp PKIX1.Dss-Sig-Value\n\nr 65\n'' 66\n";
    check(write_file("dss.txt", empty_name, sizeof empty_name - 1));
    check(tool_code("dss.asn", "dss.txt", &length) == NULL);
    unlink("dss.asn");
    unlink("dss.txt");
    /* parser.sh: pkix.asn's C file as upstream expects it, byte for
     * byte; Test_tree.asn parses, and the broken files (one written by
     * Test_parser) do not. */
    check(asn1_parser2array("pkix.asn", "pkix-tab.c", NULL, error) == ASN1_SUCCESS);
    der = read_file("pkix-tab.c", &length);
    expected = read_file("pkix.asn.out", &expected_length);
    check(same(der, length, expected, expected_length));
    free(der);
    free(expected);
    unlink("pkix-tab.c");
    check(asn1_parser2tree("Test_tree.asn", &tree, error) == ASN1_SUCCESS);
    asn1_delete_structure(&tree);
#ifndef LIBTASN1_TEST_HOST
    check(asn1_parser2tree("Test_parser_ERROR.asn", &tree, error) != ASN1_SUCCESS && tree == NULL);
#endif
    check(asn1_parser2tree("this_isnt_a_real_file.asn", &tree, error) == ASN1_FILE_NOT_FOUND);
    check(asn1_parser2tree("CVE-2018-1000654-2.asn", &tree, error) != ASN1_SUCCESS && tree == NULL);
}

#ifndef LIBTASN1_TEST_HOST
static void upstream(void) {
    for (size_t i = 0; i < sizeof upstream_tests / sizeof upstream_tests[0]; i++) {
        int code = run(upstream_tests[i]);
        printf("libtasn1-test: upstream %s: %d\n", upstream_tests[i], code);
        if (!check(code == 0))
            show_output();
    }
    unlink("upstream.out");
    /* A test that fails is seen failing: one not there does not start. */
    check(run("no-such-test") != 0);
    upstream_shell();
}
#endif

/* ---- 5. hostile DER ---- */

/* A fixed generator (xorshift64*), so the changed keys and their counts
 * are the same on every machine. */
static uint64_t rng = 0x9e3779b97f4a7c15u;
static uint32_t next(void) {
    rng ^= rng >> 12;
    rng ^= rng << 25;
    rng ^= rng >> 27;
    return (uint32_t)((rng * 0x2545f4914f6cdd1du) >> 32);
}

/* Strict decoding as WebKit's, then encoded again: 1 accepted and
 * encoded to the same bytes, 0 refused, -1 accepted and encoded
 * otherwise - DER where the input was not quite (libtasn1's strict
 * decoding takes lengths and integers longer than they need be:
 * ports/libtasn1/UPSTREAM) - and that encoding itself accepted and
 * encoded to the same bytes; -2 anything else (a bug). */
static int strictly(asn1_node tree, const char *type, const unsigned char *der, int length) {
    asn1_node root;
    if (!decode(tree, type, der, length, &root)) {
        asn1_delete_structure(&root);
        return 0;
    }
    int again_length;
    unsigned char *again = encoded(root, "", &again_length);
    asn1_delete_structure(&root);
    int result = -2;
    if (same(again, again_length, der, length))
        result = 1;
    else if (again && decode(tree, type, again, again_length, &root)) {
        int third_length;
        unsigned char *third = encoded(root, "", &third_length);
        if (same(third, third_length, again, again_length))
            result = -1;
        free(third);
    }
    asn1_delete_structure(&root);
    free(again);
    return result;
}

/* What strict decoding refuses and takes (libtasn1.patch's three
 * refusals among them), each as WebKit's element TYPE. */
static const struct {
    const char *type, *der;
    int expected; /* strictly()'s answer */
} strictness[] = {
    /* An empty SEQUENCE with members that must be there (the patch). */
    {"WebCrypto.SubjectPublicKeyInfo", "3000", 0},
    {"WebCrypto.RSAPublicKey", "3000", 0},
    /* A length whose own bytes are cut off: 30 81 is not a SEQUENCE of
     * length 0 (the patch refuses it twice over - as a length, and as
     * the empty SEQUENCE it was read as; the length reader's own checks
     * in strict() test the first alone). */
    {"WebCrypto.SubjectPublicKeyInfo", "3081", 0},
    {"WebCrypto.SubjectPublicKeyInfo", "308200", 0},
    /* An identifier's last arc cut short (the patch): 2b 65 70 ff is not
     * 1.3.101.112; nor is a first arc never finished (ff) anything. An
     * arc starting 80 was refused already. */
    {"WebCrypto.SubjectPublicKeyInfo", "300b300606042b6570ff030100", 0},
    {"WebCrypto.SubjectPublicKeyInfo", "300830030601ff030100", 0},
    {"WebCrypto.SubjectPublicKeyInfo", "30083003060180030100", 0},
    {"WebCrypto.SubjectPublicKeyInfo", "300b30060604802b6570030100", 0},
    {"WebCrypto.ECParameters", "0600", 0},
    /* The same, whole: taken. */
    {"WebCrypto.SubjectPublicKeyInfo", "300a300506032b6570030100", 1},
    {"WebCrypto.ECParameters", "06032b8104", 1},
    /* Members missing, or cut short, or the wrong tag. */
    {"WebCrypto.RSAPublicKey", "3003020101", 0},
    {"WebCrypto.RSAPublicKey", "30060201010201", 0},
    {"WebCrypto.RSAPublicKey", "3006020101040100", 0},
    /* An outer length one past the end. */
    {"WebCrypto.SubjectPublicKeyInfo", "300a300506032b65700300", 0},
    /* Constructed and indefinite forms (BER only). */
    {"WebCrypto.SubjectPublicKeyInfo", "300d300506032b6570230403020000", 0},
    {"WebCrypto.SubjectPublicKeyInfo", "3080300506032b65700301000000", 0},
    /* What strict decoding takes though DER would not, kept as the
     * bytes were (so WebKit's reading of them is unchanged): an INTEGER
     * with a leading zero it does not need, a BIT STRING whose unused
     * bit is set (WebKit refuses a key that is not whole bytes). */
    {"WebCrypto.RSAPublicKey", "300702020001020101", 1},
    {"WebCrypto.SubjectPublicKeyInfo", "300b300506032b657003020101", 1},
};

static void strict(void) {
    int wrong = 0;
    for (size_t i = 0; i < sizeof strictness / sizeof strictness[0]; i++) {
        int length;
        unsigned char *der = unhex(strictness[i].der, &length);
        int result = der ? strictly(array_tree, strictness[i].type, der, length) : -3;
        if (result != strictness[i].expected) {
            printf("libtasn1-test: %s %s: %d, not %d\n", strictness[i].type, strictness[i].der, result, strictness[i].expected);
            wrong++;
        }
        free(der);
    }
    check(wrong == 0);
    /* The length reader itself: a long form cut short is -4 (too
     * little), not the value of the bytes that are there. */
    int used;
    check(asn1_get_length_der((const unsigned char *)"\x81", 1, &used) == -4);
    check(asn1_get_length_der((const unsigned char *)"\x82\x00", 2, &used) == -4);
    check(asn1_get_length_der((const unsigned char *)"\x81\x00", 2, &used) == 0 && used == 2);
    /* And the identifier reader: a cut arc is an error. */
    char text[64];
    int oid_length;
    check(asn1_get_object_id_der((const unsigned char *)"\x04\x2b\x65\x70\xff", 5, &oid_length, text, sizeof text) == ASN1_DER_ERROR);
    check(asn1_get_object_id_der((const unsigned char *)"\x03\x2b\x65\x70", 4, &oid_length, text, sizeof text) == ASN1_SUCCESS &&
          strcmp(text, "1.3.101.112") == 0 && oid_length == 4);
}

/* DER's header for TAG and LENGTH at OUT; its size. */
static int header(unsigned char *out, unsigned char tag, size_t length) {
    out[0] = tag;
    if (length < 128) {
        out[1] = (unsigned char)length;
        return 2;
    }
    int n = 0;
    for (size_t l = length; l; l >>= 8)
        n++;
    out[1] = (unsigned char)(0x80 | n);
    for (int i = 0; i < n; i++)
        out[2 + i] = (unsigned char)(length >> (8 * (n - 1 - i)));
    return 2 + n;
}

/* The SPKI of an EC key with PARAMETERS (its DER) as the algorithm's
 * parameters, whatever they hold. */
static unsigned char *spki_around(const unsigned char *parameters, size_t parameters_length, size_t *length) {
    static const unsigned char algorithm_oid[] = {0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01};
    static const unsigned char key[] = {0x03, 0x03, 0x00, 0x04, 0x01};
    unsigned char h1[16], h2[16];
    size_t inner = sizeof algorithm_oid + parameters_length;
    int n2 = header(h2, 0x30, inner);
    size_t outer = (size_t)n2 + inner + sizeof key;
    int n1 = header(h1, 0x30, outer);
    unsigned char *der = malloc((size_t)n1 + outer);
    if (!der)
        return NULL;
    unsigned char *p = der;
    memcpy(p, h1, (size_t)n1), p += n1;
    memcpy(p, h2, (size_t)n2), p += n2;
    memcpy(p, algorithm_oid, sizeof algorithm_oid), p += sizeof algorithm_oid;
    memcpy(p, parameters, parameters_length), p += parameters_length;
    memcpy(p, key, sizeof key);
    *length = (size_t)n1 + outer;
    return der;
}

static void cut_short(void) {
    /* Every key cut short, at every length: refused (and nothing read
     * past the end: the copy is exactly that long). */
    int accepted = 0, tried = 0;
    for (int k = 0; k < key_count; k++) {
        for (int n = 0; n < keys[k].length; n++) {
            unsigned char *copy = malloc((size_t)n + 1);
            if (!copy)
                continue;
            memcpy(copy, keys[k].der, (size_t)n);
            accepted += strictly(array_tree, keys[k].type, copy, n) != 0;
            tried++;
            free(copy);
        }
    }
    printf("libtasn1-test: %d keys cut short, %d accepted\n", tried, accepted);
    check(tried > 50000);
    check(accepted == 0);
}

static void lengths(void) {
    /* A P-256 SPKI (the first key: 30 59, then the body) with a byte
     * more at the end, or its header's length not the rest. */
    const struct key *key = &keys[0];
    check(key->length == 0x5b && key->der[0] == 0x30 && key->der[1] == 0x59);
    unsigned char *big = malloc((size_t)key->length + 16);
    if (!check(big != NULL))
        return;
    memcpy(big, key->der, (size_t)key->length);
    check(strictly(array_tree, key->type, big, key->length) == 1);
    big[key->length] = 0;
    check(strictly(array_tree, key->type, big, key->length + 1) == 0);
    /* The outer length in long forms: not minimal (refused in DER), four
     * and eight bytes of 0xff, nine bytes, lengths past the end, 0xff
     * (reserved), and the indefinite form closed by 00 00 - which BER
     * decoding (no flags) takes and strict DER does not. */
    static const unsigned char forms[][10] = {
        {0x30, 0x81, 0x59}, {0x30, 0x82, 0x00, 0x59}, {0x30, 0x84, 0x00, 0x00, 0x00, 0x59}, {0x30, 0x84, 0xff, 0xff, 0xff, 0xff},
        {0x30, 0x84, 0x7f, 0xff, 0xff, 0xff}, {0x30, 0x88, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff},
        {0x30, 0x89, 0x01, 0, 0, 0, 0, 0, 0, 0}, {0x30, 0x5a}, {0x30, 0xff}, {0x30, 0x85, 0x01, 0, 0, 0, 0x59}, {0x30, 0x80},
    };
    static const int sizes[] = {3, 4, 6, 6, 6, 10, 10, 2, 2, 7, 2};
    /* The first three are the same length, not minimal: taken, and
     * encoded as DER (strictly()'s -1); the rest refused. */
    static const int expected[] = {-1, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0};
    const int count = (int)(sizeof sizes / sizeof sizes[0]);
    int right = 0;
    for (int i = 0; i < count; i++) {
        memcpy(big, forms[i], (size_t)sizes[i]);
        memcpy(big + sizes[i], key->der + 2, (size_t)key->length - 2);
        int total = sizes[i] + key->length - 2;
        if (forms[i][1] == 0x80) {
            big[total] = 0, big[total + 1] = 0;
            total += 2;
            asn1_node root = NULL;
            int size = total;
            check(asn1_create_element(array_tree, key->type, &root) == ASN1_SUCCESS &&
                  asn1_der_decoding2(&root, big, &size, 0, NULL) == ASN1_SUCCESS && size == total);
            asn1_delete_structure(&root);
        }
        right += strictly(array_tree, key->type, big, total) == expected[i];
    }
    check(right == count);
    free(big);

    /* Every byte of every eleventh key made one more, one less, 0, 0x80
     * and 0xff: refused, or accepted only as DER that encodes again to
     * the same bytes. */
    int accepted = 0, tried = 0, differ = 0, bad = 0;
    for (int k = 0; k < key_count; k += 11) {
        for (int at = 0; at < keys[k].length; at++) {
            for (int way = 0; way < 5; way++) {
                unsigned char *copy = malloc((size_t)keys[k].length);
                if (!copy)
                    continue;
                memcpy(copy, keys[k].der, (size_t)keys[k].length);
                unsigned char was = copy[at];
                copy[at] = way == 0 ? (unsigned char)(was + 1) : way == 1 ? (unsigned char)(was - 1) : way == 2 ? 0 : way == 3 ? 0x80 : 0xff;
                if (copy[at] != was) {
                    int result = strictly(array_tree, keys[k].type, copy, keys[k].length);
                    accepted += result == 1;
                    differ += result == -1;
                    bad += result == -2;
                    tried++;
                }
                free(copy);
            }
        }
    }
    printf("libtasn1-test: %d bytes changed: %d accepted, %d encoded otherwise\n", tried, accepted, differ);
    check(tried > 10000);
    check(bad == 0);
    check(accepted == PINNED_BYTES_ACCEPTED);
    check(differ == PINNED_BYTES_DIFFER);
}

static void nesting(void) {
    /* Nesting 100 000 deep in the ANY of the parameters, definite: an ANY
     * is taken whole, so strict DER accepts the SPKI, and ECParameters
     * refuses it as a curve. Indefinite, 100 000 deep: strict DER
     * refuses it; BER decoding must end (either way) without a crash. */
    int depth = 100000;
    size_t room = (size_t)depth * 8 + 64;
    unsigned char *nest = malloc(room);
    if (!check(nest != NULL))
        return;
    /* Built from the inside out: 05 00 (NULL) at the centre. */
    size_t at = room;
    nest[--at] = 0x00;
    nest[--at] = 0x05;
    for (int i = 0; i < depth; i++) {
        unsigned char h[16];
        int n = header(h, 0x30, room - at);
        at -= (size_t)n;
        memcpy(nest + at, h, (size_t)n);
    }
    size_t spki_length;
    unsigned char *spki = spki_around(nest + at, room - at, &spki_length);
    if (check(spki != NULL)) {
        check(strictly(array_tree, "WebCrypto.SubjectPublicKeyInfo", spki, (int)spki_length) == 1);
        asn1_node root;
        check(!decode(array_tree, "WebCrypto.ECParameters", nest + at, (int)(room - at), &root));
        asn1_delete_structure(&root);
        free(spki);
    }
    free(nest);
    size_t indefinite_length = (size_t)depth * 4 + 2;
    unsigned char *indefinite = malloc(indefinite_length);
    if (!check(indefinite != NULL))
        return;
    for (int i = 0; i < depth; i++)
        indefinite[2 * i] = 0x30, indefinite[2 * i + 1] = 0x80;
    indefinite[2 * depth] = 0x05, indefinite[2 * depth + 1] = 0x00;
    memset(indefinite + 2 * depth + 2, 0, (size_t)depth * 2);
    spki = spki_around(indefinite, indefinite_length, &spki_length);
    if (check(spki != NULL)) {
        check(strictly(array_tree, "WebCrypto.SubjectPublicKeyInfo", spki, (int)spki_length) == 0);
        asn1_node root = NULL;
        int size = (int)spki_length;
        check(asn1_create_element(array_tree, "WebCrypto.SubjectPublicKeyInfo", &root) == ASN1_SUCCESS);
        int result = asn1_der_decoding2(&root, spki, &size, 0, NULL);
        printf("libtasn1-test: %d deep, indefinite, BER: %s\n", depth, asn1_strerror(result));
        /* BER takes it (the ANY is copied whole, with no recursion). */
        check(result == ASN1_SUCCESS);
        asn1_delete_structure(&root);
        free(spki);
    }
    free(indefinite);
}

static void many_members(void) {
    /* A PKCS #8 with a SET OF 100 000 attributes (CVE-2024-12133's
     * shape), each SEQUENCE { 1.2.3.4, SET { } }: decoded, every member
     * counted, in bounded time (the boot's limit). */
    static const unsigned char member[] = {0x30, 0x07, 0x06, 0x03, 0x2a, 0x03, 0x04, 0x31, 0x00};
    int members = 100000;
    int p8 = -1;
    for (int i = 0; i < key_count && p8 < 0; i++)
        if (strcmp(keys[i].type, "WebCrypto.PrivateKeyInfo") == 0 && keys[i].length < 128)
            p8 = i;
    if (!check(p8 >= 0))
        return;
    const unsigned char *der = keys[p8].der;
    int header_length = (der[1] & 0x80) ? 2 + (der[1] & 0x7f) : 2;
    size_t body = (size_t)keys[p8].length - (size_t)header_length;
    size_t set_length = (size_t)members * sizeof member;
    unsigned char h0[16], h1[16];
    int n0 = header(h0, 0xa0, set_length);
    size_t inner = body + (size_t)n0 + set_length;
    int n1 = header(h1, 0x30, inner);
    size_t total = (size_t)n1 + inner;
    unsigned char *many = malloc(total);
    if (!check(many != NULL))
        return;
    unsigned char *q = many;
    memcpy(q, h1, (size_t)n1), q += n1;
    memcpy(q, der + header_length, body), q += body;
    memcpy(q, h0, (size_t)n0), q += n0;
    for (int i = 0; i < members; i++)
        memcpy(q, member, sizeof member), q += sizeof member;
    asn1_node root;
    int counted = 0;
    check(decode(array_tree, "WebCrypto.PrivateKeyInfo", many, (int)total, &root) &&
          asn1_number_of_elements(root, "attributes", &counted) == ASN1_SUCCESS && counted == members);
    asn1_delete_structure(&root);
    free(many);
}

static void fuzz(void) {
    /* Keys changed at random: a byte set, a bit flipped, a byte put in
     * or taken out, a run copied over - one to four changes each. */
    int accepted = 0, refused = 0, differ = 0, bad = 0;
    for (int round = 0; round < HOSTILE_ROUNDS; round++) {
        const struct key *from = &keys[next() % (unsigned)key_count];
        int length = from->length;
        unsigned char *copy = malloc((size_t)length + 8);
        if (!copy)
            continue;
        memcpy(copy, from->der, (size_t)length);
        int changes = 1 + (int)(next() % 4);
        for (int c = 0; c < changes && length > 1; c++) {
            int at = (int)(next() % (unsigned)length);
            switch (next() % 5) {
            case 0:
                copy[at] = (unsigned char)next();
                break;
            case 1:
                copy[at] ^= (unsigned char)(1u << (next() % 8));
                break;
            case 2:
                if (length < from->length + 8) {
                    memmove(copy + at + 1, copy + at, (size_t)(length - at));
                    copy[at] = (unsigned char)next();
                    length++;
                }
                break;
            case 3:
                memmove(copy + at, copy + at + 1, (size_t)(length - at - 1));
                length--;
                break;
            default: {
                int from_at = (int)(next() % (unsigned)length);
                int run = 1 + (int)(next() % 8);
                if (at + run <= length && from_at + run <= length)
                    memmove(copy + at, copy + from_at, (size_t)run);
            }
            }
        }
        int result = strictly(array_tree, from->type, copy, length);
        accepted += result == 1;
        refused += result == 0;
        differ += result == -1;
        bad += result == -2;
        free(copy);
    }
    printf("libtasn1-test: %d changed keys: %d accepted, %d refused, %d encoded otherwise\n", HOSTILE_ROUNDS, accepted, refused,
        differ);
    check(bad == 0);
    check(accepted + refused + differ == HOSTILE_ROUNDS);
#if HOSTILE_ROUNDS == 3000
    check(accepted == PINNED_FUZZ_ACCEPTED);
    check(refused == PINNED_FUZZ_REFUSED);
    check(differ == PINNED_FUZZ_DIFFER);
#endif

    /* The library's simple DER readers (its fuzzers' targets), on bytes
     * at random: what they give lies within what they were given. */
    int outside = 0;
    for (int round = 0; round < HOSTILE_ROUNDS; round++) {
        unsigned char bytes[32];
        int length = 1 + (int)(next() % sizeof bytes);
        for (int i = 0; i < length; i++)
            bytes[i] = (unsigned char)next();
        if (next() % 2)
            bytes[0] = (unsigned char)(next() % 2 ? 0x04 : 0x06);
        const unsigned char *value;
        unsigned int value_length;
        if (asn1_decode_simple_der(ASN1_ETYPE_OCTET_STRING, bytes, (unsigned)length, &value, &value_length) == ASN1_SUCCESS)
            outside += value < bytes || value_length > (unsigned)length || value + value_length > bytes + length;
        int used = 0;
        long l = asn1_get_length_der(bytes, length, &used);
        outside += l >= 0 && (used < 1 || used > length || l > length - used);
        char text[128];
        int oid_length;
        if (asn1_get_object_id_der(bytes, length, &oid_length, text, sizeof text) == ASN1_SUCCESS)
            outside += oid_length < 2 || oid_length > length || memchr(text, 0, sizeof text) == NULL;
        unsigned char *ber_value = NULL;
        unsigned int ber_value_length, ber_used;
        if (asn1_decode_simple_ber(ASN1_ETYPE_OCTET_STRING, bytes, (unsigned)length, &ber_value, &ber_value_length, &ber_used) ==
            ASN1_SUCCESS)
            outside += ber_used > (unsigned)length || ber_value_length > (unsigned)length;
        free(ber_value);
    }
    check(outside == 0);
}

/* ---- 6. threads ---- */

#define THREADS 4

struct work {
    int ok;
};

static void *worker(void *argument) {
    struct work *work = argument;
    work->ok = 1;
    for (int round = 0; round < 3; round++)
        for (int k = 0; k < key_count; k++)
            if (strictly(array_tree, keys[k].type, keys[k].der, keys[k].length) != 1)
                work->ok = 0;
    return NULL;
}

static void threads(void) {
    pthread_t thread[THREADS];
    struct work work[THREADS];
    int started[THREADS];
    for (int i = 0; i < THREADS; i++)
        started[i] = check(pthread_create(&thread[i], NULL, worker, &work[i]) == 0);
    for (int i = 0; i < THREADS; i++) {
        if (!started[i])
            continue;
        check(pthread_join(thread[i], NULL) == 0);
        check(work[i].ok);
    }
}

int main(void) {
    port_start();
    build();
    definitions();
    known_keys();
    known_rfc(array_tree, 1);
    known_rfc(parsed_tree, 0);
#ifndef LIBTASN1_TEST_HOST
    upstream();
#else
    upstream_shell();
#endif
    strict();
    cut_short();
    lengths();
    nesting();
    many_members();
    fuzz();
    threads();
    for (int i = 0; i < key_count; i++)
        free(keys[i].der);
    check(asn1_delete_structure(&array_tree) == ASN1_SUCCESS && array_tree == NULL);
    check(asn1_delete_structure(&parsed_tree) == ASN1_SUCCESS && parsed_tree == NULL);
    return port_done();
}
