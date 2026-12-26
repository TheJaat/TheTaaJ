/* docread-fuzz.c - libFuzzer's target for docread (make docread-fuzz).
 * The first byte chooses what the rest is:
 *   'O'  an OpenDocument's content.xml, 'S' its styles.xml (with a small
 *        content.xml), 'D' a Word document's word/document.xml, 'N' its
 *        numbering.xml and 'F' its footnotes.xml (with a small
 *        document.xml): each put in a zip made here (stored, its CRC
 *        right), so the mutations reach the XML handlers rather than
 *        stopping at the zip's checks;
 *   anything else: the whole input is the archive.
 * Each is read as Markdown and as text, under limits small enough that
 * every run is quick (the limits themselves are what the host tests
 * check). A crash, a sanitizer's report, a leak or a timeout fails. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "docread.h"
#include "zlib.h"

static unsigned char *put16(unsigned char *p, unsigned v) {
    p[0] = (unsigned char)v;
    p[1] = (unsigned char)(v >> 8);
    return p + 2;
}

static unsigned char *put32(unsigned char *p, uint32_t v) {
    p = put16(p, v & 0xffff);
    return put16(p, v >> 16);
}

struct member {
    const char *name;
    const uint8_t *data;
    size_t size;
};

/* A stored zip of N (at most 2) members; *SIZE its size. */
static unsigned char *make_zip(const struct member *m, int n, size_t *size) {
    size_t total = 22;
    for (int i = 0; i < n; i++)
        total += 30 + 46 + 2 * strlen(m[i].name) + m[i].size;
    unsigned char *zip = malloc(total), *p = zip;
    if (!zip)
        return NULL;
    uint32_t offsets[2], crcs[2];
    for (int i = 0; i < n; i++) {
        size_t len = strlen(m[i].name);
        offsets[i] = (uint32_t)(p - zip);
        crcs[i] = (uint32_t)crc32(0, m[i].data, (uInt)m[i].size);
        p = put32(p, 0x04034b50);
        p = put16(p, 20), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0);
        p = put32(p, crcs[i]), p = put32(p, (uint32_t)m[i].size), p = put32(p, (uint32_t)m[i].size);
        p = put16(p, (unsigned)len), p = put16(p, 0);
        memcpy(p, m[i].name, len), p += len;
        if (m[i].size)
            memcpy(p, m[i].data, m[i].size);
        p += m[i].size;
    }
    unsigned char *directory = p;
    for (int i = 0; i < n; i++) {
        size_t len = strlen(m[i].name);
        p = put32(p, 0x02014b50);
        p = put16(p, 20), p = put16(p, 20), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0);
        p = put32(p, crcs[i]), p = put32(p, (uint32_t)m[i].size), p = put32(p, (uint32_t)m[i].size);
        p = put16(p, (unsigned)len), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0), p = put16(p, 0);
        p = put32(p, 0), p = put32(p, offsets[i]);
        memcpy(p, m[i].name, len), p += len;
    }
    uint32_t dir_size = (uint32_t)(p - directory), dir_offset = (uint32_t)(directory - zip);
    p = put32(p, 0x06054b50);
    p = put16(p, 0), p = put16(p, 0), p = put16(p, (unsigned)n), p = put16(p, (unsigned)n);
    p = put32(p, dir_size), p = put32(p, dir_offset), p = put16(p, 0);
    *size = (size_t)(p - zip);
    return zip;
}

static const char small_odt[] = "<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" "
                                "xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\"><office:body><office:text>"
                                "<text:p><text:span text:style-name=\"S\">x</text:span></text:p>"
                                "<text:list text:style-name=\"L\"><text:list-item><text:p>y</text:p></text:list-item></text:list>"
                                "</office:text></office:body></office:document-content>";
static const char small_docx[] = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>"
                                 "<w:p><w:pPr><w:pStyle w:val=\"H\"/><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>"
                                 "<w:r><w:rPr><w:rStyle w:val=\"C\"/></w:rPr><w:t>x</w:t><w:footnoteReference w:id=\"1\"/></w:r></w:p>"
                                 "</w:body></w:document>";

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
    struct docread_limits limits;
    docread_default_limits(&limits);
    limits.archive = 1u << 20;
    limits.total = 4u << 20;
    limits.entry = 2u << 20;
    limits.ratio_grace = 256u << 10;
    limits.output = 1u << 20;
    limits.depth = 64;
    unsigned char *made = NULL;
    const uint8_t *doc = data;
    size_t doc_size = size;
    if (size >= 1 && size < (1u << 20) && data[0] && strchr("OSDNF", data[0])) {
        struct member m[2];
        int n = 1;
        const uint8_t *rest = data + 1;
        size_t rest_size = size - 1;
        switch (data[0]) {
        case 'O': m[0] = (struct member){"content.xml", rest, rest_size}; break;
        case 'S':
            m[0] = (struct member){"styles.xml", rest, rest_size};
            m[1] = (struct member){"content.xml", (const uint8_t *)small_odt, sizeof small_odt - 1};
            n = 2;
            break;
        case 'D': m[0] = (struct member){"word/document.xml", rest, rest_size}; break;
        default:
            m[0] = (struct member){data[0] == 'N' ? "word/numbering.xml" : "word/footnotes.xml", rest, rest_size};
            m[1] = (struct member){"word/document.xml", (const uint8_t *)small_docx, sizeof small_docx - 1};
            n = 2;
            break;
        }
        made = make_zip(m, n, &doc_size);
        if (!made)
            return 0;
        doc = made;
    }
    for (int format = DOCREAD_TEXT; format <= DOCREAD_MARKDOWN; format++) {
        char *out = NULL;
        size_t n = 0;
        char why[256];
        if (docread_memory(doc, doc_size, (enum docread_format)format, &limits, &out, &n, why, sizeof why) == DOCREAD_OK) {
            if (!out || out[n] != 0)
                abort();
            free(out);
        } else if (out) {
            abort();
        }
    }
    free(made);
    return 0;
}
