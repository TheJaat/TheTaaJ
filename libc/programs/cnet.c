/* cnet - TCP from C, with the socket calls every Unix has.
 *
 *   cnet send ADDRESS PORT WORD...   connects, sends the words and a
 *                                    new line, says it is done
 *                                    (shutdown), and prints everything
 *                                    that comes back until the other
 *                                    side is done too
 *   cnet serve PORT [COUNT]          listens on PORT; to each
 *                                    connection it says how many bytes
 *                                    it was sent, in upper case what
 *                                    they were, and closes. After
 *                                    COUNT connections it ends.
 *   cnet resolve NAME [SERVER:PORT]  NAME's addresses, by getaddrinfo
 *                                    (K31) - from the name server
 *                                    SERVER:PORT if given (set as
 *                                    TAAJ_NAMESERVER), else the one the
 *                                    network named
 *   cnet self [ADDRESS PORT]         this machine talking to itself
 *                                    (K33, K49, K55): UDP and TCP to
 *                                    127.0.0.1, non-blocking calls,
 *                                    poll, more sockets than the
 *                                    service had, what a socket says
 *                                    of itself, and accept in a
 *                                    thread (k264-5), connect without
 *                                    waiting and one a signal ends
 *                                    (k203-threads-2; refused by
 *                                    ADDRESS:PORT if given): "cnet:
 *                                    self: N checks, all passed"
 *   cnet six PORT                    IPv6 (K36): addresses as text and
 *                                    from getaddrinfo, a connection to
 *                                    [fec0::2]:PORT (QEMU's host, which
 *                                    sends it back), datagrams over ::1,
 *                                    and an IPv6 socket that takes an
 *                                    IPv4 machine's connection: "cnet:
 *                                    six: N checks, all passed"
 *   cnet addrs NAME 4|6|any SERVER:PORT
 *                                    NAME's addresses of that family,
 *                                    by getaddrinfo (dns6-1), in its
 *                                    order, on one line
 *   cnet name ADDRESS SERVER:PORT    ADDRESS's name, by getnameinfo
 *                                    with NI_NAMEREQD (dns6-1)
 *   cnet host NAME SERVER:PORT       gethostbyname: the name and its
 *                                    IPv4 addresses
 *   cnet hostaddr ADDRESS SERVER:PORT
 *                                    gethostbyaddr: an IPv4 address's
 *                                    name
 *   cnet loop NAME                   a connection to this machine by
 *                                    a name (hosts-1: one /etc/hosts
 *                                    gives, or localhost): listens on
 *                                    a free port, connects to NAME's
 *                                    first address there, and passes
 *                                    a line across: "cnet: loop NAME:
 *                                    ADDRESS, N bytes across"
 *
 * The same source compiles on Linux unchanged (try `cc cnet.c`): that
 * is the point of these calls. A program is given the network only by
 * whoever starts it - the shell gives it to this one. */

/* (glibc names EAI_ADDRFAMILY only for GNU's programs.) */
#define _GNU_SOURCE 1

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <pthread.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <stdio.h>
#include <stdlib.h>
#include <signal.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

static int usage(void)
{
    fprintf(stderr, "usage: cnet send ADDRESS PORT WORD...\n       cnet serve PORT [COUNT]\n");
    return 2;
}

/* All of `count` bytes, however many writes that takes. */
static int write_all(int fd, const char *data, size_t count)
{
    while (count > 0) {
        ssize_t written = write(fd, data, count);
        if (written < 0)
            return -1;
        data += written;
        count -= (size_t)written;
    }
    return 0;
}

static int send_words(const char *address, int port, int count, char **words)
{
    struct sockaddr_in to;
    memset(&to, 0, sizeof to);
    to.sin_family = AF_INET;
    to.sin_port = htons((uint16_t)port);
    if (inet_pton(AF_INET, address, &to.sin_addr) != 1) {
        fprintf(stderr, "cnet: %s is not an address\n", address);
        return 2;
    }
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) {
        perror("cnet: socket");
        return 1;
    }
    if (connect(s, (struct sockaddr *)&to, sizeof to) < 0) {
        fprintf(stderr, "cnet: %s:%d: %s\n", address, port, strerror(errno));
        close(s);
        return 1;
    }
    struct sockaddr_in here;
    socklen_t length = sizeof here;
    if (getsockname(s, (struct sockaddr *)&here, &length) == 0)
        printf("cnet: connected to %s:%d from port %d\n", inet_ntoa(to.sin_addr), port, ntohs(here.sin_port));

    for (int n = 0; n < count; n++) {
        if (write_all(s, words[n], strlen(words[n])) < 0 || write_all(s, n + 1 < count ? " " : "\n", 1) < 0) {
            perror("cnet: write");
            close(s);
            return 1;
        }
    }
    if (shutdown(s, SHUT_WR) < 0) {
        perror("cnet: shutdown");
        close(s);
        return 1;
    }
    /* Everything until the end, as it comes. */
    char piece[512];
    ssize_t got;
    long total = 0;
    while ((got = read(s, piece, sizeof piece)) > 0) {
        fwrite(piece, 1, (size_t)got, stdout);
        total += got;
    }
    fflush(stdout);
    if (got < 0) {
        perror("cnet: read");
        close(s);
        return 1;
    }
    printf("cnet: %ld bytes back, and the other side is done\n", total);
    close(s);
    return 0;
}

static int serve(int port, long count)
{
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0) {
        perror("cnet: socket");
        return 1;
    }
    int yes = 1;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof yes);
    struct sockaddr_in here;
    memset(&here, 0, sizeof here);
    here.sin_family = AF_INET;
    here.sin_port = htons((uint16_t)port);
    here.sin_addr.s_addr = htonl(INADDR_ANY);
    if (bind(s, (struct sockaddr *)&here, sizeof here) < 0 || listen(s, 4) < 0) {
        fprintf(stderr, "cnet: port %d: %s\n", port, strerror(errno));
        close(s);
        return 1;
    }
    printf("cnet: listening on port %d\n", port);
    fflush(stdout);
    for (long served = 0; served < count; served++) {
        struct sockaddr_in from;
        socklen_t length = sizeof from;
        int c = accept(s, (struct sockaddr *)&from, &length);
        if (c < 0) {
            perror("cnet: accept");
            close(s);
            return 1;
        }
        /* Read to the end, keeping the first part of it. */
        char text[256];
        size_t kept = 0;
        long total = 0;
        char piece[512];
        ssize_t got;
        while ((got = read(c, piece, sizeof piece)) > 0) {
            for (ssize_t n = 0; n < got && kept + 1 < sizeof text; n++) {
                char ch = piece[n];
                text[kept++] = ch >= 'a' && ch <= 'z' ? (char)(ch - 'a' + 'A') : ch;
            }
            total += got;
        }
        text[kept] = '\0';
        char answer[400];
        int length_out = snprintf(answer, sizeof answer, "you sent %ld bytes: %s", total, text);
        if (got < 0 || write_all(c, answer, (size_t)length_out) < 0)
            fprintf(stderr, "cnet: %s:%d: %s\n", inet_ntoa(from.sin_addr), ntohs(from.sin_port), strerror(errno));
        else
            printf("cnet: %ld bytes from %s:%d, answered\n", total, inet_ntoa(from.sin_addr), ntohs(from.sin_port));
        fflush(stdout);
        close(c);
    }
    close(s);
    return 0;
}

