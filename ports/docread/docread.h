/* docread.h - OpenDocument text (.odt) and Word (.docx) documents read
 * as plain text or Markdown (ports/docread, K236's office part,
 * office-docread-1). A library of one C file on expat (ports/expat) and
 * minizip (ports/minizip), and the program docread over it.
 *
 * What is read: headings, paragraphs, bold and italic, bulleted and
 * numbered lists (nested), tables (as rows of text), line breaks and
 * footnotes; an image becomes "[image]"; everything else is skipped or
 * read for its text only. Only the entries a format needs are opened
 * (content.xml and styles.xml; word/document.xml, word/styles.xml,
 * word/numbering.xml and word/footnotes.xml), and every size is bounded
 * (struct docread_limits): a document past a limit is refused, never cut
 * short in silence. */
#ifndef DOCREAD_H
#define DOCREAD_H

#include <stddef.h>

enum docread_format {
    DOCREAD_TEXT = 0,
    DOCREAD_MARKDOWN = 1,
};

/* Every bound docread keeps; docread_default_limits fills it. A 0 is a
 * limit of 0, not "no limit". */
struct docread_limits {
    size_t archive;      /* bytes of the file itself */
    size_t total;        /* uncompressed bytes read, all entries together */
    size_t entry;        /* uncompressed bytes of one entry */
    size_t ratio;        /* uncompressed : compressed of one entry ... */
    size_t ratio_grace;  /* ... once past this many uncompressed bytes */
    size_t entries;      /* entries in the archive's directory */
    size_t depth;        /* nesting of XML elements */
    size_t attributes;   /* attributes of one element */
    size_t attribute;    /* bytes of one attribute's value */
    size_t output;       /* bytes of the text made, and of each buffer
                            on the way to it */
};

enum docread_status {
    DOCREAD_OK = 0,
    DOCREAD_E_IO,     /* the file could not be read */
    DOCREAD_E_ZIP,    /* not a zip, a damaged one, a bad CRC, a bad name */
    DOCREAD_E_FORMAT, /* a zip, but neither .odt nor .docx */
    DOCREAD_E_XML,    /* an entry is not well-formed XML (or uses an
                         external entity, or expat's billion-laughs
                         protection stopped it) */
    DOCREAD_E_LIMIT,  /* past one of struct docread_limits */
    DOCREAD_E_NOMEM,
};

void docread_default_limits(struct docread_limits *limits);

/* Sets a limit by its name in struct docread_limits ("depth", ...);
 * -1 if there is no such name. */
int docread_set_limit(struct docread_limits *limits, const char *name, size_t value);

/* The document in DATA (SIZE bytes) as text or Markdown: *OUT is a
 * malloc'ed, NUL-terminated string of *OUT_SIZE bytes (the caller frees
 * it). On an error *OUT is NULL and WHY (WHY_SIZE bytes, may be NULL)
 * says what, naming the limit when it is one ("limit depth: ...").
 * LIMITS may be NULL for the defaults. */
int docread_memory(const void *data, size_t size, enum docread_format format,
                   const struct docread_limits *limits, char **out, size_t *out_size,
                   char *why, size_t why_size);

/* The same from a file, read whole (at most limits->archive bytes). */
int docread_file(const char *path, enum docread_format format,
                 const struct docread_limits *limits, char **out, size_t *out_size,
                 char *why, size_t why_size);

#endif
