/* libxml2-test.c - libxml2 on TheTaaJ (ports/libxml2, webkit-1), run in
 * a boot by tools/port-boot-test.sh with the files and nothing else,
 * beside upstream's regression tests and their expected results
 * (test/ and result/ of the release, the parts this build has):
 *
 *   - the library is the one built: its version, and xmlHasFeature
 *     saying yes to what is on and no to the rest (HTTP, catalogs,
 *     iconv, ICU, zlib, validation, XInclude, schemas and the rest);
 *   - upstream's own runner (runtest.c, unchanged: runtest-main.c),
 *     every test this build's parts allow: XML parsing from files, from
 *     memory, pushed, pushed a byte at a time at every boundary, with
 *     and without entity substitution, namespaces, SAX2 callbacks,
 *     URIs and SVG, and the error cases, each output compared with
 *     upstream's expected result and checked for leaks (the two XHTML
 *     serializer tests by their SAX2 callbacks only, build-libxml2.sh);
 *     upstream's test programs testrecurse, testparser, testchar and
 *     testdict; the counts pinned;
 *   - documents as WebKit parses them (XMLDocumentParserLibxml2.cpp): a
 *     push parser with XML_PARSE_NOENT | XML_PARSE_HUGE, switched to
 *     UTF-16 before the first chunk, fed in small pieces, the trees
 *     serialized and compared with known answers; the same with SAX
 *     callbacks like WebKit's and entities a callback makes up; and
 *     fragments, as WebKit's appendFragmentSource parses them (a memory
 *     parser on UTF-8, XML_PARSE_NODICT added, xmlParseContent, no
 *     document), their callbacks compared. WebKit's own calling code
 *     (its entity callbacks, its entityDecl hold-back, its error
 *     handlers, its XHTML entity path) is tested when WebKit is built
 *     (docs/design/webkit.md section 9, the integration test list);
 *   - entity attacks under WebKit's options: the billion laughs,
 *     quadratic blowup, entity loops, and nesting too deep, each
 *     stopped with the error libxml2 gives, and ordinary entities
 *     still expanded;
 *   - external loads: by libxml2's default loader a local file is read
 *     (why WebKit puts its own loader in front); WebKit's way (its own
 *     entity loader, and input callbacks) refuses or supplies them; no
 *     network, ever;
 *   - output callbacks, as WebKit registers its own
 *     (xmlRegisterOutputCallbacks): a document saved through them;
 *   - encodings: UTF-8, UTF-16 both ways, ISO-8859-1 and windows-1252
 *     decoded; ISO-8859-2 (not built in), Shift_JIS and EUC-KR (no
 *     iconv) refused; malformed UTF-16 (lone and swapped surrogates, an
 *     odd byte) pushed as WebKit pushes, and lone surrogates in a
 *     fragment as WebKit converts them;
 *   - hostile input: documents with changed bytes, pushed in random
 *     pieces with WebKit's options and parsed as fragments, counts
 *     pinned on both machines;
 *   - four threads parsing at once, each with its own last error;
 *   - libxml2's own counting allocator (runtest's): every section
 *     leaves no block behind. */
#define PORT_TEST "libxml2-test"
#include "port-test.h"

#include <limits.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <libxml/parser.h>
#include <libxml/SAX2.h>
#include <libxml/entities.h>
#include <libxml/parserInternals.h>
#include <libxml/tree.h>
#include <libxml/xmlIO.h>
#include <libxml/xmlerror.h>
#include <libxml/xmlmemory.h>
#include <libxml/xmlsave.h>
#include <libxml/xmlversion.h>

int libxml2_runtest_main(int argc, char **argv);
void libxml2_runtest_counts(int *tests, int *errors, int *leaks);
int libxml2_runtest_more(void);
int libxml2_testrecurse_main(int argc, char **argv);
void libxml2_testrecurse_counts(int *tests, int *errors, int *leaks);
int libxml2_testparser_main(void);
int libxml2_testchar_main(void);
int libxml2_testdict_main(void);

/* ---- 1. the library ---- */

static void library(void) {
    check(strcmp(LIBXML_DOTTED_VERSION, "2.15.4") == 0 && LIBXML_VERSION == 21504);
    printf("libxml2-test: xmlParserVersion %s\n", xmlParserVersion);
    check(strcmp(xmlParserVersion, "21504") == 0);
    static const xmlFeature on[] = {XML_WITH_THREAD, XML_WITH_TREE, XML_WITH_OUTPUT, XML_WITH_PUSH};
    static const xmlFeature off[] = {XML_WITH_HTML,      XML_WITH_XPATH,     XML_WITH_ISO8859X, XML_WITH_READER,
                                     XML_WITH_PATTERN,   XML_WITH_WRITER,    XML_WITH_SAX1,     XML_WITH_HTTP,
                                     XML_WITH_VALID,     XML_WITH_LEGACY,    XML_WITH_C14N,     XML_WITH_CATALOG,
                                     XML_WITH_XPTR,      XML_WITH_XINCLUDE,  XML_WITH_ICONV,    XML_WITH_UNICODE,
                                     XML_WITH_REGEXP,    XML_WITH_AUTOMATA,  XML_WITH_SCHEMAS,  XML_WITH_SCHEMATRON,
                                     XML_WITH_MODULES,   XML_WITH_DEBUG,     XML_WITH_ZLIB,     XML_WITH_ICU,
                                     XML_WITH_LZMA,      XML_WITH_RELAXNG,   XML_WITH_FTP,      XML_WITH_DEBUG_MEM,
                                     XML_WITH_DEBUG_RUN, XML_WITH_EXPR};
    int all_on = 1, all_off = 1;
    for (size_t i = 0; i < sizeof on / sizeof on[0]; i++)
        if (!xmlHasFeature(on[i])) {
            all_on = 0;
            printf("libxml2-test: feature %d is off\n", (int)on[i]);
        }
    for (size_t i = 0; i < sizeof off / sizeof off[0]; i++)
        if (xmlHasFeature(off[i])) {
            all_off = 0;
            printf("libxml2-test: feature %d is on\n", (int)off[i]);
        }
    check(all_on);
    check(all_off);
}

/* ---- 2. upstream's runner ---- */

static void upstream(void) {
    char name[] = "runtest";
    char *argv[] = {name, NULL};
    int status = libxml2_runtest_main(1, argv);
    int tests = 0, errors = 0, leaks = 0;
    libxml2_runtest_counts(&tests, &errors, &leaks);
    printf("libxml2-test: upstream's runtest: %d tests, %d errors, %d leaks\n", tests, errors, leaks);
    check(status == 0);
    check(tests == 995 && errors == 0 && leaks == 0);
    /* Its error cases and the XHTML files' SAX2 callbacks
     * (runtest-main.c). */
    int failed = libxml2_runtest_more();
    int more_tests = 0;
    libxml2_runtest_counts(&more_tests, &errors, &leaks);
    printf("libxml2-test: runtest's error cases and XHTML callbacks: %d tests, %d errors, %d leaks\n", more_tests - tests,
           errors, leaks);
    check(failed == 0 && errors == 0 && leaks == 0);
    check(more_tests - tests == 94);
    /* Upstream's test programs. */
    char recurse_name[] = "testrecurse";
    char *recurse_argv[] = {recurse_name, NULL};
    status = libxml2_testrecurse_main(1, recurse_argv);
    libxml2_testrecurse_counts(&tests, &errors, &leaks);
    printf("libxml2-test: upstream's testrecurse: %d tests, %d errors, %d leaks\n", tests, errors, leaks);
    check(status == 0 && errors == 0 && leaks == 0);
    check(tests == 49);
    int parser = libxml2_testparser_main(), chars = libxml2_testchar_main(), dict = libxml2_testdict_main();
    printf("libxml2-test: upstream's testparser %d, testchar %d, testdict %d\n", parser, chars, dict);
    check(parser == 0 && chars == 0 && dict == 0);
}

