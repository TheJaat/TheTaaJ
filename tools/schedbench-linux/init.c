/* init.c - the Linux guest's /init for K252's comparison
 * (tools/schedbench-linux/linux-guest.sh): runs TheTaaJ's own
 * schedbench.c, built for Linux, as "schedbench all CPUS", then switches
 * the machine off. PATH is the root, where the initramfs puts schedbench,
 * so its posix_spawnp("schedbench") finds itself as on TheTaaJ. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/wait.h>
#include <unistd.h>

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
    pid_t pid = fork();
    if (pid == 0) {
        execl("/schedbench", "schedbench", "all", cpus, (char *)NULL);
        _exit(127);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    printf("schedbench-linux: finished (status %d)\n", status);
    fflush(stdout);
    sync();
    reboot(RB_POWER_OFF);
    return 0;
}
