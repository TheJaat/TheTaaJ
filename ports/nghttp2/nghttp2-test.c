/* nghttp2-test.c - nghttp2 1.72.0 on TheTaaJ (webkit-1: libsoup's
 * HTTP/2; ports/nghttp2/UPSTREAM).
 *
 *   1. HPACK (RFC 7541): Appendix C's examples decoded, header by header,
 *      with the dynamic table's size and entries after each block; C.4's
 *      requests encoded to the same bytes; every byte value in a string;
 *      random header lists through one encoder and decoder and back.
 *   2. HPACK that must be refused: index 0, an index past the table, an
 *      integer that overflows, a table size past the limit or after a
 *      field, Huffman with EOS, long or wrong padding, a truncated
 *      string, a name or value past 64 KB; random bytes. A 4 KB table
 *      entry referenced 100000 times decodes with no memory held per
 *      reference: the reason for part 4's header list limit.
 *   3. Frames, end to end: a client with libsoup's options, SETTINGS
 *      and window (soup-client-message-io-http2.c; not all of its
 *      callbacks) and a server, in memory. The client's first bytes against
 *      the preface, SETTINGS and WINDOW_UPDATE written out by hand; a
 *      request and an 8 MB response with a 12000-byte header and
 *      trailers; flow control (the server stops at the stream's window
 *      until the client consumes, as libsoup does).
 *   4. Hostile servers, raw frames into that client: an HPACK bomb with
 *      and without SETTINGS_MAX_HEADER_LIST_SIZE, the CONTINUATION flood
 *      (CVE-2024-28182) on a live stream and on one the client reset,
 *      SETTINGS and PING floods, too many SETTINGS entries, PUSH_PROMISE
 *      with push off, a frame past the size limit, a window past
 *      2^31-1, DATA past the window, no SETTINGS first; random frames.
 *      Every allocation is counted: what a session holds is checked.
 *   5. upstream's unit tests (tests/main, 205 tests) and its failmalloc
 *      tests, each in a child program, with munit's --no-fork.
 *
 * Built by tools/build-nghttp2.sh; NGHTTP2_TEST_HOST builds it on the
 * host (no part 5). */
#define PORT_TEST "nghttp2-test"
#include <nghttp2/nghttp2.h>

#include <fcntl.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "port-test.h"

#ifndef FUZZ_ROUNDS
#define FUZZ_ROUNDS 3000
#endif

/* ---- counted memory ---- */

static size_t mem_now, mem_peak;

static void *counted_malloc(size_t size, void *data) {
    (void)data;
    if (size > SIZE_MAX - 16)
        return NULL;
    size_t *block = malloc(size + 16);
    if (!block)
        return NULL;
    block[0] = size;
    mem_now += size;
    if (mem_now > mem_peak)
        mem_peak = mem_now;
    return (char *)block + 16;
}

static void counted_free(void *pointer, void *data) {
    (void)data;
    if (!pointer)
        return;
    size_t *block = (size_t *)(void *)((char *)pointer - 16);
    mem_now -= block[0];
    free(block);
}

static void *counted_calloc(size_t count, size_t size, void *data) {
    if (size && count > (SIZE_MAX - 16) / size)
        return NULL;
    void *pointer = counted_malloc(count * size, data);
    if (pointer)
        memset(pointer, 0, count * size);
    return pointer;
}

static void *counted_realloc(void *pointer, size_t size, void *data) {
    if (!pointer)
        return counted_malloc(size, data);
    size_t old = ((size_t *)(void *)((char *)pointer - 16))[0];
    void *fresh = counted_malloc(size, data);
    if (!fresh)
        return NULL;
    memcpy(fresh, pointer, old < size ? old : size);
    counted_free(pointer, data);
    return fresh;
}

static nghttp2_mem counted = {NULL, counted_malloc, counted_free, counted_calloc, counted_realloc};

static void mem_reset(void) {
    mem_peak = mem_now;
}

static size_t unhex(const char *text, uint8_t *out, size_t room) {
    size_t n = 0;
    int high = -1;
    for (; *text; text++) {
        int digit;
        if (*text >= '0' && *text <= '9')
            digit = *text - '0';
        else if (*text >= 'a' && *text <= 'f')
            digit = *text - 'a' + 10;
        else
            continue;
        if (high < 0) {
            high = digit;
        } else {
            if (n < room)
                out[n] = (uint8_t)(high << 4 | digit);
            n++;
            high = -1;
        }
    }
    return n;
}

static uint32_t seed = 0x9e3779b9;

static uint32_t next_random(void) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

/* ---- part 1: HPACK known answers ---- */

struct header {
    const char *name, *value;
};

/* Decodes one block: the number of fields, -1 on an error, -2 if a field
 * differs from WANT. */
static int inflate_block(nghttp2_hd_inflater *inflater, const uint8_t *in, size_t length, const struct header *want,
    int wanted) {
    int fields = 0, right = 1;
    for (;;) {
        nghttp2_nv nv;
        int flags = 0;
        nghttp2_ssize used = nghttp2_hd_inflate_hd3(inflater, &nv, &flags, in, length, 1);
        if (used < 0)
            return -1;
        in += used;
        length -= (size_t)used;
        if (flags & NGHTTP2_HD_INFLATE_EMIT) {
            if (fields < wanted &&
                (nv.namelen != strlen(want[fields].name) || memcmp(nv.name, want[fields].name, nv.namelen) != 0 ||
                    nv.valuelen != strlen(want[fields].value) ||
                    memcmp(nv.value, want[fields].value, nv.valuelen) != 0)) {
                printf("  field %d: %.*s: %.*s\n", fields, (int)nv.namelen, nv.name, (int)nv.valuelen, nv.value);
                right = 0;
            }
            fields++;
        }
        if (flags & NGHTTP2_HD_INFLATE_FINAL) {
            nghttp2_hd_inflate_end_headers(inflater);
            break;
        }
        if (used == 0 && length == 0)
            break;
    }
    return right ? fields : -2;
}