/* ---- helpers ---- */

/* DOC serialized as UTF-8, into a static buffer. */
static const char *dumped(xmlDocPtr doc) {
    static char out[8192];
    xmlChar *text = NULL;
    int length = 0;
    out[0] = 0;
    if (!doc)
        return "(no document)";
    xmlDocDumpMemoryEnc(doc, &text, &length, "UTF-8");
    if (text) {
        snprintf(out, sizeof out, "%s", (const char *)text);
        xmlFree(text);
    }
    return out;
}

static int same(const char *got, const char *expected) {
    if (strcmp(got, expected) == 0)
        return 1;
    printf("libxml2-test: got\n%s\nlibxml2-test: expected\n%s\n", got, expected);
    return 0;
}

/* UTF-8 TEXT as UTF-16LE, as WebKit gives libxml2 the text it decoded;
 * the length in bytes into *LENGTH. Each byte that does not begin a
 * whole, shortest sequence becomes one U+FFFD (WebKit's decoder makes
 * one per maximal subpart instead; the test's texts are well formed). */
static char *utf16le(const char *text, int *length) {
    size_t n = strlen(text);
    unsigned char *out = malloc(n * 2 + 2), *o = out;
    const unsigned char *s = (const unsigned char *)text, *end = s + n;
    if (!out)
        abort();
    while (s < end) {
        uint32_t c = 0xFFFD;
        int need = s[0] < 0x80 ? 0 : s[0] >= 0xC2 && s[0] < 0xE0 ? 1 : s[0] >= 0xE0 && s[0] < 0xF0 ? 2 : s[0] >= 0xF0 && s[0] < 0xF5 ? 3 : -1;
        int whole = need >= 0 && end - s > need;
        for (int k = 1; whole && k <= need; k++)
            whole = (s[k] & 0xC0) == 0x80;
        if (whole) {
            c = need == 0 ? s[0] : (uint32_t)(s[0] & (0x3F >> need));
            for (int k = 1; k <= need; k++)
                c = c << 6 | (s[k] & 0x3F);
            static const uint32_t least[] = {0, 0x80, 0x800, 0x10000};
            if (c < least[need] || c > 0x10FFFF || (c >= 0xD800 && c < 0xE000)) {
                c = 0xFFFD;
                need = 0;
            }
        } else {
            need = 0;
        }
        s += need + 1;
        if (c >= 0x10000) {
            uint32_t high = 0xD800 + ((c - 0x10000) >> 10), low = 0xDC00 + ((c - 0x10000) & 0x3FF);
            *o++ = (unsigned char)high;
            *o++ = (unsigned char)(high >> 8);
            c = low;
        }
        *o++ = (unsigned char)c;
        *o++ = (unsigned char)(c >> 8);
    }
    *length = (int)(o - out);
    return (char *)out;
}

/* The first error of a parse (warnings aside), into *DATA. */
static void first_error(void *data, const xmlError *error) {
    int *code = data;
    if (!*code && error->level >= XML_ERR_ERROR)
        *code = error->code;
}

/* The document a finished push or memory parse left in CTXT, or NULL
 * (freed) if it was not well formed; the context freed. */
static xmlDocPtr take_document(xmlParserCtxtPtr ctxt) {
    xmlDocPtr doc = ctxt->myDoc;
    if (!ctxt->wellFormed) {
        xmlFreeDoc(doc);
        doc = NULL;
    }
    ctxt->myDoc = NULL;
    xmlFreeParserCtxt(ctxt);
    return doc;
}

/* A parse as WebKit's createStringParser makes one: a push parser on
 * SAX2 (here libxml2's own tree builder in WebKit's place), WebKit's
 * options, UTF-16LE (both machines are little-endian) set before the
 * first chunk, BYTES (LENGTH of them, UTF-16LE) fed in CHUNK-byte
 * pieces. The document, or NULL if not well formed; the first error's
 * code (or 0) into *CODE. */
static xmlDocPtr webkit_push_bytes(const char *bytes, int length, int chunk, int *code) {
    xmlSAXHandler sax;
    memset(&sax, 0, sizeof sax);
    xmlSAXVersion(&sax, 2);
    if (code)
        *code = 0;
    xmlParserCtxtPtr ctxt = xmlCreatePushParserCtxt(&sax, NULL, NULL, 0, NULL);
    if (!ctxt)
        return NULL;
    int first = 0;
    xmlCtxtSetErrorHandler(ctxt, first_error, &first);
    xmlCtxtUseOptions(ctxt, XML_PARSE_NOENT | XML_PARSE_HUGE);
    /* Once, where WebKit switches before every chunk: in 2.15 the UTF-16
     * handler is a static one and a second switch to it changes nothing
     * (webkit_push_record switches before every chunk). */
    xmlSwitchEncoding(ctxt, XML_CHAR_ENCODING_UTF16LE);
    for (int at = 0; at < length; at += chunk) {
        int n = length - at < chunk ? length - at : chunk;
        if (xmlParseChunk(ctxt, bytes + at, n, 0) != 0 && xmlCtxtIsStopped(ctxt))
            break;
    }
    xmlParseChunk(ctxt, NULL, 0, 1);
    if (code)
        *code = first;
    return take_document(ctxt);
}

/* webkit_push_bytes on UTF-8 TEXT as WebKit decodes it to UTF-16. */
static xmlDocPtr webkit_push(const char *text, int chunk, int *code) {
    int length;
    char *bytes = utf16le(text, &length);
    xmlDocPtr doc = webkit_push_bytes(bytes, length, chunk, code);
    free(bytes);
    return doc;
}

/* A whole document from memory (UTF-8 bytes, its declared encoding
 * read) under WebKit's memory-parser options (XML_PARSE_NODICT added):
 * not a path WebKit takes for documents (push) or fragments
 * (webkit_fragment), but a second look at the same parser, through
 * xmlParseDocument. */
static xmlDocPtr memory_document(const char *text, int *code) {
    if (code)
        *code = 0;
    xmlParserCtxtPtr ctxt = xmlCreateMemoryParserCtxt(text, (int)strlen(text));
    if (!ctxt)
        return NULL;
    int first = 0;
    xmlCtxtSetErrorHandler(ctxt, first_error, &first);
    xmlCtxtUseOptions(ctxt, XML_PARSE_NODICT | XML_PARSE_NOENT | XML_PARSE_HUGE);
    xmlParseDocument(ctxt);
    if (code)
        *code = first;
    return take_document(ctxt);
}

static void quiet(void *context, const xmlError *error) {
    (void)context;
    (void)error;
}

/* WebKit's own SAX callbacks (XMLDocumentParserLibxml2.cpp's
 * initializeParserContext), recording what WebKit would build: the
 * events written out as markup into a record (the parser's _private, as
 * WebKit keeps itself there), up to 1 MiB of it. */
struct record {
    char *text;
    size_t length, capacity;
    int overflow;
    int xhtml; /* set by the external subset, as WebKit's */
};

static void record_add(struct record *record, const char *text, size_t length) {
    if (record->overflow || !text)
        return;
    if (record->length + length + 1 > record->capacity) {
        size_t capacity = record->capacity ? record->capacity : 256;
        while (capacity < record->length + length + 1)
            capacity *= 2;
        char *grown = capacity <= 1 << 20 ? realloc(record->text, capacity) : NULL;
        if (!grown) {
            record->overflow = 1;
            return;
        }
        record->text = grown;
        record->capacity = capacity;
    }
    memcpy(record->text + record->length, text, length);
    record->length += length;
    record->text[record->length] = 0;
}

static void record_string(struct record *record, const xmlChar *text) {
    if (text)
        record_add(record, (const char *)text, strlen((const char *)text));
}

static struct record *record_of(void *closure) {
    return ((xmlParserCtxtPtr)closure)->_private;
}

