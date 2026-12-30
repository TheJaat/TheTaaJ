/*
 * netbench-peer.c - both ends of netbench's measurement (K53, K228), for
 * runs over a tap device rather than QEMU's own network.
 *
 *   netbench-peer serve ADDR PORT_FILE
 *       The host's side: as netbench-host.py (SINK, SOURCE and CLOSE
 *       ports, written to PORT_FILE as "SINK SOURCE CLOSE"), bound to
 *       ADDR, in C so that the host is never what limits a guest that
 *       moves gigabytes a second. Until SIGTERM.
 *
 *   netbench-peer client HOST SINK SOURCE CLOSE MIB
 *       What netbench measures of TCP, from a Linux machine: MIB to SINK,
 *       MIB from SOURCE, 200 connections to CLOSE, and MIB through this
 *       machine's own loopback. The lines are netbench's own, so one
 *       grep reads both.
 *
 * Run as process 1 (the init of tools/nettap/linux-guest.sh's
 * initramfs) it first loads /m/1.ko, /m/2.ko ... (virtio-net and what it
 * needs), gives eth0 10.0.2.15/24 and lo 127.0.0.1, takes "nb=SINK,
 * SOURCE,CLOSE,MIB" from the kernel's command line (the environment),
 * measures against 10.0.2.2, and powers the machine off.
 *
 * MB/s is netbench's: bytes * 1000 / ns, from just after the connection
 * is made until the last byte (out: until SINK's count is back).
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <net/if.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#define CHUNK (64 << 10)
#define CONNECTIONS 200
/* A short exchange (net-fast-5): the request's and the answer's sizes,
 * as a small HTTP/1.0 one, the server closing after its answer. */
#define REQUEST 64
#define ANSWER 256
#define EXCHANGES 1000
#define EXCHANGE_THREADS 4
#define PULLED_PORT 9300
#define LOOPBACK_PORT 9100

static char zeros[1 << 20];

