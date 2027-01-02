/*
 * taajbench.c - the TheTaaJ-against-Linux benchmark's in-guest program
 * (bench-1, bench/README.md). One C source, built static for both
 * systems: for TheTaaJ with its clang target and libc (make bench64), for
 * Linux with the host's gcc -static. Every result is one line,
 *
 *     taajbench: NAME VALUE UNIT
 *
 * which bench/run.py collects. It measures; it does not judge. The
 * lines are kept and printed together at the end, so that drawing them
 * (TheTaaJ's terminal and display) overlaps no measurement.
 *
 *   taajbench all DIR HOST PORT   every measurement below, in order
 *   taajbench files DIR           small files and one big file in DIR
 *   taajbench spawn               posix_spawn + waitpid of a program that exits
 *   taajbench mem                 anonymous memory: first touches
 *   taajbench switch              pipe ping-pong (processes, threads), yield
 *   taajbench syscall             getpid's round trip
 *   taajbench net HOST PORT       TCP to bench/hostserver.py
 *   taajbench exit                returns at once: what spawn starts
 *   taajbench pong                echoes bytes stdin -> stdout: the
 *                                 other process of the ping-pong
 *   taajbench mapspin SECONDS     mmap and munmap 1 MiB, untouched, for
 *                                 SECONDS: for `profile` to watch
 *                                 (mem-fast-2), no result
 *   taajbench readspin SECONDS    mem_touch_read's loop for SECONDS
 *   taajbench pingspin SECONDS    pipe_thread's ping-pong for SECONDS
 *   taajbench latencyspin SECONDS pipe_latency's stream for SECONDS,
 *                                 then its chunks' latencies: average,
 *                                 median, 90/99/99.9% (ipc-fast-2)
 *
 * The measurements:
 *   small_create     COUNT files of 4 KiB: open(O_CREAT|O_TRUNC), write,
 *                    fsync, close - us a file. TaajFS makes every request
 *                    durable before it answers; on Linux fsync is what
 *                    asks the same (small_create_nosync is without it)
 *   small_stat       stat of each, in a mixed order - us a file
 *   small_read       open, read 4 KiB, close - us a file
 *   small_reopen     the same, of one file again and again (fs-cache-1:
 *                    what a program that reads one file again costs) -
 *                    us a time
 *   small_unlink     unlink of each - us a file
 *   big_write        BIG MiB in 64 KiB writes, then fsync - MB/s
 *   big_write_1m     the same in 1 MiB writes - MB/s
 *   append_4k        4 MiB in 4 KiB writes to a new file - us a write,
 *                    the writes alone (what one write costs, apart from
 *                    bytes); append_4k_fsync, the fsync after them, in us
 *   append_12k, append_20k  256 writes of 12 KiB (3 MiB) and of 20 KiB
 *                    (5 MiB) the same way: either side of TheTaaJ's
 *                    one-message write; and each one's _fsync
 *   big_read         the same file read back in 64 KiB reads - MB/s;
 *                    whatever the system kept of it is used (Linux's page
 *                    cache holds all of it): see big_read_cold
 *   big_read_cold    Linux only: after drop_caches - MB/s from the disk
 *   spawn            posix_spawnp("taajbench exit") and waitpid - us each
 *   mem_touch        MEM MiB mapped anonymous as 1 MiB mappings, one byte
 *                    written in each 4 KiB page - ns a page (a 4 KiB
 *                    first-touch fault each; Linux: MADV_NOHUGEPAGE)
 *   mem_touch_rate   the same as faults a second
 *   mem_touch_big    one mapping of MEM MiB, touched the same way, big
 *                    pages allowed (TheTaaJ's 2 MiB windows, K91; Linux:
 *                    MADV_HUGEPAGE) - ns a 4 KiB page
 *   mem_touch_read   mem_touch read instead of written (the zero page
 *                    where the system has one) - ns a page
 *   mem_file_touch   a 16 MiB file (written first, then read whole once,
 *                    so the system holds it) mapped private read-only,
 *                    one byte read in each 4 KiB page - ns a page
 *                    (mem-fast-1: fault-around maps a fault's neighbours)
 *   mem_file_first_touch  the same, the first of the two mappings: on
 *                    TheTaaJ each page asked of the file service
 *   mmap_munmap      mmap and munmap of 1 MiB anonymous, untouched - us
 *   mmap_munmap_many the same with MANY_MAPS other mappings there, one
 *                    page each, read-only and writable in turn (so that
 *                    Linux keeps them apart, as it does not neighbours
 *                    alike): what finding room and the record cost
 *                    with many - us
 *   munmap_touched   munmap of 1 MiB anonymous, all of it touched, while
 *                    a second thread runs on the other CPU (its TLB to
 *                    be told) - us
 *   mprotect_touched mprotect of the same to read-only and back, the
 *                    second thread running - us for each of the two
 *   malloc_small     malloc(64) and free, one thread - ns a pair
 *   malloc_small_2t  the same in two threads at once - ns a pair, each
 *   malloc_mixed     2000 blocks of 16 to 1024 bytes, then all freed,
 *                    over and over - ns an allocation and its free
 *   memcpy_4k        memcpy of 4 KiB, in the cache - GB/s
 *   memcpy_big       memcpy of 16 MiB - GB/s
 *   memset_big       memset of 16 MiB - GB/s
 *   strlen_4k        strlen of a 4095-byte string - ns
 *   pipe_proc        a byte back and forth through two pipes between two
 *                    processes - us a round trip (two switches)
 *   pipe_thread      the same between two threads of one process
 *   pipe_twowrite    pipe_thread with two 1-byte writes before each read
 *                    (a header and a body; two lines of line-buffered
 *                    output): the echo thread answers each - us a round
 *                    trip of the two
 *   pipe_compute     4 KiB chunks through a pipe whose two ends both
 *                    compute 50 us a chunk (a writer thread before each
 *                    write, the reader after each read) - us a chunk: 50
 *                    when the two run at once on two CPUs, 100 when they
 *                    take turns on one (ipc-direct-1's check that a
 *                    pipe's reader woken onto its writer's CPU does not
 *                    cost a pipeline its second CPU)
 *   pipe_latency     a writer thread that computes 200 us, then writes a
 *                    4 KiB chunk stamped with the time; the reader, which
 *                    computes 10 us a chunk and so waits for each: us from
 *                    the write to the read's return, on average - the
 *                    reader's wake-up, with the writer going on working
 *   pipe_latency_slow  the same with 5 ms between writes (a slice's
 *                    scale: a reader held on its writer's CPU to the tick
 *                    would show here)
 *   yield            sched_yield in a loop, alone - ns a call
 *   getpid           getpid in a loop - ns a call (the library's answer:
 *                    TheTaaJ's libc keeps the number after the first
 *                    ask, as glibc did before 2.25; musl asks each time)
 *   getpid_syscall   the same as the system call itself, never a
 *                    library's copy: the floor of every call - ns a call
 *   clock_gettime    clock_gettime(CLOCK_MONOTONIC) in a loop - ns a call
 *   tcp_out          BIG MiB to the host, until it says it has all - MB/s
 *   tcp_in           BIG MiB from the host - MB/s
 *   tcp_rtt          64 bytes to the host's echo and back - median us
 *   tcp_connect      connect + close to the host - us each
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sched.h>
#include <spawn.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#ifdef __linux__
#include <sys/syscall.h>
#endif

extern char **environ;

#define SMALL_COUNT 500
#define SMALL_SIZE 4096
#define BIG_MIB 64
#define CHUNK (64 << 10)
#define BIG_CHUNK (1 << 20)
#define SPAWNS 200
#define MEM_MIB 256
#define FILE_MAP_MIB 16
#define MAP_ROUNDS 2000
#define SHOOT_ROUNDS 500
#define MANY_MAPS 2000
#define MALLOCS 1000000
#define MIXED_BLOCKS 2000
#define MIXED_ROUNDS 200
#define COPY_BIG (16 << 20)
#define PAGE 4096
#define PIPE_ROUNDS 20000
#define YIELDS 200000
#define GETPIDS 1000000
#define RTTS 2000
#define CONNECTS 200

/* pipe_compute: its chunks, and what each end computes for each. */
#define STREAM_CHUNKS 400
#define STREAM_CHUNK 4096
#define STREAM_SPIN_US 50.0

