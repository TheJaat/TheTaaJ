/* codeload - imaged64-test's starter for codecheck (k261-macros-2): a
 * static program in /bin, started `with programs` - no build-code, so
 * the dynamic codecheck it starts by posix_spawn is refused the unsigned
 * library. (Its manifest, `uses build-code`, is gone since k261-cargo-2's
 * second review: no test program's manifest in every shell holds it.)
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