static void webkit_start_element(void *closure, const xmlChar *local, const xmlChar *prefix, const xmlChar *uri,
                                 int namespace_count, const xmlChar **namespaces, int attribute_count, int defaulted,
                                 const xmlChar **attributes) {
    (void)uri;
    (void)namespace_count;
    (void)namespaces;
    (void)defaulted;
    struct record *record = record_of(closure);
    record_add(record, "<", 1);
    if (prefix) {
        record_string(record, prefix);
        record_add(record, ":", 1);
    }
    record_string(record, local);
    for (int i = 0; i < attribute_count; i++) {
        const xmlChar **attribute = attributes + 5 * i; /* local, prefix, URI, value, end */
        record_add(record, " ", 1);
        if (attribute[1]) {
            record_string(record, attribute[1]);
            record_add(record, ":", 1);
        }
        record_string(record, attribute[0]);
        record_add(record, "='", 2);
        record_add(record, (const char *)attribute[3], (size_t)(attribute[4] - attribute[3]));
        record_add(record, "'", 1);
    }
    record_add(record, ">", 1);
}

static void webkit_end_element(void *closure, const xmlChar *local, const xmlChar *prefix, const xmlChar *uri) {
    (void)uri;
    struct record *record = record_of(closure);
    record_add(record, "</", 2);
    if (prefix) {
        record_string(record, prefix);
        record_add(record, ":", 1);
    }
    record_string(record, local);
    record_add(record, ">", 1);
}

static void webkit_characters(void *closure, const xmlChar *text, int length) {
    record_add(record_of(closure), (const char *)text, (size_t)length);
}

static void webkit_cdata(void *closure, const xmlChar *text, int length) {
    struct record *record = record_of(closure);
    record_add(record, "<![CDATA[", 9);
    record_add(record, (const char *)text, (size_t)length);
    record_add(record, "]]>", 3);
}

static void webkit_comment(void *closure, const xmlChar *text) {
    struct record *record = record_of(closure);
    record_add(record, "<!--", 4);
    record_string(record, text);
    record_add(record, "-->", 3);
}

static void webkit_instruction(void *closure, const xmlChar *target, const xmlChar *data) {
    struct record *record = record_of(closure);
    record_add(record, "<?", 2);
    record_string(record, target);
    record_add(record, " ", 1);
    record_string(record, data);
    record_add(record, "?>", 2);
}

/* Entities a getEntity callback makes up, as WebKit's getXHTMLEntity
 * does: an HTML named character reference, decoded, put in one static
 * entity that libxml2 is handed for every name, its content the UTF-8
 * text, or for '&' and '<' a character reference (the XML parser parses
 * an entity's content). A few names stand in for WebKit's table. Each
 * content ends with a NUL: libxml2 2.15 reads an entity's content to
 * its NUL, not its length (xmlNewEntityInputStream). WebKit writes the
 * '&' and '<' forms without one, which is WebKit's bug, on the WebKit
 * patch list (docs/design/webkit.md section 9); this test checks
 * libxml2's own handling of such an entity, not WebKit's. */
static xmlChar xhtml_result[9];

static xmlEntityPtr xhtml_shared(void) {
    static xmlEntity entity;
    if (!entity.type) {
        entity.type = XML_ENTITY_DECL;
        entity.orig = xhtml_result;
        entity.content = xhtml_result;
        entity.etype = XML_INTERNAL_PREDEFINED_ENTITY;
    }
    return &entity;
}

static xmlEntityPtr xhtml_entity(const xmlChar *name) {
    static const char *const names[][2] = {
        {"nbsp", "\xC2\xA0"}, {"copy", "\xC2\xA9"}, {"AMP", "&#38;"}, {"LT", "&#x3C;"}, {"nvlt", "&#60;\xE2\x83\x92"},
    };
    for (size_t i = 0; i < sizeof names / sizeof names[0]; i++)
        if (strcmp((const char *)name, names[i][0]) == 0) {
            size_t length = strlen(names[i][1]);
            memcpy(xhtml_result, names[i][1], length + 1);
            xmlEntityPtr entity = xhtml_shared();
            entity->length = (int)length;
            entity->name = name;
            return entity;
        }
    return NULL;
}

/* WebKit's getEntity: a predefined entity, the document's, then (in an
 * XHTML document) its own. */
static xmlEntityPtr webkit_get_entity(void *closure, const xmlChar *name) {
    xmlParserCtxtPtr ctxt = closure;
    xmlEntityPtr entity = xmlGetPredefinedEntity(name);
    if (entity)
        return entity;
    entity = xmlGetDocEntity(ctxt->myDoc, name);
    if (!entity && record_of(closure)->xhtml) {
        entity = xhtml_entity(name);
        if (entity)
            entity->etype = XML_INTERNAL_GENERAL_ENTITY;
    }
    return entity;
}

static void webkit_start_document(void *closure) {
    xmlSwitchEncoding(closure, XML_CHAR_ENCODING_UTF16LE); /* switchToUTF16 */
    xmlSAX2StartDocument(closure);
}

static void webkit_internal_subset(void *closure, const xmlChar *name, const xmlChar *external_id, const xmlChar *system_id) {
    struct record *record = record_of(closure);
    record_add(record, "<!DOCTYPE ", 10);
    record_string(record, name);
    record_add(record, ">", 1);
    xmlSAX2InternalSubset(closure, name, external_id, system_id);
}

static void webkit_external_subset(void *closure, const xmlChar *name, const xmlChar *external_id, const xmlChar *system_id) {
    (void)name;
    (void)system_id;
    static const char *const xhtml[] = {"-//W3C//DTD XHTML 1.0 Transitional//EN",
                                        "-//W3C//DTD XHTML 1.1//EN",
                                        "-//W3C//DTD XHTML 1.0 Strict//EN",
                                        "-//W3C//DTD XHTML 1.0 Frameset//EN",
                                        "-//W3C//DTD XHTML Basic 1.0//EN",
                                        "-//W3C//DTD XHTML 1.1 plus MathML 2.0//EN",
                                        "-//W3C//DTD XHTML 1.1 plus MathML 2.0 plus SVG 1.1//EN",
                                        "-//W3C//DTD MathML 2.0//EN",
                                        "-//WAPFORUM//DTD XHTML Mobile 1.0//EN",
                                        "-//WAPFORUM//DTD XHTML Mobile 1.1//EN",
                                        "-//WAPFORUM//DTD XHTML Mobile 1.2//EN"};
    for (size_t i = 0; external_id && i < sizeof xhtml / sizeof xhtml[0]; i++)
        if (strcmp((const char *)external_id, xhtml[i]) == 0)
            record_of(closure)->xhtml = 1;
}

static void webkit_ignorable(void *closure, const xmlChar *text, int length) {
    (void)closure;
    (void)text;
    (void)length;
}

/* Entity declarations: libxml2's own (xmlSAX2EntityDecl), and nothing
 * more. WebKit's entityDecl is NOT imitated: it holds back internal
 * general entities whose text has an '&' until their first getEntity,
 * counts their references against a limit of its own, and skips names
 * already declared. The entity attacks here test libxml2's own limits;
 * WebKit's hold-back is tested when WebKit is built (the WebKit
 * integration test list, docs/design/webkit.md section 9). */
static void webkit_entity_declaration(void *closure, const xmlChar *name, int type, const xmlChar *public_id,
                                      const xmlChar *system_id, xmlChar *content) {
    xmlSAX2EntityDecl(closure, name, type, public_id, system_id, content);
}

static void webkit_sax(xmlSAXHandler *sax) {
    memset(sax, 0, sizeof *sax);
    sax->characters = webkit_characters;
    sax->processingInstruction = webkit_instruction;
    sax->cdataBlock = webkit_cdata;
    sax->comment = webkit_comment;
    sax->startElementNs = webkit_start_element;
    sax->endElementNs = webkit_end_element;
    sax->getEntity = webkit_get_entity;
    sax->startDocument = webkit_start_document;
    sax->endDocument = xmlSAX2EndDocument;
    sax->internalSubset = webkit_internal_subset;
    sax->externalSubset = webkit_external_subset;
    sax->ignorableWhitespace = webkit_ignorable;
    sax->entityDecl = webkit_entity_declaration;
    sax->initialized = XML_SAX2_MAGIC;
}