static int checks, failures;

static void check(int held, const char *what)
{
    checks++;
    if (!held) {
        failures++;
        printf("cnet: failed: %s (errno %d)\n", what, errno);
    }
}

/* 127.0.0.1, at `port`. */
static struct sockaddr_in loopback(int port)
{
    struct sockaddr_in at;
    memset(&at, 0, sizeof at);
    at.sin_family = AF_INET;
    at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    at.sin_port = htons(port);
    return at;
}

#define ADDRESS(a) ((struct sockaddr *)&(a))

/* Datagrams to itself (K33), and what does not wait (K33, K49). */
static void datagrams(void)
{
    char buffer[64];
    struct sockaddr_in to = loopback(9001), from;
    socklen_t length = sizeof from;
    int a = socket(AF_INET, SOCK_DGRAM, 0), b = socket(AF_INET, SOCK_DGRAM, 0);
    check(a >= 0 && b >= 0, "two datagram sockets");
    check(bind(a, ADDRESS(to), sizeof to) == 0, "one bound to port 9001");
    check(sendto(b, "ping", 4, 0, ADDRESS(to), sizeof to) == 4, "sendto 127.0.0.1:9001");
    ssize_t n = recvfrom(a, buffer, sizeof buffer, 0, ADDRESS(from), &length);
    check(n == 4 && memcmp(buffer, "ping", 4) == 0 && from.sin_addr.s_addr == htonl(INADDR_LOOPBACK), "recvfrom: it, from 127.0.0.1");
    check(connect(a, ADDRESS(from), sizeof from) == 0 && send(a, "pong", 4, 0) == 4, "connect and send back");
    n = recv(b, buffer, sizeof buffer, 0);
    check(n == 4 && memcmp(buffer, "pong", 4) == 0, "the answer");
    errno = 0;
    check(recv(b, buffer, sizeof buffer, MSG_DONTWAIT) == -1 && errno == EAGAIN, "MSG_DONTWAIT with nothing: EAGAIN");
    check(fcntl(b, F_SETFL, O_NONBLOCK) == 0 && (fcntl(b, F_GETFL) & O_NONBLOCK), "O_NONBLOCK set");
    errno = 0;
    check(recvfrom(b, buffer, sizeof buffer, 0, NULL, NULL) == -1 && errno == EAGAIN, "O_NONBLOCK with nothing: EAGAIN");
    struct pollfd waiting = {b, POLLIN, 0};
    check(poll(&waiting, 1, 0) == 0, "poll: nothing come");
    check(send(a, "x", 1, 0) == 1, "one more");
    check(poll(&waiting, 1, 2000) == 1 && (waiting.revents & POLLIN), "poll: a datagram come");
    struct pollfd out = {a, POLLOUT, 0};
    check(poll(&out, 1, 0) == 1 && (out.revents & POLLOUT), "poll: room to send");
    close(a);
    close(b);
}

/* K34: a datagram bigger than a frame, in pieces and put together; and
 * the ICMP error a datagram to a port nobody has brings back, which a
 * connected socket's next receive reports. */
static void pieces(void)
{
    static char big[5000], back[6000];
    struct sockaddr_in to = loopback(9004), closed = loopback(9005);
    int a = socket(AF_INET, SOCK_DGRAM, 0), b = socket(AF_INET, SOCK_DGRAM, 0);
    for (size_t i = 0; i < sizeof big; i++)
        big[i] = (char)(i * 7 + 3);
    check(a >= 0 && b >= 0 && bind(a, ADDRESS(to), sizeof to) == 0, "a datagram socket on 9004");
    check(sendto(b, big, sizeof big, 0, ADDRESS(to), sizeof to) == (ssize_t)sizeof big, "5000 bytes to it in one datagram");
    ssize_t n = recv(a, back, sizeof back, 0);
    check(n == (ssize_t)sizeof big && memcmp(back, big, sizeof big) == 0, "the 5000 bytes, whole");
    check(connect(b, ADDRESS(closed), sizeof closed) == 0 && send(b, "anyone?", 7, 0) == 7, "a datagram to 9005, which nobody has");
    errno = 0;
    check(recv(b, back, sizeof back, 0) == -1 && errno == ECONNREFUSED, "the next receive: ECONNREFUSED");
    close(a);
    close(b);
}

/* A TCP connection to itself, its listener non-blocking (K33, K49). */
static void streams(void)
{
    char buffer[64];
    struct sockaddr_in at = loopback(9002);
    int listener = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    check(listener >= 0 && bind(listener, ADDRESS(at), sizeof at) == 0 && listen(listener, 16) == 0, "listen on 9002");
    errno = 0;
    check(accept(listener, NULL, NULL) == -1 && errno == EAGAIN, "accept with nobody: EAGAIN");
    int client = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(client, ADDRESS(at), sizeof at) == 0, "connect to 127.0.0.1:9002");
    struct pollfd come = {listener, POLLIN, 0};
    check(poll(&come, 1, 2000) == 1 && (come.revents & POLLIN), "poll: a connection to accept");
    int server = accept(listener, NULL, NULL);
    check(server >= 0, "accept it");
    check(write(client, "hello", 5) == 5, "write");
    struct pollfd bytes = {server, POLLIN, 0};
    check(poll(&bytes, 1, 2000) == 1 && (bytes.revents & POLLIN), "poll: bytes come");
    check(read(server, buffer, sizeof buffer) == 5 && memcmp(buffer, "hello", 5) == 0, "read them");
    check(fcntl(server, F_SETFL, O_NONBLOCK) == 0, "O_NONBLOCK on the connection");
    errno = 0;
    check(read(server, buffer, sizeof buffer) == -1 && errno == EAGAIN, "read with nothing: EAGAIN");
    struct pollfd room = {server, POLLOUT, 0};
    check(poll(&room, 1, 0) == 1 && (room.revents & POLLOUT), "poll: room to write");
    close(client);
    check(poll(&bytes, 1, 2000) == 1 && read(server, buffer, sizeof buffer) == 0, "the end, when the other side closes");
    close(server);
    close(listener);
}

/* More than the service had room for (K55): 10 datagram sockets and 16
 * connections at most before. (24 sockets; 12 connections, each two to
 * the service: chosen when a program had 32 descriptors, before
 * open-max-1.) */