static char buffer[CHUNK];
static char big[BIG_CHUNK];

static double now_us(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec * 1e6 + (double)t.tv_nsec / 1e3;
}

/* Every line is kept here and printed at the end (said): on TheTaaJ
 * the terminal and the display draw each printed line, work that would
 * otherwise overlap the next measurement on the other CPU. */
static char said[16384];
static size_t said_length;

static void say(const char *format, ...) __attribute__((format(printf, 1, 2)));
static void say(const char *format, ...)
{
    va_list args;
    va_start(args, format);
    int n = vsnprintf(said + said_length, sizeof said - said_length, format, args);
    va_end(args);
    if (n > 0)
        said_length = said_length + (size_t)n < sizeof said ? said_length + (size_t)n : sizeof said - 1;
}

static void said_out(void)
{
    fwrite(said, 1, said_length, stdout);
    fflush(stdout);
    said_length = 0;
}

static int bad_values;

static void result(const char *name, double value, const char *unit)
{
    if (!isfinite(value) || value < 0) {
        bad_values++;
        say("taajbench: FAILED %s: not a number (%f)\n", name, value);
        return;
    }
    say("taajbench: %s %.3f %s\n", name, value, unit);
}

static void failed(const char *what)
{
    say("taajbench: FAILED %s: %s\n", what, strerror(errno));
}

static int compare(const void *a, const void *b)
{
    double x = *(const double *)a, y = *(const double *)b;
    return x < y ? -1 : x > y;
}

/* --- files --- */

static void small_name(char *out, size_t size, const char *dir, int n)
{
    snprintf(out, size, "%s/tb-small/f%04d", dir, n);
}

static int small_files(const char *dir, int durable, const char *create_name)
{
    char name[512];
    snprintf(name, sizeof name, "%s/tb-small", dir);
    if (mkdir(name, 0755) != 0 && errno != EEXIST) {
        failed("mkdir");
        return 1;
    }
    memset(buffer, 'x', SMALL_SIZE);
    double start = now_us();
    for (int n = 0; n < SMALL_COUNT; n++) {
        small_name(name, sizeof name, dir, n);
        int fd = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd < 0 || write(fd, buffer, SMALL_SIZE) != SMALL_SIZE || (durable && fsync(fd) != 0)) {
            failed("small create");
            if (fd >= 0)
                close(fd);
            return 1;
        }
        close(fd);
    }
    result(create_name, (now_us() - start) / SMALL_COUNT, "us");
    if (!durable)
        return 0;
    struct stat st;
    start = now_us();
    for (int i = 0; i < SMALL_COUNT; i++) {
        small_name(name, sizeof name, dir, (int)(((long)i * 7919) % SMALL_COUNT));
        if (stat(name, &st) != 0 || st.st_size != SMALL_SIZE) {
            failed("small stat");
            return 1;
        }
    }
    result("small_stat", (now_us() - start) / SMALL_COUNT, "us");
    start = now_us();
    for (int n = 0; n < SMALL_COUNT; n++) {
        small_name(name, sizeof name, dir, n);
        int fd = open(name, O_RDONLY);
        if (fd < 0 || read(fd, buffer, SMALL_SIZE) != SMALL_SIZE) {
            failed("small read");
            if (fd >= 0)
                close(fd);
            return 1;
        }
        close(fd);
    }
    result("small_read", (now_us() - start) / SMALL_COUNT, "us");
    small_name(name, sizeof name, dir, 0);
    start = now_us();
    for (int n = 0; n < SMALL_COUNT; n++) {
        int fd = open(name, O_RDONLY);
        if (fd < 0 || read(fd, buffer, SMALL_SIZE) != SMALL_SIZE) {
            failed("small reopen");
            if (fd >= 0)
                close(fd);
            return 1;
        }
        close(fd);
    }
    result("small_reopen", (now_us() - start) / SMALL_COUNT, "us");
    return 0;
}

/* Whatever of the small* loops' files is left, and their directory, gone:
 * after a loop, or a failed one (an unlink of what is not there fails
 * quietly). */
static void small_clear(const char *dir)
{
    char name[512];
    for (int n = 0; n < SMALL_COUNT; n++) {
        small_name(name, sizeof name, dir, n);
        unlink(name);
    }
    snprintf(name, sizeof name, "%s/tb-small", dir);
    rmdir(name);
}

/* The SMALL_COUNT files small_files makes with fsync, nothing timed: the
 * small* loops' files. */
static int small_make(const char *dir)
{
    char name[512];
    snprintf(name, sizeof name, "%s/tb-small", dir);
    if (mkdir(name, 0755) != 0 && errno != EEXIST) {
        failed("mkdir");
        return 1;
    }
    memset(buffer, 'x', SMALL_SIZE);
    for (int n = 0; n < SMALL_COUNT; n++) {
        small_name(name, sizeof name, dir, n);
        int fd = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        int ok = fd >= 0 && write(fd, buffer, SMALL_SIZE) == SMALL_SIZE && fsync(fd) == 0;
        if (fd >= 0)
            close(fd);
        if (!ok) {
            failed("small make");
            small_clear(dir);
            return 1;
        }
    }
    return 0;
}

static int small_remove(const char *dir, const char *unlink_name)
{
    char name[512];
    double start = now_us();
    for (int n = 0; n < SMALL_COUNT; n++) {
        small_name(name, sizeof name, dir, n);
        if (unlink(name) != 0) {
            failed("small unlink");
            return 1;
        }
    }
    if (unlink_name)
        result(unlink_name, (now_us() - start) / SMALL_COUNT, "us");
    snprintf(name, sizeof name, "%s/tb-small", dir);
    rmdir(name);
    return 0;
}

