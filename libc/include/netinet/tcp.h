/* netinet/tcp.h - TCP's socket options. */
#ifndef _NETINET_TCP_H
#define _NETINET_TCP_H

/* setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &1, ...): send small writes
 * at once. TheTaaJ's TCP never holds them back (no Nagle), so 1 is
 * what every connection does already, and getsockopt says 1; asking for
 * 0, to be held back, is refused (ENOPROTOOPT). */
#define TCP_NODELAY 1

#endif
