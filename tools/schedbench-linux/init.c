/* init.c - the Linux guest's /init for K252's comparison
 * (tools/schedbench-linux/linux-guest.sh): runs TheTaaJ's own
 * schedbench.c, built for Linux, as "schedbench all CPUS", then switches
 * the machine off. PATH is the root, where the initramfs puts schedbench,
 * so its posix_spawnp("schedbench") finds itself as on TheTaaJ.
 *
 * With "taaj_trace" on the kernel's command line (linux-guest.sh's
 * TRACE=1), it runs only "schedbench split CPUS" - the wake split
 * `trace -w` takes apart on TheTaaJ (wakeparts-test.sh) - with the
 * kernel's tracer on, and prints the trace, for wakeparts.py to take a
 * Linux wake apart the same way (K252, linux-wakeparts-1). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/wait.h>
#include <unistd.h>
#include <fcntl.h>

/* Writes `text` into the tracer's file `name`; says so if it cannot: a
 * missing event would leave its step out of the table unseen. */
static void tracer(const char *name, const char *text)
{
    char path[256];
    snprintf(path, sizeof path, "/sys/kernel/tracing/%s", name);
    int fd = open(path, O_WRONLY | O_TRUNC);
    if (fd < 0 || write(fd, text, strlen(text)) < 0)
        printf("schedbench-linux: cannot write %s\n", path);
    if (fd >= 0)
        close(fd);
}

/* The events of a wake onto another CPU, in its order: the waker's
 * futex call, the wake, the interrupt sent, taken there (a reschedule,
 * or a function call when the wake is queued to the target), the switch,
 * the woken thread's futex call returning. Futex calls only (202), so
 * that the busy programs' few other calls stay out. The TSC as the
 * clock: the same counter on every CPU, read in a few cycles, so the
 * steps on two CPUs can be subtracted; its rate is printed. */
static void trace_on(void)
{
    mount("nodev", "/sys/kernel/tracing", "tracefs", 0, NULL);
    tracer("trace_clock", "x86-tsc");
    tracer("buffer_size_kb", "16384");
    static const char *events[] = {
        "sched/sched_waking", "sched/sched_wakeup", "sched/sched_switch", "ipi/ipi_send_cpu", "ipi/ipi_send_cpumask",
        "irq_vectors/reschedule_entry", "irq_vectors/call_function_single_entry", "irq_vectors/call_function_entry",
        "raw_syscalls/sys_enter", "raw_syscalls/sys_exit",
    };
    for (unsigned i = 0; i < sizeof events / sizeof events[0]; i++) {
        char name[128];
        snprintf(name, sizeof name, "events/%s/enable", events[i]);
        tracer(name, "1");
    }
    tracer("events/raw_syscalls/sys_enter/filter", "id == 202");
    tracer("events/raw_syscalls/sys_exit/filter", "id == 202");
    tracer("tracing_on", "1");
}

/* The trace, printed between two marks for wakeparts.py. */
static void trace_print(void)
{
    tracer("tracing_on", "0");
    FILE *cpuinfo = fopen("/proc/cpuinfo", "r");
    char line[512];
    while (cpuinfo && fgets(line, sizeof line, cpuinfo))
        if (strncmp(line, "cpu MHz", 7) == 0) {
            printf("schedbench-linux: tsc %s", strchr(line, ':') + 2);
            break;
        }
    if (cpuinfo)
        fclose(cpuinfo);
    printf("schedbench-linux: trace begins\n");
    fflush(stdout);
    FILE *trace = fopen("/sys/kernel/tracing/trace", "r");
    while (trace && fgets(line, sizeof line, trace))
        fputs(line, stdout);
    if (trace)
        fclose(trace);
    printf("schedbench-linux: trace ends\n");
    fflush(stdout);
}

int main(void)
{
    char cpus[16];
    long online = sysconf(_SC_NPROCESSORS_ONLN);
    mount("proc", "/proc", "proc", 0, NULL);
    mount("sysfs", "/sys", "sysfs", 0, NULL);
    snprintf(cpus, sizeof cpus, "%ld", online);
    setenv("PATH", "/", 1);
    printf("schedbench-linux: %s CPUs\n", cpus);
    fflush(stdout);
    char cmdline[1024] = "";
    FILE *line = fopen("/proc/cmdline", "r");
    if (line) {
        if (!fgets(cmdline, sizeof cmdline, line))
            cmdline[0] = 0;
        fclose(line);
    }
    int traced = strstr(cmdline, "taaj_trace") != NULL;
    if (traced)
        trace_on();
    pid_t pid = fork();
    if (pid == 0) {
        execl("/schedbench", "schedbench", traced ? "split" : "all", cpus, (char *)NULL);
        _exit(127);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    if (traced)
        trace_print();
    printf("schedbench-linux: finished (status %d)\n", status);
    fflush(stdout);
    sync();
    reboot(RB_POWER_OFF);
    return 0;
}