static void many(void)
{
    enum { SOCKETS = 24, CONNECTIONS = 12 };
    int sockets[SOCKETS], made = 0;
    struct sockaddr_in any = loopback(0);
    for (int n = 0; n < SOCKETS; n++) {
        sockets[n] = socket(AF_INET, SOCK_DGRAM, 0);
        if (sockets[n] >= 0 && bind(sockets[n], ADDRESS(any), sizeof any) == 0)
            made++;
    }
    check(made == SOCKETS, "24 datagram sockets at once");
    for (int n = 0; n < SOCKETS; n++)
        close(sockets[n]);
    struct sockaddr_in at = loopback(9003);
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    check(listener >= 0 && bind(listener, ADDRESS(at), sizeof at) == 0 && listen(listener, 16) == 0, "listen on 9003");
    int clients[CONNECTIONS], servers[CONNECTIONS], connected = 0;
    for (int n = 0; n < CONNECTIONS; n++) {
        clients[n] = socket(AF_INET, SOCK_STREAM, 0);
        servers[n] = -1;
        if (connect(clients[n], ADDRESS(at), sizeof at) == 0 && (servers[n] = accept(listener, NULL, NULL)) >= 0)
            connected++;
    }
    check(connected == CONNECTIONS, "12 connections at once, 24 to the service");
    for (int n = 0; n < CONNECTIONS; n++) {
        close(clients[n]);
        if (servers[n] >= 0)
            close(servers[n]);
    }
    close(listener);
}

/* NAME's addresses, as getaddrinfo gives them, one a line. */
static int resolve(const char *name, const char *server)
{
    if (server && setenv("TAAJ_NAMESERVER", server, 1) != 0)
        return 1;
    struct addrinfo hints, *found;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    int code = getaddrinfo(name, "80", &hints, &found);
    if (code != 0) {
        printf("cnet: %s: %s\n", name, gai_strerror(code));
        return 1;
    }
    for (struct addrinfo *at = found; at; at = at->ai_next) {
        struct sockaddr_in *address = (struct sockaddr_in *)at->ai_addr;
        printf("cnet: %s is %s, port %d\n", name, inet_ntoa(address->sin_addr), ntohs(address->sin_port));
    }
    freeaddrinfo(found);
    return 0;
}