static uint64_t now_ns(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static int write_all(int fd, const void *data, size_t n)
{
    const char *p = data;
    while (n > 0) {
        ssize_t w = write(fd, p, n);
        if (w < 0) {
            if (errno == EINTR)
                continue;
            return -1;
        }
        p += w;
        n -= (size_t)w;
    }
    return 0;
}

static int read_exactly(int fd, void *data, size_t n)
{
    char *p = data;
    while (n > 0) {
        ssize_t r = read(fd, p, n);
        if (r < 0 && errno == EINTR)
            continue;
        if (r <= 0)
            return -1;
        p += r;
        n -= (size_t)r;
    }
    return 0;
}

/* Everything until the end: how many bytes (or -1). */
static int64_t read_all(int fd, size_t buffer)
{
    static __thread char *space;
    if (!space)
        space = malloc(1 << 20);
    int64_t total = 0;
    for (;;) {
        ssize_t r = read(fd, space, buffer);
        if (r < 0 && errno == EINTR)
            continue;
        if (r < 0)
            return -1;
        if (r == 0)
            return total;
        total += r;
    }
}

static int send_count(int fd, uint64_t count)
{
    while (count > 0) {
        size_t n = count < CHUNK ? (size_t)count : CHUNK;
        if (write_all(fd, zeros, n) < 0)
            return -1;
        count -= n;
    }
    return 0;
}

/* ---- the server's side ---- */

enum kind { SINK, SOURCE, CLOSE, EXCHANGE, PULL };
#define KINDS 5

struct served {
    int fd;
    enum kind kind;
};

/* One exchange as the client: connect, the request, the answer until the
 * end. Its time in ns, or 0 if it failed. */
static uint64_t exchange(uint32_t host, uint16_t port);

static int compare_u64(const void *a, const void *b)
{
    uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
    return x < y ? -1 : x > y;
}

struct exchanges {
    uint32_t host;
    uint16_t port;
    uint32_t count;
    uint64_t *times;
    int failed;
};

static void *exchanges_thread(void *arg)
{
    struct exchanges *e = arg;
    for (uint32_t i = 0; i < e->count; i++) {
        e->times[i] = exchange(e->host, e->port);
        if (!e->times[i]) {
            e->failed = 1;
            return NULL;
        }
    }
    return NULL;
}

/* COUNT exchanges with HOST:PORT on THREADS threads at once: the total
 * ns and the median exchange's, or 0 if any failed. */
static uint64_t exchanges(uint32_t host, uint16_t port, uint32_t count, uint32_t threads, uint64_t *median)
{
    if (threads < 1)
        threads = 1;
    if (threads > 64)
        threads = 64;
    uint64_t *times = calloc(count ? count : 1, sizeof *times);
    struct exchanges e[64];
    pthread_t t[64];
    uint64_t start = now_ns();
    uint32_t given = 0;
    for (uint32_t k = 0; k < threads; k++) {
        uint32_t n = count / threads + (k < count % threads);
        e[k] = (struct exchanges){ host, port, n, times + given, 0 };
        given += n;
        pthread_create(&t[k], NULL, exchanges_thread, &e[k]);
    }
    int failed = 0;
    for (uint32_t k = 0; k < threads; k++) {
        pthread_join(t[k], NULL);
        failed |= e[k].failed;
    }
    uint64_t ns = now_ns() - start;
    qsort(times, count, sizeof *times, compare_u64);
    *median = count ? times[count / 2] : 0;
    free(times);
    return failed ? 0 : (ns ? ns : 1);
}

/* PULL: the guest asks for COUNT exchanges with its PORT on THREADS
 * threads (u32, u16, u16, little-endian), made from here to the guest;
 * answered with the total ns and the median's (u64 each; 0 if any
 * failed). Measures the guest's accepting side. */
static void pull(int fd)
{
    unsigned char asked[8];
    struct sockaddr_in from;
    socklen_t len = sizeof from;
    if (read_exactly(fd, asked, 8) < 0 || getpeername(fd, (struct sockaddr *)&from, &len) < 0)
        return;
    uint32_t count = asked[0] | asked[1] << 8 | asked[2] << 16 | (uint32_t)asked[3] << 24;
    uint16_t port = (uint16_t)(asked[4] | asked[5] << 8);
    uint16_t threads = (uint16_t)(asked[6] | asked[7] << 8);
    uint64_t answer[2] = { 0, 0 };
    answer[0] = exchanges(from.sin_addr.s_addr, port, count, threads, &answer[1]);
    write_all(fd, answer, sizeof answer);
}

static void *handle(void *arg)
{
    struct served *s = arg;
    int fd = s->fd;
    if (s->kind == SINK) {
        int64_t total = read_all(fd, 1 << 20);
        uint64_t le = total < 0 ? 0 : (uint64_t)total;
        write_all(fd, &le, 8);
    } else if (s->kind == SOURCE) {
        uint64_t asked;
        if (read_exactly(fd, &asked, 8) == 0)
            send_count(fd, asked);
    } else if (s->kind == EXCHANGE) {
        char request[REQUEST];
        if (read_exactly(fd, request, REQUEST) == 0)
            write_all(fd, zeros, ANSWER);
    } else if (s->kind == PULL) {
        pull(fd);
    }
    close(fd);
    free(s);
    return NULL;
}

struct listening {
    int fd;
    enum kind kind;
};

static void *serve_loop(void *arg)
{
    struct listening *l = arg;
    for (;;) {
        int fd = accept(l->fd, NULL, NULL);
        if (fd < 0) {
            if (errno == EINTR)
                continue;
            return NULL;
        }
        struct served *s = malloc(sizeof *s);
        s->fd = fd;
        s->kind = l->kind;
        pthread_t t;
        if (pthread_create(&t, NULL, handle, s) != 0) {
            close(fd);
            free(s);
            continue;
        }
        pthread_detach(t);
    }
}

static int listen_on(uint32_t addr, uint16_t port, uint16_t *bound)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = addr };
    if (bind(fd, (struct sockaddr *)&a, sizeof a) < 0 || listen(fd, 64) < 0) {
        perror("netbench-peer: bind");
        exit(1);
    }
    socklen_t len = sizeof a;
    getsockname(fd, (struct sockaddr *)&a, &len);
    *bound = ntohs(a.sin_port);
    return fd;
}

/* Starts SINK, SOURCE, CLOSE, EXCHANGE and PULL on addr (port 0: any),
 * in threads. */
static void start_serving(uint32_t addr, uint16_t first_port, uint16_t ports[KINDS])
{
    for (int k = 0; k < KINDS; k++) {
        struct listening *l = malloc(sizeof *l);
        l->kind = (enum kind)k;
        l->fd = listen_on(addr, first_port ? (uint16_t)(first_port + k) : 0, &ports[k]);
        pthread_t t;
        pthread_create(&t, NULL, serve_loop, l);
        pthread_detach(t);
    }
}