/* WebKit's appendFragmentSource on UTF-8 TEXT: createMemoryParser (a
 * memory parser, WebKit's callbacks copied into its SAX handler,
 * XML_PARSE_NODICT | XML_PARSE_NOENT | XML_PARSE_HUGE, the record as
 * its _private), xmlParseContent, and WebKit's answer: well formed, or
 * not but no error recorded. The callbacks into RECORD (XHTML entities
 * if RECORD->xhtml), the first error's code into *CODE; -1 if the
 * parser could not be made or a document appeared. */
static int webkit_fragment(const char *text, size_t length, struct record *record, int *code) {
    *code = 0;
    if (length > INT_MAX)
        return 0;
    xmlParserCtxtPtr ctxt = xmlCreateMemoryParserCtxt(text, (int)length);
    if (!ctxt)
        return -1;
    xmlSAXHandler sax;
    webkit_sax(&sax);
    memcpy(ctxt->sax, &sax, sizeof sax);
    xmlCtxtSetErrorHandler(ctxt, first_error, code);
    xmlCtxtUseOptions(ctxt, XML_PARSE_NODICT | XML_PARSE_NOENT | XML_PARSE_HUGE);
    ctxt->_private = record;
    xmlParseContent(ctxt);
    int ok = ctxt->wellFormed || !xmlCtxtGetLastError(ctxt);
    if (ctxt->myDoc) {
        ok = -1;
        xmlFreeDoc(ctxt->myDoc);
        ctxt->myDoc = NULL;
    }
    xmlFreeParserCtxt(ctxt);
    return ok;
}

/* WebKit's createStringParser with its own callbacks: UTF-8 TEXT as
 * UTF-16LE, pushed in CHUNK-byte pieces, then the end. The callbacks
 * into RECORD; gives whether the document was well formed, the first
 * error's code into *CODE. */
static int webkit_push_record(const char *text, int chunk, struct record *record, int *code) {
    xmlSAXHandler sax;
    webkit_sax(&sax);
    *code = 0;
    xmlParserCtxtPtr ctxt = xmlCreatePushParserCtxt(&sax, NULL, NULL, 0, NULL);
    if (!ctxt)
        return 0;
    ctxt->_private = record;
    xmlCtxtSetErrorHandler(ctxt, first_error, code);
    xmlCtxtUseOptions(ctxt, XML_PARSE_NOENT | XML_PARSE_HUGE);
    xmlSwitchEncoding(ctxt, XML_CHAR_ENCODING_UTF16LE);
    int length;
    char *bytes = utf16le(text, &length);
    for (int at = 0; at < length; at += chunk) {
        int n = length - at < chunk ? length - at : chunk;
        xmlSwitchEncoding(ctxt, XML_CHAR_ENCODING_UTF16LE); /* before every chunk, as WebKit's */
        if (xmlParseChunk(ctxt, bytes + at, n, 0) != 0 && xmlCtxtIsStopped(ctxt))
            break;
    }
    xmlParseChunk(ctxt, NULL, 0, 1);
    free(bytes);
    int well = ctxt->wellFormed;
    xmlFreeDoc(ctxt->myDoc);
    ctxt->myDoc = NULL;
    xmlFreeParserCtxt(ctxt);
    return well;
}

static void record_free(struct record *record) {
    free(record->text);
    memset(record, 0, sizeof *record);
}

static int content_is(xmlDocPtr doc, const char *expected) {
    xmlChar *content = doc ? xmlNodeGetContent(xmlDocGetRootElement(doc)) : NULL;
    int ok = content && strcmp((const char *)content, expected) == 0;
    if (!ok)
        printf("libxml2-test: content %s, not %s\n", content ? (const char *)content : "(none)", expected);
    xmlFree(content);
    return ok;
}

/* HEAD, UNIT TIMES times and TAIL, in a new string (NULL if out of
 * memory). */
static char *repeat(const char *head, const char *unit, int times, const char *tail) {
    size_t n = strlen(head) + strlen(unit) * (size_t)times + strlen(tail) + 1;
    char *out = malloc(n), *o = out;
    if (!out)
        return NULL;
    o += sprintf(o, "%s", head);
    for (int i = 0; i < times; i++)
        o += sprintf(o, "%s", unit);
    sprintf(o, "%s", tail);
    return out;
}

/* A parse that must be refused: DOC NULL (freed if not, so a failing
 * check leaks nothing) and the first error *CODE, WANT (or, for WANT 0,
 * any error). */
static int refused(xmlDocPtr doc, const int *code, int want) {
    int ok = doc == NULL && (want ? *code == want : *code != 0);
    xmlFreeDoc(doc);
    return ok;
}

/* ---- 3. documents as WebKit parses them ---- */

static const char webkit_document[] =
    "<?xml version=\"1.0\" encoding=\"Shift_JIS\"?>\n"
    "<!DOCTYPE svg [\n"
    "  <!ENTITY name \"Caf\xC3\xA9 &amp; \xE6\x97\xA5\xE6\x9C\xAC\">\n"
    "  <!ATTLIST svg version CDATA \"1.1\">\n"
    "]>\n"
    "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:x=\"http://www.w3.org/1999/xlink\">"
    "<!-- a comment --><?pi data?>"
    "<text x:href=\"#a\" y='2'>&name; \xF0\x9F\x98\x80 &#x10348; &lt;</text>"
    "<![CDATA[ <raw> & ]]><g/></svg>\n";