/* IPv6 (K36). The host sends back what it is sent on `port`. */
static int six(int port)
{
    /* Addresses as text. */
    struct in6_addr host;
    check(inet_pton(AF_INET6, "fec0::2", &host) == 1, "inet_pton of fec0::2");
    char text[INET6_ADDRSTRLEN];
    check(inet_ntop(AF_INET6, &host, text, sizeof text) != NULL && strcmp(text, "fec0::2") == 0, "inet_ntop gives it back");
    check(inet_pton(AF_INET6, "fec0::2::1", &host) == 0, "inet_pton of what is not one");

    /* getaddrinfo: an address written as one, localhost, the other
     * family. */
    struct addrinfo hints, *found = NULL;
    memset(&hints, 0, sizeof hints);
    hints.ai_socktype = SOCK_STREAM;
    check(getaddrinfo("::1", "80", &hints, &found) == 0 && found != NULL && found->ai_family == AF_INET6 &&
              found->ai_addrlen == sizeof(struct sockaddr_in6),
          "getaddrinfo of ::1");
    if (found) {
        const struct sockaddr_in6 *at = (const struct sockaddr_in6 *)found->ai_addr;
        check(IN6_IS_ADDR_LOOPBACK(&at->sin6_addr) && ntohs(at->sin6_port) == 80, "is ::1, port 80");
        freeaddrinfo(found);
        found = NULL;
    }
    hints.ai_family = AF_INET6;
    check(getaddrinfo("localhost", NULL, &hints, &found) == 0 && found != NULL &&
              IN6_IS_ADDR_LOOPBACK(&((const struct sockaddr_in6 *)found->ai_addr)->sin6_addr),
          "localhost, for IPv6, is ::1");
    if (found)
        freeaddrinfo(found);
    found = NULL;
    check(getaddrinfo("10.0.2.2", NULL, &hints, &found) == EAI_ADDRFAMILY, "an IPv4 address is not one of IPv6's");

    /* A connection to the host, and its bytes back. */
    int s = socket(AF_INET6, SOCK_STREAM, 0);
    struct sockaddr_in6 to;
    memset(&to, 0, sizeof to);
    to.sin6_family = AF_INET6;
    to.sin6_port = htons((uint16_t)port);
    inet_pton(AF_INET6, "fec0::2", &to.sin6_addr);
    check(s >= 0 && connect(s, (struct sockaddr *)&to, sizeof to) == 0, "a connection to [fec0::2]");
    const char line[] = "hello over IPv6, from C\n";
    check(write_all(s, line, sizeof line - 1) == 0 && shutdown(s, SHUT_WR) == 0, "a line sent");
    char back[64];
    size_t got = 0;
    for (;;) {
        ssize_t count = read(s, back + got, sizeof back - got);
        if (count <= 0)
            break;
        got += (size_t)count;
    }
    check(got == sizeof line - 1 && memcmp(back, line, got) == 0, "and back whole");
    close(s);
    /* An IPv4 socket takes no IPv6 address. */
    s = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(s, (struct sockaddr *)&to, sizeof to) == -1 && errno == EAFNOSUPPORT, "an IPv4 socket refuses an IPv6 address");
    close(s);

    /* Datagrams over ::1. */
    int u = socket(AF_INET6, SOCK_DGRAM, 0), v = socket(AF_INET6, SOCK_DGRAM, 0);
    struct sockaddr_in6 any;
    memset(&any, 0, sizeof any);
    any.sin6_family = AF_INET6;
    any.sin6_addr = in6addr_any;
    check(bind(u, (struct sockaddr *)&any, sizeof any) == 0, "an IPv6 datagram socket bound");
    struct sockaddr_in6 named;
    socklen_t length = sizeof named;
    check(getsockname(u, (struct sockaddr *)&named, &length) == 0 && named.sin6_family == AF_INET6 && length == sizeof named &&
              named.sin6_port != 0,
          "getsockname says its port");
    struct sockaddr_in6 there = named;
    there.sin6_addr = in6addr_loopback;
    check(sendto(v, "six", 3, 0, (struct sockaddr *)&there, sizeof there) == 3, "a datagram to ::1");
    struct sockaddr_in6 from;
    length = sizeof from;
    char datagram[8];
    check(recvfrom(u, datagram, sizeof datagram, 0, (struct sockaddr *)&from, &length) == 3 && memcmp(datagram, "six", 3) == 0 &&
              IN6_IS_ADDR_LOOPBACK(&from.sin6_addr) && from.sin6_family == AF_INET6,
          "arrives, from ::1");
    close(u);
    close(v);

    /* An IPv6 listener, an IPv4 machine's connection. */
    int l = socket(AF_INET6, SOCK_STREAM, 0), off = 0, on = 1;
    check(setsockopt(l, IPPROTO_IPV6, IPV6_V6ONLY, &off, sizeof off) == 0, "IPV6_V6ONLY 0: IPv4 machines too");
    check(setsockopt(l, IPPROTO_IPV6, IPV6_V6ONLY, &on, sizeof on) == -1 && errno == ENOPROTOOPT, "IPV6_V6ONLY 1 is not offered");
    check(bind(l, (struct sockaddr *)&any, sizeof any) == 0 && listen(l, 4) == 0, "an IPv6 socket listens");
    length = sizeof named;
    getsockname(l, (struct sockaddr *)&named, &length);
    int c = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in four = loopback(ntohs(named.sin6_port));
    check(connect(c, (struct sockaddr *)&four, sizeof four) == 0, "connected to from 127.0.0.1");
    length = sizeof from;
    int a = accept(l, (struct sockaddr *)&from, &length);
    unsigned char mapped[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127, 0, 0, 1};
    check(a >= 0 && from.sin6_family == AF_INET6 && IN6_IS_ADDR_V4MAPPED(&from.sin6_addr) && memcmp(&from.sin6_addr, mapped, 16) == 0,
          "accepted, from ::ffff:127.0.0.1");
    check(write_all(c, "4to6", 4) == 0 && read(a, datagram, sizeof datagram) == 4 && memcmp(datagram, "4to6", 4) == 0, "and its bytes come");
    close(a);
    close(c);
    close(l);
    if (failures) {
        printf("cnet: six: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("cnet: six: %d checks, all passed\n", checks);
    return 0;
}

/* What a socket says of itself (k264-5): SO_REUSEADDR, SO_RCVBUF and
 * SO_SNDBUF as set, the address bind named, and 0.0.0.0 - "this machine" - as an address to
 * connect and send to, as Linux takes it. A server bound to every
 * address and asked where it is says 0.0.0.0, and its clients connect
 * there (CPython's tests and socketserver do). */
static void names(void)
{
    int s = socket(AF_INET, SOCK_STREAM, 0), value = -1, on = 1, off = 0;
    socklen_t size = sizeof value;
    check(s >= 0 && getsockopt(s, SOL_SOCKET, SO_REUSEADDR, &value, &size) == 0 && value == 0,
          "SO_REUSEADDR: 0 on a fresh socket");
    size = sizeof value;
    check(setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof on) == 0 &&
              getsockopt(s, SOL_SOCKET, SO_REUSEADDR, &value, &size) == 0 && value == 1,
          "SO_REUSEADDR: 1 once set");
    size = sizeof value;
    check(setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &off, sizeof off) == 0 &&
              getsockopt(s, SOL_SOCKET, SO_REUSEADDR, &value, &size) == 0 && value == 0,
          "SO_REUSEADDR: 0 again once cleared");
    int small = 4096, big = 65536, receive = 0, send = 0;
    socklen_t receive_size = sizeof receive, send_size = sizeof send;
    check(setsockopt(s, SOL_SOCKET, SO_RCVBUF, &small, sizeof small) == 0 &&
              setsockopt(s, SOL_SOCKET, SO_SNDBUF, &big, sizeof big) == 0 &&
              getsockopt(s, SOL_SOCKET, SO_RCVBUF, &receive, &receive_size) == 0 &&
              getsockopt(s, SOL_SOCKET, SO_SNDBUF, &send, &send_size) == 0 && receive >= small && receive < big && send >= big,
          "SO_RCVBUF and SO_SNDBUF: set, each said back");

    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    check(bind(s, ADDRESS(here), sizeof here) == 0 && getsockname(s, ADDRESS(named), &length) == 0 &&
              named.sin_addr.s_addr == htonl(INADDR_LOOPBACK) && named.sin_port != 0,
          "getsockname after bind to port 0: the 127.0.0.1 it named, and the port it was given");
    errno = 0;
    check(accept(s, NULL, NULL) == -1 && errno == EINVAL, "accept before listen: EINVAL");
    length = sizeof named;
    check(listen(s, 2) == 0 && getsockname(s, ADDRESS(named), &length) == 0 && named.sin_addr.s_addr == htonl(INADDR_LOOPBACK) &&
              named.sin_port != 0,
          "getsockname of the listener: 127.0.0.1, and its port");
    int c = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in mine;
    length = sizeof mine;
    check(connect(c, ADDRESS(named), sizeof named) == 0 && getsockname(c, ADDRESS(mine), &length) == 0 &&
              mine.sin_addr.s_addr == htonl(INADDR_LOOPBACK) && mine.sin_port != 0,
          "getsockname of a connection to 127.0.0.1: from 127.0.0.1");
    int a = accept(s, NULL, NULL);
    close(a);
    close(c);
    close(s);

    /* Bound to every address: says 0.0.0.0, and is reached there. */
    int l = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in any;
    memset(&any, 0, sizeof any);
    any.sin_family = AF_INET;
    length = sizeof named;
    check(bind(l, ADDRESS(any), sizeof any) == 0 && listen(l, 2) == 0 && getsockname(l, ADDRESS(named), &length) == 0 &&
              named.sin_addr.s_addr == htonl(INADDR_ANY) && named.sin_port != 0,
          "getsockname of a socket bound to every address: 0.0.0.0");
    int taken = socket(AF_INET, SOCK_STREAM, 0);
    errno = 0;
    check(bind(taken, ADDRESS(named), sizeof named) == -1 && errno == EADDRINUSE, "bind to a port taken: EADDRINUSE");
    close(taken);
    c = socket(AF_INET, SOCK_STREAM, 0);
    here = loopback(0);
    check(bind(c, ADDRESS(here), sizeof here) == 0 && connect(c, ADDRESS(named), sizeof named) == 0,
          "bound to port 0, then connect to 0.0.0.0: this machine");
    a = accept(l, NULL, NULL);
    char byte = 0;
    check(a >= 0 && write(c, "n", 1) == 1 && read(a, &byte, 1) == 1 && byte == 'n', "and a byte across");
    close(a);
    close(c);
    close(l);

    /* A datagram to 0.0.0.0. */
    int u = socket(AF_INET, SOCK_DGRAM, 0), v = socket(AF_INET, SOCK_DGRAM, 0);
    here = loopback(0);
    length = sizeof named;
    check(bind(u, ADDRESS(here), sizeof here) == 0 && getsockname(u, ADDRESS(named), &length) == 0 &&
              named.sin_addr.s_addr == htonl(INADDR_LOOPBACK),
          "a datagram socket on 127.0.0.1 says so");
    named.sin_addr.s_addr = htonl(INADDR_ANY);
    char buffer[8];
    check(sendto(v, "zero", 4, 0, ADDRESS(named), sizeof named) == 4 && recv(u, buffer, sizeof buffer, 0) == 4 &&
              memcmp(buffer, "zero", 4) == 0,
          "a datagram to 0.0.0.0 arrives at this machine");
    close(u);
    close(v);
}

/* accept, waiting in a thread (k264-5): the listener asked its name by
 * another meanwhile - the wait held the socket's lock, and getsockname
 * waited for it for ever. */
static void *accept_one(void *listener)
{
    return (void *)(long)accept(*(int *)listener, NULL, NULL);
}

static void accept_in_a_thread(void)
{
    int l = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    check(bind(l, ADDRESS(here), sizeof here) == 0 && listen(l, 1) == 0, "a listener for a thread to accept on");
    pthread_t thread;
    if (pthread_create(&thread, NULL, accept_one, &l) != 0) {
        check(0, "a thread to accept");
        close(l);
        return;
    }
    usleep(100 * 1000); /* the thread waiting in accept by now */
    check(getsockname(l, ADDRESS(named), &length) == 0 && named.sin_port != 0, "getsockname while a thread waits in accept");
    int c = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(c, ADDRESS(named), sizeof named) == 0, "connected to it");
    void *accepted = NULL;
    pthread_join(thread, &accepted);
    check((long)accepted >= 0, "and the thread's accept took it");
    if ((long)accepted >= 0)
        close((int)(long)accepted);
    close(c);
    close(l);
}

