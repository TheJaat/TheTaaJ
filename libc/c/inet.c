/* inet.c - numbers in network order, and IPv4 and IPv6 addresses as
 * text (arpa/inet.h).
 *
 * Pure arithmetic: nothing here asks the system for anything, so the
 * file is also compiled for the host and every answer compared with
 * the host's own (inet_test.c, `make libc-test`). */

#include <arpa/inet.h>
#include <errno.h>
#include <netdb.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

/* Turning a number round does not depend on which way round this CPU
 * keeps it: the bytes are taken by arithmetic, not from memory. Going
 * there and coming back are the same operation. Turned round on a CPU
 * that keeps the least significant byte first - every CPU here but
 * s390x (K172), which keeps network order already. */
#define TAAJ_NETWORK_ORDER (__BYTE_ORDER__ == __ORDER_BIG_ENDIAN__)

uint16_t htons(uint16_t value)
{
    if (TAAJ_NETWORK_ORDER)
        return value;
    return (uint16_t)((value >> 8) | (value << 8));
}

uint32_t htonl(uint32_t value)
{
    if (TAAJ_NETWORK_ORDER)
        return value;
    return (value >> 24) | ((value >> 8) & 0xff00) | ((value << 8) & 0xff0000) | (value << 24);
}

uint16_t ntohs(uint16_t value)
{
    return htons(value);
}

uint32_t ntohl(uint32_t value)
{
    return htonl(value);
}

/* Four decimal numbers from 0 to 255 with dots between them and
 * nothing else, none with a 0 in front: the bytes, in order. (The C library on Linux also
 * reads older shorter forms - "10.2" for 10.0.0.2 - and octal and
 * hex; inet_pton does not, and nor does this. A program that writes
 * an address writes it this way.) */
static int parse(const char *text, unsigned char bytes[4])
{
    for (int part = 0; part < 4; part++) {
        if (part > 0 && *text++ != '.')
            return 0;
        if (*text < '0' || *text > '9')
            return 0;
        unsigned value = 0;
        int digits = 0;
        while (*text >= '0' && *text <= '9') {
            /* No 0 in front of another digit: older readers took
             * "010" for octal - eight - and newer ones for ten. Text
             * two programs would read differently is no address. */
            if (digits == 1 && value == 0)
                return 0;
            value = value * 10 + (unsigned)(*text++ - '0');
            if (++digits > 3 || value > 255)
                return 0;
        }
        bytes[part] = (unsigned char)value;
    }
    return *text == '\0';
}

/* An IPv6 address (K36, RFC 4291 2.2): eight groups of one to four hex
 * digits with colons between, "::" once at most for one or more groups
 * of zeros, and the last 32 bits perhaps an IPv4 address written as
 * one ("::ffff:10.0.2.15"). */
static int parse6(const char *text, unsigned char bytes[16])
{
    unsigned groups[8];
    int count = 0, gap = -1;
    if (text[0] == ':') {
        if (text[1] != ':')
            return 0;
        text++;
    }
    while (*text != '\0') {
        if (*text == ':') {
            /* "::" - a second is two places the zeros could be. */
            if (gap >= 0)
                return 0;
            gap = count;
            text++;
            if (*text == '\0')
                break;
            continue;
        }
        /* An IPv4 address: the last thing there is, in two groups. */
        const char *dot = text;
        while ((*dot >= '0' && *dot <= '9'))
            dot++;
        if (*dot == '.') {
            unsigned char four[4];
            if (count > 6 || !parse(text, four))
                return 0;
            groups[count++] = (unsigned)(four[0] << 8 | four[1]);
            groups[count++] = (unsigned)(four[2] << 8 | four[3]);
            text += strlen(text);
            break;
        }
        unsigned value = 0;
        int digits = 0;
        for (;; text++) {
            int digit;
            if (*text >= '0' && *text <= '9')
                digit = *text - '0';
            else if (*text >= 'a' && *text <= 'f')
                digit = *text - 'a' + 10;
            else if (*text >= 'A' && *text <= 'F')
                digit = *text - 'A' + 10;
            else
                break;
            if (++digits > 4)
                return 0;
            value = value * 16 + (unsigned)digit;
        }
        if (digits == 0 || count == 8)
            return 0;
        groups[count++] = value;
        if (*text == ':') {
            text++;
            /* A colon at the end, after a group, is not one. */
            if (*text == '\0')
                return 0;
            if (*text == ':') {
                if (gap >= 0)
                    return 0;
                gap = count;
                text++;
            }
        } else if (*text != '\0') {
            return 0;
        }
    }
    if (gap < 0 ? count != 8 : count > 7)
        return 0;
    /* The groups after the gap go to the end. */
    unsigned full[8] = {0};
    int after = gap < 0 ? 0 : count - gap;
    for (int n = 0; n < count - after; n++)
        full[n] = groups[n];
    for (int n = 0; n < after; n++)
        full[8 - after + n] = groups[gap + n];
    for (int n = 0; n < 8; n++) {
        bytes[2 * n] = (unsigned char)(full[n] >> 8);
        bytes[2 * n + 1] = (unsigned char)full[n];
    }
    return 1;
}

