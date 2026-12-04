/* sys/socket.h - sockets: a descriptor that is one end of a connection
 * across the network.
 *
 * The functions are in libc.a (libc/src/descriptors.rs). A socket is a
 * descriptor like a file's: read, write and close work on it. TCP (a
 * stream) and UDP (datagrams), over IPv4 (AF_INET) or IPv6 (AF_INET6,
 * K36 - which reaches IPv4 machines too, as ::ffff:a.b.c.d):
 *
 *   a client                     a server
 *     s = socket(AF_INET,          s = socket(AF_INET, SOCK_STREAM, 0)
 *           SOCK_STREAM, 0)        bind(s, address with the port)
 *     connect(s, address)          listen(s, 4)
 *     write(s, ...)                c = accept(s, NULL, NULL)
 *     read(s, ...)                 read(c, ...), write(c, ...)
 *     close(s)                     close(c), and accept again
 *
 * Each returns -1 when it fails, with the reason in errno. The numbers
 * are the ones Linux uses. */
#ifndef _SYS_SOCKET_H
#define _SYS_SOCKET_H

#ifdef __cplusplus
extern "C" {
#endif

#include <sys/types.h>

typedef unsigned int socklen_t;
typedef unsigned short sa_family_t;

/* An address of any kind: what the functions take, so that one
 * function serves every kind. The real thing is a struct sockaddr_in or
 * sockaddr_in6 (netinet/in.h), and a pointer to it is cast to this. */
struct sockaddr {
    sa_family_t sa_family;
    char sa_data[14];
};

/* Room for an address of any family, aligned for each: what a program
 * that takes either kind keeps one in (as Linux lays it out). */
struct sockaddr_storage {
    sa_family_t ss_family;
    char __ss_padding[128 - sizeof(sa_family_t) - sizeof(unsigned long)];
    unsigned long __ss_align;
};

#define AF_UNSPEC 0
#define AF_UNIX 1      /* names in the file system: not here (socket fails) */
#define AF_LOCAL AF_UNIX
#define AF_INET 2      /* IPv4 */
#define AF_INET6 10    /* IPv6 (K36) */
#define PF_UNSPEC AF_UNSPEC
#define PF_INET AF_INET
#define PF_INET6 AF_INET6
#define SOCK_STREAM 1  /* a connection: TCP */
#define SOCK_DGRAM 2   /* datagrams: UDP */
/* Or'd into socket()'s type: what would wait fails with EAGAIN; the
 * descriptor is closed in a program this one starts. */
#define SOCK_NONBLOCK 04000
#define SOCK_CLOEXEC 02000000

/* send's and recv's flag: this call does not wait (EAGAIN). */
#define MSG_DONTWAIT 0x40
/* recv's flag: look without taking. Named, as Rust's std (J15) and
 * POSIX programs ask for it, and refused (EOPNOTSUPP) until the sockets
 * keep what they have read. */
#define MSG_PEEK 0x2

/* The one option there is: asked for by most servers, so that a port
 * can be listened on again at once. Here that is always so. */
#define SOL_SOCKET 1
#define SO_REUSEADDR 2
/* How long close waits for unsent data: named for Rust's std (J15), and
 * refused by setsockopt and getsockopt (ENOPROTOOPT) - close here never
 * waits. */
#define SO_LINGER 13
/* getsockopt's answers (J15): the error a connection ended with (here
 * always 0: each call already says its own) and the socket's type. */
#define SO_ERROR 4
#define SO_TYPE 3
/* Named for Rust's std and POSIX programs; refused by setsockopt and
 * getsockopt (ENOPROTOOPT): broadcasts, keepalives (the stack's own,
 * K35, are not asked for per socket), and timeouts on a socket's
 * reads and writes are not here yet. */
#define SO_BROADCAST 6
#define SO_KEEPALIVE 9
#define SO_RCVTIMEO 20
#define SO_SNDTIMEO 21

/* listen's longest backlog. */
#define SOMAXCONN 128

/* What shutdown stops. */
#define SHUT_RD 0
#define SHUT_WR 1
#define SHUT_RDWR 2

/* A socket: a new descriptor, not yet connected to anything. */
int socket(int family, int type, int protocol);

/* Connects to the address (a struct sockaddr_in), and waits until the
 * connection is made - half a minute at most, if nothing answers. */
int connect(int socket, const struct sockaddr *address, socklen_t length);

/* Says which port of this machine the socket is to listen on. */
int bind(int socket, const struct sockaddr *address, socklen_t length);

/* Listens: from now on others can connect to the port. (How many may
 * wait is the network service's to decide; `backlog` is ignored.) */
int listen(int socket, int backlog);

/* Waits for a connection to the port and returns a new descriptor for
 * it. If `address` is not NULL, who connected is written there. */
int accept(int socket, struct sockaddr *address, socklen_t *length);

/* read and write, with flags: 0 or MSG_DONTWAIT. */
ssize_t send(int socket, const void *buffer, size_t length, int flags);
ssize_t recv(int socket, void *buffer, size_t length, int flags);

/* A datagram to `address` (a struct sockaddr_in; NULL: the address the
 * socket was connected to), and one from anyone, who written to
 * `address` if it is not NULL. On a stream socket, as send and recv. */
ssize_t sendto(int socket, const void *buffer, size_t length, int flags, const struct sockaddr *address, socklen_t address_length);
ssize_t recvfrom(int socket, void *buffer, size_t length, int flags, struct sockaddr *address, socklen_t *address_length);

/* SHUT_WR: nothing more will be written - the other side reads to the
 * end. Reading goes on. */
int shutdown(int socket, int how);

/* Socket options: SO_REUSEADDR (always so), TCP_NODELAY (only on: no
 * write is ever delayed), IPV6_V6ONLY (only off). getsockopt also says
 * SO_ERROR (0) and SO_TYPE. Any other: -1 with ENOPROTOOPT. */
int setsockopt(int socket, int level, int option, const void *value, socklen_t length);
int getsockopt(int socket, int level, int option, void *value, socklen_t *length);

/* The port of this machine a socket uses: after bind with port 0, or
 * after connect, which picks one. */
int getsockname(int socket, struct sockaddr *address, socklen_t *length);

#ifdef __cplusplus
}
#endif

#endif