/* A blocking send to a peer that reads nothing, and a SIGALRM (k264-6):
 * with a handler installed without SA_RESTART it ends - the count of
 * what went, or -1 with EINTR if nothing could - as POSIX has it; with
 * SA_RESTART it goes on until all went (a thread reads, later). It went
 * on for ever either way: CPython's test_sendall_interrupted. */
static volatile sig_atomic_t alarms;

static void on_alarm(int signal)
{
    (void)signal;
    alarms++;
}

static void alarm_in(int ms, int flags)
{
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_handler = on_alarm;
    action.sa_flags = flags;
    sigemptyset(&action.sa_mask);
    sigaction(SIGALRM, &action, NULL);
    struct itimerval timer;
    memset(&timer, 0, sizeof timer);
    timer.it_value.tv_usec = ms * 1000;
    setitimer(ITIMER_REAL, &timer, NULL);
}

#define SENT_BIG (16 << 20)

struct reader { int fd; long got; };

static void *read_later(void *argument)
{
    struct reader *reader = argument;
    static char buffer[65536];
    /* The alarm is the sending thread's to take. */
    sigset_t alarm_only;
    sigemptyset(&alarm_only);
    sigaddset(&alarm_only, SIGALRM);
    pthread_sigmask(SIG_BLOCK, &alarm_only, NULL);
    usleep(400 * 1000); /* after the alarm, while send waits for room */
    for (;;) {
        ssize_t n = read(reader->fd, buffer, sizeof buffer);
        if (n <= 0)
            break;
        reader->got += n;
    }
    return NULL;
}

static void interrupted_send(void)
{
    int l = socket(AF_INET, SOCK_STREAM, 0), c = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    int a = -1;
    if (bind(l, ADDRESS(here), sizeof here) == 0 && listen(l, 1) == 0 && getsockname(l, ADDRESS(named), &length) == 0 &&
        connect(c, ADDRESS(named), sizeof named) == 0)
        a = accept(l, NULL, NULL);
    check(a >= 0, "a connection whose other end reads nothing");
    char *big = calloc(1, SENT_BIG);
    if (a < 0 || big == NULL) {
        free(big);
        return;
    }
    alarms = 0;
    alarm_in(200, 0);
    ssize_t n = send(c, big, SENT_BIG, 0);
    check(alarms == 1 && n > 0 && n < SENT_BIG, "a blocking send, a handler without SA_RESTART: the count of what went");
    /* Until there is no room at all (Linux grows its buffers a while):
     * each send cut short, and then one that moved nothing, EINTR. */
    int shorts = 0;
    for (int round = 0; round < 16; round++) {
        alarm_in(200, 0);
        errno = 0;
        n = send(c, big, SENT_BIG, 0);
        if (n <= 0 || n >= SENT_BIG)
            break;
        shorts++;
    }
    check(alarms == 2 + shorts && n == -1 && errno == EINTR, "and once nothing has room: -1, EINTR");
    /* With SA_RESTART, on a new connection: the send goes on past the
     * handler until a reader has made room for all of it. */
    close(a);
    close(c);
    close(l);
    l = socket(AF_INET, SOCK_STREAM, 0);
    c = socket(AF_INET, SOCK_STREAM, 0);
    a = -1;
    here = loopback(0);
    length = sizeof named;
    if (bind(l, ADDRESS(here), sizeof here) == 0 && listen(l, 1) == 0 && getsockname(l, ADDRESS(named), &length) == 0 &&
        connect(c, ADDRESS(named), sizeof named) == 0)
        a = accept(l, NULL, NULL);
    pthread_t thread;
    struct reader reader = { a, 0 };
    if (a < 0 || pthread_create(&thread, NULL, read_later, &reader) != 0) {
        check(0, "a second connection, and a thread to read it later");
    } else {
        alarms = 0;
        alarm_in(200, SA_RESTART);
        n = send(c, big, SENT_BIG, 0);
        /* Here all of it (the wait goes on, as a pipe's write: eintr-1);
         * Linux says what went by then, SA_RESTART or not. */
#ifdef __linux__
        check(alarms == 1 && n > 0, "a blocking send, a handler with SA_RESTART: it returns once read");
#else
        check(alarms == 1 && n == SENT_BIG, "a blocking send, a handler with SA_RESTART: all of it, once read");
#endif
        shutdown(c, SHUT_WR);
        pthread_join(thread, NULL);
        check(reader.got == n, "and what it said went came");
    }
    /* accept, waiting with no lock held (k264-5), ends the same way
     * (eintr-1): -1, EINTR. */
    int quiet = socket(AF_INET, SOCK_STREAM, 0);
    here = loopback(0);
    alarms = 0;
    if (bind(quiet, ADDRESS(here), sizeof here) == 0 && listen(quiet, 1) == 0) {
        alarm_in(200, 0);
        errno = 0;
        int none = accept(quiet, NULL, NULL);
        check(alarms == 1 && none == -1 && errno == EINTR, "accept with nobody coming, a handler without SA_RESTART: -1, EINTR");
    } else {
        check(0, "a listener for accept to wait on");
    }
    close(quiet);
    signal(SIGALRM, SIG_DFL);
    free(big);
    if (a >= 0)
        close(a);
    close(c);
    close(l);
}

/* Writing on to a peer that closed its end (asyncio's test_drain_raises,
 * k264-6): the writes fail before long - EPIPE or ECONNRESET - blocking
 * or not; they must not be taken for ever. */
static void peer_gone(int nonblocking, int unread)
{
    int l = socket(AF_INET, SOCK_STREAM, 0), c = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    int a = -1;
    if (bind(l, ADDRESS(here), sizeof here) == 0 && listen(l, 1) == 0 && getsockname(l, ADDRESS(named), &length) == 0 &&
        connect(c, ADDRESS(named), sizeof named) == 0)
        a = accept(l, NULL, NULL);
    check(a >= 0, nonblocking ? "a connection for a non-blocking writer" : "a connection for a writer");
    if (a < 0) {
        close(c);
        close(l);
        return;
    }
    /* Bytes the other end never reads, there as it closes (asyncio's
     * test: its client wrote before the server's thread closed). */
    if (unread) {
        check(send(c, "early\n", 6, MSG_NOSIGNAL) == 6, "bytes sent before the other end closes, never read");
        usleep(50 * 1000);
    }
    close(a);
    if (nonblocking)
        fcntl(c, F_SETFL, O_NONBLOCK);
    int failed = 0, code = 0;
    for (int round = 0; round < 400 && !failed; round++) {
        if (send(c, "foo\n", 4, MSG_NOSIGNAL) < 0 && errno != EAGAIN) {
            failed = 1;
            code = errno;
        }
        usleep(5 * 1000);
    }
    char what[128];
    snprintf(what, sizeof what, "%s to a peer that closed%s: EPIPE or ECONNRESET within 2 s (said %d)",
             nonblocking ? "non-blocking writes" : "writes", unread ? " with bytes unread" : "", failed ? code : 0);
    check(failed && (code == EPIPE || code == ECONNRESET), what);
    close(c);
    close(l);
}