static int table_is(nghttp2_hd_inflater *inflater, const struct header *entries, int count) {
    for (int i = 0; i < count; i++) {
        const nghttp2_nv *nv = nghttp2_hd_inflate_get_table_entry(inflater, (size_t)(62 + i));
        if (!nv || nv->namelen != strlen(entries[i].name) || memcmp(nv->name, entries[i].name, nv->namelen) != 0 ||
            nv->valuelen != strlen(entries[i].value) || memcmp(nv->value, entries[i].value, nv->valuelen) != 0)
            return 0;
    }
    return nghttp2_hd_inflate_get_table_entry(inflater, (size_t)(62 + count)) == NULL;
}

struct block {
    const char *hex;
    struct header fields[8];
    int count;
    size_t table_size;
    struct header table[8];
    int entries;
};

#define DATE1 "Mon, 21 Oct 2013 20:13:21 GMT"
#define DATE2 "Mon, 21 Oct 2013 20:13:22 GMT"
#define LOC "https://www.example.com"
#define COOKIE "foo=ASDJKHQKBZXOQWEOPIUAXQWEOIU; max-age=3600; version=1"
#define REQ1 {{":method", "GET"}, {":scheme", "http"}, {":path", "/"}, {":authority", "www.example.com"}}
#define REQ2 {{":method", "GET"}, {":scheme", "http"}, {":path", "/"}, {":authority", "www.example.com"}, \
        {"cache-control", "no-cache"}}
#define REQ3 {{":method", "GET"}, {":scheme", "https"}, {":path", "/index.html"}, \
        {":authority", "www.example.com"}, {"custom-key", "custom-value"}}
#define TAB1 {{":authority", "www.example.com"}}
#define TAB2 {{"cache-control", "no-cache"}, {":authority", "www.example.com"}}
#define TAB3 {{"custom-key", "custom-value"}, {"cache-control", "no-cache"}, {":authority", "www.example.com"}}
#define RES1 {{":status", "302"}, {"cache-control", "private"}, {"date", DATE1}, {"location", LOC}}
#define RES2 {{":status", "307"}, {"cache-control", "private"}, {"date", DATE1}, {"location", LOC}}
#define RES3 {{":status", "200"}, {"cache-control", "private"}, {"date", DATE2}, {"location", LOC}, \
        {"content-encoding", "gzip"}, {"set-cookie", COOKIE}}
#define RTAB1 {{"location", LOC}, {"date", DATE1}, {"cache-control", "private"}, {":status", "302"}}
#define RTAB2 {{":status", "307"}, {"location", LOC}, {"date", DATE1}, {"cache-control", "private"}}
#define RTAB3 {{"set-cookie", COOKIE}, {"content-encoding", "gzip"}, {"date", DATE2}}

/* RFC 7541 C.3 (requests, no Huffman) and C.4 (the same, Huffman). */
static const struct block requests[2][3] = {
    {{"8286 8441 0f77 7777 2e65 7861 6d70 6c65 2e63 6f6d", REQ1, 4, 57, TAB1, 1},
        {"8286 84be 5808 6e6f 2d63 6163 6865", REQ2, 5, 110, TAB2, 2},
        {"8287 85bf 400a 6375 7374 6f6d 2d6b 6579 0c63 7573 746f 6d2d 7661 6c75 65", REQ3, 5, 164, TAB3, 3}},
    {{"8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff", REQ1, 4, 57, TAB1, 1},
        {"8286 84be 5886 a8eb 1064 9cbf", REQ2, 5, 110, TAB2, 2},
        {"8287 85bf 4088 25a8 49e9 5ba9 7d7f 8925 a849 e95b b8e8 b4bf", REQ3, 5, 164, TAB3, 3}}};

/* RFC 7541 C.5 (responses, a 256-byte table, no Huffman) and C.6 (the
 * same, Huffman). The examples' table of 256 bytes is said in the first
 * block, by a size update (3fe101) as an encoder would send it. */
static const struct block responses[2][3] = {
    {{"3fe101 4803 3330 3258 0770 7269 7661 7465 611d 4d6f 6e2c 2032 3120 4f63 7420 3230 3133 2032 303a 3133 3a32 "
      "3120 474d 546e 1768 7474 7073 3a2f 2f77 7777 2e65 7861 6d70 6c65 2e63 6f6d",
         RES1, 4, 222, RTAB1, 4},
        {"4803 3330 37c1 c0bf", RES2, 4, 222, RTAB2, 4},
        {"88c1 611d 4d6f 6e2c 2032 3120 4f63 7420 3230 3133 2032 303a 3133 3a32 3220 474d 54c0 5a04 677a 6970 7738 "
         "666f 6f3d 4153 444a 4b48 514b 425a 584f 5157 454f 5049 5541 5851 5745 4f49 553b 206d 6178 2d61 6765 3d33 "
         "3630 303b 2076 6572 7369 6f6e 3d31",
            RES3, 6, 215, RTAB3, 3}},
    {{"3fe101 4882 6402 5885 aec3 771a 4b61 96d0 7abe 9410 54d4 44a8 2005 9504 0b81 66e0 82a6 2d1b ff6e 919d 29ad "
      "1718 63c7 8f0b 97c8 e9ae 82ae 43d3",
         RES1, 4, 222, RTAB1, 4},
        {"4883 640e ffc1 c0bf", RES2, 4, 222, RTAB2, 4},
        {"88c1 6196 d07a be94 1054 d444 a820 0595 040b 8166 e084 a62d 1bff c05a 839b d9ab 77ad 94e7 821d d7f2 e6c7 "
         "b335 dfdf cd5b 3960 d5af 2708 7f36 72c1 ab27 0fb5 291f 9587 3160 65c0 03ed 4ee5 b106 3d50 07",
            RES3, 6, 215, RTAB3, 3}}};

static void known_sequence(const struct block blocks[3], const char *name) {
    nghttp2_hd_inflater *inflater;
    if (!check(nghttp2_hd_inflate_new(&inflater) == 0))
        return;
    for (int i = 0; i < 3; i++) {
        uint8_t in[512];
        size_t length = unhex(blocks[i].hex, in, sizeof in);
        int fields = inflate_block(inflater, in, length, blocks[i].fields, blocks[i].count);
        if (!check(fields == blocks[i].count))
            printf("  %s.%d: %d fields\n", name, i + 1, fields);
        check(nghttp2_hd_inflate_get_dynamic_table_size(inflater) == blocks[i].table_size);
        check(table_is(inflater, blocks[i].table, blocks[i].entries));
    }
    nghttp2_hd_inflate_del(inflater);
}

