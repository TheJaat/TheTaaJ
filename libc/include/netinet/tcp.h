/* netinet/tcp.h - TCP's socket options. */
#ifndef _NETINET_TCP_H
#define _NETINET_TCP_H

/* setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &1, ...): send small writes
 * at once. TheTaaJ's TCP never holds them back (no Nagle), so 1 is
 * what every connection does already, and getsockopt says 1; asking for
 * 0, to be held back, is refused (ENOPROTOOPT). */
#define TCP_NODELAY 1
/* Keepalives' timing, named for Rust's socket2 (K261) and refused
 * (ENOPROTOOPT): the stack's own keepalives (K35) are not asked for per
 * socket. */
#define TCP_KEEPIDLE 4
#define TCP_KEEPINTVL 5
#define TCP_KEEPCNT 6
/* On a listening socket: connections accepted once their first bytes
 * have come, or after a second (net-fast-5). The seconds asked for are
 * not kept: any value above 0 turns it on. */
#define TCP_DEFER_ACCEPT 9

#endif