/* connect without waiting, and a connect a signal ends (k203-threads-2):
 * a non-blocking connect says EINPROGRESS, poll says it writable once
 * made, and SO_ERROR says 0 - or, to a port nobody listens on, why not
 * (ECONNREFUSED), once: `refused`, another machine's closed port if
 * given (tcp-test.sh's host: a refusal from this machine itself is a
 * segment answered "no such connection", which that test counts on
 * being 0), else 127.0.0.1:9007. Connections to a listener nobody accepts from
 * are made until its queue is full; the next one's SYN is not answered,
 * so it stays being made: connect on it again says EALREADY, and a
 * blocking connect then waits - a handler without SA_RESTART ends it
 * with EINTR, and the connection goes on being made: once one is
 * accepted, both are made. CPython's socket and asyncio connects. */
#define PENDING_MOST 64

static int writable_within(int fd, int ms)
{
    struct pollfd out = { fd, POLLOUT, 0 };
    return poll(&out, 1, ms) == 1 && (out.revents & POLLOUT);
}

static int socket_error(int fd)
{
    int error = -1;
    socklen_t size = sizeof error;
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &error, &size) != 0)
        return -1;
    return error;
}

static long now_ms(void)
{
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return at.tv_sec * 1000L + at.tv_nsec / 1000000;
}

struct writer { int fd; volatile int started; ssize_t wrote; int error; };

static void *write_waiting(void *argument)
{
    struct writer *writer = argument;
    writer->started = 1;
    errno = 0;
    writer->wrote = write(writer->fd, "w", 1);
    writer->error = writer->wrote == 1 ? 0 : errno;
    return NULL;
}

struct poller { int fd; short revents; };

static void *poll_waiting(void *argument)
{
    struct poller *poller = argument;
    struct pollfd out = { poller->fd, POLLOUT, 0 };
    if (poll(&out, 1, 20000) == 1)
        poller->revents = out.revents;
    return NULL;
}

/* Connects given up before they are made - a listener whose queue is
 * full answers no SYN - each closed at once, more of them than the
 * machine has places for connections: each place given back when its
 * program lets go (k203-threads-2's review: kept until the SYN's tries
 * were over, 31 s - the next connects found no place, ENOBUFS). */
#define ABANDONED 400

static void abandoned_connects(const struct sockaddr_in *named)
{
    int started = 0, refused = 0;
    for (int i = 0; i < ABANDONED; i++) {
        int c = socket(AF_INET, SOCK_STREAM, 0);
        fcntl(c, F_SETFL, O_NONBLOCK);
        errno = 0;
        if (connect(c, (const struct sockaddr *)named, sizeof *named) == -1 && errno == EINPROGRESS)
            started++;
        else
            refused++;
        close(c);
    }
    if (refused)
        printf("cnet: abandoned connects: %d of %d not started (errno %d)\n", refused, ABANDONED, errno);
    check(started == ABANDONED, "connects given up before made, more than there are places: each started");
    /* A non-blocking connect is answered later (SO_ERROR): whether the
     * places were given back is what the next connect finds - made, not
     * ENOBUFS. */
    int l = socket(AF_INET, SOCK_STREAM, 0), c = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here = loopback(0), other;
    socklen_t length = sizeof other;
    int made = 0;
    if (bind(l, ADDRESS(here), sizeof here) == 0 && listen(l, 4) == 0 && getsockname(l, ADDRESS(other), &length) == 0) {
        fcntl(c, F_SETFL, O_NONBLOCK);
        errno = 0;
        int r = connect(c, ADDRESS(other), sizeof other);
        made = r == 0 || (errno == EINPROGRESS && writable_within(c, 10000) && socket_error(c) == 0);
    }
    check(made, "and a connect after them is made: their places were given back");
    close(c);
    close(l);
}

static void unfinished_connects(const struct sockaddr_in *refused)
{
    /* Refused: why, from SO_ERROR, once. */
    int nobody = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in closed = *refused;
    fcntl(nobody, F_SETFL, O_NONBLOCK);
    errno = 0;
    int r = connect(nobody, ADDRESS(closed), sizeof closed);
    if (r == -1 && errno == EINPROGRESS) {
        check(writable_within(nobody, 5000), "a non-blocking connect to a port nobody has: EINPROGRESS, then poll says it");
        check(socket_error(nobody) == ECONNREFUSED, "SO_ERROR: ECONNREFUSED");
        check(socket_error(nobody) == 0, "and then 0: said once");
    } else {
        check(r == -1 && errno == ECONNREFUSED, "a non-blocking connect to a port nobody has: refused");
    }
    close(nobody);

    int l = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    if (bind(l, ADDRESS(here), sizeof here) != 0 || listen(l, 1) != 0 || getsockname(l, ADDRESS(named), &length) != 0) {
        check(0, "a listener for connects to wait on");
        close(l);
        return;
    }
    int made[PENDING_MOST], count = 0, pending = -1, started = 1;
    for (int i = 0; i < PENDING_MOST && pending < 0; i++) {
        int c = socket(AF_INET, SOCK_STREAM, 0);
        fcntl(c, F_SETFL, O_NONBLOCK);
        errno = 0;
        if (connect(c, ADDRESS(named), sizeof named) == 0) {
            made[count++] = c;
            continue;
        }
        started &= errno == EINPROGRESS;
        if (writable_within(c, 500) && socket_error(c) == 0)
            made[count++] = c;
        else
            pending = c;
    }
    check(started && count > 0 && pending >= 0, "non-blocking connects: EINPROGRESS, writable and SO_ERROR 0 once made - until nobody takes more");
    if (pending < 0) {
        for (int i = 0; i < count; i++)
            close(made[i]);
        close(l);
        return;
    }
    errno = 0;
    check(connect(pending, ADDRESS(named), sizeof named) == -1 && errno == EALREADY, "connect again while it is being made: EALREADY");
    check(socket_error(pending) == 0, "SO_ERROR while it is being made: 0");

    int blocking = socket(AF_INET, SOCK_STREAM, 0);
    alarms = 0;
    alarm_in(300, 0);
    errno = 0;
    r = connect(blocking, ADDRESS(named), sizeof named);
    check(alarms == 1 && r == -1 && errno == EINTR, "a blocking connect, a handler without SA_RESTART: -1, EINTR");
    signal(SIGALRM, SIG_DFL);
    /* Asked again, it is still being made: EALREADY, as Linux says -
     * not a second wait (k203-threads-2's review). */
    errno = 0;
    check(connect(blocking, ADDRESS(named), sizeof named) == -1 && errno == EALREADY, "the interrupted blocking connect asked again: EALREADY");

    /* Room: both go on to be made. */
    int taken[3] = {-1, -1, -1};
    taken[0] = accept(l, NULL, NULL);
    check(taken[0] >= 0, "one connection taken: room for another");
    check(writable_within(pending, 10000) && socket_error(pending) == 0, "the connection being made is made: writable, SO_ERROR 0");
    errno = 0;
    r = connect(pending, ADDRESS(named), sizeof named);
    check(r == 0 || errno == EISCONN, "and connect again says so");
    check(write(pending, "x", 1) == 1, "and takes bytes");
    taken[1] = accept(l, NULL, NULL);
    check(taken[1] >= 0, "another taken");
    check(writable_within(blocking, 10000) && socket_error(blocking) == 0, "the interrupted connect went on: made");

    /* The queue full again (the two made took the room): a blocking
     * socket whose connection is being made - started without waiting,
     * then made blocking, so that its SYN's tries begin now - and a
     * write on it waits for the connection, without the socket's lock:
     * another thread's look at the socket is answered meanwhile
     * (k203-threads-2's review: it waited behind the write, up to the
     * connect's 31 s); a third thread polls it, waiting on the answer
     * the write and the look settle (its handle kept open while anyone
     * may wait on it). */
    int third = socket(AF_INET, SOCK_STREAM, 0);
    fcntl(third, F_SETFL, O_NONBLOCK);
    errno = 0;
    int connecting = connect(third, ADDRESS(named), sizeof named) == -1 && errno == EINPROGRESS;
    fcntl(third, F_SETFL, 0);
    struct writer writer = { third, 0, -2, 0 };
    struct poller poller = { third, 0 };
    pthread_t writing, polling;
    int threads = connecting && pthread_create(&writing, NULL, write_waiting, &writer) == 0;
    threads = threads && pthread_create(&polling, NULL, poll_waiting, &poller) == 0;
    /* The writer in its write (it has begun; a write that does not
     * wait is done at once). */
    for (int waited = 0; threads && !writer.started && waited < 5000; waited += 10)
        usleep(10 * 1000);
    usleep(300 * 1000);
    long before = now_ms();
    struct sockaddr_in peer;
    socklen_t peer_length = sizeof peer;
    errno = 0;
    int looked = getpeername(third, ADDRESS(peer), &peer_length);
    check(threads && writer.started && looked == -1 && errno == ENOTCONN && now_ms() - before < 2000 && writer.wrote == -2, "while a write waits for the connection: another thread's look answered at once, not made yet");
    taken[2] = accept(l, NULL, NULL);
    if (threads) {
        pthread_join(writing, NULL);
        pthread_join(polling, NULL);
    }
    check(threads && writer.wrote == 1 && writer.error == 0, "the waiting write went once it was made");
    check(threads && (poller.revents & POLLOUT) && !(poller.revents & (POLLERR | POLLNVAL)), "and the poll waiting on it said writable");
    /* The queue full again: connects given up there. Last, so that the
     * waits above are not the longer for it (a SYN asked again backs
     * off). */
    abandoned_connects(&named);
    for (int i = 0; i < 3; i++)
        if (taken[i] >= 0)
            close(taken[i]);
    for (int i = 0; i < count; i++)
        close(made[i]);
    close(pending);
    close(blocking);
    close(third);
    close(l);
}

