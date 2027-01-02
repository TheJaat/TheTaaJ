/* lldb-stand-in: what debugauth-test puts on a test disk as /bin/lldb,
   signed as it, for lldbrun to start (TheTaaJ debug-auth-1). lldb itself
   is 86 MB and needs LLVM's objects built; this speaks for it with
   libc's own start - which takes the directory lldbrun mounts at
   /debugserver - and libc's own connect(), as lldb's DomainSocket does,
   and enough of gdb's protocol to see the program served.

   argv as lldbrun gives it: PROGRAM-FILE -o "process connect -p
   gdb-remote unix-connect:///debugserver/link" OPTION...

   The options, the test's:
     (none)        connect; ?, g; a second connect (refused); no network
                   (a TCP connect fails); c to the program's end; then a
                   typed line read and shown
     --word        only shown with the rest of argv
     --quit-first  exit 3 at once, never connecting
     --loop        connect; ?, c; Ctrl+C at the terminal sends ^C on the
                   link, as lldb's handler does: the stop shown; g (the
                   program still there); k
     --no-read     connect; ?, c; then wait for the link to end (a
                   background job: reads nothing typed); SIGTERM ignored */
#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

static volatile sig_atomic_t interrupted;

static void on_interrupt(int signal)
{
    (void)signal;
    interrupted = 1;
}

static const char *url_path(const char *command)
{
    const char *scheme = strstr(command, "unix-connect://");
    return scheme ? scheme + strlen("unix-connect://") : NULL;
}

static int connect_to(const char *path)
{
    struct sockaddr_un address;
    int link = socket(AF_UNIX, SOCK_STREAM, 0);
    if (link < 0)
        return -errno;
    memset(&address, 0, sizeof address);
    address.sun_family = AF_UNIX;
    strncpy(address.sun_path, path, sizeof address.sun_path - 1);
    if (connect(link, (struct sockaddr *)&address, sizeof address) < 0) {
        int error = errno;
        close(link);
        return -error;
    }
    return link;
}

static void send_packet(int link, const char *data)
{
    char framed[256];
    unsigned sum = 0;
    for (const char *p = data; *p; p++)
        sum = (sum + (unsigned char)*p) & 0xff;
    int length = snprintf(framed, sizeof framed, "$%s#%02x", data, sum);
    if (write(link, framed, (size_t)length) != length)
        printf("stand-in: a write to the link failed: %s\n", strerror(errno));
}

/* The next packet's data into out ('+' acks skipped), acknowledged;
   waiting at most ms for each read (-1: for ever, Ctrl+C looked at
   each second). 0 on success. */
static char held[8192];
static size_t held_length;

static int next_packet(int link, char *out, size_t out_size, int ms)
{
    for (;;) {
        size_t start = 0;
        while (start < held_length && held[start] == '+')
            start++;
        char *dollar = memchr(held + start, '$', held_length - start);
        char *hash = dollar ? memchr(dollar, '#', (size_t)(held + held_length - dollar)) : NULL;
        if (hash && hash + 3 <= held + held_length) {
            size_t length = (size_t)(hash - dollar - 1);
            if (length >= out_size)
                length = out_size - 1;
            memcpy(out, dollar + 1, length);
            out[length] = 0;
            size_t used = (size_t)(hash + 3 - held);
            memmove(held, held + used, held_length - used);
            held_length -= used;
            /* The ack: lost if the link has gone meanwhile (lldbrun
               closes it once the session is over), which is no error. */
            if (write(link, "+", 1) != 1)
                (void)0;
            return 0;
        }
        struct pollfd wait = { link, POLLIN, 0 };
        int ready = poll(&wait, 1, ms < 0 ? 1000 : ms);
        if (ready < 0 && errno == EINTR)
            ready = 0;
        if (ready < 0)
            return -1;
        if (ready == 0) {
            if (ms >= 0)
                return -1;
            if (interrupted) {
                interrupted = 0;
                printf("stand-in: Ctrl+C: ^C sent on the link\n");
                fflush(stdout);
                if (write(link, "\x03", 1) != 1)
                    return -1;
            }
            continue;
        }
        if (held_length == sizeof held)
            return -1;
        ssize_t got = read(link, held + held_length, sizeof held - held_length);
        if (got <= 0)
            return -1;
        held_length += (size_t)got;
    }
}

