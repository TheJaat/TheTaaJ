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
 * /bin/rustc - the registry's log names each namespace by it. */
static int run(const char *path, const char *mode)
{
    char *words[] = {strrchr(path, '/') + 1, (char *)mode, NULL};
    pid_t child;
    int error = posix_spawn(&child, path, NULL, NULL, words, environ);
    if (error != 0) {
        printf("codecarry: cannot start %s: error %d\n", path, error);
        return -1;
    }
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
    /* A program that is not the signed /bin/rustc: nothing carried. */
    check(run("/codecheck", "deny") == 0, "/codecheck, started by the carrier, was given build-code");
    /* The signed /bin/rustc: build-code - or, changed, nothing. */
    if (unsigned_rustc) {
        check(run("/bin/rustc", "deny") == 0, "an unsigned /bin/rustc was given build-code");
        if (failures == 0)
            printf("codecarry: an unsigned /bin/rustc is given nothing carried\n");
    } else {
        check(run("/bin/rustc", NULL) == 0, "the signed /bin/rustc was not given build-code");
        if (failures == 0)
            printf("codecarry: build-code handed to the signed /bin/rustc alone\n");
    }
    if (failures == 0)
        printf("codecarry: all passed\n");
    return failures != 0;
}