/* nghttp2 indexes as C.4 does and takes Huffman where it is shorter:
 * the same bytes. */
static void encode_requests(void) {
    nghttp2_hd_deflater *deflater;
    if (!check(nghttp2_hd_deflate_new(&deflater, 4096) == 0))
        return;
    for (int i = 0; i < 3; i++) {
        nghttp2_nv nva[8];
        for (int j = 0; j < requests[1][i].count; j++) {
            const struct header *h = &requests[1][i].fields[j];
            nva[j] = (nghttp2_nv){(uint8_t *)(uintptr_t)h->name, (uint8_t *)(uintptr_t)h->value, strlen(h->name),
                strlen(h->value), NGHTTP2_NV_FLAG_NONE};
        }
        uint8_t want[128], got[256];
        size_t wanted = unhex(requests[1][i].hex, want, sizeof want);
        nghttp2_ssize length = nghttp2_hd_deflate_hd2(deflater, got, sizeof got, nva, (size_t)requests[1][i].count);
        if (!check(length == (nghttp2_ssize)wanted && memcmp(got, want, wanted) == 0))
            printf("  C.4.%d encoded to %ld bytes\n", i + 1, (long)length);
    }
    nghttp2_hd_deflate_del(deflater);
}

static int round_trip(nghttp2_hd_deflater *deflater, nghttp2_hd_inflater *inflater, const nghttp2_nv *nva,
    size_t count) {
    size_t room = nghttp2_hd_deflate_bound(deflater, nva, count);
    uint8_t *buffer = malloc(room);
    if (!buffer)
        return 0;
    nghttp2_ssize length = nghttp2_hd_deflate_hd2(deflater, buffer, room, nva, count);
    int right = length >= 0;
    const uint8_t *in = buffer;
    size_t left = length >= 0 ? (size_t)length : 0, field = 0;
    while (right) {
        nghttp2_nv nv;
        int flags = 0;
        nghttp2_ssize used = nghttp2_hd_inflate_hd3(inflater, &nv, &flags, in, left, 1);
        if (used < 0) {
            right = 0;
            break;
        }
        in += used;
        left -= (size_t)used;
        if (flags & NGHTTP2_HD_INFLATE_EMIT) {
            if (field >= count || nv.namelen != nva[field].namelen || nv.valuelen != nva[field].valuelen ||
                memcmp(nv.name, nva[field].name, nv.namelen) != 0 ||
                (nv.valuelen && memcmp(nv.value, nva[field].value, nv.valuelen) != 0))
                right = 0;
            field++;
        }
        if (flags & NGHTTP2_HD_INFLATE_FINAL) {
            nghttp2_hd_inflate_end_headers(inflater);
            break;
        }
    }
    free(buffer);
    return right && field == count;
}

static void part_hpack(void) {
    known_sequence(requests[0], "C.3");
    known_sequence(requests[1], "C.4");
    known_sequence(responses[0], "C.5");
    known_sequence(responses[1], "C.6");
    encode_requests();

    nghttp2_hd_inflater *inflater;
    nghttp2_hd_deflater *deflater;
    if (!check(nghttp2_hd_inflate_new(&inflater) == 0 && nghttp2_hd_deflate_new(&deflater, 4096) == 0))
        return;
    /* Every byte value in one value (0..255, then back), Huffman where
     * shorter, and never indexed. */
    uint8_t every[512];
    for (int i = 0; i < 256; i++) {
        every[i] = (uint8_t)i;
        every[511 - i] = (uint8_t)i;
    }
    nghttp2_nv all = {(uint8_t *)"x-every", every, 7, sizeof every, NGHTTP2_NV_FLAG_NONE};
    check(round_trip(deflater, inflater, &all, 1));
    all.flags = NGHTTP2_NV_FLAG_NO_INDEX;
    check(round_trip(deflater, inflater, &all, 1));

    /* Random lists through one long-lived pair: the dynamic tables fill,
     * evict and are referenced. */
    int right = 1;
    for (int round = 0; round < FUZZ_ROUNDS / 3; round++) {
        nghttp2_nv nva[12];
        uint8_t names[12][24], values[12][300];
        size_t count = 1 + next_random() % 12;
        for (size_t i = 0; i < count; i++) {
            size_t namelen = 1 + next_random() % 20, valuelen = next_random() % 300;
            for (size_t j = 0; j < namelen; j++)
                names[i][j] = (uint8_t)('a' + next_random() % 26);
            for (size_t j = 0; j < valuelen; j++)
                values[i][j] = (uint8_t)(next_random() % 8 == 0 ? next_random() : 'a' + next_random() % 4);
            nva[i] = (nghttp2_nv){names[i], values[i], namelen, valuelen,
                (uint8_t)(next_random() % 5 == 0 ? NGHTTP2_NV_FLAG_NO_INDEX : NGHTTP2_NV_FLAG_NONE)};
            if (i > 0 && next_random() % 3 == 0)
                nva[i] = nva[next_random() % i];
        }
        if (!round_trip(deflater, inflater, nva, count))
            right = 0;
    }
    check(right);
    nghttp2_hd_inflate_del(inflater);
    nghttp2_hd_deflate_del(deflater);
}

/* ---- part 2: HPACK refused ---- */

static int inflate_fails(const char *hex) {
    uint8_t in[256];
    size_t length = unhex(hex, in, sizeof in);
    nghttp2_hd_inflater *inflater;
    if (nghttp2_hd_inflate_new(&inflater) != 0)
        return 0;
    int result = inflate_block(inflater, in, length, NULL, 0);
    nghttp2_hd_inflate_del(inflater);
    return result == -1;
}

