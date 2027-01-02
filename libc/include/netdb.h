/* netdb.h - names to addresses (K31): getaddrinfo, freeaddrinfo,
 * gai_strerror; addresses to names (dns6-1): getnameinfo; and POSIX's
 * gethostbyname and gethostbyaddr. IPv4 and IPv6 (K36, dns6-1).
 *
 * A name is looked up in /etc/hosts (hosts-1), then by the name server
 * DHCP named (or QEMU's, 10.0.2.3) - A and AAAA records, and PTR for an
 * address's name; the environment's TAAJ_NAMESERVER, "ADDRESS" or
 * "ADDRESS:PORT", names another. An address written as one, and
 * "localhost", are not looked up. */
#ifndef _NETDB_H
#define _NETDB_H

#include <sys/socket.h>
#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

struct addrinfo {
    int ai_flags;
    int ai_family;
    int ai_socktype;
    int ai_protocol;
    socklen_t ai_addrlen;
    struct sockaddr *ai_addr;
    char *ai_canonname;
    struct addrinfo *ai_next;
};

/* ai_flags, as Linux has them. */
#define AI_PASSIVE     0x0001  /* no name: INADDR_ANY, to bind */
#define AI_CANONNAME   0x0002  /* the first's ai_canonname: the name */
#define AI_NUMERICHOST 0x0004  /* the name must be an address */
#define AI_NUMERICSERV 0x0400  /* the service must be a number */

/* getaddrinfo's errors, as Linux has them. */
#define EAI_BADFLAGS  -1
#define EAI_NONAME    -2
#define EAI_AGAIN     -3
#define EAI_FAIL      -4
#define EAI_NODATA    -5
#define EAI_FAMILY    -6
#define EAI_SOCKTYPE  -7
#define EAI_SERVICE   -8
#define EAI_MEMORY    -10
#define EAI_SYSTEM    -11
/* An address of the other family than the one asked for (K36). */
#define EAI_ADDRFAMILY -9

/* The addresses of `node` (a name or an address; NULL with AI_PASSIVE
 * for INADDR_ANY, else 127.0.0.1) at `service` (a port's number, or
 * http, https, ftp, ssh, telnet, smtp, domain, ntp; NULL for 0), as
 * `hints` asks (NULL: any family, any type), one entry each for TCP and
 * UDP unless one is asked. 0, and the list in *res; or an EAI_ code. */
int getaddrinfo(const char *node, const char *service, const struct addrinfo *hints, struct addrinfo **res);

/* getnameinfo's flags and sizes, as Linux has them. */
#define NI_NUMERICHOST 0x01
#define NI_NUMERICSERV 0x02
#define NI_NOFQDN      0x04
#define NI_NAMEREQD    0x08
#define NI_DGRAM       0x10
#define NI_MAXHOST     1025
#define NI_MAXSERV     32
/* A buffer too small for the answer. */
#define EAI_OVERFLOW  -12

/* The name of an address (IPv4 or IPv6) and the text of its port.
 * The name is /etc/hosts's, else a name server's (PTR); with none, or
 * with NI_NUMERICHOST, the address as numbers - unless NI_NAMEREQD,
 * then EAI_NONAME (or EAI_AGAIN, EAI_FAIL: no name server could say).
 * The port is always a number; NI_NOFQDN and NI_DGRAM change nothing.
 * `host` or `service` may be NULL (not both). 0, or an EAI_ code. */
int getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_size,
                char *service, socklen_t service_size, int flags);
void freeaddrinfo(struct addrinfo *res);
const char *gai_strerror(int code);

/* A service's port (POSIX): getservbyname knows the names getaddrinfo
 * knows (above), each for "tcp" and "udp" (NULL: "tcp"), and no others:
 * there is no /etc/services. The entries are this library's, shared by
 * every caller and never changed by it (a caller must not write to
 * one), so it is thread-safe; s_port is in network order, s_aliases
 * an empty list. NULL for any other name or protocol. */
struct servent {
    char *s_name;
    char **s_aliases;
    int s_port;
    char *s_proto;
};
struct servent *getservbyname(const char *name, const char *proto);

/* POSIX's older calls (dns6-1): IPv4 only, as POSIX has them. The
 * answer is in this library's storage, overwritten by the next call (they
 * are not thread-safe); NULL, and why in h_errno, if there is none. */
struct hostent {
    char *h_name;       /* the name */
    char **h_aliases;   /* none here: an empty list */
    int h_addrtype;     /* AF_INET */
    int h_length;       /* 4 */
    char **h_addr_list; /* the addresses, ending in NULL */
};
#define h_addr h_addr_list[0]
extern int h_errno;
#define HOST_NOT_FOUND 1  /* no such name */
#define TRY_AGAIN      2  /* no name server answered */
#define NO_RECOVERY    3  /* one failed */
#define NO_DATA        4  /* the name has no IPv4 address */
#define NO_ADDRESS     NO_DATA
/* A name's IPv4 addresses, as getaddrinfo finds them. */
struct hostent *gethostbyname(const char *name);
/* An IPv4 address's name (type AF_INET, length 4), as getnameinfo finds it. */
struct hostent *gethostbyaddr(const void *address, socklen_t length, int type);

#ifdef __cplusplus
}
#endif

#endif
