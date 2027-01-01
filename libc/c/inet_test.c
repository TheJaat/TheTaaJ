/* inet_test.c - inet.c against this machine's own.
 *
 * Runs on the host. inet.c is compiled for the host and its names
 * changed (host_names: inet_pton to taaj_inet_pton), so that both sit
 * in one program. Then:
 *
 *   htons ... ntohl   every 16-bit value, and many 32-bit ones
 *   inet_ntop         every value of each byte
 *   inet_pton         texts chosen to be awkward; and the text of
 *                     every address inet_ntop wrote must come back as
 *                     the same address
 *   IPv6 (K36)        the same both ways: addresses with zeros in every
 *                     place (where "::" goes), with an IPv4 address in
 *                     them, and texts chosen to be awkward
 *
 * Built and run by `make libc-test`. */

#define _DEFAULT_SOURCE

#include <arpa/inet.h>
#include <errno.h>
#include <netdb.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

uint16_t taaj_htons(uint16_t value);
uint32_t taaj_htonl(uint32_t value);
uint16_t taaj_ntohs(uint16_t value);
uint32_t taaj_ntohl(uint32_t value);
in_addr_t taaj_inet_addr(const char *text);
int taaj_inet_aton(const char *text, struct in_addr *address);
char *taaj_inet_ntoa(struct in_addr address);
int taaj_inet_pton(int family, const char *text, void *address);
const char *taaj_inet_ntop(int family, const void *address, char *out, socklen_t size);
int taaj_getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_size,
                     char *service, socklen_t service_size, int flags);
/* TheTaaJ's netdb.h's, which glibc's need not equal. */
#define TAAJ_EAI_NONAME -2
#define TAAJ_EAI_FAMILY -6
#define TAAJ_EAI_OVERFLOW -12

static int checks, failures;

#define TAAJ_EAI_AGAIN -3

/* errno.h's errno is (*__errno_location()): this one here. */
static int taaj_errno;
int *taaj___errno_location(void)
{
    return &taaj_errno;
}

/* net/if.h's (cmake-2): no interface has a name here. */
unsigned int taaj_if_nametoindex(const char *name);
char *taaj_if_indextoname(unsigned int index, char *name);

/* What libc's Rust side does on TheTaaJ (dns6-1: /etc/hosts, then a
 * name server), made up here: 10.0.2.99 is taaj.test, ::1 localhost,
 * 10.0.2.98's name server does not answer; nothing else has a name. */
int __taaj_name_of(int family, const void *bytes, char *host, socklen_t host_size)
{
    static const unsigned char named[4] = { 10, 0, 2, 99 }, silent[4] = { 10, 0, 2, 98 };
    static const unsigned char loopback6[16] = { [15] = 1 };
    const char *name = NULL;
    if (family == AF_INET && memcmp(bytes, named, 4) == 0)
        name = "taaj.test";
    else if (family == AF_INET && memcmp(bytes, silent, 4) == 0)
        return TAAJ_EAI_AGAIN;
    else if (family == AF_INET6 && memcmp(bytes, loopback6, 16) == 0)
        name = "localhost";
    if (name == NULL)
        return TAAJ_EAI_NONAME;
    if (strlen(name) + 1 > host_size)
        return TAAJ_EAI_OVERFLOW;
    memcpy(host, name, strlen(name) + 1);
    return 0;
}

static void check(int passed, const char *what, const char *text)
{
    checks++;
    if (!passed) {
        failures++;
        if (failures < 20)
            fprintf(stderr, "inet: %s: %s\n", what, text);
    }
}

