/*
 * fill-symbols.c LISTING KERNEL_ELF - writes the kernel's own symbols into
 * it: TheKernel's kernel/kernel64/scripts/fill-symbols.py, in C, for a
 * build on TheTaaJ (selfbuild-7, J97/J25), which has no Python and no GNU
 * nm. make's kernel64 recipe runs the Python after cargo; TheTaaJ's own
 * build (build/selfbuild/self-build/self-build-x86_64.sh) runs this, and
 * self-build-plan-test compares the kernels the two make: the same bytes,
 * or the test fails. A change to the Python is a change here.
 *
 * The block (src/symbols.rs's format): TAAJ_SYMBOLS in the kernel's
 * read-only data, BLOCK_SIZE bytes starting with MAGIC; a panic looks up
 * its backtrace's addresses there. Filled in place, in the linked file:
 * no address moves, nothing is linked again.
 *
 * LISTING is what `llvm-nm -C --defined-only -n KERNEL_ELF` printed (the
 * script runs it and redirects it to a file: this program starts no
 * other). The Python reads GNU nm's `nm -C --defined-only -n`. The two
 * list the same symbols in the same order with the same names, but for
 * one thing (measured on the kernel, 2870 lines): where a name carries
 * LLVM's suffix for a local symbol made global ("NAME.llvm.N", or
 * "NAME.0.llvm.N"), GNU's demangler drops it and llvm-nm prints it as
 * " (.llvm.N)" after the name. So that suffix is dropped here.
 *
 * What the Python does, step for step: each line split at its first two
 * spaces (address, kind, name; other lines skipped); TAAJ_SYMBOLS's
 * address kept; functions are kinds "T" and "t" (Python's `kind in "Tt"`,
 * so an empty kind too) whose names start with neither "$" nor ".L";
 * __text_end and __rodata_start named "(past the code)"; generic
 * argument lists after "::" left out; one name per address (the first).
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAGIC "TAAJSYM1"
#define BLOCK_SIZE (256 * 1024) /* abi::symbols::BLOCK_SIZE (256 KiB since symbols-256k-1) */

struct function {
    uint64_t address;
    char *name;
};

static void fail(const char *what, const char *detail) {
    fprintf(stderr, "fill-symbols: %s%s\n", what, detail ? detail : "");
    exit(1);
}

/* The name without its generic argument lists (fill-symbols.py's short):
 * `quicksort::<u64, ...>` is `quicksort`. Only lists after "::": in
 * `<A as B>::f` the brackets are the name itself. In place. */
static void shorten(char *name) {
    size_t length = strlen(name), i = 0, out = 0;
    while (i < length) {
        if (strncmp(name + i, "::<", 3) == 0) {
            int depth = 0;
            i += 2;
            while (i < length) {
                if (name[i] == '<')
                    depth++;
                else if (name[i] == '>')
                    depth--;
                i++;
                if (depth == 0)
                    break;
            }
            continue;
        }
        name[out++] = name[i++];
    }
    name[out] = 0;
}

/* llvm-nm's " (.llvm.N)" or " (.0.llvm.N)" after a demangled name, which
 * GNU nm -C does not print: dropped. */
static void drop_llvm_suffix(char *name) {
    size_t length = strlen(name);
    if (length < 4 || name[length - 1] != ')')
        return;
    char *open = strstr(name, " (.");
    if (!open)
        return;
    /* The last " (." in the name. */
    for (char *next; (next = strstr(open + 1, " (.")) != NULL;)
        open = next;
    if (strstr(open, ".llvm.") == NULL)
        return;
    for (const char *c = open + 2; c < name + length - 1; c++)
        if (!(*c == '.' || (*c >= '0' && *c <= '9') || (*c >= 'a' && *c <= 'z')))
            return;
    *open = 0;
}

static uint64_t le(const unsigned char *bytes, int size) {
    uint64_t value = 0;
    for (int i = size - 1; i >= 0; i--)
        value = value << 8 | bytes[i];
    return value;
}

static void put(unsigned char *at, uint64_t value, int size) {
    for (int i = 0; i < size; i++)
        at[i] = (unsigned char)(value >> (8 * i));
}

