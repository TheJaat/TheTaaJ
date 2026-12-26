/* expat_config.h - expat 2.11.0's configuration for TheTaaJ and for the
 * host build (ports/expat, office-docread-1), written here in place of
 * its configure script's. Both machines TheTaaJ runs on (x86_64,
 * AArch64) are little-endian. */
#ifndef EXPAT_CONFIG_H
#define EXPAT_CONFIG_H 1

#define BYTEORDER 1234

/* The hash salt's entropy (against hash flooding): arc4random_buf, which
 * TheTaaJ's libc has (stdlib.h, from the kernel's random bytes) and
 * glibc has since 2.36. */
#define HAVE_ARC4RANDOM_BUF 1

/* The bytes of context kept for XML_GetInputContext (the default). */
#define XML_CONTEXT_BYTES 1024

/* Document type declarations are parsed (an internal subset's entities),
 * which is what keeps expat's billion-laughs protection in force for
 * them; docread refuses every DOCTYPE outright (no .odt or .docx has
 * one) and every external entity (its handlers), and parses no parameter
 * entities (XML_PARAM_ENTITY_PARSING_NEVER): the protection is a second
 * guard. */
#define XML_DTD 1
#define XML_GE 1

/* Namespaces: docread matches names by their namespace, not a prefix. */
#define XML_NS 1

#endif