int inet_pton(int family, const char *text, void *address)
{
    if (family == AF_INET6) {
        unsigned char bytes[16];
        if (text == NULL || !parse6(text, bytes))
            return 0;
        unsigned char *out = address;
        for (int n = 0; n < 16; n++)
            out[n] = bytes[n];
        return 1;
    }
    if (family != AF_INET) {
        errno = EAFNOSUPPORT; /* POSIX */
        return -1;
    }
    unsigned char bytes[4];
    if (text == NULL || !parse(text, bytes))
        return 0;
    unsigned char *out = address;
    for (int n = 0; n < 4; n++)
        out[n] = bytes[n];
    return 1;
}

/* inet_aton and inet_addr read what POSIX's inet_addr says
 * (libc-conf-1): one to four numbers with dots between, each as C
 * writes a number - decimal, octal after a 0, hex after 0x - the last
 * filling the bytes left: "a" all four, "a.b" a byte then three, "a.b.c"
 * two then two. So "1.2.03.4" is 1.2.3.4 and "10.2" 10.0.0.2, as every
 * C library reads them; inet_pton keeps the strict reading above. Text
 * after the address, even a space, makes it none (as musl). */
int inet_aton(const char *text, struct in_addr *address)
{
    if (text == NULL)
        return 0;
    /* 64 bits, so a part past 32 bits is seen before it wraps - on
     * i686, ARMv7 and RV32 too, where long is 32. */
    uint64_t parts[4];
    int count = 0;
    for (;;) {
        if (*text < '0' || *text > '9')
            return 0;
        uint64_t value = 0, base = 10;
        if (*text == '0') {
            base = 8;
            text++;
            if (*text == 'x' || *text == 'X') {
                base = 16;
                text++;
                if (!((*text >= '0' && *text <= '9') || ((*text | 32) >= 'a' && (*text | 32) <= 'f')))
                    return 0;
            }
        }
        for (;; text++) {
            unsigned digit;
            if (*text >= '0' && *text <= '9')
                digit = (unsigned)(*text - '0');
            else if (base == 16 && (*text | 32) >= 'a' && (*text | 32) <= 'f')
                digit = (unsigned)((*text | 32) - 'a' + 10);
            else
                break;
            if (digit >= base)
                return 0; /* an 8 or 9 in an octal number */
            value = value * base + digit;
            if (value > 0xffffffffu)
                return 0;
        }
        parts[count++] = value;
        if (*text == '\0')
            break;
        if (*text != '.' || count == 4)
            return 0;
        text++;
    }
    /* Each part but the last a byte; the last fills what is left. */
    uint64_t result = 0;
    for (int n = 0; n < count - 1; n++) {
        if (parts[n] > 255)
            return 0;
        result |= parts[n] << (24 - 8 * n);
    }
    uint64_t last = parts[count - 1];
    if (count > 1 && last >> (8 * (4 - (count - 1))) != 0)
        return 0;
    result |= last;
    if (address != NULL) {
        unsigned char *out = (unsigned char *)&address->s_addr;
        for (int n = 0; n < 4; n++)
            out[n] = (unsigned char)(result >> (24 - 8 * n));
    }
    return 1;
}

