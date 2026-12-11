/* netdb.h - names to addresses (K31): getaddrinfo, freeaddrinfo,
 * gai_strerror. IPv4, and IPv6 addresses written as such (K36).
 *
 * A name is looked up by the name server DHCP named (or QEMU's,
 * 10.0.2.3); the environment's TAAJ_NAMESERVER, "ADDRESS" or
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

/* A host by its old name-lookup functions' kind (gethostbyname): its
 * name, other names, and addresses, each list ending in NULL. Here only
 * as a type - programs that can use getaddrinfo (curl) still name it;
 * there is no gethostbyname. */
struct hostent {
    char *h_name;
    char **h_aliases;
    int h_addrtype;
    int h_length;
    char **h_addr_list;
};
#define h_addr h_addr_list[0]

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

/* The text of an address (IPv4 or IPv6) and of its port: always as
 * numbers - no name is looked up for an address here, so NI_NAMEREQD
 * is EAI_NONAME, and the other flags change nothing. `host` or
 * `service` may be NULL (not both). 0, or an EAI_ code. */
int getnameinfo(const struct sockaddr *address, socklen_t length, char *host, socklen_t host_size,
                char *service, socklen_t service_size, int flags);
void freeaddrinfo(struct addrinfo *res);
const char *gai_strerror(int code);

#ifdef __cplusplus
}
#endif

#endif