/* SO_REUSEPORT and TCP_DEFER_ACCEPT (net-fast-5): two sockets of this
 * program listening on one port, each set so, take its connections
 * between them; one not set so hears EADDRINUSE; the port is listened
 * on until the last is closed. A deferred listener's connection comes
 * with its first bytes. */
static void shared_port(void)
{
    int on = 1, value = 0;
    socklen_t size = sizeof value;
    int a = socket(AF_INET, SOCK_STREAM, 0), b = socket(AF_INET, SOCK_STREAM, 0), other = socket(AF_INET, SOCK_STREAM, 0);
    check(setsockopt(a, SOL_SOCKET, SO_REUSEPORT, &on, sizeof on) == 0 && setsockopt(b, SOL_SOCKET, SO_REUSEPORT, &on, sizeof on) == 0 &&
              getsockopt(b, SOL_SOCKET, SO_REUSEPORT, &value, &size) == 0 && value == 1,
          "SO_REUSEPORT: set, and said back");
    struct sockaddr_in here = loopback(0), named;
    socklen_t length = sizeof named;
    check(bind(a, ADDRESS(here), sizeof here) == 0 && listen(a, 4) == 0 && getsockname(a, ADDRESS(named), &length) == 0,
          "SO_REUSEPORT: the first bound and listening");
    check(bind(b, ADDRESS(named), sizeof named) == 0 && listen(b, 4) == 0, "SO_REUSEPORT: a second bound to the same port");
    errno = 0;
    check(bind(other, ADDRESS(named), sizeof named) == -1 && errno == EADDRINUSE, "without SO_REUSEPORT: EADDRINUSE");
    close(other);
    int c1 = socket(AF_INET, SOCK_STREAM, 0), c2 = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(c1, ADDRESS(named), sizeof named) == 0 && connect(c2, ADDRESS(named), sizeof named) == 0, "two connections to the shared port");
    int x = accept(a, NULL, NULL), y = accept(b, NULL, NULL);
    check(x >= 0 && y >= 0, "each listener accepts one of them");
    close(x);
    close(y);
    close(c1);
    close(c2);
    /* The first gone: the second still listens - and, deferred, hands a
     * connection over with its first bytes. */
    close(a);
    check(setsockopt(b, IPPROTO_TCP, TCP_DEFER_ACCEPT, &on, sizeof on) == 0 && getsockopt(b, IPPROTO_TCP, TCP_DEFER_ACCEPT, &value, &size) == 0 &&
              value == 1,
          "TCP_DEFER_ACCEPT: set, and said back");
    int c3 = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(c3, ADDRESS(named), sizeof named) == 0 && write(c3, "first", 5) == 5, "a connection to it, and its first bytes");
    int z = accept(b, NULL, NULL);
    char got[8] = { 0 };
    check(z >= 0 && recv(z, got, sizeof got, MSG_DONTWAIT) == 5 && memcmp(got, "first", 5) == 0,
          "the one left accepts it, its first bytes there at once");
    close(z);
    close(c3);
    close(b);
}