static int read_all(const char *name, const char *what)
{
    int fd = open(name, O_RDONLY);
    if (fd < 0) {
        failed("big open");
        return 1;
    }
    double start = now_us();
    long total = 0;
    for (;;) {
        ssize_t got = read(fd, buffer, CHUNK);
        if (got < 0) {
            failed("big read");
            close(fd);
            return 1;
        }
        if (got == 0)
            break;
        total += got;
    }
    double took = now_us() - start;
    close(fd);
    if (total != (long)BIG_MIB << 20) {
        errno = EIO;
        failed("big read: short");
        return 1;
    }
    result(what, (double)total / took, "MB/s");
    return 0;
}

/* TOTAL bytes written to `name` in writes of `chunk` bytes, then
 * fsync: MB/s, writes and fsync together. With `per_write`, the writes
 * alone in microseconds a write (the clock stopped before the fsync),
 * and the fsync on its own as WHAT_fsync, in microseconds. */
static int big_write(const char *name, int chunk, long total, const char *what, int per_write)
{
    int fd = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        failed("big create");
        return 1;
    }
    double start = now_us();
    for (long n = 0; n < total / chunk; n++)
        if (write(fd, big, (size_t)chunk) != chunk) {
            failed("big write");
            close(fd);
            return 1;
        }
    double written = now_us();
    if (fsync(fd) != 0) {
        failed("big fsync");
        close(fd);
        return 1;
    }
    double synced = now_us();
    close(fd);
    if (per_write) {
        char name_fsync[64];
        snprintf(name_fsync, sizeof name_fsync, "%s_fsync", what);
        result(what, (written - start) / (double)(total / chunk), "us");
        result(name_fsync, synced - written, "us");
    } else {
        result(what, (double)total / (synced - start), "MB/s");
    }
    return 0;
}

static int big_file(const char *dir)
{
    char name[512];
    snprintf(name, sizeof name, "%s/tb-big", dir);
    for (int i = 0; i < BIG_CHUNK; i++)
        big[i] = (char)(i * 31 + 7);
    /* 4 KiB writes (4 MiB of them: a write's own cost), 1 MiB writes
     * (fsbench's request size), then 64 KiB writes: the file read back
     * is the last's. */
    long total = (long)BIG_MIB << 20;
    /* 12 KiB and 20 KiB writes: on TheTaaJ the first goes in the
     * request's message (WRITE), the second through a memory object
     * (WRITE_FROM), as libc sends a write over one message (16 KiB). */
    if (big_write(name, 4096, 4L << 20, "append_4k", 1) || unlink(name) != 0
        || big_write(name, 12 << 10, 12L << 18, "append_12k", 1) || unlink(name) != 0
        || big_write(name, 20 << 10, 20L << 18, "append_20k", 1) || unlink(name) != 0
        || big_write(name, BIG_CHUNK, total, "big_write_1m", 0) || unlink(name) != 0
        || big_write(name, CHUNK, total, "big_write", 0))
        return 1;
    if (read_all(name, "big_read"))
        return 1;
#ifdef __linux__
    /* Linux's page cache emptied (root only): a read from the disk. The
     * file was fsynced, so its pages are clean and all of them go. */
    int drop = open("/proc/sys/vm/drop_caches", O_WRONLY);
    if (drop >= 0) {
        if (write(drop, "3\n", 2) == 2) {
            close(drop);
            if (read_all(name, "big_read_cold"))
                return 1;
        } else {
            close(drop);
        }
    }
#endif
    unlink(name);
    return 0;
}

static int files(const char *dir)
{
    if (small_files(dir, 0, "small_create_nosync") || small_remove(dir, NULL))
        return 1;
    if (small_files(dir, 1, "small_create") || small_remove(dir, "small_unlink"))
        return 1;
    return big_file(dir);
}

/* One file operation again and again for SECONDS, for a profiler to
 * watch (fs-pages-1): `taajbench loop WHAT DIR SECONDS`, WHAT one of
 * append (4 KiB writes to one file, cut back to nothing every 4 MiB),
 * create (create, write 4 KiB, close, no fsync; then unlink), stat,
 * read (open, read 4 KiB, close), readall (open, read 4 KiB, read to
 * the end, close: what cat and fread do), pread (one descriptor, the
 * same 4 KiB read again and again: fs-pages-2), unlink (create and
 * close, then unlink: both timed), bigwrite (64 KiB writes to one
 * file, fsynced and cut back to nothing every 64 MiB: big_write's
 * pattern, fs-bulk-1), bigread (a file of BIG_MIB MiB - or of N MiB,
 * bigreadN - read in 64 KiB reads, opened again at its end: big_read's
 * pattern, fs-bulk-2), smallstat, smallread, smallunlink (the rows
 * small_stat, small_read and small_unlink: SMALL_COUNT files made with
 * fsync, each looked at, read or removed in turn - the files made again
 * once all are removed, that time not counted: fs-small-1). Prints how
 * many and the microseconds each: not a result of the table. */
