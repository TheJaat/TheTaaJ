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
#define AF_UNIX 1      /* socketpair (k264-4), and names in the file system (unix-named-1): SOCK_STREAM and SOCK_SEQPACKET - not SOCK_DGRAM names, nor abstract ones (EOPNOTSUPP) */
#define AF_LOCAL AF_UNIX
#define AF_INET 2      /* IPv4 */
#define AF_INET6 10    /* IPv6 (K36) */
#define PF_UNSPEC AF_UNSPEC
#define PF_INET AF_INET
#define PF_INET6 AF_INET6
#define PF_UNIX AF_UNIX
#define PF_LOCAL AF_LOCAL
#define SOCK_STREAM 1  /* a connection: TCP */
#define SOCK_DGRAM 2   /* datagrams: UDP */
/* The other types, named for programs that ask for them (Rust's socket2,
 * K261): socket() refuses them (EPROTONOSUPPORT), TCP and UDP being all
 * there is. */
#define SOCK_RAW 3
#define SOCK_RDM 4
#define SOCK_SEQPACKET 5 /* AF_UNIX's (unix-named-1): records */
/* Or'd into socket()'s type: what would wait fails with EAGAIN; the
 * descriptor is closed in a program this one starts. */
#define SOCK_NONBLOCK 04000
#define SOCK_CLOEXEC 02000000

/* send's and recv's flag: this call does not wait (EAGAIN). */
#define MSG_DONTWAIT 0x40
/* send's flag: a connection found ended is EPIPE alone, without
 * SIGPIPE (k264-2), as on Linux. */
#define MSG_NOSIGNAL 0x4000
/* recv's flag: look without taking. Named, as Rust's std (J15) and
 * POSIX programs ask for it, and refused (EOPNOTSUPP) until the sockets
 * keep what they have read. */
#define MSG_PEEK 0x2
/* Out-of-band data and the end of a record: named (Rust's socket2,
 * K261) and never so - TCP's urgent data and records are not here. */
#define MSG_OOB 0x1
#define MSG_EOR 0x80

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
/* Whether the socket is listening (1) or not (0); getsockopt only. */
#define SO_ACCEPTCONN 30
/* Named for Rust's std and POSIX programs; refused by setsockopt and
 * getsockopt (ENOPROTOOPT): broadcasts, keepalives (the stack's own,
 * K35, are not asked for per socket), timeouts on a socket's reads and
 * writes, and the sizes of its buffers (the network service's own)
 * are not here yet. */
#define SO_BROADCAST 6
#define SO_SNDBUF 7
#define SO_RCVBUF 8
#define SO_OOBINLINE 10
#define SO_KEEPALIVE 9
#define SO_RCVTIMEO 20
#define SO_SNDTIMEO 21

/* An AF_UNIX socket's peer (unix-named-1): getsockopt fills a struct
 * ucred. SO_PEERCRED is never authority on TheTaaJ (unix-named-2): the
 * pid is what the peer's library said - the kernel does not say who
 * sent a message, so it is a claim, never proof - and uid and gid are
 * 65534, nobody's, so that no program written for Linux takes a peer
 * for root (uid 0) and trusts it. Decide nothing on them; a capability
 * - the socket's path, which only a channel that may write it reaches -
 * is what lets a peer in. */
#define SO_PEERCRED 17
struct ucred {
    pid_t pid;
    uid_t uid;
    gid_t gid;
};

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

/* read and write, with flags: 0, MSG_DONTWAIT, and for send MSG_NOSIGNAL. */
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
 * SO_ERROR (0), SO_TYPE and SO_ACCEPTCONN (1 once listen() was called
 * on it, else 0). Any other: -1 with ENOPROTOOPT. */
int setsockopt(int socket, int level, int option, const void *value, socklen_t length);
int getsockopt(int socket, int level, int option, void *value, socklen_t *length);

/* The port of this machine a socket uses: after bind with port 0, or
 * after connect, which picks one. */
int getsockname(int socket, struct sockaddr *address, socklen_t *length);
int getpeername(int socket, struct sockaddr *address, socklen_t *length);

