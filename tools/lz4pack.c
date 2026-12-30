/*
 * lz4pack.c OUT_DIR SOURCE_DIR NAME... - the programs built into the PC's
 * kernel, packed (boot-fast-2).
 *
 * The PC's kernel carries its programs (TheKernel's
 * kernel/kernel64/src/programs.rs), 16 MiB of them. The loader reads every
 * byte of the kernel from the boot medium before it starts, and from a CD
 * that is about 18 MB a second. Packed, the programs are about half the
 * size. The kernel (built with its feature `packed-programs`) includes
 * OUT_DIR/NAME and unpacks a program at its first start (src/lz4.rs).
 *
 * In C, not Rust, for the same reason as fill-symbols.c. TheTaaJ's own
 * build (tools/selfbuild-driver.py) runs this between the programs and the
 * kernel, as make's user64 does, and self-build-plan-test compares the two
 * kernels. One program makes both, so the bytes are the same.
 *
 * Each SOURCE_DIR/NAME is written to OUT_DIR/NAME as:
 *   - the magic "TLZ4";
 *   - its size, four bytes little-endian;
 *   - one LZ4 block (the format TaajFS's extents use, taajfs/src/lz4.rs):
 *     sequences, each a token (literal count in the high four bits, match
 *     length less 4 in the low four), the count's extra bytes (while 255),
 *     the literals, the match's offset (two bytes little-endian, 1-65535)
 *     and the length's extra bytes. The last sequence is literals only:
 *     the last 5 bytes are always literals, and no match starts in the
 *     last 12.
 *
 * Matches are greedy: the longest among the last DEPTH places the same
 * four bytes were seen. This runs once a build, and every boot reads what
 * it saves.
 *
 * Every block is unpacked again here and compared with its file before it
 * is written. The decoder here is a separate one from the kernel's; the
 * kernel's tests check its own against a separate packer.
 *
 * A file whose packed form is already there, byte for byte, is left alone:
 * its time does not change, and cargo does not build the kernel again for
 * nothing. A NAME with no SOURCE_DIR/NAME (another CPU's program) has its
 * OUT_DIR/NAME removed, so that no stale one is ever included.
 */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MIN_MATCH 4
#define LAST_LITERALS 5
#define MF_LIMIT 12
#define MAX_OFFSET 65535
#define HASH_LOG 16
#define DEPTH 8
#define NOWHERE UINT32_MAX

static const char *program_name = "lz4pack";

static void die(const char *what, const char *path)
{
    fprintf(stderr, "%s: %s: %s\n", program_name, path, what);
    exit(1);
}

/* The whole file, or NULL with errno set; its size in *size. */
static unsigned char *read_file(const char *path, size_t *size)
{
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    size_t room = 1 << 16, used = 0;
    unsigned char *bytes = malloc(room);
    if (!bytes) {
        fclose(f);
        return NULL;
    }
    for (;;) {
        if (used == room) {
            unsigned char *more = realloc(bytes, room * 2);
            if (!more) {
                free(bytes);
                fclose(f);
                return NULL;
            }
            bytes = more;
            room *= 2;
        }
        size_t got = fread(bytes + used, 1, room - used, f);
        used += got;
        if (got == 0)
            break;
    }
    int failed = ferror(f);
    fclose(f);
    if (failed) {
        free(bytes);
        errno = EIO;
        return NULL;
    }
    *size = used;
    return bytes;
}

struct out {
    unsigned char *bytes;
    size_t used, room;
};

static void put(struct out *out, const unsigned char *bytes, size_t n)
{
    if (out->used + n > out->room) {
        size_t room = out->room ? out->room : 4096;
        while (room < out->used + n)
            room *= 2;
        unsigned char *more = realloc(out->bytes, room);
        if (!more)
            die("out of memory", "packing");
        out->bytes = more;
        out->room = room;
    }
    memcpy(out->bytes + out->used, bytes, n);
    out->used += n;
}

static void put_byte(struct out *out, unsigned char byte)
{
    put(out, &byte, 1);
}

static void put_length(struct out *out, size_t length)
{
    while (length >= 255) {
        put_byte(out, 255);
        length -= 255;
    }
    put_byte(out, (unsigned char)length);
}

/* One sequence: the literals, then a match of `length` at `offset` back
 * (length 0: none, the last sequence). */
static void emit(struct out *out, const unsigned char *literals, size_t count, size_t offset, size_t length)
{
    size_t extra = length ? length - MIN_MATCH : 0;
    put_byte(out, (unsigned char)(((count < 15 ? count : 15) << 4) | (extra < 15 ? extra : 15)));
    if (count >= 15)
        put_length(out, count - 15);
    put(out, literals, count);
    if (length) {
        put_byte(out, (unsigned char)(offset & 0xFF));
        put_byte(out, (unsigned char)(offset >> 8));
        if (extra >= 15)
            put_length(out, extra - 15);
    }
}

static uint32_t hash(const unsigned char *at)
{
    uint32_t four = (uint32_t)at[0] | (uint32_t)at[1] << 8 | (uint32_t)at[2] << 16 | (uint32_t)at[3] << 24;
    return (uint32_t)(four * 2654435761u) >> (32 - HASH_LOG);
}

