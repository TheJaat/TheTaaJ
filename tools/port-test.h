/* port-test.h - the checks of a library port's test program (webkit-1,
 * K235's library ports; tools/port-boot-test.sh runs the program in a
 * boot). Define PORT_TEST, the program's name, before including it.
 *
 *   check(CONDITION)   counted; a false one prints
 *                      "NAME: FAILED file:line: CONDITION"
 *   port_done()        prints "NAME: N checks, all passed" and gives 0,
 *                      or "NAME: F of N checks FAILED" and gives 1:
 *                      main returns it; then "port-test-end NAME",
 *                      which tools/port-boot-test.sh waits for
 *
 * Output is unbuffered, so what was checked before a crash is in the
 * log. */
#ifndef PORT_TEST_H
#define PORT_TEST_H

#include <stdio.h>

static int port_checks, port_failed;

static int port_check(int ok, const char *what, const char *file, int line) {
    port_checks++;
    if (!ok) {
        port_failed++;
        printf("%s: FAILED %s:%d: %s\n", PORT_TEST, file, line, what);
    }
    return ok;
}

#define check(condition) port_check((condition) ? 1 : 0, #condition, __FILE__, __LINE__)

static void port_start(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
}

static int port_done(void) {
    if (port_failed) {
        printf("%s: %d of %d checks FAILED\n", PORT_TEST, port_failed, port_checks);
        printf("port-test-end %s\n", PORT_TEST);
        return 1;
    }
    printf("%s: %d checks, all passed\n", PORT_TEST, port_checks);
    printf("port-test-end %s\n", PORT_TEST);
    return 0;
}

#endif
