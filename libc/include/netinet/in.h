/* netinet/in.h - the address of a port on an IPv4 or IPv6 machine. */
#ifndef _NETINET_IN_H
#define _NETINET_IN_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>
#include <sys/socket.h>

typedef uint16_t in_port_t;
typedef uint32_t in_addr_t;

struct in_addr {
    in_addr_t s_addr; /* in network order: 10.0.2.15 is the bytes 10, 0, 2, 15 */
};

/* As Linux lays it out: the family, the port and the address - both of
 * those in network order (htons, htonl: arpa/inet.h) - and padding to
 * the size of a struct sockaddr. */
struct sockaddr_in {
    sa_family_t sin_family;
    in_port_t sin_port;
    struct in_addr sin_addr;
    unsigned char sin_zero[8];
};

#define INADDR_ANY ((in_addr_t)0x00000000)
#define INADDR_LOOPBACK ((in_addr_t)0x7f000001)
#define INADDR_NONE ((in_addr_t)0xffffffff)
#define INADDR_BROADCAST ((in_addr_t)0xffffffff)

#define IPPROTO_IP 0
#define IPPROTO_TCP 6
#define IPPROTO_UDP 17
#define IPPROTO_IPV6 41

/* IPv6 (K36): an address is sixteen bytes, in order. */
struct in6_addr {
    union {
        uint8_t __u6_addr8[16];
        uint16_t __u6_addr16[8];
        uint32_t __u6_addr32[4];
    } __in6_union;
};
#define s6_addr __in6_union.__u6_addr8
#define s6_addr16 __in6_union.__u6_addr16
#define s6_addr32 __in6_union.__u6_addr32

/* As Linux lays it out: the family, the port (network order), the flow
 * label (0 here), the address, and which interface a link-local
 * address is on (0: the first). */
struct sockaddr_in6 {
    sa_family_t sin6_family;
    in_port_t sin6_port;
    uint32_t sin6_flowinfo;
    struct in6_addr sin6_addr;
    uint32_t sin6_scope_id;
};

#define IN6ADDR_ANY_INIT {{{0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0}}}
#define IN6ADDR_LOOPBACK_INIT {{{0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}}}
extern const struct in6_addr in6addr_any;      /* "::" */
extern const struct in6_addr in6addr_loopback; /* "::1" */

/* The longest text of an address, with its terminating 0. */
#define INET6_ADDRSTRLEN 46

/* Named for Rust's std and POSIX programs (J15), with Linux's numbers;
 * refused by setsockopt and getsockopt (ENOPROTOOPT): a packet's hop
 * limit and multicast are the network service's own here. */
#define IP_TTL 2
#define IP_MULTICAST_TTL 33
#define IP_MULTICAST_LOOP 34
#define IP_ADD_MEMBERSHIP 35
#define IP_DROP_MEMBERSHIP 36
#define IPV6_UNICAST_HOPS 16
#define IPV6_MULTICAST_HOPS 18
#define IPV6_MULTICAST_LOOP 19
#define IPV6_ADD_MEMBERSHIP 20
#define IPV6_DROP_MEMBERSHIP 21
/* And these (Rust's socket2, K261): a packet's type of service, and the
 * interface multicast goes out on, and source-specific multicast -
 * refused as well. */
#define IP_TOS 1
#define IP_RECVTOS 13
#define IP_MULTICAST_IF 32
#define IP_ADD_SOURCE_MEMBERSHIP 39
#define IP_DROP_SOURCE_MEMBERSHIP 40
#define IPV6_MULTICAST_IF 17
#define IPV6_RECVTCLASS 66
/* POSIX's names for joining and leaving an IPv6 group (the same
 * options as IPV6_ADD_MEMBERSHIP and IPV6_DROP_MEMBERSHIP, refused),
 * and the control message a packet's traffic class would come in
 * (IPV6_RECVTCLASS being refused, none ever does). */
#define IPV6_JOIN_GROUP IPV6_ADD_MEMBERSHIP
#define IPV6_LEAVE_GROUP IPV6_DROP_MEMBERSHIP
#define IPV6_TCLASS 67

/* A multicast group to join (IP_ADD_MEMBERSHIP, IPV6_ADD_MEMBERSHIP). */
struct ip_mreq {
    struct in_addr imr_multiaddr;
    struct in_addr imr_interface;
};
/* IP_ADD_MEMBERSHIP's longer form (an interface by its index), and a
 * group with one source (IP_ADD_SOURCE_MEMBERSHIP), as Linux lays them
 * out: for the options above, which are refused. */
