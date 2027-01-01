/* codecarry - a carried name (k261-cargo-1, the user's choice for cargo:
 * it carries build-code without using it, and hands it only to the rustc
 * processes it starts). Signed, linked with libc.so, put in /bin as
 * /bin/cargo (k261-cargo-2: cargo's manifest, `carries build-code` - no
 * test program's manifest carries it), so the shell gives it
 * `carried.build-code`: init's channel to ask on for build-code, never
 * build-code itself (k261-cargo-2's second review). posix_spawn asks
 * there for a start of /bin/rustc, and init decides.
 *
 *   codecarry           its own dlopen of /target/libunsigned.so fails,
 *                       errno EPERM: the carrier cannot use what it
 *                       carries. Then two programs it starts, both
 *                       codecheck: /codecheck deny - not the program
 *                       build-code goes to, so started without it (the
 *                       way a build script is) - and /bin/rustc, a signed
 *                       copy of codecheck at the one path build-code is
 *                       handed to, which loads the library with it - and
 *                       starts two children of its own - /codecheck and
 *                       /bin/rustc itself - given none.
 *   codecarry unsigned  the same, /bin/rustc no longer as /bin/signed
 *                       says (the test changed it): it is started
 *                       `deny` and must be refused too - the signature,
 *                       not the path alone, decides.
 *
 * While each child runs, codecarry looks through its own handles for a
 * process handle that can be copied with DEBUG (handle_duplicate, the
 * raw system call; the copy a process if process_wait_events takes it):
 * one that lets it debug the child. /codecheck's, started without
 * build-code, has it - the look works; the signed /bin/rustc's, given
 * build-code, must not (k261-cargo-2's third review: init answers that
 * start with KILL and TRANSFER alone).
 *
 * Says "codecarry: carried, not used: ..." and each child's verdict, and
 * ends with "codecarry: all passed" and 0, or "codecarry: WRONG: ..." and
 * 1. codecheck prints its own lines. */
#include <dlfcn.h>
#include <errno.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>

extern char **environ;

/* abi::call::HANDLE_DUPLICATE, HANDLE_CLOSE, PROCESS_WAIT_EVENTS;
 * abi::wait_events::NOHANG, OUT_WORDS; abi::Error::WrongType;
 * abi::rights::DEBUG. A
 * handle is its slot + 1 with the slot's generation above bit 32 (the
 * kernel's cap.rs): this new program has used few slots, few times. */
#define CALL_HANDLE_CLOSE 9
#define CALL_HANDLE_DUPLICATE 10
#define CALL_PROCESS_WAIT_EVENTS 91
#define WAIT_NOHANG (1L << 2)
#define WAIT_OUT_WORDS 2
#define WRONG_TYPE (-10L)
#define RIGHT_DEBUG (1u << 7)
#define SLOTS 256
#define GENERATIONS 256

static long call4(long number, long a, long b, long c, long d)
{
#if defined(__x86_64__)
    long result;
    register long r10 __asm__("r10") = d;
    __asm__ volatile("syscall" : "=a"(result) : "a"(number), "D"(a), "S"(b), "d"(c), "r"(r10) : "rcx", "r11", "memory");
    return result;
#elif defined(__aarch64__)
    register long x8 __asm__("x8") = number;
    register long x0 __asm__("x0") = a;
    register long x1 __asm__("x1") = b;
    register long x2 __asm__("x2") = c;
    register long x3 __asm__("x3") = d;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3) : "memory");
    return x0;
#else
#error "codecarry: no system call for this CPU"
#endif
}

/* How many of this program's process handles can be copied with DEBUG:
 * those it could debug a process by. Not every such copy is a process's
 * - a memory object is made with every right, DEBUG's bit among them -
 * so each is asked whether its process has news, never waiting
 * (process_wait_events, NOHANG, no stop asked: nothing is taken): any
 * answer but WrongType is a process's. Each copy closed at once. */
static int debuggable(void)
{
    int found = 0;
    for (long generation = 0; generation < GENERATIONS; generation++) {
        for (long slot = 1; slot <= SLOTS; slot++) {
            long copy = call4(CALL_HANDLE_DUPLICATE, generation << 32 | slot, RIGHT_DEBUG, 0, 0);
            if (copy >= 0) {
                unsigned long news[WAIT_OUT_WORDS];
                if (call4(CALL_PROCESS_WAIT_EVENTS, (long)&copy, 1, (long)news, WAIT_NOHANG) != WRONG_TYPE)
                    found++;
                call4(CALL_HANDLE_CLOSE, copy, 0, 0, 0);
            }
        }
    }
    return found;
}

static int failures;

static void check(int good, const char *what)
{
    if (!good) {
        printf("codecarry: WRONG: %s\n", what);
        failures++;
    }
}

/* Runs `path` with `mode` (NULL for codecheck's allowed run): its exit
 * status, or -1. Its name (argv[0]) is the file's, "rustc" for
 * /bin/rustc - the registry's log names each namespace by it. While it
 * runs, how many more handles could be copied with DEBUG than just
 * before it started goes to *debug: those that could debug it. */
static int run(const char *path, const char *mode, int *debug)
{
    char *words[] = {strrchr(path, '/') + 1, (char *)mode, NULL};
    pid_t child;
    int before = debuggable();
    int error = posix_spawn(&child, path, NULL, NULL, words, environ);
    if (error != 0) {
        printf("codecarry: cannot start %s: error %d\n", path, error);
        return -1;
    }
    *debug = debuggable() - before;
    printf("codecarry: %s: %d handle(s) to debug it\n", path, *debug);
    int status;
    if (waitpid(child, &status, 0) != child)
        return -1;
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

int main(int argc, char **argv)
{
    int unsigned_rustc = argc > 1 && strcmp(argv[1], "unsigned") == 0;
    /* The carrier itself: build-code is a startup handle init hands the
     * signed /bin/rustc alone - this program has none. */
    errno = 0;
    void *library = dlopen("/target/libunsigned.so", RTLD_NOW);
    int error = errno;
    check(library == NULL, "the carrier loaded an unsigned library itself");
    if (library == NULL) {
        const char *why = dlerror();
        check(error == EPERM, "the carrier's refusal was not EPERM");
        printf("codecarry: carried, not used: %s\n", why != NULL ? why : "(no reason)");
    }
    /* A program that is not the signed /bin/rustc: nothing carried - and
     * its process handle, as any start's, could debug it. */
    int debug = 0;
    check(run("/codecheck", "deny", &debug) == 0, "/codecheck, started by the carrier, was given build-code");
    check(debug == 1, "the look for a handle to debug a child found none for /codecheck's");
    /* The signed /bin/rustc: build-code - or, changed, nothing. */
    if (unsigned_rustc) {
        check(run("/bin/rustc", "deny", &debug) == 0, "an unsigned /bin/rustc was given build-code");
        if (failures == 0)
            printf("codecarry: an unsigned /bin/rustc is given nothing carried\n");
    } else {
        check(run("/bin/rustc", NULL, &debug) == 0, "the signed /bin/rustc was not given build-code");
        check(debug == 0, "the signed /bin/rustc, given build-code, could be debugged by its starter");
        if (failures == 0)
            printf("codecarry: build-code handed to the signed /bin/rustc alone, its starter unable to debug it\n");
    }
    if (failures == 0)
        printf("codecarry: all passed\n");
    return failures != 0;
}