static void part_hpack_refused(void) {
    check(inflate_fails("80"));                              /* index 0 */
    check(inflate_fails("be"));                              /* index 62, the table empty */
    check(inflate_fails("ff ff ff ff ff ff ff ff ff ff 0f")); /* an integer past 2^32 */
    check(inflate_fails("3f e2 1f"));                        /* a table size of 4097 */
    check(inflate_fails("82 20"));                           /* a size update after a field */
    check(inflate_fails("41 84 ff ff ff ff"));               /* Huffman holding EOS */
    check(inflate_fails("41 82 1f ff"));                     /* 'a', then 11 bits of padding */
    check(inflate_fails("41 81 18"));                        /* 'a', padded with zeros */
    check(inflate_fails("41 0a 61"));                        /* a string past the end */
    check(inflate_fails("40 00 03 61 62 63 7f"));            /* an unfinished integer */
    /* Their right forms decode: the refusals are of the faults. */
    check(!inflate_fails("41 81 1f")); /* 'a', padded with ones */
    check(!inflate_fails("3f e1 1f")); /* a table size of 4096 */
    check(!inflate_fails("20 82"));    /* size 0, then a field */

    /* A name or value of 65537 bytes, whole, is refused; 65536 decodes
     * (NGHTTP2_HD_MAX_NV). */
    for (int name = 0; name < 2; name++) {
        for (size_t size = 65536; size <= 65537; size++) {
            uint8_t *field = malloc(size + 16);
            if (!check(field != NULL))
                return;
            size_t k = 0, rest = size - 127;
            field[k++] = 0x00; /* without indexing, a new name */
            if (!name) {
                field[k++] = 1;
                field[k++] = 'x';
            }
            field[k++] = 0x7f;
            for (; rest >= 128; rest >>= 7)
                field[k++] = (uint8_t)(0x80 | (rest & 0x7f));
            field[k++] = (uint8_t)rest;
            memset(field + k, 'n', size);
            k += size;
            if (name)
                field[k++] = 0; /* an empty value */
            nghttp2_hd_inflater *inflater;
            if (check(nghttp2_hd_inflate_new(&inflater) == 0)) {
                int fields = inflate_block(inflater, field, k, NULL, 0);
                if (!check(size == 65536 ? fields == 1 : fields == -1))
                    printf("  a %s of %zu bytes: %d\n", name ? "name" : "value", size, fields);
                nghttp2_hd_inflate_del(inflater);
            }
            free(field);
        }
    }

    for (int round = 0; round < FUZZ_ROUNDS; round++) {
        uint8_t in[96];
        size_t length = next_random() % sizeof in;
        for (size_t i = 0; i < length; i++)
            in[i] = (uint8_t)next_random();
        nghttp2_hd_inflater *inflater;
        if (nghttp2_hd_inflate_new2(&inflater, &counted) != 0)
            continue;
        inflate_block(inflater, in, length, NULL, 0);
        nghttp2_hd_inflate_del(inflater);
    }
    check(mem_now == 0);

    /* A 4 KB entry, then 100000 one-byte references: 400 MB of header
     * values, no memory held for them. */
    nghttp2_hd_inflater *inflater;
    mem_reset();
    uint8_t *block = malloc(104016);
    if (!check(block && nghttp2_hd_inflate_new2(&inflater, &counted) == 0)) {
        free(block);
        return;
    }
    size_t n = 0;
    block[n++] = 0x40; /* incremental indexing, a new name */
    block[n++] = 1;
    block[n++] = 'x';
    block[n++] = 0x7f; /* 4000 = 127 + 3873 */
    block[n++] = 0xa1;
    block[n++] = 0x1e;
    memset(block + n, 'v', 4000);
    n += 4000;
    memset(block + n, 0xbe, 100000);
    n += 100000;
    size_t emitted = 0, fields = 0;
    const uint8_t *in = block;
    size_t left = n;
    for (;;) {
        nghttp2_nv nv;
        int flags = 0;
        nghttp2_ssize used = nghttp2_hd_inflate_hd3(inflater, &nv, &flags, in, left, 1);
        if (used < 0)
            break;
        in += used;
        left -= (size_t)used;
        if (flags & NGHTTP2_HD_INFLATE_EMIT) {
            emitted += nv.namelen + nv.valuelen;
            fields++;
        }
        if (flags & NGHTTP2_HD_INFLATE_FINAL) {
            nghttp2_hd_inflate_end_headers(inflater);
            break;
        }
    }
    check(fields == 100001 && emitted == (size_t)100001 * 4001);
    if (!check(mem_peak < 64 * 1024))
        printf("  the bomb held %zu bytes\n", mem_peak);
    nghttp2_hd_inflate_del(inflater);
    free(block);
    check(mem_now == 0);
}

/* ---- sessions ---- */

struct side {
    nghttp2_session *session;
    size_t header_bytes, headers, data_bytes;
    uint32_t data_sum;
    int closed;
    uint32_t close_code;
    int frames[16];
    int got_request, big_header_ok, consume;
    int32_t response_stream;
    size_t body_left;
};

static int on_header(nghttp2_session *session, const nghttp2_frame *frame, const uint8_t *name, size_t namelen,
    const uint8_t *value, size_t valuelen, uint8_t flags, void *data) {
    (void)session;
    (void)frame;
    (void)flags;
    struct side *side = data;
    side->headers++;
    side->header_bytes += namelen + valuelen;
    if (namelen == 7 && memcmp(name, "x-large", 7) == 0 && valuelen == 12000) {
        int same = 1;
        for (size_t i = 0; i < valuelen; i++)
            if (value[i] != (uint8_t)('a' + i % 26))
                same = 0;
        side->big_header_ok = same;
    }
    return 0;
}

static nghttp2_ssize body_source(nghttp2_session *session, int32_t stream, uint8_t *buffer, size_t length,
    uint32_t *flags, nghttp2_data_source *source, void *data) {
    (void)session;
    (void)stream;
    (void)source;
    struct side *side = data;
    size_t n = side->body_left < length ? side->body_left : length;
    for (size_t i = 0; i < n; i++)
        buffer[i] = (uint8_t)((side->body_left - i) * 7);
    side->body_left -= n;
    if (side->body_left == 0)
        *flags |= NGHTTP2_DATA_FLAG_EOF | NGHTTP2_DATA_FLAG_NO_END_STREAM;
    return (nghttp2_ssize)n;
}

static char large[12000];