static volatile sig_atomic_t stopping;
static void on_term(int sig)
{
    (void)sig;
    stopping = 1;
}

static int serve(const char *addr, const char *port_file)
{
    struct in_addr a;
    if (inet_pton(AF_INET, addr, &a) != 1) {
        fprintf(stderr, "netbench-peer: %s is not an address\n", addr);
        return 2;
    }
    signal(SIGTERM, on_term);
    signal(SIGPIPE, SIG_IGN);
    uint16_t ports[KINDS];
    start_serving(a.s_addr, 0, ports);
    char tmp[4096];
    snprintf(tmp, sizeof tmp, "%s.new", port_file);
    FILE *f = fopen(tmp, "w");
    if (!f) {
        perror(tmp);
        return 1;
    }
    fprintf(f, "%u %u %u %u %u\n", ports[0], ports[1], ports[2], ports[3], ports[4]);
    fclose(f);
    rename(tmp, port_file);
    while (!stopping)
        pause();
    return 0;
}

/* ---- the client's side ---- */

static int connect_to(uint32_t host, uint16_t port)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = host };
    if (connect(fd, (struct sockaddr *)&a, sizeof a) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static int64_t to_sink(uint32_t host, uint16_t port, uint64_t bulk)
{
    int fd = connect_to(host, port);
    if (fd < 0)
        return -1;
    uint64_t start = now_ns();
    uint64_t count = 0;
    if (send_count(fd, bulk) < 0 || shutdown(fd, SHUT_WR) < 0 || read_exactly(fd, &count, 8) < 0 || count != bulk) {
        close(fd);
        return -1;
    }
    uint64_t ns = now_ns() - start;
    close(fd);
    return (int64_t)(bulk * 1000 / (ns ? ns : 1));
}

static int64_t from_source(uint32_t host, uint16_t port, uint64_t bulk)
{
    int fd = connect_to(host, port);
    if (fd < 0)
        return -1;
    uint64_t start = now_ns();
    if (write_all(fd, &bulk, 8) < 0) {
        close(fd);
        return -1;
    }
    int64_t got = read_all(fd, CHUNK);
    uint64_t ns = now_ns() - start;
    close(fd);
    if (got != (int64_t)bulk)
        return -1;
    return (int64_t)(bulk * 1000 / (ns ? ns : 1));
}

static int64_t connections(uint32_t host, uint16_t port)
{
    uint64_t start = now_ns();
    for (int i = 0; i < CONNECTIONS; i++) {
        int fd = connect_to(host, port);
        if (fd < 0)
            return -1;
        read_all(fd, CHUNK);
        close(fd);
    }
    uint64_t ns = now_ns() - start;
    return (int64_t)((uint64_t)CONNECTIONS * 1000000000u / (ns ? ns : 1));
}

static uint64_t exchange(uint32_t host, uint16_t port)
{
    uint64_t start = now_ns();
    int fd = connect_to(host, port);
    if (fd < 0)
        return 0;
    int64_t got = -1;
    if (write_all(fd, zeros, REQUEST) == 0)
        got = read_all(fd, CHUNK);
    close(fd);
    return got == ANSWER ? now_ns() - start : 0;
}

/* netbench's lines for short exchanges: made from here with EXCHANGE on
 * one thread and on EXCHANGE_THREADS, and taken here (the host pulled:
 * PULL) by one thread and by EXCHANGE_THREADS, each accepting on its
 * own listener of one port (SO_REUSEPORT). */
static void print_exchanges(const char *what, uint32_t count, uint32_t threads, uint64_t ns, uint64_t median)
{
    if (!ns)
        printf("netbench: %s, %u on %u threads FAILED\n", what, count, threads);
    else
        printf("netbench: %s, %u on %u threads: %llu a second, median %llu us\n", what, count, threads,
               (unsigned long long)((uint64_t)count * 1000000000u / ns), (unsigned long long)(median / 1000));
    fflush(stdout);
}

struct accepting {
    int fd;
};

static void *accept_loop(void *arg)
{
    struct accepting *a = arg;
    for (;;) {
        int fd = accept(a->fd, NULL, NULL);
        if (fd < 0) {
            if (errno == EINTR)
                continue;
            return NULL;
        }
        char request[REQUEST];
        if (read_exactly(fd, request, REQUEST) == 0)
            write_all(fd, zeros, ANSWER);
        close(fd);
    }
}

static void pulled(uint32_t host, uint16_t pull_port, uint16_t port, uint32_t count, uint16_t threads)
{
    /* One listener a thread on one port, SO_REUSEPORT, each handing a
     * connection over with its request (TCP_DEFER_ACCEPT): Linux's
     * best, and what TheTaaJ's netbench asks of its own. */
    for (uint16_t k = 0; k < threads; k++) {
        int fd = socket(AF_INET, SOCK_STREAM, 0);
        int one = 1;
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
        setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &one, sizeof one);
        setsockopt(fd, IPPROTO_TCP, TCP_DEFER_ACCEPT, &one, sizeof one);
        struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(INADDR_ANY) };
        if (bind(fd, (struct sockaddr *)&a, sizeof a) < 0 || listen(fd, 128) < 0) {
            printf("netbench: taken, %u on %u threads FAILED (listen: %s)\n", count, threads, strerror(errno));
            return;
        }
        struct accepting *l = malloc(sizeof *l);
        l->fd = fd;
        pthread_t t;
        pthread_create(&t, NULL, accept_loop, l);
        pthread_detach(t);
    }
    uint64_t answer[2] = { 0, 0 };
    int fd = connect_to(host, pull_port);
    unsigned char asked[8] = { count, count >> 8, count >> 16, count >> 24, port, port >> 8, threads, threads >> 8 };
    if (fd < 0 || write_all(fd, asked, 8) < 0 || read_exactly(fd, answer, sizeof answer) < 0)
        answer[0] = 0;
    if (fd >= 0)
        close(fd);
    print_exchanges("taken", count, threads, answer[0], answer[1]);
}

