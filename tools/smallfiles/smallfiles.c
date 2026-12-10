/*
 * smallfiles.c - J115's workload on Linux: what small files cost a C
 * program, the same steps fsbench's `small SIZE COUNT` takes on TheTaaJ
 * (user/src/bin/fsbench.rs), so the two can be put side by side.
 *
 *   smallfiles DIR SIZE COUNT [sync]
 *       COUNT files of SIZE bytes in a new directory under DIR:
 *         made:      open(O_CREAT|O_TRUNC|O_WRONLY), write, close
 *         looked up: stat, in a mixed order (n * 7919 mod COUNT)
 *         read:      open, read to the end, close
 *         removed:   unlink
 *       each a mean in microseconds. With `sync`, every change is on the
 *       disk before the call returns, as every TaajFS request is: made
 *       adds fsync(file), removed adds fsync(directory).
 *
 *   As /init (process 1) in a Linux guest (tools/smallfiles/linux-guest.sh):
 *       mounts /proc, /sys and /dev, loads /virtio_blk.ko, mounts
 *       /dev/vda (ext4) on /mnt, runs every size and count in both modes
 *       on it, and powers the machine off.
 *
 * Built static (gcc -O2 -static), so the guest needs nothing else.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

/* The biggest size measured: one TaajFS block, and one ext4 block here. */
#define ONE_BLOCK (4 << 10)

static double now_us(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}

static void die(const char *what, const char *name) {
    fprintf(stderr, "smallfiles: FAILED - %s %s: %s\n", what, name, strerror(errno));
    exit(1);
}

static int run(const char *base, size_t size, int count, int durable) {
    char directory[512], name[600];
    static char data[1 << 16], buffer[1 << 16];
    memset(data, 0x5a, sizeof data);
    if (size > sizeof data) {
        fprintf(stderr, "smallfiles: at most %zu bytes a file\n", sizeof data);
        return 2;
    }
    snprintf(directory, sizeof directory, "%s/smallfiles-%zu-%d-%s", base, size, count, durable ? "sync" : "nosync");
    if (mkdir(directory, 0755) != 0) die("making", directory);
    int dirfd = open(directory, O_RDONLY | O_DIRECTORY);
    if (dirfd < 0) die("opening", directory);
    sync(); /* nothing from before is written back while timing */

    double start = now_us();
    for (int n = 0; n < count; n++) {
        snprintf(name, sizeof name, "%s/f%05d", directory, n);
        int fd = open(name, O_CREAT | O_TRUNC | O_WRONLY, 0644);
        if (fd < 0) die("making", name);
        if (size > 0 && write(fd, data, size) != (ssize_t)size) die("writing", name);
        if (durable && fsync(fd) != 0) die("fsync", name);
        if (close(fd) != 0) die("closing", name);
    }
    double made = now_us() - start;

    long long sizes = 0;
    start = now_us();
    for (int n = 0; n < count; n++) {
        struct stat st;
        snprintf(name, sizeof name, "%s/f%05d", directory, (int)((long long)n * 7919 % count));
        if (stat(name, &st) != 0) die("stat", name);
        sizes += st.st_size;
    }
    double looked = now_us() - start;

    long long total = 0;
    start = now_us();
    for (int n = 0; n < count; n++) {
        snprintf(name, sizeof name, "%s/f%05d", directory, n);
        int fd = open(name, O_RDONLY);
        if (fd < 0) die("opening", name);
        ssize_t got;
        while ((got = read(fd, buffer, sizeof buffer)) > 0) total += got;
        if (got < 0) die("reading", name);
        close(fd);
    }
    double read_us = now_us() - start;
    if (total != (long long)size * count || sizes != total) {
        fprintf(stderr, "smallfiles: FAILED - not every byte came back\n");
        return 1;
    }

    start = now_us();
    for (int n = 0; n < count; n++) {
        snprintf(name, sizeof name, "%s/f%05d", directory, n);
        if (unlink(name) != 0) die("removing", name);
        if (durable && fsync(dirfd) != 0) die("fsync", directory);
    }
    double removed = now_us() - start;
    close(dirfd);
    if (rmdir(directory) != 0) die("removing", directory);
    sync();
    printf("smallfiles: small %zu B x %d (%s): made %.1f us, looked up %.1f us, read %.1f us, removed %.1f us each\n",
           size, count, durable ? "sync" : "nosync", made / count, looked / count, read_us / count, removed / count);
    fflush(stdout);
    return 0;
}

/* Process 1 in the guest: the disk, every run, then off. */
static int guest(void) {
    mount("proc", "/proc", "proc", 0, NULL);
    mount("sysfs", "/sys", "sysfs", 0, NULL);
    mount("devtmpfs", "/dev", "devtmpfs", 0, NULL);
    int module = open("/virtio_blk.ko", O_RDONLY);
    if (module < 0 || syscall(SYS_finit_module, module, "", 0) != 0) perror("smallfiles: loading virtio_blk");
    for (int tries = 0; access("/dev/vda", F_OK) != 0 && tries < 100; tries++) usleep(50000);
    if (mount("/dev/vda", "/mnt", "ext4", 0, NULL) != 0) die("mounting", "/dev/vda");
    printf("smallfiles: Linux, ext4 on /dev/vda (virtio-blk), mounted\n");
    static const size_t sizes[] = {0, 100, ONE_BLOCK};
    static const int counts[] = {1000, 10000};
    int failures = 0;
    for (int durable = 0; durable < 2; durable++)
        for (int c = 0; c < 2; c++)
            for (int s = 0; s < 3; s++) failures += run("/mnt", sizes[s], counts[c], durable) != 0;
    sync();
    umount("/mnt");
    printf("smallfiles: done%s\n", failures ? " (with failures)" : "");
    fflush(stdout);
    reboot(RB_POWER_OFF);
    return 0;
}

int main(int argc, char **argv) {
    if (getpid() == 1) return guest();
    if (argc < 4) {
        fprintf(stderr, "usage: smallfiles DIR SIZE COUNT [sync]\n");
        return 2;
    }
    return run(argv[1], (size_t)atol(argv[2]), atoi(argv[3]), argc > 4 && strcmp(argv[4], "sync") == 0);
}