static int on_frame(nghttp2_session *session, const nghttp2_frame *frame, void *data) {
    struct side *side = data;
    if (frame->hd.type < 16)
        side->frames[frame->hd.type]++;
    if (nghttp2_session_check_server_session(session) && frame->hd.type == NGHTTP2_HEADERS &&
        (frame->hd.flags & NGHTTP2_FLAG_END_STREAM) && !side->got_request) {
        side->got_request = 1;
        side->response_stream = frame->hd.stream_id;
        nghttp2_nv nva[] = {
            {(uint8_t *)":status", (uint8_t *)"200", 7, 3, NGHTTP2_NV_FLAG_NONE},
            {(uint8_t *)"content-type", (uint8_t *)"application/octet-stream", 12, 24, NGHTTP2_NV_FLAG_NONE},
            {(uint8_t *)"x-large", (uint8_t *)large, 7, sizeof large, NGHTTP2_NV_FLAG_NONE},
        };
        nghttp2_data_provider2 provider = {{0}, body_source};
        if (nghttp2_submit_response2(session, frame->hd.stream_id, nva, 3, &provider) != 0)
            return NGHTTP2_ERR_CALLBACK_FAILURE;
    }
    return 0;
}

static int on_data(nghttp2_session *session, uint8_t flags, int32_t stream, const uint8_t *bytes, size_t length,
    void *data) {
    (void)flags;
    struct side *side = data;
    side->data_bytes += length;
    for (size_t i = 0; i < length; i++)
        side->data_sum = side->data_sum * 31 + bytes[i];
    if (side->consume)
        nghttp2_session_consume(session, stream, length);
    return 0;
}

static int on_close(nghttp2_session *session, int32_t stream, uint32_t code, void *data) {
    (void)session;
    (void)stream;
    struct side *side = data;
    side->closed++;
    side->close_code = code;
    return 0;
}

static nghttp2_session_callbacks *callbacks(void) {
    nghttp2_session_callbacks *cb;
    if (nghttp2_session_callbacks_new(&cb) != 0)
        return NULL;
    nghttp2_session_callbacks_set_on_header_callback(cb, on_header);
    nghttp2_session_callbacks_set_on_frame_recv_callback(cb, on_frame);
    nghttp2_session_callbacks_set_on_data_chunk_recv_callback(cb, on_data);
    nghttp2_session_callbacks_set_on_stream_close_callback(cb, on_close);
    return cb;
}

#define STREAM_WINDOW (6 * 1024 * 1024)
#define CONNECTION_WINDOW (15 * 1024 * 1024)
#define HEADER_LIST_LIMIT 262144

/* A client as soup_client_message_io_http2_init and _new make theirs
 * (libsoup 3.8.2): the same two options, SETTINGS and local window.
 * LIMIT adds SETTINGS_MAX_HEADER_LIST_SIZE, which libsoup does not send. */
static int client_new(struct side *side, int limit) {
    memset(side, 0, sizeof *side);
    nghttp2_session_callbacks *cb = callbacks();
    nghttp2_option *option;
    if (!cb)
        return 0;
    if (nghttp2_option_new(&option) != 0) {
        nghttp2_session_callbacks_del(cb);
        return 0;
    }
    nghttp2_option_set_no_rfc9113_leading_and_trailing_ws_validation(option, 1);
    nghttp2_option_set_no_auto_window_update(option, 1);
    int ok = nghttp2_session_client_new3(&side->session, cb, side, option, &counted) == 0;
    nghttp2_option_del(option);
    nghttp2_session_callbacks_del(cb);
    if (!ok)
        return 0;
    nghttp2_settings_entry settings[] = {
        {NGHTTP2_SETTINGS_INITIAL_WINDOW_SIZE, STREAM_WINDOW},
        {NGHTTP2_SETTINGS_HEADER_TABLE_SIZE, 65536},
        {NGHTTP2_SETTINGS_ENABLE_PUSH, 0},
        {NGHTTP2_SETTINGS_MAX_HEADER_LIST_SIZE, HEADER_LIST_LIMIT},
    };
    return nghttp2_submit_settings(side->session, NGHTTP2_FLAG_NONE, settings, limit ? 4 : 3) == 0 &&
           nghttp2_session_set_local_window_size(side->session, NGHTTP2_FLAG_NONE, 0, CONNECTION_WINDOW) == 0;
}

static int32_t submit_get(struct side *side) {
    nghttp2_nv nva[] = {
        {(uint8_t *)":method", (uint8_t *)"GET", 7, 3, NGHTTP2_NV_FLAG_NONE},
        {(uint8_t *)":scheme", (uint8_t *)"https", 7, 5, NGHTTP2_NV_FLAG_NONE},
        {(uint8_t *)":path", (uint8_t *)"/", 5, 1, NGHTTP2_NV_FLAG_NONE},
        {(uint8_t *)":authority", (uint8_t *)"example.org", 10, 11, NGHTTP2_NV_FLAG_NONE},
    };
    return nghttp2_submit_request2(side->session, NULL, nva, 4, NULL, NULL);
}

/* What SESSION sends now, the first ROOM bytes kept in OUT. */
static size_t drain(nghttp2_session *session, uint8_t *out, size_t room) {
    size_t n = 0;
    for (;;) {
        const uint8_t *bytes;
        nghttp2_ssize length = nghttp2_session_mem_send2(session, &bytes);
        if (length <= 0)
            break;
        if (out && n + (size_t)length <= room)
            memcpy(out + n, bytes, (size_t)length);
        n += (size_t)length;
    }
    return n;
}

struct sent {
    int goaway, rst;
    uint32_t goaway_code, rst_code;
    int32_t rst_stream;
};

static uint32_t be32(const uint8_t *p) {
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
}

static struct sent frames_in(const uint8_t *out, size_t length) {
    struct sent sent = {0};
    size_t at = 0;
    while (at + 9 <= length) {
        size_t size = (size_t)out[at] << 16 | (size_t)out[at + 1] << 8 | out[at + 2];
        uint8_t type = out[at + 3];
        if (at + 9 + size > length)
            break;
        const uint8_t *p = out + at + 9;
        if (type == NGHTTP2_GOAWAY && size >= 8) {
            sent.goaway++;
            sent.goaway_code = be32(p + 4);
        } else if (type == NGHTTP2_RST_STREAM && size == 4) {
            sent.rst++;
            sent.rst_stream = (int32_t)(be32(out + at + 5) & 0x7fffffff);
            sent.rst_code = be32(p);
        }
        at += 9 + size;
    }
    return sent;
}