static int loop(const char *what, const char *dir, int seconds)
{
    char name[480], file[512];
    if (seconds < 1) {
        printf("taajbench loop: SECONDS is 1 or more\n");
        return 2;
    }
    snprintf(name, sizeof name, "%s/tb-loop", dir);
    file[0] = 0;
    memset(buffer, 'x', SMALL_SIZE);
    int fd = -1, reading = -1;
    struct stat st;
    int bigwrite = !strcmp(what, "bigwrite");
    int bigread = !strncmp(what, "bigread", 7);
    int split = !strcmp(what, "smallreadsplit");
    int small = !strcmp(what, "smallstat") || !strcmp(what, "smallread") || !strcmp(what, "smallunlink") || split;
    double skipped = 0, parts[3] = {0, 0, 0};
    if (bigwrite || bigread) {
        /* The same bytes big_write writes, not zeros. */
        for (size_t i = 0; i < sizeof big; i++)
            big[i] = (char)(i * 31 + 7);
    }
    if (!strcmp(what, "append") || bigwrite) {
        fd = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd < 0) {
            failed("loop open");
            return 1;
        }
    } else if (!strcmp(what, "stat") || !strcmp(what, "read") || !strcmp(what, "readall") || !strcmp(what, "pread")) {
        int made = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (made < 0 || write(made, buffer, SMALL_SIZE) != SMALL_SIZE || fsync(made) != 0) {
            failed("loop make");
            if (made >= 0)
                close(made);
            unlink(name);
            return 1;
        }
        close(made);
    } else if (bigread) {
        int made = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        int ok = made >= 0;
        for (long n = 0; ok && n < (what[7] ? atol(what + 7) : (long)BIG_MIB) * 16; n++)
            ok = write(made, big, CHUNK) == CHUNK;
        if (!ok || fsync(made) != 0) {
            failed("loop make");
            if (made >= 0)
                close(made);
            unlink(name);
            return 1;
        }
        close(made);
        reading = open(name, O_RDONLY);
        if (reading < 0) {
            failed("loop open");
            unlink(name);
            return 1;
        }
    } else if (small) {
        if (small_make(dir))
            return 1;
    } else if (strcmp(what, "create") && strcmp(what, "unlink")) {
        printf("taajbench loop: WHAT is append, bigwrite, bigread, create, stat, read, readall, pread, unlink, smallstat, smallread, smallreadsplit or smallunlink\n");
        return 1;
    }
    if (!strcmp(what, "pread")) {
        /* A program's first few path requests go on its shared channel
         * to the file service; from the fourth its private root is open
         * (j115-13), and a file opened through it can be read with no
         * message (fs-pages-2). A few looks first, as any program that
         * reads a file again and again has made. */
        for (int i = 0; i < 4; i++)
            stat(name, &st);
        reading = open(name, O_RDONLY);
        if (reading < 0) {
            failed("loop open");
            unlink(name);
            return 1;
        }
    }
    long count = 0;
    double start = now_us(), end = start + seconds * 1e6, at = start;
    while (at < end) {
        for (int i = 0; i < 64; i++, count++) {
            int ok = 1;
            if (fd >= 0 && bigwrite) {
                ok = write(fd, big, CHUNK) == CHUNK;
                if (ok && (count + 1) % (BIG_MIB * 16) == 0)
                    ok = fsync(fd) == 0 && ftruncate(fd, 0) == 0 && lseek(fd, 0, SEEK_SET) == 0;
            } else if (fd >= 0) {
                ok = write(fd, buffer, SMALL_SIZE) == SMALL_SIZE;
                if (ok && (count + 1) % 1024 == 0)
                    ok = ftruncate(fd, 0) == 0 && lseek(fd, 0, SEEK_SET) == 0;
            } else if (small) {
                int n = (int)(count % SMALL_COUNT);
                if (what[5] == 's') {
                    small_name(file, sizeof file, dir, (int)((count * 7919) % SMALL_COUNT));
                    ok = stat(file, &st) == 0 && st.st_size == SMALL_SIZE;
                } else if (what[5] == 'r') {
                    small_name(file, sizeof file, dir, n);
                    double t0 = split ? now_us() : 0;
                    int r = open(file, O_RDONLY);
                    double t1 = split ? now_us() : 0;
                    ok = r >= 0 && read(r, buffer, SMALL_SIZE) == SMALL_SIZE;
                    double t2 = split ? now_us() : 0;
                    if (r >= 0)
                        close(r);
                    if (split) {
                        parts[0] += t1 - t0;
                        parts[1] += t2 - t1;
                        parts[2] += now_us() - t2;
                    }
                } else {
                    if (n == 0 && count > 0) {
                        double made = now_us();
                        ok = !small_make(dir);
                        skipped += now_us() - made;
                    }
                    small_name(file, sizeof file, dir, n);
                    ok = ok && unlink(file) == 0;
                }
            } else if (!strcmp(what, "stat")) {
                ok = stat(name, &st) == 0 && st.st_size == SMALL_SIZE;
            } else if (bigread) {
                ssize_t got = read(reading, buffer, CHUNK);
                if (got == 0) {
                    close(reading);
                    reading = open(name, O_RDONLY);
                    got = reading >= 0 ? read(reading, buffer, CHUNK) : -1;
                }
                ok = got == CHUNK;
            } else if (reading >= 0) {
                ok = pread(reading, buffer, SMALL_SIZE, 0) == SMALL_SIZE;
            } else if (!strcmp(what, "read") || !strcmp(what, "readall")) {
                int r = open(name, O_RDONLY);
                ok = r >= 0 && read(r, buffer, SMALL_SIZE) == SMALL_SIZE;
                if (ok && what[4] == 'a')
                    ok = read(r, buffer, SMALL_SIZE) == 0;
                if (r >= 0)
                    close(r);
            } else {
                snprintf(file, sizeof file, "%s-%d", name, i);
                int c = open(file, O_WRONLY | O_CREAT | O_TRUNC, 0644);
                ok = c >= 0 && (what[0] == 'u' || write(c, buffer, SMALL_SIZE) == SMALL_SIZE);
                if (c >= 0)
                    close(c);
                ok = ok && unlink(file) == 0;
            }
            if (!ok) {
                failed("loop");
                if (fd >= 0)
                    close(fd);
                if (reading >= 0)
                    close(reading);
                unlink(file);
                unlink(name);
                if (small)
                    small_clear(dir);
                return 1;
            }
        }
        at = now_us();
    }
    if (fd >= 0)
        close(fd);
    if (reading >= 0)
        close(reading);
    unlink(name);
    if (small)
        small_clear(dir);
    at -= skipped;
    printf("taajbench: loop %s %ld in %.0f ms: %.2f us each\n", what, count, (at - start) / 1e3, (at - start) / (double)count);
    if (split)
        printf("taajbench: open %.2f, read %.2f, close %.2f us each\n", parts[0] / count, parts[1] / count, parts[2] / count);
    return 0;
}

/* --- programs --- */

static int spawn(void)
{
    char *args[] = {"taajbench", "exit", NULL};
    double start = now_us();
    for (int n = 0; n < SPAWNS; n++) {
        pid_t pid;
        int status;
        int error = posix_spawnp(&pid, "taajbench", NULL, NULL, args, environ);
        if (error != 0) {
            errno = error;
            failed("posix_spawnp");
            return 1;
        }
        if (waitpid(pid, &status, 0) != pid || !WIFEXITED(status) || WEXITSTATUS(status) != 0) {
            failed("waitpid");
            return 1;
        }
    }
    result("spawn", (now_us() - start) / SPAWNS, "us");
    return 0;
}

/* --- memory --- */

/* Writes one byte in each 4 KiB page of `pieces` mappings of `size`
 * bytes: nanoseconds a page, the mappings made before the clock starts
 * and given back after it stops. */
static double touch(size_t size, int pieces, int huge)
{
    static char *maps[MEM_MIB];
    for (int n = 0; n < pieces; n++) {
        maps[n] = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (maps[n] == MAP_FAILED) {
            failed("mmap");
            return -1;
        }
#if defined(MADV_HUGEPAGE) && defined(MADV_NOHUGEPAGE)
        madvise(maps[n], size, huge ? MADV_HUGEPAGE : MADV_NOHUGEPAGE);
#else
        (void)huge;
#endif
    }
    size_t pages = size / PAGE;
    double start = now_us();
    for (int n = 0; n < pieces; n++)
        for (size_t i = 0; i < pages; i++)
            maps[n][i * PAGE] = (char)i;
    double took = now_us() - start;
    for (int n = 0; n < pieces; n++)
        munmap(maps[n], size);
    return took * 1e3 / (double)(pages * (size_t)pieces);
}

/* mem_touch_read: as touch, read not written. */
static double touch_read(size_t size, int pieces)
{
    static char *maps[MEM_MIB];
    for (int n = 0; n < pieces; n++) {
        maps[n] = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (maps[n] == MAP_FAILED) {
            failed("mmap");
            return -1;
        }
#if defined(MADV_NOHUGEPAGE)
        madvise(maps[n], size, MADV_NOHUGEPAGE);
#endif
    }
    size_t pages = size / PAGE;
    volatile char sink = 0;
    double start = now_us();
    for (int n = 0; n < pieces; n++)
        for (size_t i = 0; i < pages; i++)
            sink += maps[n][i * PAGE];
    double took = now_us() - start;
    (void)sink;
    for (int n = 0; n < pieces; n++)
        munmap(maps[n], size);
    return took * 1e3 / (double)(pages * (size_t)pieces);
}

