/* codeload - imaged64-test's starter for codecheck (k261-macros-2): a
 * static program in /bin, signed, whose manifest says `uses build-code`.
 * It starts the dynamic codecheck by posix_spawn, with its arguments and
 * this program's names - but never build-code (k261-cargo-2: posix_spawn
 * hands build-code itself to no program, so `codeload deny` checks that
 * a holder of it, as rustc for its linker, passes it to nothing).
 *
 *   codeload [deny]   runs /codecheck [deny], exits with its status */
#include <spawn.h>
#include <stdio.h>
#include <sys/wait.h>

extern char **environ;

int main(int argc, char **argv)
{
    char *words[] = {"codecheck", argc > 1 ? argv[1] : NULL, NULL};
    pid_t child;
    int error = posix_spawn(&child, "/codecheck", NULL, NULL, words, environ);
    if (error != 0) {
        printf("codeload: cannot start /codecheck: error %d\n", error);
        return 2;
    }
    int status;
    if (waitpid(child, &status, 0) != child) {
        printf("codeload: lost /codecheck\n");
        return 2;
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 2;
}