static size_t put_frame(uint8_t *out, size_t length, uint8_t type, uint8_t flags, int32_t stream) {
    out[0] = (uint8_t)(length >> 16);
    out[1] = (uint8_t)(length >> 8);
    out[2] = (uint8_t)length;
    out[3] = type;
    out[4] = flags;
    out[5] = (uint8_t)((uint32_t)stream >> 24);
    out[6] = (uint8_t)((uint32_t)stream >> 16);
    out[7] = (uint8_t)((uint32_t)stream >> 8);
    out[8] = (uint8_t)stream;
    return 9 + length;
}

/* ---- part 3: frames, end to end ---- */

static int pump(struct side *client, struct side *server) {
    for (int i = 0; i < 100000; i++) {
        int moved = 0;
        for (int way = 0; way < 2; way++) {
            nghttp2_session *from = way ? server->session : client->session;
            nghttp2_session *to = way ? client->session : server->session;
            for (;;) {
                const uint8_t *bytes;
                nghttp2_ssize length = nghttp2_session_mem_send2(from, &bytes);
                if (length < 0)
                    return 0;
                if (length == 0)
                    break;
                moved = 1;
                if (nghttp2_session_mem_recv2(to, bytes, (size_t)length) != length)
                    return 0;
            }
        }
        if (!moved)
            return 1;
    }
    return 0;
}

static void part_frames(void) {
    /* The client's first bytes, written out by hand: the preface;
     * SETTINGS: INITIAL_WINDOW_SIZE 6 MB, HEADER_TABLE_SIZE 65536,
     * ENABLE_PUSH 0; WINDOW_UPDATE on stream 0 of 15 MB - 65535. */
    struct side client, server;
    if (!check(client_new(&client, 0)))
        return;
    uint8_t out[256], want[128];
    size_t length = drain(client.session, out, sizeof out);
    size_t wanted = unhex("505249202a20485454502f322e300d0a0d0a534d0d0a0d0a"
                          "000012 04 00 00000000 0004 00600000 0001 00010000 0002 00000000"
                          "000004 08 00 00000000 00ef0001",
        want, sizeof want);
    if (!check(length == wanted && memcmp(out, want, wanted) == 0))
        printf("  the client's first bytes: %zu\n", length);
    nghttp2_session_del(client.session);
    check(mem_now == 0);

    /* A request and an 8 MB response with a large header and trailers.
     * The client does not consume at first: the server stops at the
     * stream's window. */
    for (size_t i = 0; i < sizeof large; i++)
        large[i] = (char)('a' + i % 26);
    if (!check(client_new(&client, 1)))
        return;
    memset(&server, 0, sizeof server);
    nghttp2_session_callbacks *cb = callbacks();
    if (!check(cb && nghttp2_session_server_new3(&server.session, cb, &server, NULL, &counted) == 0)) {
        nghttp2_session_callbacks_del(cb);
        nghttp2_session_del(client.session);
        return;
    }
    nghttp2_session_callbacks_del(cb);
    check(nghttp2_submit_settings(server.session, NGHTTP2_FLAG_NONE, NULL, 0) == 0);
    server.body_left = 8 * 1024 * 1024;
    int32_t stream = submit_get(&client);
    check(stream == 1);
    check(pump(&client, &server));
    check(server.got_request == 1 && server.headers == 4);
    check(client.big_header_ok);
    check(client.data_bytes == STREAM_WINDOW);
    check(server.body_left == 8 * 1024 * 1024 - STREAM_WINDOW);
    /* The client reads it now, as libsoup does with its own window
     * updates. */
    check(nghttp2_session_consume(client.session, stream, client.data_bytes) == 0);
    client.consume = 1;
    check(pump(&client, &server));
    check(server.body_left == 0 && client.data_bytes == 8 * 1024 * 1024);
    check(client.closed == 0);
    /* The body ended with NO_END_STREAM: the trailers end it. */
    nghttp2_nv trailer = {(uint8_t *)"x-checksum", (uint8_t *)"ok", 10, 2, NGHTTP2_NV_FLAG_NONE};
    check(nghttp2_submit_trailer(server.session, server.response_stream, &trailer, 1) == 0);
    check(pump(&client, &server));
    uint32_t sum = 0;
    for (size_t left = 8 * 1024 * 1024; left > 0; left--)
        sum = sum * 31 + (uint8_t)(left * 7);
    check(client.data_sum == sum);
    check(client.closed == 1 && client.close_code == NGHTTP2_NO_ERROR);
    check(client.frames[NGHTTP2_HEADERS] == 2 && client.headers == 4);
    check(server.frames[NGHTTP2_SETTINGS] >= 1 && client.frames[NGHTTP2_SETTINGS] >= 1);
    nghttp2_session_del(client.session);
    nghttp2_session_del(server.session);
    check(mem_now == 0);
}

/* ---- part 4: hostile servers ---- */

#define HOSTILE_ROOM (8 * 1024 * 1024)
static uint8_t *hostile;

/* A client (client_new's, with LIMIT), its request sent if REQUEST, and
 * the server's first SETTINGS taken: ready for raw frames. */
static int ready(struct side *client, int limit, int request) {
    if (!client_new(client, limit))
        return 0;
    if (request && submit_get(client) != 1)
        return 0;
    drain(client->session, NULL, 0);
    uint8_t settings[9];
    put_frame(settings, 0, NGHTTP2_SETTINGS, 0, 0);
    return nghttp2_session_mem_recv2(client->session, settings, 9) == 9;
}

static nghttp2_ssize feed(struct side *client, const uint8_t *bytes, size_t length) {
    return nghttp2_session_mem_recv2(client->session, bytes, length);
}

static struct sent answer(struct side *client) {
    static uint8_t out[1 << 20];
    size_t length = drain(client->session, out, sizeof out);
    return frames_in(out, length < sizeof out ? length : sizeof out);
}

/* HEADERS for stream 1: :status 200, a 4000-byte entry put in the table,
 * references to it; 8 CONTINUATIONs of references, the last with
 * END_HEADERS: the most one header block can be under nghttp2's
 * CONTINUATION limit and the 16 KB frame size. */