/* mem_file_touch: ns a page of a cached file mapped private read-only;
 * the first mapping's into *first (mem_file_first_touch). */
static double file_touch(const char *dir, double *first)
{
    char name[256];
    snprintf(name, sizeof name, "%s/tb-map", dir);
    int fd = open(name, O_RDWR | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        failed("open the mapped file");
        return -1;
    }
    memset(big, 0x5a, sizeof big);
    for (int n = 0; n < FILE_MAP_MIB; n++)
        if (write(fd, big, BIG_CHUNK) != BIG_CHUNK) {
            failed("write the mapped file");
            close(fd);
            unlink(name);
            return -1;
        }
    fsync(fd);
    size_t size = (size_t)FILE_MAP_MIB << 20;
    /* Read whole once: what the system caches of a file it holds. */
    lseek(fd, 0, SEEK_SET);
    while (read(fd, big, BIG_CHUNK) > 0)
        ;
    double best = -1;
    /* Twice: the first mapping may still bring the file in. */
    for (int round = 0; round < 2; round++) {
        char *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
        if (map == MAP_FAILED) {
            failed("mmap the file");
            best = -1;
            break;
        }
        volatile char sink = 0;
        double start = now_us();
        for (size_t i = 0; i < size / PAGE; i++)
            sink += map[i * PAGE];
        double took = (now_us() - start) * 1e3 / (double)(size / PAGE);
        (void)sink;
        munmap(map, size);
        if (round == 0)
            *first = took;
        best = round ? took : best;
    }
    close(fd);
    unlink(name);
    return best;
}

/* A second thread busy on the other CPU while munmap and mprotect run,
 * in the same address space: its TLB has to be told of each change. */
static atomic_int spinning;
static void *spinner(void *arg)
{
    (void)arg;
    while (atomic_load(&spinning))
        ;
    return NULL;
}