/* SO_LINGER's value (as Linux lays it out). */
struct linger {
    int l_onoff;
    int l_linger;
};

/* sendmsg and recvmsg: send and recv with the bytes in several places
 * (msg_iov, sys/uio.h's struct iovec) and the address beside them -
 * as Linux lays the message out. Control data (msg_control) carries
 * descriptors (SCM_RIGHTS) on a SOCK_SEQPACKET socket pair's end or a
 * named SOCK_SEQPACKET connection's (webkit-1): socket pairs' ends,
 * pipes' ends, shared memory objects and files, at most 8 in one
 * message (more: ETOOMANYREFS). A receiver takes no file from a peer,
 * and no memory object that is not plain memory: such a descriptor is
 * closed and MSG_CTRUNC said. What travels is a copy, not a shared
 * open file description: O_NONBLOCK and a file's offset go their own
 * way after. Control data on any other socket is EOPNOTSUPP;
 * credentials (SCM_CREDENTIALS) are not carried. A receiver whose
 * handle table is full gets EMFILE, and the message stays to be read
 * again once descriptors are closed. */
#include <sys/uio.h>

struct msghdr {
    void *msg_name;        /* the address, or NULL */
    socklen_t msg_namelen;
    struct iovec *msg_iov; /* the bytes, in order */
    size_t msg_iovlen;
    void *msg_control;     /* control data: SCM_RIGHTS */
    size_t msg_controllen;
    int msg_flags;         /* what recvmsg says: MSG_TRUNC, MSG_CTRUNC */
};

struct cmsghdr {
    size_t cmsg_len; /* the header and its data */
    int cmsg_level;
    int cmsg_type;
};

#define SCM_RIGHTS 1
/* recvmsg's msg_flags: descriptors were not all given (no room in the
 * control buffer or the table, or refused); the record's data did not
 * all fit, and the rest is dropped. */
#define MSG_CTRUNC 0x8
#define MSG_TRUNC 0x20
/* recvmsg's flag: the descriptors received are close-on-exec. */
#define MSG_CMSG_CLOEXEC 0x40000000

#define CMSG_ALIGN(length) (((length) + sizeof(size_t) - 1) & ~(sizeof(size_t) - 1))
#define CMSG_DATA(header) ((unsigned char *)((struct cmsghdr *)(header) + 1))
#define CMSG_SPACE(length) (CMSG_ALIGN(length) + CMSG_ALIGN(sizeof(struct cmsghdr)))
#define CMSG_LEN(length) (CMSG_ALIGN(sizeof(struct cmsghdr)) + (length))
#define CMSG_FIRSTHDR(message) \
    ((message)->msg_controllen >= sizeof(struct cmsghdr) ? (struct cmsghdr *)(message)->msg_control : (struct cmsghdr *)0)
#define CMSG_NXTHDR(message, header) \
    ((header)->cmsg_len < sizeof(struct cmsghdr) || \
             CMSG_ALIGN((header)->cmsg_len) + sizeof(struct cmsghdr) >= \
                 (size_t)((unsigned char *)(message)->msg_control + (message)->msg_controllen - (unsigned char *)(header)) \
         ? (struct cmsghdr *)0 \
         : (struct cmsghdr *)((unsigned char *)(header) + CMSG_ALIGN((header)->cmsg_len)))

ssize_t sendmsg(int socket, const struct msghdr *message, int flags);
ssize_t recvmsg(int socket, struct msghdr *message, int flags);

/* A pair of connected sockets (k264-4): AF_UNIX and SOCK_STREAM (with
 * SOCK_NONBLOCK, SOCK_CLOEXEC), made of one channel; no other AF_UNIX
 * type (EPROTONOSUPPORT); TCP and UDP have no such pair, as on Linux
 * (EOPNOTSUPP). socket(AF_UNIX, ...) makes one that stays unnamed. */
int socketpair(int domain, int type, int protocol, int sockets[2]);

#ifdef __cplusplus
}
#endif

#endif
