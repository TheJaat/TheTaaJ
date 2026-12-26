/* notes_name_test - notes' suggested file names (notes_name.h,
   k275-chooser-1), on the host: make libc-test. Every name it makes must
   be one gui::chooser::plain_name takes - checked here by the same rule,
   written again in C: 1-64 bytes, UTF-8, no '/', no C0, DEL or C1, not
   "." or "..", not "*.saving". */

#include <stdio.h>
#include <string.h>

#include "notes_name.h"

static int failed;

static void expect(const char *title, const char *wanted) {
    char name[65];
    file_name(title, name, sizeof name);
    if (strcmp(name, wanted) != 0) {
        printf("FAILED: \"%s\" gave \"%s\", not \"%s\"\n", title, name, wanted);
        failed++;
    }
}

/* plain_name's rule. */
static int plain(const char *name) {
    size_t length = strlen(name);
    if (length == 0 || length > 64 || strcmp(name, ".") == 0 || strcmp(name, "..") == 0)
        return 0;
    if (length >= 7 && strcmp(name + length - 7, ".saving") == 0)
        return 0;
    for (const unsigned char *p = (const unsigned char *)name; *p;) {
        size_t n;
        int32_t c = notes_name_decode(p, &n);
        if (c < 0x20 || c == '/' || (c >= 0x7F && c <= 0x9F))
            return 0;
        p += n;
    }
    return 1;
}

int main(void) {
    expect("Welcome", "Welcome.txt");
    expect("", "note.txt");
    expect("...", "note.txt");
    expect("a.", "a.txt");
    expect("a/b", "a-b.txt");
    expect("tab\there", "tab-here.txt");
    expect("del\x7f", "del-.txt");
    /* C1, which plain_name refuses as char::is_control does: U+0085 (NEL)
       and U+009F, each one '-' for its two bytes. */
    expect("next\xc2\x85line", "next-line.txt");
    expect("\xc2\x80\xc2\x9f", "--.txt");
    /* U+00A0, just past C1, is a name's. */
    expect("no\xc2\xa0" "break", "no\xc2\xa0" "break.txt");
    /* The bidirectional controls: the override that would show
       "txt.exe" turned around, the isolates, the marks. */
    expect("evil\xe2\x80\xaetxt.exe", "evil-txt.exe.txt");
    expect("\xe2\x81\xa6x\xe2\x81\xa9", "-x-.txt");
    expect("\xe2\x80\x8e\xe2\x80\x8f\xd8\x9c", "---.txt");
    expect("\xe2\x80\xaa\xe2\x80\xad", "--.txt");
    /* Not UTF-8: each byte one '-' - a stray continuation byte, a cut
       character, an overlong '/', a surrogate. */
    expect("a\x80z", "a-z.txt");
    expect("a\xe2\x82", "a--.txt");
    expect("\xc0\xaf", "--.txt");
    expect("\xed\xa0\x80", "---.txt");
    /* Kept whole: other languages, and 4-byte characters. */
    expect("caf\xc3\xa9 \xf0\x9f\x93\x9d", "caf\xc3\xa9 \xf0\x9f\x93\x9d.txt");
    /* Cut to 60 bytes at a character's edge, then ".txt". */
    char title[200], wanted[80];
    memset(title, 'x', 70);
    title[70] = 0;
    memset(wanted, 'x', 60);
    strcpy(wanted + 60, ".txt");
    expect(title, wanted);
    memset(title, 'x', 59);
    strcpy(title + 59, "\xc3\xa9tail"); /* the 2-byte character would end at 61 */
    memset(wanted, 'x', 59);
    strcpy(wanted + 59, ".txt");
    expect(title, wanted);
    /* A buffer too small is given nothing. */
    char small[8] = "unset";
    file_name("Welcome", small, sizeof small);
    if (small[0] != 0) {
        printf("FAILED: a buffer of 8 bytes was written: \"%s\"\n", small);
        failed++;
    }
    /* Every byte value after a letter, and every 2- and 3-byte sequence's
       first two bytes: the name is always plain. */
    for (int a = 1; a < 256; a++)
        for (int b = 0; b < 256; b++) {
            char some[4] = {(char)a, (char)b, (char)0xA0, 0};
            char name[65];
            file_name(some, name, sizeof name);
            if (!plain(name)) {
                printf("FAILED: %02x %02x a0 gave a name plain_name refuses\n", a, b);
                failed++;
            }
        }
    if (failed) {
        printf("notes_name_test: %d failed\n", failed);
        return 1;
    }
    printf("notes_name_test: all passed\n");
    return 0;
}