static void short_exchanges(uint32_t host, uint16_t exchange_port, uint16_t pull_port)
{
    uint64_t median;
    uint64_t ns = exchanges(host, exchange_port, EXCHANGES, 1, &median);
    print_exchanges("made", EXCHANGES, 1, ns, median);
    ns = exchanges(host, exchange_port, EXCHANGES, EXCHANGE_THREADS, &median);
    print_exchanges("made", EXCHANGES, EXCHANGE_THREADS, ns, median);
    pulled(host, pull_port, PULLED_PORT, EXCHANGES, 1);
    pulled(host, pull_port, PULLED_PORT + 1, EXCHANGES, EXCHANGE_THREADS);
}

static int client(uint32_t host, uint16_t sink, uint16_t source, uint16_t closing, uint64_t mib, int loopback)
{
    signal(SIGPIPE, SIG_IGN);
    uint64_t bulk = mib << 20;
    int64_t r = to_sink(host, sink, bulk);
    if (r < 0)
        printf("netbench: TCP out FAILED\n");
    else
        printf("netbench: TCP out, %llu MiB: %lld MB/s (linux)\n", (unsigned long long)mib, (long long)r);
    fflush(stdout);
    r = from_source(host, source, bulk);
    if (r < 0)
        printf("netbench: TCP in FAILED\n");
    else
        printf("netbench: TCP in, %llu MiB: %lld MB/s\n", (unsigned long long)mib, (long long)r);
    fflush(stdout);
    r = connections(host, closing);
    if (r < 0)
        printf("netbench: connections FAILED\n");
    else
        printf("netbench: connections, %d made and ended: %lld a second\n", CONNECTIONS, (long long)r);
    fflush(stdout);
    if (loopback) {
        uint16_t ports[KINDS];
        uint32_t lo = htonl(INADDR_LOOPBACK);
        start_serving(lo, LOOPBACK_PORT, ports);
        r = to_sink(lo, ports[0], bulk);
        if (r < 0)
            printf("netbench: TCP through loopback FAILED\n");
        else
            printf("netbench: TCP through loopback, %llu MiB: %lld MB/s (linux)\n", (unsigned long long)mib, (long long)r);
    }
    printf("netbench: done\n");
    fflush(stdout);
    return 0;
}

/* ---- process 1 of the Linux guest ---- */

static void load_modules(void)
{
    for (int i = 1; i < 10; i++) {
        char path[32];
        snprintf(path, sizeof path, "/m/%d.ko", i);
        int fd = open(path, O_RDONLY | O_CLOEXEC);
        if (fd < 0)
            return;
        if (syscall(SYS_finit_module, fd, "", 0) != 0 && errno != EEXIST)
            printf("netbench-peer: %s: %s\n", path, strerror(errno));
        close(fd);
    }
}