static int ask(int link, const char *data, char *out, size_t size, const char *what)
{
    send_packet(link, data);
    if (next_packet(link, out, size, 10000) != 0) {
        printf("stand-in: FAILED: no answer to %s\n", what);
        return -1;
    }
    return 0;
}

int main(int argc, char **argv)
{
    char reply[4096];
    int loop = 0, no_read = 0;

    /* As lldb: a write to a link that has gone is an error, not an end. */
    signal(SIGPIPE, SIG_IGN);
    printf("stand-in: argv:");
    for (int i = 0; i < argc; i++)
        printf(" [%s]", argv[i]);
    printf("\n");
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--quit-first") == 0) {
            printf("stand-in: quitting first\n");
            return 3;
        }
        loop |= strcmp(argv[i], "--loop") == 0;
        no_read |= strcmp(argv[i], "--no-read") == 0;
    }
    /* argv[1] the program's file, argv[2] "-o", argv[3] the command. */
    const char *path = argc > 3 && strcmp(argv[2], "-o") == 0 ? url_path(argv[3]) : NULL;
    if (!path) {
        printf("stand-in: FAILED: no unix-connect:// command after the program's file\n");
        return 1;
    }
    int link = connect_to(path);
    if (link < 0) {
        printf("stand-in: FAILED: connect to %s: %s\n", path, strerror(-link));
        return 1;
    }
    printf("stand-in: connected to %s\n", path);
    if (ask(link, "?", reply, sizeof reply, "?") != 0)
        return 1;
    printf("stand-in: ? answered %.40s\n", reply);

    if (loop || no_read) {
        signal(SIGINT, on_interrupt);
        /* In the background, SIGTERM is lldbrun's to act on: ignored
           here, so that its handler, not this program's end, is tested. */
        if (no_read)
            signal(SIGTERM, SIG_IGN);
        send_packet(link, "c");
        printf("stand-in: running\n");
        fflush(stdout);
        if (next_packet(link, reply, sizeof reply, -1) != 0) {
            printf("stand-in: the link ended\n");
            return 0;
        }
        printf("stand-in: stopped: %.40s\n", reply);
        if (ask(link, "g", reply, sizeof reply, "g") != 0)
            return 1;
        printf("stand-in: g answered %zu hex digits: the program is there\n", strlen(reply));
        send_packet(link, "k");
        if (next_packet(link, reply, sizeof reply, 10000) == 0)
            printf("stand-in: k answered %.40s\n", reply);
        return 0;
    }

    if (ask(link, "g", reply, sizeof reply, "g") != 0)
        return 1;
    printf("stand-in: g answered %zu hex digits\n", strlen(reply));
    int second = connect_to(path);
    if (second >= 0) {
        printf("stand-in: FAILED: a second connect was taken\n");
        close(second);
    } else {
        printf("stand-in: a second connect: %s%s\n", strerror(-second), -second == ECONNREFUSED ? " (ECONNREFUSED)" : "");
    }
    int tcp = socket(AF_INET, SOCK_STREAM, 0);
    if (tcp < 0) {
        printf("stand-in: no network: a TCP socket: %s\n", strerror(errno));
    } else {
        struct sockaddr_in to;
        memset(&to, 0, sizeof to);
        to.sin_family = AF_INET;
        to.sin_port = htons(1240);
        to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        if (connect(tcp, (struct sockaddr *)&to, sizeof to) == 0)
            printf("stand-in: FAILED: a TCP connection was made\n");
        else
            printf("stand-in: no network: a TCP connect: %s\n", strerror(errno));
        close(tcp);
    }
    send_packet(link, "c");
    if (next_packet(link, reply, sizeof reply, 20000) != 0) {
        printf("stand-in: FAILED: no stop reply to c\n");
        return 1;
    }
    printf("stand-in: c answered %.40s\n", reply);
    close(link);
    printf("stand-in: type a line\n");
    fflush(stdout);
    char line[128];
    if (fgets(line, sizeof line, stdin)) {
        line[strcspn(line, "\n")] = 0;
        printf("stand-in: read: %s\n", line);
    } else {
        printf("stand-in: FAILED: no line read\n");
    }
    return 0;
}