in_addr_t inet_addr(const char *text)
{
    struct in_addr parsed;
    return inet_aton(text, &parsed) ? parsed.s_addr : INADDR_NONE;
}

/* An IPv4 address as dotted decimal: at most 15 characters. */
static void ntop4(const unsigned char *bytes, char *out)
{
    char *at = out;
    for (int n = 0; n < 4; n++) {
        if (n > 0)
            *at++ = '.';
        unsigned value = bytes[n];
        if (value >= 100)
            *at++ = (char)('0' + value / 100);
        if (value >= 10)
            *at++ = (char)('0' + value / 10 % 10);
        *at++ = (char)('0' + value % 10);
    }
    *at = '\0';
}

/* An IPv6 address as RFC 5952 writes it, which is what glibc writes:
 * lower case, no zeros in front, the longest run of two or more zero
 * groups (the first of two as long) as "::"; and an IPv4 address at the
 * end, written as one, after ::ffff: or after 96 zero bits (not :: and
 * ::1). */
static const char *ntop6(const unsigned char *bytes, char *out, socklen_t size)
{
    if (size < INET6_ADDRSTRLEN)
        return NULL;
    unsigned groups[8];
    for (int n = 0; n < 8; n++)
        groups[n] = (unsigned)(bytes[2 * n] << 8 | bytes[2 * n + 1]);
    int best = -1, best_length = 0;
    for (int n = 0; n < 8;) {
        if (groups[n] != 0) {
            n++;
            continue;
        }
        int start = n;
        while (n < 8 && groups[n] == 0)
            n++;
        if (n - start > best_length) {
            best = start;
            best_length = n - start;
        }
    }
    if (best_length < 2)
        best = -1;
    char *at = out;
    for (int n = 0; n < 8; n++) {
        if (n == best) {
            *at++ = ':';
            if (n + best_length == 8)
                *at++ = ':';
            n += best_length - 1;
            continue;
        }
        if (n > 0)
            *at++ = ':';
        /* The last two groups as an IPv4 address. */
        if (n == 6 && best == 0 && (best_length == 6 || (best_length == 5 && groups[5] == 0xffff))) {
            inet_ntop(AF_INET, bytes + 12, at, (socklen_t)(size - (socklen_t)(at - out)));
            return out;
        }
        static const char hex[] = "0123456789abcdef";
        int shift = 12;
        while (shift > 0 && (groups[n] >> shift) == 0)
            shift -= 4;
        for (; shift >= 0; shift -= 4)
            *at++ = hex[(groups[n] >> shift) & 15];
    }
    *at = '\0';
    return out;
}

const char *inet_ntop(int family, const void *address, char *out, socklen_t size)
{
    /* Written in full first, then copied if it fits: POSIX's ENOSPC is
     * for a result that does not fit, not a buffer under the longest. */
    char text[INET6_ADDRSTRLEN];
    if (family == AF_INET6) {
        ntop6(address, text, sizeof text);
    } else if (family == AF_INET) {
        ntop4(address, text);
    } else {
        errno = EAFNOSUPPORT;
        return NULL;
    }
    size_t length = strlen(text);
    if (out == NULL || length >= size) {
        errno = ENOSPC;
        return NULL;
    }
    memcpy(out, text, length + 1);
    return out;
}

const struct in6_addr in6addr_any = IN6ADDR_ANY_INIT;
const struct in6_addr in6addr_loopback = IN6ADDR_LOOPBACK_INIT;

char *inet_ntoa(struct in_addr address)
{
    static char text[INET_ADDRSTRLEN];
    inet_ntop(AF_INET, &address, text, sizeof text);
    return text;
}

/* ---- getnameinfo (netdb.h) ---- */

/* The address's name (dns6-1, libc/src/netdb.rs): /etc/hosts's, as the
 * network service reads it, then a name server's (PTR). 0 and the name
 * in `host`; EAI_NONAME if it has none; EAI_OVERFLOW if it does not fit;
 * EAI_AGAIN or EAI_FAIL if no name server could say. */
int __taaj_name_of(int family, const void *bytes, char *host, socklen_t host_size);

int getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_size,
                char *service, socklen_t service_size, int flags)
{
    if (address == NULL || (host == NULL && service == NULL))
        return EAI_NONAME;
    const void *bytes;
    unsigned port;
    if (address->sa_family == AF_INET && length >= (socklen_t)sizeof(struct sockaddr_in)) {
        const struct sockaddr_in *in = (const struct sockaddr_in *)address;
        bytes = &in->sin_addr;
        port = ntohs(in->sin_port);
    } else if (address->sa_family == AF_INET6 && length >= (socklen_t)sizeof(struct sockaddr_in6)) {
        const struct sockaddr_in6 *in = (const struct sockaddr_in6 *)address;
        bytes = &in->sin6_addr;
        port = ntohs(in->sin6_port);
    } else {
        return EAI_FAMILY;
    }
    if (host != NULL && host_size > 0) {
        /* Its name, unless only numbers are asked for; the numbers if it
         * has none - or an error, if a name is required (NI_NAMEREQD),
         * or the name found does not fit. */
        int named = (flags & NI_NUMERICHOST) ? EAI_NONAME : __taaj_name_of(address->sa_family, bytes, host, host_size);
        if (named == EAI_OVERFLOW || (named != 0 && (flags & NI_NAMEREQD)))
            return named;
        if (named != 0) {
            /* inet_ntop wants room for the longest address: written to a
             * buffer that has it, and copied if it fits. */
            char text[INET6_ADDRSTRLEN];
            if (inet_ntop(address->sa_family, bytes, text, sizeof text) == NULL)
                return EAI_FAMILY;
            size_t needed = strlen(text) + 1;
            if (needed > host_size)
                return EAI_OVERFLOW;
            memcpy(host, text, needed);
        }
    }
    if (service != NULL && service_size > 0) {
        char digits[6];
        size_t count = 0;
        do {
            digits[count++] = (char)('0' + port % 10);
            port /= 10;
        } while (port != 0);
        if (count + 1 > service_size)
            return EAI_OVERFLOW;
        for (size_t n = 0; n < count; n++)
            service[n] = digits[count - 1 - n];
        service[count] = '\0';
    }
    return 0;
}

/* ---- getservbyname (webkit-1: GLib's service names) ---------------- */

/* The names libc/src/netdb.rs's port_of gives getaddrinfo, the same
 * ports (clib checks that the two agree), for TCP and UDP. */
static char *no_aliases[] = { NULL };
#define NET_PORT(port) (int)(TAAJ_NETWORK_ORDER ? (port) : (((port) >> 8) | (((port) & 0xff) << 8)))
#define SERVICE(name, port) \
    { { (char *)name, no_aliases, NET_PORT(port), (char *)"tcp" }, \
      { (char *)name, no_aliases, NET_PORT(port), (char *)"udp" } }
static struct servent services[][2] = {
    SERVICE("ftp", 21), SERVICE("ssh", 22), SERVICE("telnet", 23), SERVICE("smtp", 25),
    SERVICE("domain", 53), SERVICE("http", 80), SERVICE("ntp", 123), SERVICE("https", 443),
};

struct servent *getservbyname(const char *name, const char *proto)
{
    int which;
    if (name == NULL)
        return NULL;
    if (proto == NULL || strcmp(proto, "tcp") == 0)
        which = 0;
    else if (strcmp(proto, "udp") == 0)
        which = 1;
    else
        return NULL;
    for (size_t n = 0; n < sizeof services / sizeof services[0]; n++)
        if (strcmp(services[n][which].s_name, name) == 0)
            return &services[n][which];
    return NULL;
}

/* ---- net/if.h (cmake-2: libuv's uv_if_indextoname) ----------------- */

#include <errno.h>
#include <net/if.h>
#include <stdlib.h>

/* No interface is known by name here (net/if.h says why). */
unsigned int if_nametoindex(const char *name)
{
    (void)name;
    errno = ENXIO;
    return 0;
}

char *if_indextoname(unsigned int index, char *name)
{
    (void)index;
    (void)name;
    errno = ENXIO;
    return NULL;
}

struct if_nameindex *if_nameindex(void)
{
    struct if_nameindex *list = calloc(1, sizeof *list); /* the end alone */
    if (!list)
        errno = ENOBUFS;
    return list;
}

void if_freenameindex(struct if_nameindex *list)
{
    free(list);
}
