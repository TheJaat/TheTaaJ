/* codecheck - build-code (k261-macros-2, the user's option A for Rust
 * proc-macros): a library that is no signed package's, loaded by its
 * path into a dynamic program that holds build-code - as rustc, started
 * by cargo, loads a proc-macro cargo has just built. Started by codeload
 * (static, in /bin, signed, its manifest says `uses build-code`), whose
 * names it has, as rustc has cargo's:
 *
 *   codecheck       build-code held. dlopen of /target/libunsigned.so (a
 *                   writable directory, no package) loads it - imaged
 *                   links it with liblatedep.so from /system/lib - its
 *                   constructor runs once, unsigned_answer() is 42; the
 *                   same path again is the same handle; a file named as
 *                   a signed library (/target/liblate.so) and a file
 *                   that is not there are refused. Says "codecheck: an
 *                   unsigned library loaded with build-code: 42 from it"
 *                   Then, as rustc starts its linker, it starts
 *                   /codecheck deny (k261-cargo-2): a program started by
 *                   one holding build-code is not given it; and, as a
 *                   proc-macro could, /bin/rustc deny - itself, signed and
 *                   dynamic, for which nothing is asked (this program
 *                   does not hold carried.build-code), so given nothing
 *                   either (k261-cargo-2's second and third reviews) -
 *                   "codecheck: a program it starts is given no
 *                   build-code"
 *   codecheck deny  no build-code (codeload started `with programs`).
 *                   The same dlopen fails, errno EPERM, dlerror naming
 *                   build-code. Says "codecheck: without build-code an
 *                   unsigned library is refused"
 *
 * Each ends with "codecheck: N checks, all passed" and exits 0, or says
 * which check was WRONG and exits 1. */
#include <dlfcn.h>
#include <errno.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>

extern char **environ;

static int checks;
static int failures;

static void check(int good, const char *what)
{
    checks++;
    if (!good) {
        printf("codecheck: WRONG: %s\n", what);
        failures++;
    }
}

static const char *reason(void)
{
    const char *why = dlerror();
    return why != NULL ? why : "(no reason)";
}

/* Starts `path` as `name` deny, and waits: whether it was refused
 * build-code, as it must be. */
static int started_denied(const char *path, char *name)
{
    char *words[] = {name, "deny", NULL};
    pid_t child;
    int status = -1;
    int error = posix_spawn(&child, path, NULL, NULL, words, environ);
    if (error != 0)
        printf("codecheck: cannot start %s deny: error %d\n", path, error);
    else if (waitpid(child, &status, 0) != child)
        status = -1;
    return error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

static void allowed(void)
{
    void *library = dlopen("/target/libunsigned.so", RTLD_NOW);
    if (library == NULL)
        printf("codecheck: dlopen: %s\n", reason());
    check(library != NULL, "the unsigned library was not loaded with build-code");
    if (library == NULL)
        return;
    int (*answer)(void) = (int (*)(void))dlsym(library, "unsigned_answer");
    int (*constructions)(void) = (int (*)(void))dlsym(library, "unsigned_constructions");
    check(answer != NULL && constructions != NULL, "the unsigned library's functions were not found");
    if (answer == NULL || constructions == NULL)
        return;
    check(answer() == 42, "unsigned_answer() was not 42: a reference linked wrongly");
    check(constructions() == 1, "its constructor did not run once");
    check(dlopen("/target/libunsigned.so", RTLD_NOW) == library, "the same path again gave another handle");
    check(dlopen("libunsigned.so", RTLD_NOW | RTLD_NOLOAD) == library, "its name did not find it once loaded");
    check(constructions() == 1, "its constructor ran again");
    /* An unsigned file never stands in for a signed library. */
    void *shadow = dlopen("/target/liblate.so", RTLD_NOW);
    check(shadow == NULL, "an unsigned file named as a library in /system/lib was loaded");
    if (shadow == NULL) {
        const char *why = reason();
        check(strstr(why, "/system/lib") != NULL, "the refusal of a signed library's name did not say why");
        printf("codecheck: /target/liblate.so: %s\n", why);
    }
    check(dlopen("/target/nosuch.so", RTLD_NOW) == NULL && errno == ENOENT, "a library file that is not there was not ENOENT");
    if (failures == 0)
        printf("codecheck: an unsigned library loaded with build-code: %d from it\n", answer());
    /* k261-cargo-2: what this program starts - rustc's linker, a
     * project's `linker = "./evil"`, anything a proc-macro starts - is
     * not given build-code. The child is refused, or says WRONG. */
    check(started_denied("/codecheck", "codecheck"), "a program started by one holding build-code was given it");
    /* The second review's design: /bin/rustc started by rustc - init
     * hands build-code only to a start asked on carried.build-code's
     * channel, which this program does not hold (and libc asks nothing
     * without it: the third review). */
    check(started_denied("/bin/rustc", "rustc"), "/bin/rustc, started by one holding build-code, was given it");
    if (failures == 0)
        printf("codecheck: a program it starts is given no build-code\n");
}

static void denied(void)
{
    errno = 0;
    void *library = dlopen("/target/libunsigned.so", RTLD_NOW);
    int error = errno;
    check(library == NULL, "the unsigned library was loaded without build-code");
    if (library != NULL)
        return;
    const char *why = reason();
    check(error == EPERM, "the refusal was not EPERM");
    check(strstr(why, "build-code") != NULL, "the refusal did not name build-code");
    printf("codecheck: deny: %s\n", why);
    /* Nor by its name: names are /system/lib's alone. */
    check(dlopen("libunsigned.so", RTLD_NOW) == NULL, "an unsigned library was loaded by its name");
    if (failures == 0)
        printf("codecheck: without build-code an unsigned library is refused\n");
}

int main(int argc, char **argv)
{
    if (argc > 1 && strcmp(argv[1], "deny") == 0)
        denied();
    else
        allowed();
    if (failures == 0)
        printf("codecheck: %d checks, all passed\n", checks);
    return failures != 0;
}
