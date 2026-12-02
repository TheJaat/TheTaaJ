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
 *   cnet self                        this machine talking to itself
 *                                    (K33, K49, K55): UDP and TCP to
 *                                    127.0.0.1, non-blocking calls,
 *                                    poll, and more sockets than the
 *                                    service had: "cnet: self: N
 *                                    checks, all passed"
 *
 * The same source compiles on Linux unchanged (try `cc cnet.c`): that
 * is the point of these calls. A program is given the network only by
 * whoever starts it - the shell gives it to this one. */

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <netinet/in.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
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
        printf("cnet: self: failed: %s (errno %d)\n", what, errno);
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
 * connections at most before. (Within the 32 descriptors a program has
 * here: 24 sockets; 12 connections, each two to the service.) */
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

static int self(void)
{
    datagrams();
    pieces();
    streams();
    many();
    if (failures) {
        printf("cnet: self: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    printf("cnet: self: %d checks, all passed\n", checks);
    return 0;
}

int main(int argc, char **argv)
{
    if (argc == 2 && strcmp(argv[1], "self") == 0)
        return self();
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
