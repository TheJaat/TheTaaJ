/* notes_name.h - the file name notes suggests for a note (TheTaaJ
   k275-chooser-1): included by notes.c, and by notes_name_test.c, which
   checks it on the host (make libc-test).

   The name must be one the file chooser takes (gui::chooser::plain_name:
   1 to 64 bytes of UTF-8, no '/', no control character - Rust's
   char::is_control, C0, DEL and C1 alike - not "." or "..", not
   "*.saving"), or the save is refused before it is asked. */

#ifndef NOTES_NAME_H
#define NOTES_NAME_H

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

/* The character at `p` (UTF-8): its code point, its bytes in *length; -1
   with *length 1 for a byte that does not start a well-formed one
   (a stray continuation byte, an overlong form, a surrogate, past
   U+10FFFF, cut short - a NUL is never a continuation, so the string's
   end is never read past). */
static int32_t notes_name_decode(const unsigned char *p, size_t *length) {
    *length = 1;
    if (p[0] < 0x80)
        return p[0];
    size_t n;
    uint32_t c, least;
    if ((p[0] & 0xE0) == 0xC0) {
        n = 2, c = p[0] & 0x1F, least = 0x80;
    } else if ((p[0] & 0xF0) == 0xE0) {
        n = 3, c = p[0] & 0x0F, least = 0x800;
    } else if ((p[0] & 0xF8) == 0xF0) {
        n = 4, c = p[0] & 0x07, least = 0x10000;
    } else {
        return -1;
    }
    for (size_t i = 1; i < n; i++) {
        if ((p[i] & 0xC0) != 0x80)
            return -1;
        c = c << 6 | (p[i] & 0x3F);
    }
    if (c < least || c > 0x10FFFF || (c >= 0xD800 && c <= 0xDFFF))
        return -1;
    *length = n;
    return (int32_t)c;
}

/* Whether code point `c` (-1: not UTF-8) may not be in a name: a '/', a
   control character (C0, DEL, C1: what plain_name refuses), and - not
   refused by plain_name, but they turn the name shown around, so that
   "txt.exe" can show as "exe.txt" - the bidirectional controls: ALM,
   LRM, RLM, the embeddings and overrides U+202A-202E and the isolates
   U+2066-2069. */
static int notes_name_refused(int32_t c) {
    return c < 0x20 || c == '/' || (c >= 0x7F && c <= 0x9F) || c == 0x061C || c == 0x200E || c == 0x200F ||
           (c >= 0x202A && c <= 0x202E) || (c >= 0x2066 && c <= 0x2069);
}

/* The note's title as a file's name, into `out` (`size` bytes, at least
   9): each character a name may not hold (`notes_name_refused`), and each
   byte that is not UTF-8, as one '-'; cut at a character's edge to leave
   room for ".txt" within 64 bytes; dots at the end taken off ("." and
   ".." are not names); "note.txt" for a title with nothing left. */
static void file_name(const char *title, char *out, size_t size) {
    if (size < sizeof "note.txt") {
        if (size > 0)
            out[0] = 0;
        return;
    }
    size_t at = 0, limit = 64 - 4 < size - 5 ? 64 - 4 : size - 5;
    const unsigned char *p = (const unsigned char *)title;
    while (*p) {
        size_t length;
        int32_t c = notes_name_decode(p, &length);
        if (notes_name_refused(c)) {
            if (at + 1 > limit)
                break;
            out[at++] = '-';
        } else {
            if (at + length > limit)
                break;
            for (size_t i = 0; i < length; i++)
                out[at++] = (char)p[i];
        }
        p += length;
    }
    while (at > 0 && out[at - 1] == '.')
        at--;
    if (at == 0)
        snprintf(out, size, "note.txt");
    else
        snprintf(out + at, size - at, ".txt");
}

#endif