static int self(const struct sockaddr_in *refused)
{
    datagrams();
    pieces();
    streams();
    many();
    names();
    shared_port();
    accept_in_a_thread();
    interrupted_send();
    peer_gone(0, 0);
    peer_gone(1, 0);
    peer_gone(0, 1);
    peer_gone(1, 1);
    unfinished_connects(refused);
    if (failures) {
        printf("cnet: self: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("cnet: self: %d checks, all passed\n", checks);
    return 0;
}

/* NAME's addresses of one family (or both), as getaddrinfo orders them. */
static int addresses(const char *name, const char *family, const char *server)
{
    if (setenv("TAAJ_NAMESERVER", server, 1) != 0)
        return 1;
    struct addrinfo hints, *found;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = strcmp(family, "4") == 0 ? AF_INET : strcmp(family, "6") == 0 ? AF_INET6 : AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int code = getaddrinfo(name, NULL, &hints, &found);
    if (code != 0) {
        printf("cnet: addrs %s %s: %s\n", name, family, gai_strerror(code));
        return 1;
    }
    printf("cnet: addrs %s %s:", name, family);
    for (struct addrinfo *at = found; at; at = at->ai_next) {
        char text[INET6_ADDRSTRLEN];
        const void *bytes = at->ai_family == AF_INET6 ? (const void *)&((struct sockaddr_in6 *)at->ai_addr)->sin6_addr
                                                      : (const void *)&((struct sockaddr_in *)at->ai_addr)->sin_addr;
        printf(" %s", inet_ntop(at->ai_family, bytes, text, sizeof text) ? text : "?");
    }
    printf("\n");
    freeaddrinfo(found);
    return 0;
}

/* ADDRESS's name, by getnameinfo: required (NI_NAMEREQD). */
static int name_of(const char *address, const char *server)
{
    if (setenv("TAAJ_NAMESERVER", server, 1) != 0)
        return 1;
    struct sockaddr_storage storage;
    memset(&storage, 0, sizeof storage);
    socklen_t length;
    if (strchr(address, ':')) {
        struct sockaddr_in6 *in = (struct sockaddr_in6 *)&storage;
        in->sin6_family = AF_INET6;
        length = sizeof *in;
        if (inet_pton(AF_INET6, address, &in->sin6_addr) != 1)
            return 2;
    } else {
        struct sockaddr_in *in = (struct sockaddr_in *)&storage;
        in->sin_family = AF_INET;
        length = sizeof *in;
        if (inet_pton(AF_INET, address, &in->sin_addr) != 1)
            return 2;
    }
    char host[NI_MAXHOST];
    int code = getnameinfo((struct sockaddr *)&storage, length, host, sizeof host, NULL, 0, NI_NAMEREQD);
    if (code != 0) {
        printf("cnet: name %s: %s\n", address, gai_strerror(code));
        return 1;
    }
    printf("cnet: name %s: %s\n", address, host);
    return 0;
}

/* gethostbyname's or gethostbyaddr's answer, on one line. */
static int show_host(const char *asked, struct hostent *found)
{
    if (found == NULL) {
        printf("cnet: host %s: h_errno %d\n", asked, h_errno);
        return 1;
    }
    printf("cnet: host %s: %s,", asked, found->h_name);
    for (char **address = found->h_addr_list; *address; address++) {
        char text[INET_ADDRSTRLEN];
        printf(" %s", inet_ntop(AF_INET, *address, text, sizeof text) ? text : "?");
    }
    printf("\n");
    return 0;
}

/* A connection to this machine by name: whatever NAME is, it has to be
 * this machine, which is listening on every address. */
static int loop_by_name(const char *name)
{
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in here;
    memset(&here, 0, sizeof here);
    here.sin_family = AF_INET;
    socklen_t length = sizeof here;
    if (listener < 0 || bind(listener, (struct sockaddr *)&here, sizeof here) != 0 || listen(listener, 1) != 0
        || getsockname(listener, (struct sockaddr *)&here, &length) != 0) {
        printf("cnet: loop: cannot listen: %s\n", strerror(errno));
        return 1;
    }
    char port[8];
    snprintf(port, sizeof port, "%d", ntohs(here.sin_port));
    struct addrinfo hints, *found;
    memset(&hints, 0, sizeof hints);
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    int code = getaddrinfo(name, port, &hints, &found);
    if (code != 0) {
        printf("cnet: loop %s: %s\n", name, gai_strerror(code));
        close(listener);
        return 1;
    }
    char shown[INET_ADDRSTRLEN];
    inet_ntop(AF_INET, &((struct sockaddr_in *)found->ai_addr)->sin_addr, shown, sizeof shown);
    int out = socket(AF_INET, SOCK_STREAM, 0);
    if (out < 0 || connect(out, found->ai_addr, found->ai_addrlen) != 0) {
        printf("cnet: loop %s: cannot connect to %s: %s\n", name, shown, strerror(errno));
        freeaddrinfo(found);
        close(listener);
        return 1;
    }
    freeaddrinfo(found);
    static const char line[] = "across by name\n";
    int in = accept(listener, NULL, NULL);
    char got[64];
    size_t total = 0;
    if (in >= 0 && write_all(out, line, sizeof line - 1) == 0) {
        shutdown(out, SHUT_WR);
        ssize_t n;
        while (total < sizeof got && (n = read(in, got + total, sizeof got - total)) > 0)
            total += (size_t)n;
    }
    close(out);
    if (in >= 0)
        close(in);
    close(listener);
    if (total != sizeof line - 1 || memcmp(got, line, total) != 0) {
        printf("cnet: loop %s: %zu bytes came, not the line sent\n", name, total);
        return 1;
    }
    printf("cnet: loop %s: %s, %zu bytes across\n", name, shown, total);
    return 0;
}

int main(int argc, char **argv)
{
    /* The interrupted sends alone, ten times over (a lost wake-up is
     * not there every time). */
    if (argc == 2 && strcmp(argv[1], "sends") == 0) {
        for (int n = 0; n < 10; n++) {
            interrupted_send();
            printf("cnet: sends %d: %d checks, %d failed\n", n, checks, failures);
        }
        return failures != 0;
    }
    /* The writes to a peer that closed alone, each said as it ends. */
    if (argc == 2 && strcmp(argv[1], "gone") == 0) {
        for (int n = 0; n < 4; n++) {
            peer_gone(n & 1, n >> 1);
            printf("cnet: gone %d: %d checks, %d failed\n", n, checks, failures);
        }
        return failures != 0;
    }
    if (argc == 2 && strcmp(argv[1], "self") == 0) {
        struct sockaddr_in refused = loopback(9007);
        return self(&refused);
    }
    if (argc == 4 && strcmp(argv[1], "self") == 0) {
        struct sockaddr_in refused = loopback(atoi(argv[3]));
        if (inet_pton(AF_INET, argv[2], &refused.sin_addr) != 1)
            return usage();
        return self(&refused);
    }
    if (argc == 3 && strcmp(argv[1], "six") == 0)
        return six(atoi(argv[2]));
    if (argc == 5 && strcmp(argv[1], "addrs") == 0)
        return addresses(argv[2], argv[3], argv[4]);
    if (argc == 4 && strcmp(argv[1], "name") == 0)
        return name_of(argv[2], argv[3]);
    if (argc == 4 && strcmp(argv[1], "host") == 0) {
        if (setenv("TAAJ_NAMESERVER", argv[3], 1) != 0)
            return 1;
        return show_host(argv[2], gethostbyname(argv[2]));
    }
    if (argc == 4 && strcmp(argv[1], "hostaddr") == 0) {
        struct in_addr address;
        if (inet_pton(AF_INET, argv[2], &address) != 1 || setenv("TAAJ_NAMESERVER", argv[3], 1) != 0)
            return 2;
        return show_host(argv[2], gethostbyaddr(&address, sizeof address, AF_INET));
    }
    if (argc == 3 && strcmp(argv[1], "loop") == 0)
        return loop_by_name(argv[2]);
    if ((argc == 3 || argc == 4) && strcmp(argv[1], "resolve") == 0)
        return resolve(argv[2], argc == 4 ? argv[3] : NULL);
    if (argc >= 5 && strcmp(argv[1], "send") == 0) {
        int port = atoi(argv[3]);
        if (port <= 0 || port > 65535)
            return usage();
        return send_words(argv[2], port, argc - 4, argv + 4);
    }
    if ((argc == 3 || argc == 4) && strcmp(argv[1], "serve") == 0) {
        int port = atoi(argv[2]);
        long count = argc == 4 ? atol(argv[3]) : 1000000000L;
        if (port <= 0 || port > 65535 || count <= 0)
            return usage();
        return serve(port, count);
    }
    return usage();
}
