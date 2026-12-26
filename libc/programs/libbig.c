/* libbig - a big shared library, for dynbig and dynpaged-test
 * (j29-paged-2): 6 MiB of constants, so that imaged maps it paged from
 * its package (past one MAP, 4 MiB) and a program linked with it reads
 * only the pages it touches. Built by tools/build-libc-so.sh; needs
 * nothing, not even libc.
 *
 * Word n of the table is n * 4097 + 11. One word, three quarters into
 * it, is the marker (big_marker): dynpaged-test makes the library's
 * second version by writing another value there, in a copy of this
 * file - a library upgraded while a program runs from the first. */

#define WORDS (6UL << 17)
#define PAGE_WORDS 512UL
#define PAGES (WORDS / PAGE_WORDS)
#define MARKER_PAGE (PAGES * 3 / 4)
#define MARKER (MARKER_PAGE * PAGE_WORDS)
/* The second version's marker: "BIGMARK2". */
#define MARKER_2 0x324b52414d474942UL

/* The table, made by the assembler: in C it would be 6 MiB of source. */
__asm__(".section .rodata.big_table,\"a\"\n"
        ".balign 4096\n"
        ".globl big_table\n"
        ".hidden big_table\n"
        "big_table:\n"
        ".set big_n, 0\n"
        ".rept 786432\n"
        ".quad big_n * 4097 + 11\n"
        ".set big_n, big_n + 1\n"
        ".endr\n"
        ".previous\n");
extern const volatile unsigned long big_table[WORDS] __attribute__((visibility("hidden")));

unsigned long big_pages(void)
{
    return PAGES;
}

unsigned long big_marker_page(void)
{
    return MARKER_PAGE;
}

/* The pages a FILL brings in with the one asked for: the file service
 * reads 15 more after it (serve.rs's READ_AHEAD). */
#define READ_AHEAD 16
/* Pages first, first + stride, ... below end, one word of each compared
 * with what it should be; the marker's page left out, and the 15 before
 * it, whose FILL would bring the marker's page in too - so it is read
 * only by big_marker, from the version the object holds. The words
 * wrong; how many pages were read added to *read. */
long big_check(unsigned long first, unsigned long end, unsigned long stride, unsigned long *read)
{
    long wrong = 0;
    for (unsigned long page = first; page < end && page < PAGES; page += stride) {
        if (page + READ_AHEAD > MARKER_PAGE && page <= MARKER_PAGE)
            continue;
        unsigned long n = page * PAGE_WORDS + 7;
        if (big_table[n] != n * 4097 + 11)
            wrong++;
        (*read)++;
    }
    return wrong;
}

/* Which version the marker says: 1, 2, or 0 for neither. */
int big_marker(void)
{
    unsigned long word = big_table[MARKER];
    if (word == MARKER * 4097 + 11)
        return 1;
    if (word == MARKER_2)
        return 2;
    return 0;
}
