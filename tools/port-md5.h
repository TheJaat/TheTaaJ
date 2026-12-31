/* port-md5.h - MD5 (RFC 1321) for the library ports' test programs
 * (webkit-1): the releases' own test suites give their known answers as
 * MD5 sums, so a test on TheTaaJ compares with those. Not for anything
 * that needs a secure hash.
 *
 *   port_md5_init(&m); port_md5_update(&m, data, size)...;
 *   port_md5_hex(&m, out)   out: 33 bytes, lowercase hex and a 0 */
#ifndef PORT_MD5_H
#define PORT_MD5_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

struct port_md5 {
    uint32_t state[4];
    uint64_t length;
    unsigned char block[64];
    size_t used;
};

static uint32_t port_md5_rotate(uint32_t x, int n) {
    return (x << n) | (x >> (32 - n));
}

static void port_md5_block(struct port_md5 *m, const unsigned char *p) {
    static const uint32_t K[64] = {
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    };
    static const int R[64] = {
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    };
    uint32_t w[16];
    for (int i = 0; i < 16; i++)
        w[i] = (uint32_t)p[4 * i] | (uint32_t)p[4 * i + 1] << 8 | (uint32_t)p[4 * i + 2] << 16 | (uint32_t)p[4 * i + 3] << 24;
    uint32_t a = m->state[0], b = m->state[1], c = m->state[2], d = m->state[3];
    for (int i = 0; i < 64; i++) {
        uint32_t f;
        int g;
        if (i < 16) {
            f = (b & c) | (~b & d);
            g = i;
        } else if (i < 32) {
            f = (d & b) | (~d & c);
            g = (5 * i + 1) % 16;
        } else if (i < 48) {
            f = b ^ c ^ d;
            g = (3 * i + 5) % 16;
        } else {
            f = c ^ (b | ~d);
            g = (7 * i) % 16;
        }
        uint32_t next = d;
        d = c;
        c = b;
        b = b + port_md5_rotate(a + f + K[i] + w[g], R[i]);
        a = next;
    }
    m->state[0] += a;
    m->state[1] += b;
    m->state[2] += c;
    m->state[3] += d;
}

static void port_md5_init(struct port_md5 *m) {
    m->state[0] = 0x67452301;
    m->state[1] = 0xefcdab89;
    m->state[2] = 0x98badcfe;
    m->state[3] = 0x10325476;
    m->length = 0;
    m->used = 0;
}

static void port_md5_update(struct port_md5 *m, const void *data, size_t size) {
    const unsigned char *p = data;
    m->length += size;
    while (size > 0) {
        size_t take = 64 - m->used < size ? 64 - m->used : size;
        memcpy(m->block + m->used, p, take);
        m->used += take;
        p += take;
        size -= take;
        if (m->used == 64) {
            port_md5_block(m, m->block);
            m->used = 0;
        }
    }
}

static void port_md5_hex(struct port_md5 *m, char out[33]) {
    uint64_t bits = m->length * 8;
    unsigned char pad = 0x80;
    port_md5_update(m, &pad, 1);
    pad = 0;
    while (m->used != 56)
        port_md5_update(m, &pad, 1);
    unsigned char size[8];
    for (int i = 0; i < 8; i++)
        size[i] = (unsigned char)(bits >> (8 * i));
    port_md5_update(m, size, 8);
    for (int i = 0; i < 16; i++) {
        unsigned char byte = (unsigned char)(m->state[i / 4] >> (8 * (i % 4)));
        out[2 * i] = "0123456789abcdef"[byte >> 4];
        out[2 * i + 1] = "0123456789abcdef"[byte & 15];
    }
    out[32] = 0;
}

#endif
