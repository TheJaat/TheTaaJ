/* dyntls - thread-locals in a program and in its library, linked by
 * imaged ahead of time into one block (shlib-3, K216 step 4).
 *
 * The program's own `own` (where lld put it), and libtls.so's
 * `lib_value` both read directly (the program's initial-exec reference
 * into the library) and through the library's own code (__tls_get_addr
 * on x86_64, a TLS descriptor on AArch64). A new thread starts with
 * every initial value again, and what it changes stays its own. And
 * libtls.so's constructor runs before the program's (shlib-4); its
 * destructor says so on the kernel's log after main returns.
 *
 *   dyntls      says "dyntls: thread-locals right", exits 0; or says
 *               which check failed, exits 1 */
#include <pthread.h>
#include <stdio.h>

extern __thread int lib_value;
extern int *lib_value_at(void);
extern int lib_bump(void);
extern long lib_zero_now(void);
extern int lib_constructed;

/* shlib-4: the library's constructor ran before this one. */
static int own_constructed;

__attribute__((constructor)) static void construct(void)
{
    own_constructed = lib_constructed + 1;
}

__thread int own = 5;

static const char *wrong;

static void check(int ok, const char *what)
{
    if (!ok && !wrong)
        wrong = what;
}

static void *thread(void *unused)
{
    (void)unused;
    check(own == 5, "a new thread's own thread-local does not start at 5");
    check(lib_value == 7, "a new thread's library thread-local does not start at 7");
    check(lib_zero_now() == 0, "a new thread's library .tbss does not start at 0");
    check(lib_bump() == 8, "the library's code in a new thread");
    check(*lib_value_at() == 8 && lib_value == 8, "the library's thread-local, two ways, in a new thread");
    own = 6;
    return NULL;
}

int main(void)
{
    check(lib_constructed == 1, "libtls.so's constructor did not run");
    check(own_constructed == 2, "the program's constructor ran before its library's");
    check(own == 5, "the program's own thread-local does not start at 5");
    check(lib_value == 7, "the library's thread-local does not start at 7");
    check(lib_value_at() == &lib_value, "the library's and the program's address of its thread-local differ");
    check(lib_bump() == 8 && lib_bump() == 9, "the library's code on its thread-local");
    check(lib_zero_now() == 2, "the library's .tbss");
    pthread_t t;
    if (pthread_create(&t, NULL, thread, NULL) != 0 || pthread_join(t, NULL) != 0)
        check(0, "no thread");
    check(own == 5 && lib_value == 9 && lib_zero_now() == 2, "a thread's changes reached the main thread");
    if (wrong) {
        printf("dyntls: WRONG - %s\n", wrong);
        return 1;
    }
    printf("dyntls: thread-locals right\n");
    return 0;
}