int main(void)
{
    for (uint32_t value = 0; value <= 0xffff; value++) {
        check(taaj_htons((uint16_t)value) == htons((uint16_t)value), "htons", "");
        check(taaj_ntohs((uint16_t)value) == ntohs((uint16_t)value), "ntohs", "");
    }
    for (uint64_t value = 0; value <= 0xffffffffu; value += 65537) {
        check(taaj_htonl((uint32_t)value) == htonl((uint32_t)value), "htonl", "");
        check(taaj_ntohl((uint32_t)value) == ntohl((uint32_t)value), "ntohl", "");
    }

    /* Each byte through every value, the others fixed. */
    for (int place = 0; place < 4; place++) {
        for (int value = 0; value < 256; value++) {
            unsigned char bytes[4] = {10, 0, 2, 15};
            bytes[place] = (unsigned char)value;
            char ours[INET_ADDRSTRLEN], theirs[INET_ADDRSTRLEN];
            check(taaj_inet_ntop(AF_INET, bytes, ours, sizeof ours) == ours, "inet_ntop returns its buffer", "");
            inet_ntop(AF_INET, bytes, theirs, sizeof theirs);
            check(strcmp(ours, theirs) == 0, "inet_ntop", theirs);
            unsigned char back[4] = {0};
            check(taaj_inet_pton(AF_INET, ours, back) == 1 && memcmp(back, bytes, 4) == 0, "inet_pton of inet_ntop", ours);
            struct in_addr address;
            memcpy(&address, bytes, 4);
            check(strcmp(taaj_inet_ntoa(address), theirs) == 0, "inet_ntoa", theirs);
        }
    }
    char small[INET_ADDRSTRLEN - 1];
    unsigned char biggest[4] = {255, 255, 255, 255};
    taaj_errno = 0;
    check(taaj_inet_ntop(AF_INET, biggest, small, sizeof small) == NULL && taaj_errno == ENOSPC, "inet_ntop with too little room: ENOSPC", "");
    taaj_errno = 0;
    check(taaj_inet_ntop(99, biggest, small, sizeof small) == NULL && taaj_errno == EAFNOSUPPORT, "inet_ntop of a family not known: EAFNOSUPPORT", "");
    /* Room for this address, if not for the longest (libc-conf-1). */
    unsigned char one_two[4] = {1, 2, 3, 4};
    char eight[8];
    check(taaj_inet_ntop(AF_INET, one_two, eight, sizeof eight) == eight && strcmp(eight, "1.2.3.4") == 0, "inet_ntop into just enough room", "");
    taaj_errno = 0;
    check(taaj_inet_ntop(AF_INET, one_two, eight, 7) == NULL && taaj_errno == ENOSPC, "inet_ntop one byte short: ENOSPC", "");

    /* Texts that are, and are not, addresses - as this machine's
     * inet_pton reads them (which is the strict reading). */
    const char *texts[] = {
        "10.0.2.2", "0.0.0.0", "255.255.255.255", "1.2.3.4", "010.0.2.2", "10.0.2.256", "10.0.2", "10.0.2.2.",
        "10.0.2.2.1", ".10.0.2.2", "10..2.2", "10.0.2.2 ", " 10.0.2.2", "10.0.2.-1", "10.0.2.0x2", "1000.0.2.2",
        "", "a.b.c.d", "10.0.2.2\n", "0255.0.0.1", "00.0.0.0", "999.0.0.0", "1.2.3.4x",
        /* POSIX's inet_addr forms (libc-conf-1): octal, hex, fewer parts. */
        "1.2.03.4", "1.2.0x33.4", "1.2.0XAB.4", "1.2.0xabcd", "1.0xabcdef", "0x01020304", "10.2", "10.0.513",
        "16909060", "0", "0x", "1.2.3.08", "4294967295", "4294967296", "1.16777216", "1.2.65536", "0xffffffff",
        "1.2.3.4.5", "1..2", "01.02.03.04", "1.2.3.0400",
    };
    for (size_t n = 0; n < sizeof texts / sizeof texts[0]; n++) {
        unsigned char ours[4] = {0}, theirs[4] = {0};
        int a = taaj_inet_pton(AF_INET, texts[n], ours), b = inet_pton(AF_INET, texts[n], theirs);
        check(a == b && memcmp(ours, theirs, 4) == 0, "inet_pton", texts[n]);
        /* inet_aton and inet_addr against the host's, but for text
         * ending in white space: glibc stops there, musl and this
         * library take it for no address. */
        size_t length = strlen(texts[n]);
        if (length > 0 && (texts[n][length - 1] == ' ' || texts[n][length - 1] == '\n'))
            continue;
        struct in_addr address = {0}, host_address = {0};
        int c = taaj_inet_aton(texts[n], &address), d = inet_aton(texts[n], &host_address);
        check(c == d && (c == 0 || address.s_addr == host_address.s_addr), "inet_aton", texts[n]);
        check(taaj_inet_addr(texts[n]) == inet_addr(texts[n]), "inet_addr", texts[n]);
    }
    check(taaj_inet_pton(99, "10.0.2.2", small) == -1, "inet_pton of a family not known", "");
    taaj_errno = 0;
    check(taaj_if_nametoindex("lo") == 0 && taaj_errno == ENXIO, "if_nametoindex: no such interface", "lo");
    taaj_errno = 0;
    check(taaj_if_indextoname(1, small) == NULL && taaj_errno == ENXIO, "if_indextoname: no such interface", "1");

    /* IPv6: every pattern of zero and non-zero groups (256), each with
     * a few values - where "::" goes, and what is written - and the
     * same with ::ffff: and with 96 zero bits in front. */
    const unsigned values[] = {1, 0xabcd, 0x10, 0xffff};
    for (int pattern = 0; pattern < 256; pattern++) {
        for (int v = 0; v < 4; v++) {
            for (int mapped = 0; mapped < 3; mapped++) {
                unsigned char bytes[16] = {0};
                for (int n = 0; n < 8; n++) {
                    unsigned value = (pattern >> n) & 1 ? values[(v + n) % 4] : 0;
                    bytes[2 * n] = (unsigned char)(value >> 8);
                    bytes[2 * n + 1] = (unsigned char)value;
                }
                if (mapped) {
                    memset(bytes, 0, 10);
                    bytes[10] = bytes[11] = mapped == 1 ? 0xff : 0;
                }
                char ours[INET6_ADDRSTRLEN], theirs[INET6_ADDRSTRLEN];
                check(taaj_inet_ntop(AF_INET6, bytes, ours, sizeof ours) == ours, "inet_ntop (IPv6) returns its buffer", "");
                inet_ntop(AF_INET6, bytes, theirs, sizeof theirs);
                check(strcmp(ours, theirs) == 0, "inet_ntop (IPv6)", theirs);
                unsigned char back[16] = {0};
                check(taaj_inet_pton(AF_INET6, theirs, back) == 1 && memcmp(back, bytes, 16) == 0, "inet_pton (IPv6) of inet_ntop", theirs);
            }
        }
    }
    char short6[INET6_ADDRSTRLEN - 1];
    unsigned char any6[16] = {0};
    /* Room for "::", if not for the longest (libc-conf-1, as glibc):
     * written; two bytes are one too few. */
    check(taaj_inet_ntop(AF_INET6, any6, short6, sizeof short6) == short6 && strcmp(short6, "::") == 0, "inet_ntop (IPv6) into room for this address", "");
    taaj_errno = 0;
    check(taaj_inet_ntop(AF_INET6, any6, short6, 2) == NULL && taaj_errno == ENOSPC, "inet_ntop (IPv6) with too little room: ENOSPC", "");
    const char *texts6[] = {
        "::", "::1", "1::", "1::2", "fe80::5054:ff:fe12:3456", "FE80::5054:FF:FE12:3456", "2001:db8:0:0:8:800:200c:417a", "::ffff:10.0.2.15",
        "::10.0.2.15", "1:2:3:4:5:6:1.2.3.4", "1:2:3:4:5:6:7::", "::2:3:4:5:6:7:8", "1:2:3:4:5:6:7:8", "0:0:0:0:0:0:0:0", "00001::",
        ":", ":::", "1:2:3:4:5:6:7", "1:2:3:4:5:6:7:8:9", "1::2::3", "12345::", "g::", "1:2:3:4:5:6:7:8::", "::1:2:3:4:5:6:7:8",
        "1.2.3.4::", "::1.2.3", ":1::", "1::2:", "fe80::1%eth0", " ::1", "::1 ", "1:2:3:4:5:6:7:1.2.3.4", "::01.2.3.4", "::1.2.3.256",
        "::ffff:1.2.3.4:5", "1:::2", "", "0x1::", "::-1", "1:2:3:4:5::6:7:8",
    };
    for (size_t n = 0; n < sizeof texts6 / sizeof texts6[0]; n++) {
        unsigned char ours[16] = {0}, theirs[16] = {0};
        int a = taaj_inet_pton(AF_INET6, texts6[n], ours), b = inet_pton(AF_INET6, texts6[n], theirs);
        check(a == b && memcmp(ours, theirs, 16) == 0, "inet_pton (IPv6)", texts6[n]);
    }

    /* getnameinfo, numbers only: as glibc's with NI_NUMERICHOST and
     * NI_NUMERICSERV, for IPv4 and IPv6 addresses and ports. */
    const char *hosts[] = { "0.0.0.0", "10.0.2.15", "255.255.255.255", "::", "::1", "fe80::1:2", "2001:db8::ff00:42:8329", "::ffff:1.2.3.4" };
    const unsigned ports[] = { 0, 1, 22, 80, 9418, 65535 };
    for (size_t h = 0; h < sizeof hosts / sizeof hosts[0]; h++) {
        for (size_t p = 0; p < sizeof ports / sizeof ports[0]; p++) {
            struct sockaddr_storage storage;
            memset(&storage, 0, sizeof storage);
            socklen_t length;
            if (strchr(hosts[h], ':')) {
                struct sockaddr_in6 *in = (struct sockaddr_in6 *)&storage;
                in->sin6_family = AF_INET6;
                in->sin6_port = htons((uint16_t)ports[p]);
                inet_pton(AF_INET6, hosts[h], &in->sin6_addr);
                length = sizeof *in;
            } else {
                struct sockaddr_in *in = (struct sockaddr_in *)&storage;
                in->sin_family = AF_INET;
                in->sin_port = htons((uint16_t)ports[p]);
                inet_pton(AF_INET, hosts[h], &in->sin_addr);
                length = sizeof *in;
            }
            char host[NI_MAXHOST], service[NI_MAXSERV], their_host[NI_MAXHOST], their_service[NI_MAXSERV];
            int ours = taaj_getnameinfo((struct sockaddr *)&storage, length, host, sizeof host, service, sizeof service, NI_NUMERICHOST | NI_NUMERICSERV);
            int theirs = getnameinfo((struct sockaddr *)&storage, length, their_host, sizeof their_host, their_service, sizeof their_service, NI_NUMERICHOST | NI_NUMERICSERV);
            check(ours == 0 && theirs == 0 && strcmp(host, their_host) == 0 && strcmp(service, their_service) == 0, "getnameinfo", hosts[h]);
        }
    }
    {
        struct sockaddr_in in;
        memset(&in, 0, sizeof in);
        in.sin_family = AF_INET;
        in.sin_port = htons(9418);
        inet_pton(AF_INET, "192.168.100.200", &in.sin_addr);
        char host[NI_MAXHOST], tight[15], service[5], small[4];
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, tight, sizeof tight, NULL, 0, 0) == TAAJ_EAI_OVERFLOW, "getnameinfo: a host buffer one too small", "");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, NULL, 0, small, sizeof small, 0) == TAAJ_EAI_OVERFLOW, "getnameinfo: a service buffer one too small", "");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, NULL, 0, service, sizeof service, 0) == 0 && strcmp(service, "9418") == 0, "getnameinfo: the service alone", "");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, NI_NAMEREQD) == TAAJ_EAI_NONAME, "getnameinfo: a name required, none looked up", "");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in - 1, host, sizeof host, NULL, 0, 0) == TAAJ_EAI_FAMILY, "getnameinfo: an address too short", "");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, NULL, 0, NULL, 0, 0) == TAAJ_EAI_NONAME, "getnameinfo: nothing asked", "");
        in.sin_family = 99;
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, 0) == TAAJ_EAI_FAMILY, "getnameinfo: a family not known", "");
    }

    /* getnameinfo with names (dns6-1): the name when there is one; the
     * numbers when there is none, or NI_NUMERICHOST; with NI_NAMEREQD,
     * no name is EAI_NONAME, and a name server that did not answer
     * EAI_AGAIN; a name that does not fit is EAI_OVERFLOW. */
    {
        struct sockaddr_in in;
        memset(&in, 0, sizeof in);
        in.sin_family = AF_INET;
        in.sin_port = htons(80);
        char host[NI_MAXHOST], service[NI_MAXSERV], small[8];
        inet_pton(AF_INET, "10.0.2.99", &in.sin_addr);
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, service, sizeof service, 0) == 0 && strcmp(host, "taaj.test") == 0 && strcmp(service, "80") == 0, "getnameinfo: a name", "10.0.2.99");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, NI_NAMEREQD) == 0 && strcmp(host, "taaj.test") == 0, "getnameinfo: a name required, and found", "10.0.2.99");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, NI_NUMERICHOST) == 0 && strcmp(host, "10.0.2.99") == 0, "getnameinfo: numbers asked for", "10.0.2.99");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, small, sizeof small, NULL, 0, 0) == TAAJ_EAI_OVERFLOW, "getnameinfo: a name that does not fit", "10.0.2.99");
        inet_pton(AF_INET, "10.0.2.98", &in.sin_addr);
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, 0) == 0 && strcmp(host, "10.0.2.98") == 0, "getnameinfo: no answer, so the numbers", "10.0.2.98");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, NI_NAMEREQD) == TAAJ_EAI_AGAIN, "getnameinfo: no answer, a name required", "10.0.2.98");
        inet_pton(AF_INET, "10.0.2.96", &in.sin_addr);
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, 0) == 0 && strcmp(host, "10.0.2.96") == 0, "getnameinfo: no name, the numbers", "10.0.2.96");
        check(taaj_getnameinfo((struct sockaddr *)&in, sizeof in, host, sizeof host, NULL, 0, NI_NAMEREQD) == TAAJ_EAI_NONAME, "getnameinfo: no name, a name required", "10.0.2.96");
        struct sockaddr_in6 in6;
        memset(&in6, 0, sizeof in6);
        in6.sin6_family = AF_INET6;
        inet_pton(AF_INET6, "::1", &in6.sin6_addr);
        check(taaj_getnameinfo((struct sockaddr *)&in6, sizeof in6, host, sizeof host, NULL, 0, NI_NAMEREQD) == 0 && strcmp(host, "localhost") == 0, "getnameinfo: IPv6's name", "::1");
    }

    if (failures) {
        fprintf(stderr, "inet-test: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("inet-test: all %d checks passed\n", checks);
    return 0;
}