static int interface_up(const char *name, const char *addr, const char *mask)
{
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    struct ifreq r;
    memset(&r, 0, sizeof r);
    strncpy(r.ifr_name, name, IFNAMSIZ - 1);
    struct sockaddr_in *a = (struct sockaddr_in *)&r.ifr_addr;
    a->sin_family = AF_INET;
    inet_pton(AF_INET, addr, &a->sin_addr);
    if (ioctl(fd, SIOCSIFADDR, &r) < 0)
        goto fail;
    inet_pton(AF_INET, mask, &a->sin_addr);
    if (ioctl(fd, SIOCSIFNETMASK, &r) < 0)
        goto fail;
    if (ioctl(fd, SIOCGIFFLAGS, &r) < 0)
        goto fail;
    r.ifr_flags |= IFF_UP | IFF_RUNNING;
    if (ioctl(fd, SIOCSIFFLAGS, &r) < 0)
        goto fail;
    close(fd);
    return 0;
fail:
    printf("netbench-peer: %s: %s\n", name, strerror(errno));
    close(fd);
    return -1;
}

static int as_init(void)
{
    mkdir("/proc", 0755);
    mount("proc", "/proc", "proc", 0, NULL);
    load_modules();
    interface_up("lo", "127.0.0.1", "255.0.0.0");
    const char *nb = getenv("nb");
    unsigned sink, source, closing, mib, exchange_port = 0, pull_port = 0;
    if (interface_up("eth0", "10.0.2.15", "255.255.255.0") == 0 && nb &&
        sscanf(nb, "%u,%u,%u,%u,%u,%u", &sink, &source, &closing, &mib, &exchange_port, &pull_port) >= 4) {
        printf("netbench-peer: this machine is 10.0.2.15 (Linux)\n");
        fflush(stdout);
        /* The host's side may need a moment to see the link. */
        uint32_t host;
        inet_pton(AF_INET, "10.0.2.2", &host);
        for (int tries = 0; tries < 50; tries++) {
            int fd = connect_to(host, (uint16_t)closing);
            if (fd >= 0) {
                close(fd);
                break;
            }
            usleep(100000);
        }
        if (mib)
            client(host, (uint16_t)sink, (uint16_t)source, (uint16_t)closing, mib, 1);
        if (exchange_port && pull_port) {
            short_exchanges(host, (uint16_t)exchange_port, (uint16_t)pull_port);
            printf("netbench: exchanges done\n");
        }
        /* What was sent again, as TheTaaJ's netinfo says it. */
        FILE *snmp = fopen("/proc/net/snmp", "r");
        char line[1024];
        int seen = 0;
        while (snmp && fgets(line, sizeof line, snmp)) {
            unsigned long v[13];
            if (strncmp(line, "Tcp: ", 5) == 0 && seen++ == 1 &&
                sscanf(line + 5, "%lu %lu %lu %lu %lu %lu %lu %lu %lu %lu %lu %lu", &v[0], &v[1], &v[2], &v[3], &v[4],
                       &v[5], &v[6], &v[7], &v[8], &v[9], &v[10], &v[11]) == 12)
                printf("tcp      %lu segments in, %lu sent again\n", v[9], v[11]);
        }
        if (snmp)
            fclose(snmp);
    } else {
        printf("netbench-peer: no network, or no nb= on the command line\n");
    }
    fflush(stdout);
    sync();
    reboot(RB_POWER_OFF);
    return 0;
}

int main(int argc, char **argv)
{
    if (getpid() == 1)
        return as_init();
    if (argc == 4 && strcmp(argv[1], "serve") == 0)
        return serve(argv[2], argv[3]);
    if ((argc == 7 || argc == 8) && strcmp(argv[1], "client") == 0) {
        struct in_addr a;
        if (inet_pton(AF_INET, argv[2], &a) != 1)
            return 2;
        return client(a.s_addr, (uint16_t)atoi(argv[3]), (uint16_t)atoi(argv[4]), (uint16_t)atoi(argv[5]),
                      strtoull(argv[6], NULL, 10), argc == 8);
    }
    fprintf(stderr, "usage: netbench-peer serve ADDR PORT_FILE\n"
                    "       netbench-peer client HOST SINK SOURCE CLOSE MIB [loopback]\n");
    return 2;
}