static size_t bomb(uint8_t *out) {
    size_t n = put_frame(out, 16384, NGHTTP2_HEADERS, 0, 1);
    uint8_t *p = out + 9;
    size_t k = 0;
    p[k++] = 0x88;
    p[k++] = 0x40;
    p[k++] = 1;
    p[k++] = 'x';
    p[k++] = 0x7f;
    p[k++] = 0xa1;
    p[k++] = 0x1e;
    memset(p + k, 'v', 4000);
    k += 4000;
    memset(p + k, 0xbe, 16384 - k);
    for (int i = 0; i < 8; i++) {
        size_t at = n;
        n += put_frame(out + at, 16384, NGHTTP2_CONTINUATION, i == 7 ? NGHTTP2_FLAG_END_HEADERS : 0, 1);
        memset(out + at + 9, 0xbe, 16384);
    }
    return n;
}

static void part_hostile(void) {
    struct side client;
    struct sent sent;
    size_t n;

    /* The HPACK bomb as libsoup is today, with no header list limit: one
     * response gives the header callback over 500 MB of values. */
    check(ready(&client, 0, 1));
    mem_reset();
    n = bomb(hostile);
    check(feed(&client, hostile, n) == (nghttp2_ssize)n);
    check(client.header_bytes > (size_t)500 * 1024 * 1024);
    check(mem_peak < 512 * 1024);
    printf("  an HPACK bomb, no header list limit: %zu MB of header values in %zu fields\n",
        client.header_bytes >> 20, client.headers);
    nghttp2_session_del(client.session);

    /* With SETTINGS_MAX_HEADER_LIST_SIZE 256 KB: the stream is reset at
     * the limit; the connection lives. */
    check(ready(&client, 1, 1));
    n = bomb(hostile);
    check(feed(&client, hostile, n) == (nghttp2_ssize)n);
    check(client.header_bytes <= HEADER_LIST_LIMIT);
    sent = answer(&client);
    check(sent.rst == 1 && sent.rst_stream == 1 && sent.rst_code == NGHTTP2_PROTOCOL_ERROR && !sent.goaway);
    check(client.closed == 1);
    check(nghttp2_session_want_read(client.session));
    nghttp2_session_del(client.session);

    /* The CONTINUATION flood (CVE-2024-28182): HEADERS without
     * END_HEADERS, then empty CONTINUATIONs one at a time: the ninth is
     * refused. On a live stream, then on one the client reset before
     * (the CVE's case). */
    for (int reset = 0; reset < 2; reset++) {
        check(ready(&client, 0, 1));
        if (reset) {
            check(nghttp2_submit_rst_stream(client.session, NGHTTP2_FLAG_NONE, 1, NGHTTP2_CANCEL) == 0);
            drain(client.session, NULL, 0);
        }
        uint8_t frame[10];
        put_frame(frame, 1, NGHTTP2_HEADERS, 0, 1);
        frame[9] = 0x88;
        check(feed(&client, frame, 10) == 10);
        int refused_at = 0;
        for (int i = 1; i <= 100 && !refused_at; i++) {
            put_frame(frame, 0, NGHTTP2_CONTINUATION, 0, 1);
            nghttp2_ssize rv = feed(&client, frame, 9);
            if (rv < 0) {
                check(rv == NGHTTP2_ERR_TOO_MANY_CONTINUATIONS);
                refused_at = i;
            }
        }
        if (!check(refused_at == 9))
            printf("  continuation flood (reset %d): refused at %d\n", reset, refused_at);
        nghttp2_session_del(client.session);
    }

    /* A SETTINGS flood, the client's ACKs never taken: refused at the
     * outbound limit (1000 waiting). Then a PING flood, the same. */
    for (int ping = 0; ping < 2; ping++) {
        check(ready(&client, 0, 0));
        n = 0;
        for (int i = 0; i < 2000; i++) {
            size_t at = n;
            n += put_frame(hostile + at, ping ? 8 : 0, ping ? NGHTTP2_PING : NGHTTP2_SETTINGS, 0, 0);
            if (ping)
                memset(hostile + at + 9, i & 0xff, 8);
        }
        check(feed(&client, hostile, n) == NGHTTP2_ERR_FLOODED);
        nghttp2_session_del(client.session);
    }

    /* 33 SETTINGS entries in one frame (the limit is 32); 32 are taken. */
    for (int entries = 33; entries >= 32; entries--) {
        check(ready(&client, 0, 0));
        n = put_frame(hostile, (size_t)entries * 6, NGHTTP2_SETTINGS, 0, 0);
        for (int i = 0; i < entries; i++)
            memcpy(hostile + 9 + i * 6, "\x00\x03\x00\x00\x00\x64", 6); /* MAX_CONCURRENT_STREAMS 100 */
        check(feed(&client, hostile, n) == (nghttp2_ssize)n);
        sent = answer(&client);
        if (entries == 33)
            check(sent.goaway == 1 && sent.goaway_code == NGHTTP2_ENHANCE_YOUR_CALM &&
                  !nghttp2_session_want_read(client.session));
        else
            check(sent.goaway == 0 && nghttp2_session_want_read(client.session));
        nghttp2_session_del(client.session);
    }

    /* PUSH_PROMISE with push off (SETTINGS_ENABLE_PUSH 0, acknowledged
     * by the server). */
    check(ready(&client, 0, 1));
    n = put_frame(hostile, 0, NGHTTP2_SETTINGS, NGHTTP2_FLAG_ACK, 0);
    n += put_frame(hostile + n, 5, NGHTTP2_PUSH_PROMISE, NGHTTP2_FLAG_END_HEADERS, 1);
    memcpy(hostile + n - 5, "\x00\x00\x00\x02\x82", 5);
    feed(&client, hostile, n);
    sent = answer(&client);
    check(sent.goaway == 1 && sent.goaway_code == NGHTTP2_PROTOCOL_ERROR);
    nghttp2_session_del(client.session);
    /* Before the acknowledgement the client's setting is not in force
     * yet (RFC 9113 6.5.3): the promised stream is refused, not the
     * connection: the client's pending ENABLE_PUSH 0 cancels the promised
     * stream (RST_STREAM CANCEL). */
    check(ready(&client, 0, 1));
    n = put_frame(hostile, 5, NGHTTP2_PUSH_PROMISE, NGHTTP2_FLAG_END_HEADERS, 1);
    memcpy(hostile + 9, "\x00\x00\x00\x02\x82", 5);
    feed(&client, hostile, n);
    sent = answer(&client);
    check(!sent.goaway && sent.rst == 1 && sent.rst_stream == 2 && sent.rst_code == NGHTTP2_CANCEL);
    nghttp2_session_del(client.session);

    /* A frame past SETTINGS_MAX_FRAME_SIZE (16384). */
    check(ready(&client, 0, 1));
    n = put_frame(hostile, 16385, NGHTTP2_HEADERS, NGHTTP2_FLAG_END_HEADERS, 1);
    memset(hostile + 9, 0x88, 16385);
    feed(&client, hostile, n);
    sent = answer(&client);
    check(sent.goaway == 1 && sent.goaway_code == NGHTTP2_FRAME_SIZE_ERROR);
    nghttp2_session_del(client.session);

    /* The connection's send window past 2^31-1. */
    check(ready(&client, 0, 0));
    n = 0;
    for (int i = 0; i < 2; i++) {
        size_t at = n;
        n += put_frame(hostile + at, 4, NGHTTP2_WINDOW_UPDATE, 0, 0);
        memcpy(hostile + at + 9, "\x7f\xff\xff\xff", 4);
    }
    feed(&client, hostile, n);
    sent = answer(&client);
    check(sent.goaway == 1 && sent.goaway_code == NGHTTP2_FLOW_CONTROL_ERROR);
    nghttp2_session_del(client.session);

    /* DATA past the stream's window, the client never consuming: the
     * client's INITIAL_WINDOW_SIZE is in force once the server has
     * acknowledged it, so 384 frames (6 MB) are taken and the 385th is
     * refused. */
    check(ready(&client, 0, 1));
    n = put_frame(hostile, 0, NGHTTP2_SETTINGS, NGHTTP2_FLAG_ACK, 0);
    n += put_frame(hostile + n, 1, NGHTTP2_HEADERS, NGHTTP2_FLAG_END_HEADERS, 1);
    hostile[n - 1] = 0x88;
    for (size_t i = 0; i < STREAM_WINDOW / 16384 + 1; i++) {
        size_t at = n;
        n += put_frame(hostile + at, 16384, NGHTTP2_DATA, 0, 1);
        memset(hostile + at + 9, 'd', 16384);
    }
    feed(&client, hostile, n);
    sent = answer(&client);
    check((sent.goaway == 1 && sent.goaway_code == NGHTTP2_FLOW_CONTROL_ERROR) ||
          (sent.rst == 1 && sent.rst_code == NGHTTP2_FLOW_CONTROL_ERROR));
    if (!check(client.data_bytes == STREAM_WINDOW))
        printf("  DATA taken before the window was past: %zu\n", client.data_bytes);
    nghttp2_session_del(client.session);

    /* The server's first frame is not SETTINGS. */
    check(client_new(&client, 0));
    drain(client.session, NULL, 0);
    n = put_frame(hostile, 8, NGHTTP2_PING, 0, 0);
    memset(hostile + 9, 0, 8);
    feed(&client, hostile, n);
    sent = answer(&client);
    check(sent.goaway == 1 && sent.goaway_code == NGHTTP2_PROTOCOL_ERROR);
    nghttp2_session_del(client.session);
    check(mem_now == 0);

    /* Random frames after the server's SETTINGS: no crash, and no
     * session holds 1 MB. */
    size_t worst = 0;
    for (int round = 0; round < FUZZ_ROUNDS; round++) {
        if (!ready(&client, round & 1, (round & 2) != 0)) {
            nghttp2_session_del(client.session);
            continue;
        }
        mem_reset();
        n = 0;
        int count = 1 + (int)(next_random() % 16);
        for (int i = 0; i < count; i++) {
            size_t length = next_random() % 48;
            uint8_t type = (uint8_t)(next_random() % 11), flags = (uint8_t)next_random();
            int32_t stream = (int32_t)(next_random() % 6);
            size_t at = n;
            n += put_frame(hostile + at, length, type, flags, stream);
            for (size_t j = 0; j < length; j++)
                hostile[at + 9 + j] = (uint8_t)(next_random() % 4 == 0 ? 0x80 | next_random() : next_random());
        }
        if (round % 7 == 0)
            hostile[next_random() % n] ^= (uint8_t)(1u << (next_random() % 8));
        feed(&client, hostile, n);
        answer(&client);
        if (mem_peak > worst)
            worst = mem_peak;
        nghttp2_session_del(client.session);
    }
    check(mem_now == 0);
    check(worst < 1024 * 1024);
}