static int map_costs(void)
{
    size_t size = (size_t)1 << 20;
    double start = now_us();
    for (int n = 0; n < MAP_ROUNDS; n++) {
        char *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (map == MAP_FAILED) {
            failed("mmap");
            return 1;
        }
        munmap(map, size);
    }
    result("mmap_munmap", (now_us() - start) / MAP_ROUNDS, "us");

    static char *many[MANY_MAPS];
    for (int n = 0; n < MANY_MAPS; n++) {
        int protection = n % 2 ? PROT_READ : PROT_READ | PROT_WRITE;
        many[n] = mmap(NULL, PAGE, protection, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (many[n] == MAP_FAILED) {
            failed("mmap");
            while (n--)
                munmap(many[n], PAGE);
            return 1;
        }
    }
    start = now_us();
    int cut = 0;
    for (int n = 0; n < MAP_ROUNDS; n++) {
        char *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (map == MAP_FAILED) {
            failed("mmap");
            cut = 1;
            break;
        }
        munmap(map, size);
    }
    /* No number from a loop cut short. */
    if (!cut)
        result("mmap_munmap_many", (now_us() - start) / MAP_ROUNDS, "us");
    for (int n = 0; n < MANY_MAPS; n++)
        munmap(many[n], PAGE);
    if (cut)
        return 1;

    pthread_t other;
    atomic_store(&spinning, 1);
    if (pthread_create(&other, NULL, spinner, NULL)) {
        failed("pthread_create");
        return 1;
    }
    double unmapping = 0, protecting = 0;
    int bad = 0;
    for (int n = 0; n < SHOOT_ROUNDS && !bad; n++) {
        char *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (map == MAP_FAILED) {
            failed("mmap");
            bad = 1;
            break;
        }
#if defined(MADV_NOHUGEPAGE)
        madvise(map, size, MADV_NOHUGEPAGE);
#endif
        for (size_t i = 0; i < size; i += PAGE)
            map[i] = 1;
        double t = now_us();
        if (mprotect(map, size, PROT_READ) || mprotect(map, size, PROT_READ | PROT_WRITE)) {
            failed("mprotect");
            bad = 1;
        }
        protecting += now_us() - t;
        t = now_us();
        munmap(map, size);
        unmapping += now_us() - t;
    }
    atomic_store(&spinning, 0);
    pthread_join(other, NULL);
    if (bad)
        return 1;
    result("munmap_touched", unmapping / SHOOT_ROUNDS, "us");
    result("mprotect_touched", protecting / (2.0 * SHOOT_ROUNDS), "us");
    return 0;
}

/* mapspin: mmap_munmap's loop for `seconds`, to profile it. */
static int map_spin(double seconds)
{
    size_t size = (size_t)1 << 20;
    double end = now_us() + seconds * 1e6;
    while (now_us() < end) {
        for (int n = 0; n < MAP_ROUNDS; n++) {
            char *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
            if (map == MAP_FAILED) {
                failed("mmap");
                return 1;
            }
            munmap(map, size);
        }
    }
    return 0;
}

/* readspin: mem_touch_read's loop for `seconds`, to trace or profile
 * it. */
static int read_spin(double seconds)
{
    double end = now_us() + seconds * 1e6;
    while (now_us() < end)
        if (touch_read((size_t)1 << 20, 1) < 0)
            return 1;
    return 0;
}

/* malloc_small: ns a malloc(64) and its free. */
static void *small_mallocs(void *arg)
{
    double *ns = arg;
    void *volatile keep;
    double start = now_us();
    for (int n = 0; n < MALLOCS; n++) {
        void *p = malloc(64);
        keep = p;
        free(p);
    }
    (void)keep;
    *ns = (now_us() - start) * 1e3 / MALLOCS;
    return NULL;
}

static int malloc_costs(void)
{
    double one, two[2];
    small_mallocs(&one);
    result("malloc_small", one, "ns");
    pthread_t other;
    if (pthread_create(&other, NULL, small_mallocs, &two[1])) {
        failed("pthread_create");
        return 1;
    }
    small_mallocs(&two[0]);
    pthread_join(other, NULL);
    result("malloc_small_2t", (two[0] + two[1]) / 2, "ns");

    static void *blocks[MIXED_BLOCKS];
    unsigned seed = 12345;
    double start = now_us();
    for (int round = 0; round < MIXED_ROUNDS; round++) {
        for (int n = 0; n < MIXED_BLOCKS; n++) {
            seed = seed * 1103515245u + 12345u;
            blocks[n] = malloc(16 + (seed >> 16) % 1009);
            if (!blocks[n]) {
                failed("malloc");
                return 1;
            }
        }
        for (int n = 0; n < MIXED_BLOCKS; n++)
            free(blocks[(n * 7) % MIXED_BLOCKS]);
    }
    result("malloc_mixed", (now_us() - start) * 1e3 / ((double)MIXED_ROUNDS * MIXED_BLOCKS), "ns");
    return 0;
}

static int string_costs(void)
{
    static char small_from[4096], small_to[4096];
    char *from = malloc(COPY_BIG), *to = malloc(COPY_BIG);
    if (!from || !to) {
        failed("malloc");
        free(from);
        free(to);
        return 1;
    }
    memset(from, 1, COPY_BIG);
    memset(to, 2, COPY_BIG);
    memset(small_from, 3, sizeof small_from);
    int rounds = 200000;
    double start = now_us();
    for (int n = 0; n < rounds; n++) {
        memcpy(small_to, small_from, sizeof small_to);
        __asm__ volatile("" : : "r"(small_to) : "memory");
    }
    result("memcpy_4k", (double)rounds * sizeof small_to / ((now_us() - start) * 1e3), "GB/s");
    start = now_us();
    for (int n = 0; n < 20; n++) {
        memcpy(to, from, COPY_BIG);
        __asm__ volatile("" : : "r"(to) : "memory");
    }
    result("memcpy_big", 20.0 * COPY_BIG / ((now_us() - start) * 1e3), "GB/s");
    start = now_us();
    for (int n = 0; n < 20; n++) {
        memset(to, n, COPY_BIG);
        __asm__ volatile("" : : "r"(to) : "memory");
    }
    result("memset_big", 20.0 * COPY_BIG / ((now_us() - start) * 1e3), "GB/s");
    memset(small_from, 'a', sizeof small_from - 1);
    small_from[sizeof small_from - 1] = 0;
    size_t total = 0;
    start = now_us();
    for (int n = 0; n < rounds; n++) {
        __asm__ volatile("" : : "r"(small_from) : "memory");
        total += strlen(small_from);
    }
    double took = now_us() - start;
    if (total != (size_t)rounds * (sizeof small_from - 1))
        failed("strlen");
    result("strlen_4k", took * 1e3 / rounds, "ns");
    free(from);
    free(to);
    return 0;
}

static int mem(const char *dir)
{
    /* Big pages where the system gives them: TheTaaJ fills an empty
     * 2 MiB window of a reservation with one big page at its first
     * fault (K91); Linux is asked for the same (MADV_HUGEPAGE: a
     * transparent huge page at the fault, where it has one free). */
    double big_touch = touch((size_t)MEM_MIB << 20, 1, 1);
    /* 4 KiB pages on both: 1 MiB mappings, which hold no whole 2 MiB
     * window on TheTaaJ; Linux told MADV_NOHUGEPAGE. */
    double small = touch((size_t)1 << 20, MEM_MIB, 0);
    if (big_touch < 0 || small < 0)
        return 1;
    result("mem_touch_big", big_touch, "ns");
    result("mem_touch", small, "ns");
    result("mem_touch_rate", 1e9 / small, "faults/s");
    double reading = touch_read((size_t)1 << 20, MEM_MIB);
    if (reading >= 0)
        result("mem_touch_read", reading, "ns");
    double first = -1;
    double file = dir ? file_touch(dir, &first) : -1;
    if (file >= 0) {
        result("mem_file_first_touch", first, "ns");
        result("mem_file_touch", file, "ns");
    }
    int bad = reading < 0 || (dir && file < 0);
    bad |= map_costs();
    bad |= malloc_costs();
    bad |= string_costs();
    return bad;
}

/* --- switching --- */

static int pong(void)
{
    char c;
    while (read(0, &c, 1) == 1)
        if (write(1, &c, 1) != 1)
            return 1;
    return 0;
}

static double ping(int to, int from, int rounds)
{
    char c = 'p';
    double start = now_us();
    for (int n = 0; n < rounds; n++)
        if (write(to, &c, 1) != 1 || read(from, &c, 1) != 1)
            return -1;
    return (now_us() - start) / rounds;
}

/* pipe_twowrite's side: two writes, then both echoes read back. */
static double ping_twice(int to, int from, int rounds)
{
    char c[2] = {'p', 'q'};
    double start = now_us();
    for (int n = 0; n < rounds; n++) {
        if (write(to, &c[0], 1) != 1 || write(to, &c[1], 1) != 1)
            return -1;
        for (size_t got = 0; got < 2;) {
            ssize_t r = read(from, c + got, 2 - got);
            if (r <= 0)
                return -1;
            got += (size_t)r;
        }
    }
    return (now_us() - start) / rounds;
}

struct pipes {
    int in, out;
};

static void *pong_thread(void *arg)
{
    struct pipes *p = arg;
    char c;
    while (read(p->in, &c, 1) == 1)
        if (write(p->out, &c, 1) != 1)
            break;
    return NULL;
}

/* pingspin: pipe_thread's ping-pong for `seconds`, to trace or profile
 * it. */
static int ping_spin(double seconds)
{
    int down[2], up[2];
    if (pipe(down) != 0 || pipe(up) != 0) {
        failed("pipe");
        return 1;
    }
    struct pipes p = {down[0], up[1]};
    pthread_t thread;
    if (pthread_create(&thread, NULL, pong_thread, &p) != 0) {
        failed("pthread_create");
        return 1;
    }
    double end = now_us() + seconds * 1e6;
    while (now_us() < end)
        if (ping(down[1], up[0], 1000) < 0)
            break;
    close(down[1]);
    pthread_join(thread, NULL);
    close(down[0]);
    close(up[0]);
    close(up[1]);
    return 0;
}

/* The second yielding thread: says it runs (`started`), then yields
 * until told to stop. */
static atomic_int yielder_started, yielder_stop;

static void *yielder(void *arg)
{
    (void)arg;
    atomic_store(&yielder_started, 1);
    while (!atomic_load(&yielder_stop))
        sched_yield();
    return NULL;
}

static void close_pipes(int down[2], int up[2])
{
    close(down[0]);
    close(down[1]);
    close(up[0]);
    close(up[1]);
}

/* Busy for `us` microseconds: computing, as far as the scheduler can
 * tell. */
static void spin_us(double us)
{
    double end = now_us() + us;
    while (now_us() < end)
        ;
}

/* pipe_compute's writer: each chunk computed, then written whole. */
static void *stream_writer(void *arg)
{
    int fd = *(int *)arg;
    static char chunk[STREAM_CHUNK];
    memset(chunk, 'x', sizeof chunk);
    for (int i = 0; i < STREAM_CHUNKS; i++) {
        spin_us(STREAM_SPIN_US);
        size_t done = 0;
        while (done < sizeof chunk) {
            ssize_t n = write(fd, chunk + done, sizeof chunk - done);
            if (n <= 0)
                return NULL;
            done += (size_t)n;
        }
    }
    return NULL;
}

/* pipe_compute: us a chunk, or -1. */
static double stream_compute(void)
{
    int fds[2];
    if (pipe(fds) != 0)
        return -1;
    pthread_t thread;
    double start = now_us();
    if (pthread_create(&thread, NULL, stream_writer, &fds[1]) != 0) {
        close(fds[0]);
        close(fds[1]);
        return -1;
    }
    static char chunk[STREAM_CHUNK];
    int bad = 0;
    for (int i = 0; i < STREAM_CHUNKS && !bad; i++) {
        size_t done = 0;
        while (done < sizeof chunk) {
            ssize_t n = read(fds[0], chunk + done, sizeof chunk - done);
            if (n <= 0) {
                bad = 1;
                break;
            }
            done += (size_t)n;
        }
        spin_us(STREAM_SPIN_US);
    }
    double us = (now_us() - start) / STREAM_CHUNKS;
    pthread_join(thread, NULL);
    close(fds[0]);
    close(fds[1]);
    return bad ? -1 : us;
}

/* pipe_latency: what the writer computes between writes, and how many. */
struct latency {
    int fd;
    int chunks;
    double spin_us;
};

static void *latency_writer(void *arg)
{
    struct latency *l = arg;
    static char chunk[STREAM_CHUNK];
    for (int i = 0; i < l->chunks; i++) {
        spin_us(l->spin_us);
        double now = now_us();
        memcpy(chunk, &now, sizeof now);
        size_t done = 0;
        while (done < sizeof chunk) {
            ssize_t n = write(l->fd, chunk + done, sizeof chunk - done);
            if (n <= 0)
                return NULL;
            done += (size_t)n;
        }
    }
    return NULL;
}

/* Each chunk's latency, when latencyspin asks (else NULL). */
static double *latencies;

/* us from a chunk's write to its read's return, on average, or -1. */
static double stream_latency(int chunks, double writer_spin_us)
{
    int fds[2];
    if (pipe(fds) != 0)
        return -1;
    struct latency l = {fds[1], chunks, writer_spin_us};
    pthread_t thread;
    if (pthread_create(&thread, NULL, latency_writer, &l) != 0) {
        close(fds[0]);
        close(fds[1]);
        return -1;
    }
    static char chunk[STREAM_CHUNK];
    double total = 0;
    int bad = 0;
    for (int i = 0; i < chunks && !bad; i++) {
        size_t done = 0;
        while (done < sizeof chunk) {
            ssize_t n = read(fds[0], chunk + done, sizeof chunk - done);
            if (n <= 0) {
                bad = 1;
                break;
            }
            done += (size_t)n;
        }
        double sent;
        memcpy(&sent, chunk, sizeof sent);
        total += now_us() - sent;
        if (latencies)
            latencies[i] = now_us() - sent;
        spin_us(10);
    }
    pthread_join(thread, NULL);
    close(fds[0]);
    close(fds[1]);
    return bad ? -1 : total / chunks;
}

/* latencyspin: pipe_latency's stream for `seconds`, to trace it; says
 * its average at the end. */
static int by_value(const void *a, const void *b)
{
    double x = *(const double *)a, y = *(const double *)b;
    return x < y ? -1 : x > y;
}

static int latency_spin(double seconds)
{
    int chunks = (int)(seconds * 1e6 / 210);
    latencies = calloc((size_t)chunks, sizeof *latencies);
    double latency = stream_latency(chunks, 200);
    if (latency < 0 || !latencies) {
        failed("pipe_latency");
        return 1;
    }
    qsort(latencies, (size_t)chunks, sizeof *latencies, by_value);
    say("taajbench: latencyspin %.3f us on average; median %.3f, 90%% %.3f, 99%% %.3f, 99.9%% %.3f\n", latency,
        latencies[chunks / 2], latencies[chunks * 9 / 10], latencies[chunks * 99 / 100], latencies[chunks * 999 / 1000]);
    free(latencies);
    latencies = NULL;
    return 0;
}

static int switching(void)
{
    int down[2], up[2];
    /* Two processes: the child's stdin and stdout are the pipes. */
    if (pipe(down) != 0) {
        failed("pipe");
        return 1;
    }
    if (pipe(up) != 0) {
        failed("pipe");
        close(down[0]);
        close(down[1]);
        return 1;
    }
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, down[0], 0);
    posix_spawn_file_actions_adddup2(&actions, up[1], 1);
    posix_spawn_file_actions_addclose(&actions, down[1]);
    posix_spawn_file_actions_addclose(&actions, up[0]);
    char *args[] = {"taajbench", "pong", NULL};
    pid_t pid;
    int error = posix_spawnp(&pid, "taajbench", &actions, NULL, args, environ);
    posix_spawn_file_actions_destroy(&actions);
    if (error != 0) {
        errno = error;
        failed("posix_spawnp pong");
        close_pipes(down, up);
        return 1;
    }
    close(down[0]);
    close(up[1]);
    ping(down[1], up[0], 100);
    double rt = ping(down[1], up[0], PIPE_ROUNDS);
    close(down[1]);
    close(up[0]);
    waitpid(pid, NULL, 0);
    if (rt < 0) {
        failed("pipe ping-pong");
        return 1;
    }
    result("pipe_proc", rt, "us");

    /* Two threads of this process. */
    if (pipe(down) != 0) {
        failed("pipe");
        return 1;
    }
    if (pipe(up) != 0) {
        failed("pipe");
        close(down[0]);
        close(down[1]);
        return 1;
    }
    struct pipes p = {down[0], up[1]};
    pthread_t thread;
    if (pthread_create(&thread, NULL, pong_thread, &p) != 0) {
        failed("pthread_create");
        close_pipes(down, up);
        return 1;
    }
    ping(down[1], up[0], 100);
    rt = ping(down[1], up[0], PIPE_ROUNDS);
    ping_twice(down[1], up[0], 100);
    double twice = ping_twice(down[1], up[0], PIPE_ROUNDS);
    close(down[1]);
    pthread_join(thread, NULL);
    close(down[0]);
    close(up[0]);
    close(up[1]);
    if (rt < 0) {
        failed("thread ping-pong");
        return 1;
    }
    result("pipe_thread", rt, "us");
    if (twice < 0) {
        failed("two-write ping-pong");
        return 1;
    }
    result("pipe_twowrite", twice, "us");

    double chunk_us = stream_compute();
    if (chunk_us < 0) {
        failed("pipe_compute");
        return 1;
    }
    result("pipe_compute", chunk_us, "us");

    double latency = stream_latency(400, 200);
    if (latency < 0) {
        failed("pipe_latency");
        return 1;
    }
    result("pipe_latency", latency, "us");

    latency = stream_latency(100, 5000);
    if (latency < 0) {
        failed("pipe_latency_slow");
        return 1;
    }
    result("pipe_latency_slow", latency, "us");

    /* sched_yield alone, and with a second thread yielding too. */
    double start = now_us();
    for (int n = 0; n < YIELDS; n++)
        sched_yield();
    result("yield", (now_us() - start) * 1e3 / YIELDS, "ns");
    atomic_store(&yielder_started, 0);
    atomic_store(&yielder_stop, 0);
    if (pthread_create(&thread, NULL, yielder, NULL) != 0) {
        failed("pthread_create");
        return 1;
    }
    /* Timed only once the second thread runs. */
    while (!atomic_load(&yielder_started))
        sched_yield();
    start = now_us();
    for (int n = 0; n < YIELDS; n++)
        sched_yield();
    double took = now_us() - start;
    atomic_store(&yielder_stop, 1);
    pthread_join(thread, NULL);
    result("yield_2threads", took * 1e3 / YIELDS, "ns");
    return 0;
}