int main(int argc, char **argv) {
    if (argc != 3)
        fail("usage: fill-symbols LISTING KERNEL_ELF", NULL);
    FILE *listing = fopen(argv[1], "r");
    if (!listing)
        fail("cannot read ", argv[1]);
    struct function *table = NULL;
    size_t count = 0, room = 0;
    int have_block = 0;
    uint64_t block = 0;
    static char line[65536];
    while (fgets(line, sizeof line, listing)) {
        size_t length = strlen(line);
        if (length && line[length - 1] == '\n')
            line[--length] = 0;
        char *first = strchr(line, ' ');
        if (!first)
            continue;
        char *second = strchr(first + 1, ' ');
        if (!second)
            continue;
        *first = 0;
        *second = 0;
        char *kind = first + 1, *name = second + 1;
        char *end;
        uint64_t address = strtoull(line, &end, 16);
        if (*line == 0 || *end != 0)
            fail("not an address: ", line);
        drop_llvm_suffix(name);
        if (strcmp(name, "TAAJ_SYMBOLS") == 0) {
            block = address;
            have_block = 1;
        }
        int function_kind = strcmp(kind, "") == 0 || strcmp(kind, "T") == 0 || strcmp(kind, "t") == 0 ||
                            strcmp(kind, "Tt") == 0;
        if (!function_kind || name[0] == '$' || strncmp(name, ".L", 2) == 0)
            continue;
        if (strcmp(name, "__text_end") == 0 || strcmp(name, "__rodata_start") == 0)
            name = "(past the code)";
        char *copy = malloc(strlen(name) + 1);
        if (!copy)
            fail("out of memory", NULL);
        strcpy(copy, name);
        shorten(copy);
        /* One name per address, the first: the listing is sorted (-n). */
        if (count && table[count - 1].address == address) {
            free(copy);
            continue;
        }
        if (count == room) {
            room = room ? room * 2 : 4096;
            table = realloc(table, room * sizeof *table);
            if (!table)
                fail("out of memory", NULL);
        }
        table[count].address = address;
        table[count].name = copy;
        count++;
    }
    fclose(listing);
    if (!have_block)
        fail(argv[2], " has no TAAJ_SYMBOLS");

    static unsigned char data[BLOCK_SIZE];
    size_t names = 0;
    for (size_t i = 0; i < count; i++)
        names += strlen(table[i].name);
    size_t size = 8 + 8 + 16 * count + names;
    if (size > BLOCK_SIZE) {
        fprintf(stderr, "fill-symbols: %zu functions need %zu bytes; the block has %d (symbols::BLOCK_SIZE)\n", count,
                size, BLOCK_SIZE);
        return 1;
    }
    memcpy(data, MAGIC, 8);
    put(data + 8, count, 4);
    put(data + 12, names, 4);
    size_t at = 0, entry = 16, text = 16 + 16 * count;
    for (size_t i = 0; i < count; i++) {
        size_t n = strlen(table[i].name);
        put(data + entry, table[i].address, 8);
        put(data + entry + 8, at, 4);
        put(data + entry + 12, n, 4);
        memcpy(data + text + at, table[i].name, n);
        entry += 16;
        at += n;
    }

    FILE *elf = fopen(argv[2], "r+");
    if (!elf)
        fail("cannot open ", argv[2]);
    unsigned char header[64];
    if (fread(header, 1, 64, elf) != 64 || memcmp(header, "\177ELF", 4) != 0 || header[4] != 2 || header[5] != 1)
        fail("not a 64-bit little-endian ELF file", NULL);
    uint64_t phoff = le(header + 0x20, 8);
    unsigned phentsize = (unsigned)le(header + 0x36, 2), phnum = (unsigned)le(header + 0x38, 2);
    long offset = -1;
    for (unsigned i = 0; i < phnum && offset < 0; i++) {
        unsigned char ph[56];
        if (phentsize < 56 || fseek(elf, (long)(phoff + (uint64_t)i * phentsize), SEEK_SET) != 0 ||
            fread(ph, 1, 56, elf) != 56)
            fail("cannot read the program headers", NULL);
        uint64_t kind = le(ph, 4), file = le(ph + 8, 8), vaddr = le(ph + 16, 8), filesz = le(ph + 32, 8);
        if (kind == 1 && vaddr <= block && block < vaddr + filesz)
            offset = (long)(file + (block - vaddr));
    }
    if (offset < 0) {
        fprintf(stderr, "fill-symbols: %#llx is in no loaded part of the file\n", (unsigned long long)block);
        return 1;
    }
    unsigned char magic[8];
    if (fseek(elf, offset, SEEK_SET) != 0 || fread(magic, 1, 8, elf) != 8 || memcmp(magic, MAGIC, 8) != 0)
        fail("TAAJ_SYMBOLS does not start with the magic - not the block the kernel keeps", NULL);
    if (fseek(elf, offset, SEEK_SET) != 0 || fwrite(data, 1, BLOCK_SIZE, elf) != BLOCK_SIZE || fclose(elf) != 0)
        fail("cannot write the block into ", argv[2]);
    printf("  SYMBOLS %zu functions\n", count);
    return 0;
}