static void webkit_parsing(void) {
    static const char expected[] =
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<!DOCTYPE svg [\n"
        "<!ENTITY name \"Caf\xC3\xA9 &amp; \xE6\x97\xA5\xE6\x9C\xAC\">\n"
        "<!ATTLIST svg version CDATA \"1.1\">\n"
        "]>\n"
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:x=\"http://www.w3.org/1999/xlink\"><!-- a comment --><?pi data?>"
        "<text x:href=\"#a\" y=\"2\">Caf\xC3\xA9 &amp; \xE6\x97\xA5\xE6\x9C\xAC \xF0\x9F\x98\x80 \xF0\x90\x8D\x88 &lt;</text>"
        "<![CDATA[ <raw> & ]]><g/></svg>\n";
    int pieces[] = {1, 2, 3, 7, 64, 100000};
    for (size_t i = 0; i < sizeof pieces / sizeof pieces[0]; i++) {
        int code = -1;
        xmlDocPtr doc = webkit_push(webkit_document, pieces[i], &code);
        check(doc != NULL && code == 0);
        check(same(dumped(doc), expected));
        xmlFreeDoc(doc);
    }
    /* A second look, from memory in UTF-8 (where the declared encoding
     * would be read: it says UTF-8 here). */
    int code = 0;
    char utf8[sizeof webkit_document];
    const char *declared = strstr(webkit_document, "Shift_JIS");
    snprintf(utf8, sizeof utf8, "%.*sUTF-8%s", (int)(declared - webkit_document), webkit_document, declared + 9);
    xmlDocPtr doc = memory_document(utf8, &code);
    check(doc != NULL && code == 0);
    check(same(dumped(doc), expected));
    xmlFreeDoc(doc);
    /* Not well formed: mismatched tags, a stray "&", a bad character. */
    static const char *const broken[] = {"<a><b></a>", "<a>&</a>", "<a>\x01</a>", "<a x='1' x='2'/>", "<a/><b/>", ""};
    for (size_t i = 0; i < sizeof broken / sizeof broken[0]; i++) {
        check(refused(webkit_push(broken[i], 3, &code), &code, 0));
        check(refused(memory_document(broken[i], &code), &code, 0));
    }
    /* With WebKit's own callbacks, as it builds its DOM: the same
     * document in pieces, the events it would get. */
    static const char expected_events[] =
        "<!DOCTYPE svg><svg version='1.1'><!-- a comment --><?pi data?><text x:href='#a' y='2'>Caf\xC3\xA9 & \xE6\x97\xA5\xE6\x9C\xAC "
        "\xF0\x9F\x98\x80 \xF0\x90\x8D\x88 <</text><![CDATA[ <raw> & ]]><g></g></svg>";
    for (size_t i = 0; i < sizeof pieces / sizeof pieces[0]; i++) {
        struct record record = {0};
        check(webkit_push_record(webkit_document, pieces[i], &record, &code) && code == 0 && !record.overflow);
        check(same(record.text ? record.text : "", expected_events));
        record_free(&record);
    }
}

/* ---- 3b. fragments as WebKit parses them ---- */

/* FRAGMENT through webkit_fragment: WebKit's answer OK, the first error
 * CODE, and the callbacks EVENTS (NULL: not compared). */
static int fragment_is(const char *fragment, int xhtml, int ok, int code, const char *events) {
    struct record record = {0};
    record.xhtml = xhtml;
    int got_code = 0;
    int got = webkit_fragment(fragment, strlen(fragment), &record, &got_code);
    const char *text = record.text ? record.text : "";
    int same_events = !events || strcmp(text, events) == 0;
    if (got != ok || got_code != code || !same_events || record.overflow)
        printf("libxml2-test: fragment \"%.60s\": %d, code %d, \"%.200s\"\n", fragment, got, got_code, text);
    int overflow = record.overflow;
    record_free(&record);
    return got == ok && got_code == code && same_events && !overflow;
}

static void fragments(void) {
    /* Several roots, text, references and characters. */
    check(fragment_is("<p class='a'>one</p><p>two &amp; &#x1F600;</p> tail", 0, 1, 0,
                      "<p class='a'>one</p><p>two & \xF0\x9F\x98\x80</p> tail"));
    check(fragment_is("<svg:g xmlns:svg='http://www.w3.org/2000/svg'><svg:rect/></svg:g><!--c--><?p q?><![CDATA[<x>]]>", 0, 1,
                      0, "<svg:g><svg:rect></svg:rect></svg:g><!--c--><?p q?><![CDATA[<x>]]>"));
    check(fragment_is("", 0, 1, 0, ""));
    /* An entity no document declares (no DTD in a fragment); and
     * entities getEntity makes up (xhtml_entity), the record's xhtml flag
     * set by hand: libxml2's handling of an entity a callback hands it,
     * its content parsed, character references and all. (WebKit's own
     * fragment parser never sets its XHTML flag; its XHTML entity path is
     * on the WebKit integration test list.) */
    check(fragment_is("<p>&nbsp;</p>", 0, 0, XML_ERR_UNDECLARED_ENTITY, NULL));
    check(fragment_is("<p>&nbsp;&copy;&AMP;&LT;&nvlt;&AMP;&LT;x</p>", 1, 1, 0,
                      "<p>\xC2\xA0\xC2\xA9&<<\xE2\x83\x92&<x</p>"));
    check(fragment_is("<p>&LT;&AMP;</p>", 1, 1, 0, "<p><&</p>"));
    check(fragment_is("<p>&unknown;</p>", 1, 0, XML_ERR_UNDECLARED_ENTITY, NULL));
    memset(xhtml_result, 0, sizeof xhtml_result);
    /* Not well formed. */
    check(fragment_is("<a><b></a>", 0, 0, XML_ERR_TAG_NAME_MISMATCH, NULL));
    check(fragment_is("<a>", 0, 0, XML_ERR_TAG_NOT_FINISHED, NULL));
    check(fragment_is("</a>", 0, 0, XML_ERR_NOT_WELL_BALANCED, NULL));
    check(fragment_is("<a x='1' x='2'/>", 0, 0, XML_ERR_ATTRIBUTE_REDEFINED, NULL));
    check(fragment_is("<a>\x01</a>", 0, 0, XML_ERR_INVALID_CHAR, NULL));
    /* A declaration is not content: neither the XML declaration nor a
     * document type. */
    check(fragment_is("<?xml version='1.0'?><a/>", 0, 0, XML_ERR_RESERVED_XML_NAME, NULL));
    check(fragment_is("<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;</a>", 0, 0, XML_ERR_NAME_REQUIRED, NULL));
    /* Nesting: 2048 deep with XML_PARSE_HUGE, not 3000. */
    char *open = repeat("", "<a>", 3000, ""), *close = repeat("", "</a>", 3000, "");
    check(open != NULL && close != NULL);
    if (open && close) {
        struct record record = {0};
        int code;
        size_t open_length = strlen(open), close_length = strlen(close);
        char *deep = malloc(open_length + close_length + 1);
        check(deep != NULL);
        if (deep) {
            /* 2000 deep: the first 2000 openings, the last 2000 closings. */
            memcpy(deep, open, 2000 * 3);
            memcpy(deep + 2000 * 3, close, 2000 * 4);
            deep[2000 * 7] = 0;
            int ok = webkit_fragment(deep, strlen(deep), &record, &code);
            if (ok != 1 || code != 0 || record.overflow || record.length != 2000 * 7)
                printf("libxml2-test: fragment 2000 deep: %d, code %d, %zu bytes of callbacks\n", ok, code, record.length);
            check(ok == 1 && code == 0 && !record.overflow && record.length == 2000 * 7);
            record_free(&record);
            memcpy(deep, open, open_length);
            memcpy(deep + open_length, close, close_length + 1);
            check(webkit_fragment(deep, strlen(deep), &record, &code) == 0 && code == XML_ERR_RESOURCE_LIMIT);
            record_free(&record);
            free(deep);
        }
    }
    free(open);
    free(close);
}

/* ---- 4. entity attacks under WebKit's options ---- */

static void entities(void) {
    static const char laughs[] = "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n"
                                 "<!ENTITY lol \"lol\">\n"
                                 "<!ENTITY lol1 \"&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;\">\n"
                                 "<!ENTITY lol2 \"&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;\">\n"
                                 "<!ENTITY lol3 \"&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;\">\n"
                                 "<!ENTITY lol4 \"&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;\">\n"
                                 "<!ENTITY lol5 \"&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;\">\n"
                                 "<!ENTITY lol6 \"&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;&lol5;\">\n"
                                 "<!ENTITY lol7 \"&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;&lol6;\">\n"
                                 "<!ENTITY lol8 \"&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;&lol7;\">\n"
                                 "<!ENTITY lol9 \"&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;&lol8;\">\n"
                                 "]>\n<lolz>&lol9;</lolz>\n";
    int code = 0;
    check(refused(webkit_push(laughs, 4096, &code), &code, XML_ERR_RESOURCE_LIMIT));
    check(refused(memory_document(laughs, &code), &code, XML_ERR_RESOURCE_LIMIT));
    /* Quadratic blowup: one 64 KiB entity, referred to 20 000 times. */
    char *big = repeat("<!DOCTYPE a [<!ENTITY e \"", "x", 65536, "\">]><a>");
    char *body = big ? repeat(big, "&e;", 20000, "</a>") : NULL;
    check(body != NULL);
    if (body) {
        check(refused(webkit_push(body, 65536, &code), &code, XML_ERR_RESOURCE_LIMIT));
        check(refused(memory_document(body, &code), &code, XML_ERR_RESOURCE_LIMIT));
    }
    free(big);
    free(body);
    /* Loops, direct and through parameter entities. */
    static const char loop[] = "<!DOCTYPE a [<!ENTITY a \"&b;\"><!ENTITY b \"&a;\">]><a>&a;</a>";
    check(refused(webkit_push(loop, 7, &code), &code, XML_ERR_ENTITY_LOOP));
    check(refused(memory_document(loop, &code), &code, XML_ERR_ENTITY_LOOP));
    static const char parameter_loop[] = "<!DOCTYPE a [<!ENTITY % p \"&#37;p;\"> %p;]><a/>";
    xmlDocPtr loop_doc = webkit_push(parameter_loop, 7, &code);
    check(loop_doc == NULL && code == XML_ERR_ENTITY_LOOP);
    xmlFreeDoc(loop_doc);
    check(refused(memory_document(parameter_loop, &code), &code, XML_ERR_ENTITY_LOOP));
    /* Nesting: 2048 deep is the limit with XML_PARSE_HUGE. */
    for (int depth = 2000; depth <= 3000; depth += 1000) {
        char *open = repeat("", "<a>", depth, ""), *close = repeat("", "</a>", depth, "");
        char *deep = open && close ? malloc(strlen(open) + strlen(close) + 1) : NULL;
        check(deep != NULL);
        if (deep) {
            sprintf(deep, "%s%s", open, close);
            xmlDocPtr doc = memory_document(deep, &code);
            check(depth == 2000 ? doc != NULL && code == 0 : doc == NULL && code == XML_ERR_RESOURCE_LIMIT);
            xmlFreeDoc(doc);
            doc = webkit_push(deep, 1000, &code);
            check(depth == 2000 ? doc != NULL && code == 0 : doc == NULL && code == XML_ERR_RESOURCE_LIMIT);
            xmlFreeDoc(doc);
        }
        free(open);
        free(close);
        free(deep);
    }
    /* Ordinary entities, a thousand references, still expand. */
    char *many = repeat("<!DOCTYPE a [<!ENTITY e \"word \">]><a>", "&e;", 1000, "</a>");
    check(many != NULL);
    if (!many)
        return;
    xmlDocPtr doc = webkit_push(many, 333, &code);
    check(doc != NULL && code == 0);
    xmlChar *content = doc ? xmlNodeGetContent(xmlDocGetRootElement(doc)) : NULL;
    check(content && xmlStrlen(content) == 5000 && strncmp((const char *)content, "word word ", 10) == 0);
    xmlFree(content);
    xmlFreeDoc(doc);
    free(many);
}

/* ---- 5. external loads ---- */

static int loader_calls;

static xmlParserInputPtr refusing_loader(const char *url, const char *id, xmlParserCtxtPtr ctxt) {
    (void)url;
    (void)id;
    (void)ctxt;
    loader_calls++;
    return NULL;
}

/* Input callbacks, as WebKit registers its own (xmlRegisterInputCallbacks):
 * "taaj:" names, served from memory. */
struct memory_input {
    const char *data;
    size_t left;
};
static int input_opens;

static int taaj_match(const char *name) {
    return name && strncmp(name, "taaj:", 5) == 0;
}

static void *taaj_open(const char *name) {
    struct memory_input *input = malloc(sizeof *input);
    if (!input)
        return NULL;
    input_opens++;
    /* An entity, and one in ISO-8859-2 (WebKit hands an external
     * entity's bytes over as they came: libxml2 decodes them, and has no
     * ISO-8859-2). */
    input->data = strcmp(name, "taaj:entity") == 0    ? "from TheTaaJ's loader"
                  : strcmp(name, "taaj:latin2") == 0 ? "<?xml encoding='ISO-8859-2'?>\xA1\xB3"
                                                      : "";
    input->left = strlen(input->data);
    return input;
}

static int taaj_read(void *context, char *buffer, int length) {
    struct memory_input *input = context;
    size_t n = input->left < (size_t)length ? input->left : (size_t)length;
    memcpy(buffer, input->data, n);
    input->data += n;
    input->left -= n;
    return (int)n;
}

static int taaj_close(void *context) {
    free(context);
    return 0;
}

static void external(void) {
    FILE *file = fopen("external.ent", "w");
    check(file != NULL);
    if (file) {
        fputs("read from the disk", file);
        fclose(file);
    }
    static const char local[] = "<!DOCTYPE a [<!ENTITY e SYSTEM \"external.ent\">]><a>&e;</a>";
    int code = 0;
    /* libxml2's own loader reads the file: WebKit must stand in front. */
    xmlDocPtr doc = webkit_push(local, 16, &code);
    check(doc != NULL);
    xmlChar *content = doc ? xmlNodeGetContent(xmlDocGetRootElement(doc)) : NULL;
    check(content && strcmp((const char *)content, "read from the disk") == 0);
    xmlFree(content);
    xmlFreeDoc(doc);
    /* WebKit's way: its entity loader first, which refuses - a general
     * entity, and a parameter entity in the internal subset. */
    xmlExternalEntityLoader previous = xmlGetExternalEntityLoader();
    xmlSetExternalEntityLoader(refusing_loader);
    loader_calls = 0;
    doc = webkit_push(local, 16, &code);
    content = doc ? xmlNodeGetContent(xmlDocGetRootElement(doc)) : NULL;
    check(loader_calls == 1 && (!content || !strstr((const char *)content, "disk")));
    xmlFree(content);
    xmlFreeDoc(doc);
    loader_calls = 0;
    doc = webkit_push("<!DOCTYPE a [<!ENTITY % p SYSTEM \"external.ent\"> %p;]><a>x</a>", 16, &code);
    check(loader_calls == 1 && doc && content_is(doc, "x") && code == 0);
    xmlFreeDoc(doc);
    xmlSetExternalEntityLoader(previous);
    /* Input callbacks, as WebKit's: its names are served by them; an
     * entity's own encoding is libxml2's to decode, and ISO-8859-2 is
     * refused. */
    check(xmlRegisterInputCallbacks(taaj_match, taaj_open, taaj_read, taaj_close) >= 0);
    input_opens = 0;
    doc = webkit_push("<!DOCTYPE a [<!ENTITY e SYSTEM \"taaj:entity\">]><a>&e;</a>", 16, &code);
    content = doc ? xmlNodeGetContent(xmlDocGetRootElement(doc)) : NULL;
    check(input_opens == 1 && content && strcmp((const char *)content, "from TheTaaJ's loader") == 0);
    xmlFree(content);
    xmlFreeDoc(doc);
    doc = webkit_push("<!DOCTYPE a [<!ENTITY e SYSTEM \"taaj:latin2\">]><a>&e;</a>", 16, &code);
    check(input_opens == 2 && doc == NULL && code == XML_ERR_UNSUPPORTED_ENCODING);
    xmlFreeDoc(doc);
    xmlPopInputCallbacks();
    remove("external.ent");
}

/* ---- 6. output callbacks ---- */

/* Output callbacks, as WebKit registers its own (its write callback
 * takes nothing; this one keeps what it is given): "taaj:" names. */
static char saved[256];
static size_t saved_length;
static int output_opens, output_closes, fail_writes;

static void *taaj_output_open(const char *name) {
    if (strcmp(name, "taaj:saved") != 0)
        return NULL;
    output_opens++;
    saved_length = 0;
    return saved;
}

static int taaj_write(void *context, const char *buffer, int length) {
    if (fail_writes || context != saved || length < 0 || (size_t)length > sizeof saved - 1 - saved_length)
        return -1;
    memcpy(saved + saved_length, buffer, (size_t)length);
    saved_length += (size_t)length;
    saved[saved_length] = 0;
    return length;
}

static int taaj_output_close(void *context) {
    if (context == saved)
        output_closes++;
    return 0;
}

static void output(void) {
    int code;
    xmlDocPtr doc = webkit_push("<a b='1'>caf\xC3\xA9 &amp; &#x1F600;</a>", 64, &code);
    check(doc != NULL && code == 0);
    if (!doc)
        return;
    check(xmlRegisterOutputCallbacks(taaj_match, taaj_output_open, taaj_write, taaj_output_close) >= 0);
    output_opens = output_closes = 0;
    int written = xmlSaveFormatFileEnc("taaj:saved", doc, "UTF-8", 0);
    static const char expected[] = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                                   "<a b=\"1\">caf\xC3\xA9 &amp; \xF0\x9F\x98\x80</a>\n";
    check(written == (int)strlen(expected) && output_opens == 1 && output_closes == 1);
    check(same(saved, expected));
    /* A write callback that fails: the save fails, and the output is
     * still closed. */
    fail_writes = 1;
    check(xmlSaveFormatFileEnc("taaj:saved", doc, "UTF-8", 0) < 0 && output_opens == 2 && output_closes == 2);
    fail_writes = 0;
    xmlPopOutputCallbacks();
    xmlFreeDoc(doc);
}

/* ---- 8. encodings ---- */

static xmlDocPtr bytes_parse(const char *bytes, int length, int *code) {
    xmlParserCtxtPtr ctxt = xmlNewParserCtxt();
    *code = 0;
    if (!ctxt)
        return NULL;
    xmlCtxtSetErrorHandler(ctxt, first_error, code);
    xmlDocPtr doc = xmlCtxtReadMemory(ctxt, bytes, length, "bytes.xml", NULL, XML_PARSE_NOENT | XML_PARSE_HUGE);
    xmlFreeParserCtxt(ctxt);
    return doc;
}

static void encodings(void) {
    int code;
    static const char latin1[] = "<?xml version='1.0' encoding='ISO-8859-1'?><a>caf\xE9 \xFF</a>";
    xmlDocPtr doc = bytes_parse(latin1, (int)strlen(latin1), &code);
    check(doc && code == 0 && content_is(doc, "caf\xC3\xA9 \xC3\xBF"));
    xmlFreeDoc(doc);
    static const char utf16be[] = "\xFE\xFF\0<\0a\0>\x65\xE5\0<\0/\0a\0>";
    doc = bytes_parse(utf16be, (int)sizeof utf16be - 1, &code);
    check(doc && code == 0 && content_is(doc, "\xE6\x97\xA5"));
    xmlFreeDoc(doc);
    static const char utf16le_bom[] = "\xFF\xFE<\0a\0>\0\x3D\xD8\x00\xDE<\0/\0a\0>\0";
    doc = bytes_parse(utf16le_bom, (int)sizeof utf16le_bom - 1, &code);
    check(doc && code == 0 && content_is(doc, "\xF0\x9F\x98\x80"));
    xmlFreeDoc(doc);
    /* windows-1252 is built in too (libxml2 2.14 on). */
    static const char cp1252[] = "<?xml version='1.0' encoding='windows-1252'?><a>\x80\x93</a>";
    doc = bytes_parse(cp1252, (int)strlen(cp1252), &code);
    check(doc && code == 0 && content_is(doc, "\xE2\x82\xAC\xE2\x80\x9C"));
    xmlFreeDoc(doc);
    /* Not built in: refused, not guessed. */
    static const char *const refused[] = {"<?xml version='1.0' encoding='ISO-8859-2'?><a>\xA1\xB3</a>",
                                          "<?xml version='1.0' encoding='Shift_JIS'?><a>\x93\xfa</a>",
                                          "<?xml version='1.0' encoding='EUC-KR'?><a/>",
                                          "<?xml version='1.0' encoding='no-such-encoding'?><a/>"};
    for (size_t i = 0; i < sizeof refused / sizeof refused[0]; i++) {
        doc = bytes_parse(refused[i], (int)strlen(refused[i]), &code);
        if (doc || code != XML_ERR_UNSUPPORTED_ENCODING)
            printf("libxml2-test: %s: %s, code %d\n", refused[i], doc ? "parsed" : "refused", code);
        check(doc == NULL && code == XML_ERR_UNSUPPORTED_ENCODING);
        xmlFreeDoc(doc);
    }
    /* Malformed UTF-8 is an error, not replaced. */
    doc = bytes_parse("<a>\xC3\x28</a>", 9, &code);
    check(doc == NULL && code == XML_ERR_INVALID_ENCODING);
    xmlFreeDoc(doc);
}

/* UTF-16 units as UTF-8 the way WebKit's String::utf8 makes them
 * (lenient: a lone surrogate becomes U+FFFD), into OUT (SIZE bytes, at
 * least 3 per unit and one more); gives the length. */
static size_t webkit_utf8(const uint16_t *units, size_t count, char *out) {
    size_t n = 0;
    for (size_t i = 0; i < count; i++) {
        uint32_t c = units[i];
        if (c >= 0xD800 && c < 0xDC00 && i + 1 < count && units[i + 1] >= 0xDC00 && units[i + 1] < 0xE000)
            c = 0x10000 + ((c - 0xD800) << 10) + (units[++i] - 0xDC00);
        else if (c >= 0xD800 && c < 0xE000)
            c = 0xFFFD;
        if (c < 0x80) {
            out[n++] = (char)c;
        } else if (c < 0x800) {
            out[n++] = (char)(0xC0 | c >> 6);
            out[n++] = (char)(0x80 | (c & 0x3F));
        } else if (c < 0x10000) {
            out[n++] = (char)(0xE0 | c >> 12);
            out[n++] = (char)(0x80 | (c >> 6 & 0x3F));
            out[n++] = (char)(0x80 | (c & 0x3F));
        } else {
            out[n++] = (char)(0xF0 | c >> 18);
            out[n++] = (char)(0x80 | (c >> 12 & 0x3F));
            out[n++] = (char)(0x80 | (c >> 6 & 0x3F));
            out[n++] = (char)(0x80 | (c & 0x3F));
        }
    }
    out[n] = 0;
    return n;
}

/* Malformed UTF-16, as a page's script can hand WebKit a string with
 * lone surrogates (DOMParser.parseFromString): pushed as WebKit pushes
 * it (the units as they are, in pieces); in a fragment WebKit first
 * makes UTF-8 of it, each lone surrogate a U+FFFD. And an odd byte at
 * the end, which WebKit never sends, for the decoder's sake. */
static void malformed_utf16(void) {
    static const uint16_t cases[][8] = {
        {'<', 'a', '>', 0xD800, '<', '/', 'a', '>'},    /* a lone high surrogate */
        {'<', 'a', '>', 0xDC00, '<', '/', 'a', '>'},    /* a lone low one */
        {'<', 'a', '>', 0xDE00, 0xD83D, '<', '/', 'a'}, /* swapped (and the end cut) */
        {'<', 'a', '/', '>', ' ', ' ', ' ', 0xD83D},    /* a high surrogate last */
        {'<', 'a', ' ', 'b', '=', '"', 0xDBFF, '"'},    /* in an attribute */
    };
    static const int lengths[] = {8, 8, 8, 8, 8};
    int codes[5][3];
    for (int c = 0; c < 5; c++) {
        char bytes[17];
        for (int i = 0; i < lengths[c]; i++) {
            bytes[2 * i] = (char)(cases[c][i] & 0xFF);
            bytes[2 * i + 1] = (char)(cases[c][i] >> 8);
        }
        int code;
        for (int chunk = 1; chunk <= 3; chunk += 2) {
            xmlDocPtr doc = webkit_push_bytes(bytes, 2 * lengths[c], chunk, &code);
            check(doc == NULL);
            xmlFreeDoc(doc);
            codes[c][chunk / 2] = code;
        }
        char utf8[8 * 3 + 1];
        struct record record = {0};
        size_t n = webkit_utf8(cases[c], (size_t)lengths[c], utf8);
        int ok = webkit_fragment(utf8, n, &record, &code);
        codes[c][2] = ok == 1 ? -code - 1 : code; /* -1: WebKit's answer yes, no error */
        record_free(&record);
    }
    printf("libxml2-test: malformed UTF-16, pushed in pieces of 1 and 3 bytes, then as a fragment:");
    for (int c = 0; c < 5; c++)
        printf(" %d/%d/%d", codes[c][0], codes[c][1], codes[c][2]);
    printf("\n");
    /* The same error whatever the pieces. */
    for (int c = 0; c < 5; c++)
        check(codes[c][0] == codes[c][1] && codes[c][0] != 0);
    for (int c = 0; c < 5; c++)
        check(codes[c][0] == XML_ERR_INVALID_ENCODING);
    /* As fragments, with U+FFFD in their places: the first, second and
     * fourth are well formed; the swapped pair's text lacks its '>', the
     * attribute's element its end. */
    check(codes[0][2] == -1 && codes[1][2] == -1 && codes[2][2] == XML_ERR_GT_REQUIRED && codes[3][2] == -1 &&
          codes[4][2] == XML_ERR_SPACE_REQUIRED);
    /* A lone surrogate made U+FFFD by WebKit parses in a fragment. */
    static const uint16_t lone[] = {'<', 'p', '>', 0xD800, 'x', '<', '/', 'p', '>'};
    char utf8[9 * 3 + 1];
    struct record record = {0};
    int code;
    size_t n = webkit_utf8(lone, 9, utf8);
    check(webkit_fragment(utf8, n, &record, &code) == 1 && code == 0 && record.text &&
          strcmp(record.text, "<p>\xEF\xBF\xBDx</p>") == 0);
    record_free(&record);
    /* An odd byte at the end. */
    static const char odd[] = "<\0a\0/\0>\0<";
    xmlDocPtr doc = webkit_push_bytes(odd, 9, 4, &code);
    check(doc == NULL && code != 0);
    xmlFreeDoc(doc);
}

/* ---- 9. hostile input ---- */

static uint64_t rng_state = 0x9e3779b97f4a7c15ull;
static uint32_t rng(void) {
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return (uint32_t)(rng_state >> 16);
}

static void hostile(void) {
    static const char *const seeds[] = {webkit_document,
                                        "<!DOCTYPE a [<!ENTITY e \"&#60;b>x&#60;/b>\"><!ENTITY f \"&e;&e;\">"
                                        "<!ATTLIST a z CDATA 'q'>]><a y='&f;'>&f;<![CDATA[c]]><?p?></a>",
                                        "<r xmlns='u' xmlns:p='v'><p:x p:a='1'/><y a='&#x1F600;'/>text&#10;</r>"};
    int well = 0, refused = 0, fragment_well = 0, fragment_refused = 0;
    for (size_t s = 0; s < sizeof seeds / sizeof seeds[0]; s++) {
        size_t n = strlen(seeds[s]);
        char *copy = malloc(n + 1);
        check(copy != NULL);
        if (!copy)
            continue;
        for (int round = 0; round < 400; round++) {
            memcpy(copy, seeds[s], n + 1);
            int changes = 1 + (int)(rng() % 6);
            for (int k = 0; k < changes; k++) {
                char c = (char)(rng() % 3 ? "<>&;#'\"[]!%x0 \xC3\xA9"[rng() % 17] : (char)rng());
                copy[rng() % n] = c ? c : ' ';
            }
            int code;
            xmlDocPtr doc = webkit_push(copy, 1 + (int)(rng() % 40), &code);
            if (doc) {
                well++;
                xmlFreeDoc(doc);
            } else {
                refused++;
            }
            /* As a fragment: after the document type (which content
             * cannot hold) if there is one, and its whole text. */
            const char *body = strstr(copy, "]>");
            body = body ? body + 2 : copy;
            for (int whole = 0; whole < 2; whole++) {
                struct record record = {0};
                const char *text = whole ? copy : body;
                int ok = webkit_fragment(text, strlen(text), &record, &code);
                if (ok == 1)
                    fragment_well++;
                else if (ok == 0)
                    fragment_refused++;
                record_free(&record);
            }
        }
        free(copy);
    }
    printf("libxml2-test: changed documents: %d well formed, %d refused; as fragments %d well formed, %d refused\n", well,
           refused, fragment_well, fragment_refused);
    check(well + refused == 1200 && fragment_well + fragment_refused == 2400);
    check(well == 70 && refused == 1130);
    check(fragment_well == 45 && fragment_refused == 2355);
}

/* ---- 10. threads ---- */

struct work {
    int ok;
    const char *broken; /* this thread's broken document */
    int last; /* the last error it gives, alone */
};

/* Four broken documents, each ending on its own last error. */
static const char *const thread_broken[4] = {"<a><b></a>", "<a>\x01</a>", "<a x='1' x='2'/>", "<a/><b/>"};

/* The code of the per-thread last error after pushing TEXT, or -1. */
static int last_error_after(const char *text) {
    int code;
    xmlResetLastError();
    xmlDocPtr doc = webkit_push(text, 3, &code);
    xmlFreeDoc(doc);
    const xmlError *last = xmlGetLastError();
    return doc == NULL && last ? last->code : -1;
}

/* The text element's content in webkit_document. */
static const char webkit_text[] = "Caf\xC3\xA9 & \xE6\x97\xA5\xE6\x9C\xAC \xF0\x9F\x98\x80 \xF0\x90\x8D\x88 <";

static void *worker(void *argument) {
    struct work *work = argument;
    work->ok = 1;
    for (int round = 0; round < 100; round++) {
        int code;
        xmlDocPtr doc = webkit_push(webkit_document, 5 + round % 50, &code);
        if (!doc) {
            work->ok = 0;
            continue;
        }
        xmlNodePtr text = xmlDocGetRootElement(doc)->children;
        while (text && !(text->type == XML_ELEMENT_NODE && xmlStrEqual(text->name, (const xmlChar *)"text")))
            text = text->next;
        xmlChar *content = text ? xmlNodeGetContent(text) : NULL;
        if (!content || strcmp((const char *)content, webkit_text) != 0)
            work->ok = 0;
        xmlFree(content);
        xmlFreeDoc(doc);
        /* libxml2's last error is per thread: this thread's broken
         * document leaves its own, whatever the others parse. */
        if (last_error_after(work->broken) != work->last)
            work->ok = 0;
    }
    xmlResetLastError();
    return NULL;
}

static void threads(void) {
    pthread_t thread[4];
    struct work work[4];
    int started[4], count = 0, ok = 1;
    /* Each broken document's last error, from this thread alone: four
     * different codes, so one thread's error seen in another shows. */
    for (int i = 0; i < 4; i++) {
        work[i].broken = thread_broken[i];
        work[i].last = last_error_after(thread_broken[i]);
        check(work[i].last > 0);
        for (int j = 0; j < i; j++)
            check(work[i].last != work[j].last);
    }
    int mine = last_error_after("<a>&</a>"); /* this thread's own, kept through the others' */
    check(mine > 0);
    for (int i = 0; i < 4; i++)
        check(mine != work[i].last);
    for (int i = 0; i < 4; i++) {
        started[i] = pthread_create(&thread[i], NULL, worker, &work[i]) == 0;
        count += started[i];
    }
    check(count == 4);
    for (int i = 0; i < 4; i++) {
        if (!started[i])
            continue;
        pthread_join(thread[i], NULL);
        ok &= work[i].ok;
    }
    check(ok);
    const xmlError *last = xmlGetLastError();
    check(last && last->code == mine);
}

/* Each section, with libxml2's allocator (runtest's xmlMemSetup) counting
 * its blocks: none may be left after it. */
static void section(const char *name, void (*run)(void)) {
    xmlResetLastError(); /* the last error's copy is a block too */
    int before = xmlMemBlocks();
    run();
    xmlResetLastError();
    int after = xmlMemBlocks();
    if (after != before)
        printf("libxml2-test: %s left %d blocks\n", name, after - before);
    check(after == before);
}

int main(void) {
    port_start();
    library();
    upstream(); /* first: it sets up libxml2's counting allocator */
    xmlSetStructuredErrorFunc(NULL, quiet);
    section("WebKit's parsing", webkit_parsing);
    section("fragments", fragments);
    section("entities", entities);
    section("external loads", external);
    section("output callbacks", output);
    section("encodings", encodings);
    section("malformed UTF-16", malformed_utf16);
    section("hostile input", hostile);
    section("threads", threads);
    xmlCleanupParser();
    return port_done();
}