/* getpid as the system call itself (spawn-fast-1), whatever the
 * library keeps: Linux's syscall(2); TheTaaJ's PROCESS_ID (abi::call, 4)
 * by the instruction, as its runtime makes it (user/src/lib.rs). */
static long raw_getpid(void)
{
#if defined(__linux__)
    return syscall(SYS_getpid);
#elif defined(__x86_64__)
    long result;
    __asm__ volatile("syscall" : "=a"(result) : "a"(4L) : "rcx", "r11", "memory");
    return result;
#else
    return getpid();
#endif
}

static int syscall_cost(void)
{
    volatile long sink = 0;
    double start = now_us();
    for (int n = 0; n < GETPIDS; n++)
        sink += getpid();
    result("getpid", (now_us() - start) * 1e3 / GETPIDS, "ns");
    start = now_us();
    for (int n = 0; n < GETPIDS; n++)
        sink += raw_getpid();
    result("getpid_syscall", (now_us() - start) * 1e3 / GETPIDS, "ns");
    struct timespec t;
    start = now_us();
    for (int n = 0; n < GETPIDS; n++) {
        clock_gettime(CLOCK_MONOTONIC, &t);
        sink += t.tv_nsec;
    }
    result("clock_gettime", (now_us() - start) * 1e3 / GETPIDS, "ns");
    return sink == 0;
}