struct ip_mreqn {
    struct in_addr imr_multiaddr;
    struct in_addr imr_address;
    int imr_ifindex;
};
struct ip_mreq_source {
    struct in_addr imr_multiaddr;
    struct in_addr imr_interface;
    struct in_addr imr_sourceaddr;
};
struct ipv6_mreq {
    struct in6_addr ipv6mr_multiaddr;
    unsigned int ipv6mr_interface;
};

/* setsockopt(fd, IPPROTO_IPV6, IPV6_V6ONLY, &0, ...): an IPv6 socket
 * that reaches IPv4 machines too (::ffff:a.b.c.d) - the only kind here,
 * and the default; 1 is refused (ENOPROTOOPT). */
#define IPV6_V6ONLY 26

#define IN6_IS_ADDR_UNSPECIFIED(a) \
    ((a)->s6_addr32[0] == 0 && (a)->s6_addr32[1] == 0 && (a)->s6_addr32[2] == 0 && (a)->s6_addr32[3] == 0)
#define IN6_IS_ADDR_LOOPBACK(a) \
    ((a)->s6_addr32[0] == 0 && (a)->s6_addr32[1] == 0 && (a)->s6_addr32[2] == 0 && (a)->s6_addr[12] == 0 && \
     (a)->s6_addr[13] == 0 && (a)->s6_addr[14] == 0 && (a)->s6_addr[15] == 1)
#define IN6_IS_ADDR_MULTICAST(a) ((a)->s6_addr[0] == 0xff)
#define IN6_IS_ADDR_LINKLOCAL(a) ((a)->s6_addr[0] == 0xfe && ((a)->s6_addr[1] & 0xc0) == 0x80)
#define IN6_IS_ADDR_SITELOCAL(a) ((a)->s6_addr[0] == 0xfe && ((a)->s6_addr[1] & 0xc0) == 0xc0)
#define IN6_IS_ADDR_V4MAPPED(a) \
    ((a)->s6_addr32[0] == 0 && (a)->s6_addr32[1] == 0 && (a)->s6_addr[8] == 0 && (a)->s6_addr[9] == 0 && \
     (a)->s6_addr[10] == 0xff && (a)->s6_addr[11] == 0xff)
/* An IPv4-compatible address (::a.b.c.d, deprecated): the first twelve
 * bytes 0, and not :: or ::1. */
#define IN6_IS_ADDR_V4COMPAT(a) \
    ((a)->s6_addr32[0] == 0 && (a)->s6_addr32[1] == 0 && (a)->s6_addr32[2] == 0 && \
     !((a)->s6_addr[12] == 0 && (a)->s6_addr[13] == 0 && (a)->s6_addr[14] == 0 && (a)->s6_addr[15] <= 1))
/* A multicast address of each scope (RFC 4291: the second byte's low
 * four bits): interface (node), link, site, organisation, global. */
#define IN6_IS_ADDR_MC_NODELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && ((a)->s6_addr[1] & 0x0f) == 0x1)
#define IN6_IS_ADDR_MC_LINKLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && ((a)->s6_addr[1] & 0x0f) == 0x2)
#define IN6_IS_ADDR_MC_SITELOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && ((a)->s6_addr[1] & 0x0f) == 0x5)
#define IN6_IS_ADDR_MC_ORGLOCAL(a) (IN6_IS_ADDR_MULTICAST(a) && ((a)->s6_addr[1] & 0x0f) == 0x8)
#define IN6_IS_ADDR_MC_GLOBAL(a) (IN6_IS_ADDR_MULTICAST(a) && ((a)->s6_addr[1] & 0x0f) == 0xe)
/* An IPv4 address (in_addr_t, in the machine's order, as BSD has it)
 * in 224.0.0.0/4. */
#define IN_MULTICAST(a) ((((in_addr_t)(a)) & 0xf0000000u) == 0xe0000000u)

/* POSIX has <netinet/in.h> give these too (arpa/inet.h's, libc/c/inet.c). */
uint16_t htons(uint16_t value);
uint32_t htonl(uint32_t value);
uint16_t ntohs(uint16_t value);
uint32_t ntohl(uint32_t value);

#define IN6_ARE_ADDR_EQUAL(a, b) \
    ((a)->s6_addr32[0] == (b)->s6_addr32[0] && (a)->s6_addr32[1] == (b)->s6_addr32[1] && \
     (a)->s6_addr32[2] == (b)->s6_addr32[2] && (a)->s6_addr32[3] == (b)->s6_addr32[3])

#ifdef __cplusplus
}
#endif

#endif