/* ---- part 5: upstream's tests ---- */

#ifndef NGHTTP2_TEST_HOST
static int run_upstream(const char *program) {
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    char *args[] = {(char *)(uintptr_t)program, "--no-fork", NULL};
    char *env[] = {NULL};
    pid_t child;
    int started = posix_spawn(&child, program, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

/* munit's summary: "N of N (100%) tests successful". */
static void upstream_summary(const char *program, int want) {
    FILE *f = fopen("upstream.out", "r");
    char line[512], summary[512] = "";
    int total = 0;
    while (f && fgets(line, sizeof line, f)) {
        if (strstr(line, "tests successful"))
            snprintf(summary, sizeof summary, "%s", line);
        total++;
    }
    int passed = -1, of = -2;
    int parsed = sscanf(summary, "%d of %d", &passed, &of) == 2;
    if (!check(parsed && passed == want && of == want)) {
        printf("  %s: %s", program, summary[0] ? summary : "no summary\n");
        if (f) {
            rewind(f);
            int lines = 0;
            while (fgets(line, sizeof line, f))
                if (++lines > total - 20)
                    printf("  | %s", line);
        }
    }
    if (f)
        fclose(f);
}

static void part_upstream(void) {
    check(run_upstream("./upstream/main") == 0);
    upstream_summary("main", 205);
    check(run_upstream("./upstream/failmalloc") == 0);
    upstream_summary("failmalloc", 5);
}
#endif

int main(void) {
    port_start();
    hostile = malloc(HOSTILE_ROOM);
    if (!check(hostile != NULL))
        return port_done();
    check(strcmp(nghttp2_version(0)->version_str, "1.72.0") == 0);
    part_hpack();
    part_hpack_refused();
    part_frames();
    part_hostile();
#ifndef NGHTTP2_TEST_HOST
    part_upstream();
#endif
    free(hostile);
    return port_done();
}