/* --- network: bench/hostserver.py on the host --- */

static int dial(const char *host, int port)
{
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0)
        return -1;
    struct sockaddr_in to;
    memset(&to, 0, sizeof to);
    to.sin_family = AF_INET;
    to.sin_port = htons((uint16_t)port);
    /* Small writes sent at once on both (TheTaaJ's TCP never holds
     * them back; Linux's Nagle would). */
    int one = 1;
    if (setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one) != 0 || inet_pton(AF_INET, host, &to.sin_addr) != 1
        || connect(s, (struct sockaddr *)&to, sizeof to) != 0) {
        close(s);
        return -1;
    }
    return s;
}

static int send_all(int s, const char *p, size_t n)
{
    while (n) {
        ssize_t put = send(s, p, n, 0);
        if (put <= 0)
            return -1;
        p += put;
        n -= (size_t)put;
    }
    return 0;
}

static int recv_all(int s, char *p, size_t n)
{
    while (n) {
        ssize_t got = recv(s, p, n, 0);
        if (got <= 0)
            return -1;
        p += got;
        n -= (size_t)got;
    }
    return 0;
}

static int net(const char *host, int port)
{
    long total = (long)BIG_MIB << 20;
    char line[64];
    /* Out: the host answers one byte once it has every byte. */
    int s = dial(host, port);
    if (s < 0) {
        failed("connect");
        return 1;
    }
    snprintf(line, sizeof line, "sink %ld\n", total);
    memset(buffer, 's', CHUNK);
    double start = now_us();
    if (send_all(s, line, strlen(line)) != 0) {
        failed("tcp out");
        close(s);
        return 1;
    }
    for (long sent = 0; sent < total; sent += CHUNK)
        if (send_all(s, buffer, CHUNK) != 0) {
            failed("tcp out");
            close(s);
            return 1;
        }
    char ack;
    if (recv_all(s, &ack, 1) != 0) {
        failed("tcp out ack");
        close(s);
        return 1;
    }
    result("tcp_out", (double)total / (now_us() - start), "MB/s");
    close(s);

    /* In. */
    s = dial(host, port);
    if (s < 0) {
        failed("connect");
        return 1;
    }
    snprintf(line, sizeof line, "source %ld\n", total);
    start = now_us();
    if (send_all(s, line, strlen(line)) != 0) {
        failed("tcp in");
        close(s);
        return 1;
    }
    long got = 0;
    while (got < total) {
        ssize_t n = recv(s, buffer, CHUNK, 0);
        if (n <= 0) {
            failed("tcp in");
            close(s);
            return 1;
        }
        got += n;
    }
    result("tcp_in", (double)total / (now_us() - start), "MB/s");
    close(s);

    /* Round trips. */
    s = dial(host, port);
    if (s < 0) {
        failed("connect");
        return 1;
    }
    if (send_all(s, "echo\n", 5) != 0) {
        failed("tcp echo");
        close(s);
        return 1;
    }
    static double rtt[RTTS];
    char message[64];
    memset(message, 'e', sizeof message);
    for (int n = -100; n < RTTS; n++) {
        double t = now_us();
        if (send_all(s, message, sizeof message) != 0 || recv_all(s, message, sizeof message) != 0) {
            failed("tcp echo");
            close(s);
            return 1;
        }
        if (n >= 0)
            rtt[n] = now_us() - t;
    }
    close(s);
    qsort(rtt, RTTS, sizeof rtt[0], compare);
    result("tcp_rtt", rtt[RTTS / 2], "us");
    result("tcp_rtt_p99", rtt[RTTS * 99 / 100], "us");

    /* Connections. */
    start = now_us();
    for (int n = 0; n < CONNECTS; n++) {
        s = dial(host, port);
        if (s < 0 || send_all(s, "close\n", 6) != 0 || recv_all(s, &ack, 1) != 0) {
            failed("tcp connect");
            if (s >= 0)
                close(s);
            return 1;
        }
        close(s);
    }
    result("tcp_connect", (now_us() - start) / CONNECTS, "us");
    return 0;
}

int main(int argc, char **argv)
{
    const char *what = argc > 1 ? argv[1] : "";
    if (!strcmp(what, "exit"))
        return 0;
    if (!strcmp(what, "pong"))
        return pong();
    if (!strcmp(what, "loop") && argc > 4)
        return loop(argv[2], argv[3], atoi(argv[4]));
    int bad = 0;
    double start = now_us();
    if (!strcmp(what, "files") && argc > 2)
        bad = files(argv[2]);
    else if (!strcmp(what, "spawn"))
        bad = spawn();
    else if (!strcmp(what, "mem"))
        bad = mem(argc > 2 ? argv[2] : NULL);
    else if (!strcmp(what, "mapspin") && argc > 2)
        bad = map_spin(atof(argv[2]));
    else if (!strcmp(what, "readspin") && argc > 2)
        bad = read_spin(atof(argv[2]));
    else if (!strcmp(what, "latencyspin") && argc > 2)
        bad = latency_spin(atof(argv[2]));
    else if (!strcmp(what, "pingspin") && argc > 2)
        bad = ping_spin(atof(argv[2]));
    else if (!strcmp(what, "switch"))
        bad = switching();
    else if (!strcmp(what, "syscall"))
        bad = syscall_cost();
    else if (!strcmp(what, "net") && argc > 3)
        bad = net(argv[2], atoi(argv[3]));
    else if (!strcmp(what, "all") && argc > 4) {
        bad |= syscall_cost();
        bad |= mem(argv[2]);
        bad |= switching();
        bad |= spawn();
        bad |= files(argv[2]);
        bad |= net(argv[3], atoi(argv[4]));
    } else {
        printf("usage: taajbench all DIR HOST PORT | files DIR | spawn | mem [DIR] | mapspin SECONDS | readspin SECONDS | pingspin SECONDS | latencyspin SECONDS | switch | syscall | net HOST PORT | loop WHAT DIR SECONDS\n");
        return 2;
    }
    bad |= bad_values != 0;
    say("taajbench: done %s in %.0f ms%s\n", what, (now_us() - start) / 1e3, bad ? " (with failures)" : "");
    said_out();
    return bad;
}