static void compress(const unsigned char *input, size_t n, struct out *out)
{
    size_t anchor = 0;
    if (n > MF_LIMIT) {
        uint32_t *head = malloc(sizeof *head << HASH_LOG);
        uint32_t *previous = malloc(sizeof *previous * n);
        if (!head || !previous)
            die("out of memory", "packing");
        for (size_t i = 0; i < (size_t)1 << HASH_LOG; i++)
            head[i] = NOWHERE;
        size_t limit = n - MF_LIMIT, end = n - LAST_LITERALS, i = 0;
        while (i < limit) {
            size_t best_offset = 0, best_length = 0;
            uint32_t slot = hash(input + i);
            uint32_t candidate = head[slot];
            for (int tried = 0; candidate != NOWHERE && i - candidate <= MAX_OFFSET && tried < DEPTH; tried++) {
                size_t length = 0;
                while (i + length < end && input[candidate + length] == input[i + length])
                    length++;
                if (length >= MIN_MATCH && length > best_length) {
                    best_offset = i - candidate;
                    best_length = length;
                }
                candidate = previous[candidate];
            }
            previous[i] = head[slot];
            head[slot] = (uint32_t)i;
            if (best_length >= MIN_MATCH) {
                emit(out, input + anchor, i - anchor, best_offset, best_length);
                size_t stop = i + best_length < limit ? i + best_length : limit;
                for (size_t at = i + 1; at < stop; at++) {
                    uint32_t s = hash(input + at);
                    previous[at] = head[s];
                    head[s] = (uint32_t)at;
                }
                i += best_length;
                anchor = i;
                continue;
            }
            i++;
        }
        free(head);
        free(previous);
    }
    emit(out, input + anchor, n - anchor, 0, 0);
}

/* Whether the block of `n` bytes unpacks to exactly `want` (`size` bytes). */
static int unpacks_to(const unsigned char *block, size_t n, const unsigned char *want, size_t size)
{
    unsigned char *made = malloc(size ? size : 1);
    if (!made)
        die("out of memory", "checking");
    size_t at = 0, out = 0;
    int ok = 0;
    for (;;) {
        if (at >= n)
            goto done;
        unsigned char token = block[at++];
        size_t count = token >> 4;
        if (count == 15) {
            unsigned char byte;
            do {
                if (at >= n)
                    goto done;
                byte = block[at++];
                count += byte;
            } while (byte == 255);
        }
        if (count > n - at || count > size - out)
            goto done;
        memcpy(made + out, block + at, count);
        out += count;
        at += count;
        if (at == n)
            break;
        if (n - at < 2)
            goto done;
        size_t offset = block[at] | (size_t)block[at + 1] << 8;
        at += 2;
        if (offset == 0 || offset > out)
            goto done;
        size_t length = token & 15;
        if (length == 15) {
            unsigned char byte;
            do {
                if (at >= n)
                    goto done;
                byte = block[at++];
                length += byte;
            } while (byte == 255);
        }
        length += MIN_MATCH;
        if (length > size - out)
            goto done;
        for (size_t k = 0; k < length; k++, out++)
            made[out] = made[out - offset];
    }
    ok = out == size && memcmp(made, want, size) == 0;
done:
    free(made);
    return ok;
}

static char *join(const char *dir, const char *name)
{
    size_t a = strlen(dir), b = strlen(name);
    char *path = malloc(a + b + 2);
    if (!path)
        die("out of memory", name);
    memcpy(path, dir, a);
    path[a] = '/';
    memcpy(path + a + 1, name, b + 1);
    return path;
}

int main(int argc, char **argv)
{
    if (argc < 3) {
        fprintf(stderr, "usage: lz4pack OUT_DIR SOURCE_DIR NAME...\n");
        return 2;
    }
    for (int k = 3; k < argc; k++) {
        const char *name = argv[k];
        if (!*name || strchr(name, '/'))
            die("not a plain name", name);
        char *source = join(argv[2], name), *target = join(argv[1], name);
        size_t size;
        unsigned char *input = read_file(source, &size);
        if (!input) {
            if (errno != ENOENT)
                die(strerror(errno), source);
            /* Not built for this CPU: none, not a stale one. */
            if (remove(target) != 0 && errno != ENOENT)
                die(strerror(errno), target);
            free(source);
            free(target);
            continue;
        }
        if (size > UINT32_MAX)
            die("over 4 GiB", source);
        struct out out = { 0 };
        unsigned char header[8] = { 'T', 'L', 'Z', '4', (unsigned char)size, (unsigned char)(size >> 8),
                                    (unsigned char)(size >> 16), (unsigned char)(size >> 24) };
        put(&out, header, sizeof header);
        compress(input, size, &out);
        if (!unpacks_to(out.bytes + 8, out.used - 8, input, size))
            die("its block does not unpack to it", source);
        size_t old_size;
        unsigned char *old = read_file(target, &old_size);
        int same = old && old_size == out.used && memcmp(old, out.bytes, out.used) == 0;
        free(old);
        if (!same) {
            FILE *f = fopen(target, "wb");
            if (!f)
                die(strerror(errno), target);
            if (fwrite(out.bytes, 1, out.used, f) != out.used || fclose(f) != 0)
                die("could not be written", target);
        }
        free(out.bytes);
        free(input);
        free(source);
        free(target);
    }
    return 0;
}
