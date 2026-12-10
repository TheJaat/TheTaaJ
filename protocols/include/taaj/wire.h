/* What TheTaaJ's written-out protocols (protocols/include/taaj/NAME.h,
 * K151) are made of: each field put into a message at *at, little-endian.
 * Each returns 1, or 0 if it does not fit in `room`. */
#ifndef TAAJ_WIRE_H
#define TAAJ_WIRE_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

static inline int taaj_put(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length)
{
    if (length > room || *at > room - length)
        return 0;
    memcpy(out + *at, bytes, length);
    *at += length;
    return 1;
}

static inline int taaj_put_le(unsigned char *out, size_t room, size_t *at, uint64_t value, size_t size)
{
    unsigned char bytes[8];
    for (size_t n = 0; n < size; n++)
        bytes[n] = (unsigned char)(value >> (8 * n));
    return taaj_put(out, room, at, bytes, size);
}

static inline int taaj_put_u8(unsigned char *out, size_t room, size_t *at, uint8_t value) { return taaj_put_le(out, room, at, value, 1); }
static inline int taaj_put_u16(unsigned char *out, size_t room, size_t *at, uint16_t value) { return taaj_put_le(out, room, at, value, 2); }
static inline int taaj_put_u32(unsigned char *out, size_t room, size_t *at, uint32_t value) { return taaj_put_le(out, room, at, value, 4); }
static inline int taaj_put_u64(unsigned char *out, size_t room, size_t *at, uint64_t value) { return taaj_put_le(out, room, at, value, 8); }
static inline int taaj_put_i64(unsigned char *out, size_t room, size_t *at, int64_t value) { return taaj_put_le(out, room, at, (uint64_t)value, 8); }

static inline int taaj_put_bytes8(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length)
{
    return length <= 255 && taaj_put_u8(out, room, at, (uint8_t)length) && taaj_put(out, room, at, bytes, length);
}
static inline int taaj_put_text8(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length) { return taaj_put_bytes8(out, room, at, bytes, length); }
static inline int taaj_put_text16(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length)
{
    return length <= 65535 && taaj_put_u16(out, room, at, (uint16_t)length) && taaj_put(out, room, at, bytes, length);
}
static inline int taaj_put_bytes(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length) { return taaj_put(out, room, at, bytes, length); }
static inline int taaj_put_text(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length) { return taaj_put(out, room, at, bytes, length); }
static inline int taaj_put_words(unsigned char *out, size_t room, size_t *at, const void *bytes, size_t length) { return taaj_put(out, room, at, bytes, length); }

#endif
