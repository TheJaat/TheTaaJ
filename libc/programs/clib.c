/* clib.c - checks of the parts of the C library a C compiler needs:
 * setjmp and longjmp, numbers from text (strtod and its family, with
 * cases that are hard to round right), ldexp, fabs, printf's floating
 * point, the long long conversions, strpbrk, the time and the calendar, getcwd, realpath,
 * fdopen, getenv and execvp - and of what C++'s library needs of it:
 * sscanf, asprintf, strftime and mktime, the exact parts of math.h,
 * regular expressions, C11 threads, nftw, syslog and ioctl, complex.h,
 * wordexp,
 * aligned_alloc, the locale, constructors and atexit - and of what
 * LLVM needs of it: stat and directories, chdir, truncate, dup2 and
 * fcntl, mmap, signals, pthreads, sysconf, nanosleep,
 * rand - and of what make needs: change times, and utimensat - and
 * attributes with their types, indexes and queries (fs_query.h) -
 * and shared memory by name (shm_open, J59).
 *
 *   with files clib     every check; "library: N checks, all passed",
 *                       then, from the atexit handlers, "library: atexit
 *                       ran its handlers, newest first"
 *   clib assert         a false assert: the message, and exit code 134
 *   clib smash          writes past an array on the stack: the stack
 *                       protector ends the program, by SIGABRT (K26)
 *
 * The files checks read `welcome` and `docs/`, which every test disk
 * has, and make and remove a directory `clibtmp` with a file in it. */

#include <assert.h>
#include <spawn.h>
#include <sys/uio.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <stddef.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <netinet/tcp.h>
#include <stdint.h>
#include <sys/wait.h>
#include <wordexp.h>
/* Complex numbers are optional in C11: a compiler without them (tcc, which
 * compiles this in the TCC test) skips those checks. */
#if !defined(__STDC_NO_COMPLEX__) && !defined(__TINYC__)
#define CLIB_COMPLEX 1
#include <complex.h>
#endif
#include <ftw.h>
#include <sys/ioctl.h>
#include <syslog.h>
#include <threads.h>
#include <regex.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <float.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h> /* tcc: the __atomic builtins */
#include <sched.h>
#include <semaphore.h> /* semopen-1 */
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/timeb.h>
#include <time.h>
#include <unistd.h>

/* The stack protector's guard (libc/src/stack.rs, K26). */
extern uintptr_t __stack_chk_guard;
#include <utime.h>
#include <sys/xattr.h>
#include <fs_attr.h>
#include <fs_index.h>
#include <fs_query.h>
#include <sys/file.h>
#include <langinfo.h>
#include <sys/param.h>
#include <sys/times.h>
#include <pwd.h>
#include <libintl.h> /* webkit-1 */
#include <taaj/futex.h> /* webkit-1 */
#include <inttypes.h>
#include <netdb.h>
#include <sys/poll.h> /* the older name, for GLib */
#include <sys/random.h>
#include <taaj.h> /* box-allowlist-1 */

static int checks;
static int failures;

/* C's constants of stdio.h (NASM sizes its file names by FILENAME_MAX,
 * J23): a whole path fits, and at least C's eight streams. */
_Static_assert(FILENAME_MAX == PATH_MAX, "FILENAME_MAX is a whole path");
_Static_assert(FOPEN_MAX >= 8, "FOPEN_MAX is at least C's eight");

/* Whether a changed after b, to the nanosecond. */
static int newer(const struct stat *a, const struct stat *b)
{
    return a->st_mtim.tv_sec > b->st_mtim.tv_sec
        || (a->st_mtim.tv_sec == b->st_mtim.tv_sec && a->st_mtim.tv_nsec > b->st_mtim.tv_nsec);
}

/* Checks a machine cannot run - no complex numbers in this compiler,
 * no programs to start, no zone files on this disk - each said once, with
 * how many, so that every run's count adds up to the same whole
 * (clib-count-1): those run, and those skipped. */
static int skipped;

static void skip(int count, const char *what, const char *why)
{
    skipped += count;
    printf("clib: %d check%s skipped: %s not checked: %s\n", count, count == 1 ? "" : "s", what, why);
}

static void check(int ok, const char *what)
{
    checks++;
    if (!ok) {
        failures++;
        printf("clib: FAILED: %s\n", what);
    }
}

static uint64_t bits(double value)
{
    uint64_t b;
    memcpy(&b, &value, sizeof b);
    return b;
}

static uint32_t float_bits(float value)
{
    uint32_t b;
    memcpy(&b, &value, sizeof b);
    return b;
}

/* ---- setjmp and longjmp ---- */

static jmp_buf place;
static int depth;

static void dive(int levels, int value)
{
    depth++;
    if (levels == 0)
        longjmp(place, value);
    dive(levels - 1, value);
    depth = -1000; /* never reached: the jump skips the way back */
}

/* Doubles kept in registers across the jump: on AArch64, in the
 * callee-saved d8 to d15, which longjmp must put back. */
static double __attribute__((noinline)) after_jump(double a, double b)
{
    return a * b + 1.0;
}

static void jumps(void)
{
    volatile int times = 0;
    volatile double kept = 2.5;
    int got = setjmp(place);
    times++;
    if (got == 0) {
        dive(20, 7);
    } else if (got == 7) {
        check(depth == 21, "longjmp left all the calls between");
        check(times == 2, "setjmp returned a second time");
        check(after_jump(kept, 4.0) == 11.0, "doubles after longjmp");
        depth = 0;
        dive(3, 0);
    } else {
        check(got == 1, "longjmp with 0 makes setjmp return 1");
    }
}

/* ---- numbers ---- */

static void numbers(void)
{
    char *end;
    check(bits(strtod("0.1", NULL)) == 0x3fb999999999999aULL, "strtod 0.1, correctly rounded");
    check(float_bits(strtof("0.1", NULL)) == 0x3dcccccdU, "strtof 0.1, correctly rounded");
    /* 2^53 + 1 lies exactly between two doubles: to the even one. */
    check(bits(strtod("9007199254740993", NULL)) == 0x4340000000000000ULL, "strtod rounds a tie to even");
    /* A famous hard case: the largest subnormal double. */
    check(bits(strtod("2.2250738585072011e-308", NULL)) == 0x000fffffffffffffULL, "strtod 2.2250738585072011e-308");
    check(bits(strtod("1.7976931348623157e308", NULL)) == 0x7fefffffffffffffULL, "strtod the largest double");
    check(strtod("  -12.5e1xyz", &end) == -125.0 && strcmp(end, "xyz") == 0, "strtod spaces, sign, exponent, end");
    check(strtod(".5", NULL) == 0.5 && strtod("5.", NULL) == 5.0, "strtod .5 and 5.");
    check(strtod("7e", &end) == 7.0 && strcmp(end, "e") == 0, "strtod leaves an e with no exponent");
    end = NULL;
    const char *nothing = "abc";
    check(strtod(nothing, &end) == 0.0 && end == nothing, "strtod with no number");
    errno = 0;
    double huge = strtod("1e999", NULL);
    check(huge > 1e308 && huge - huge != 0 && errno == ERANGE, "strtod overflow: infinity, ERANGE");
    errno = 0;
    check(strtod("1e-999", NULL) == 0.0 && errno == ERANGE, "strtod underflow: 0, ERANGE");
    errno = 0;
    double inf = strtod("-Infinity", NULL);
    check(inf < -1e308 && errno == 0, "strtod -Infinity, no ERANGE");
    double nan = strtod("nan", NULL);
    check(nan != nan, "strtod nan");
    check(strtold("2.5", NULL) == 2.5L, "strtold");
    check(atof("3.25") == 3.25, "atof");

    check(ldexp(1.0, 10) == 1024.0, "ldexp up");
    check(ldexp(3.0, -2) == 0.75, "ldexp down");
    check(bits(ldexp(1.0, -1074)) == 1, "ldexp to the smallest double");
    check(bits(ldexp(1.0, -1075)) == 0, "ldexp below it: 0");
    check(ldexp(1.0, 1024) > 1e308, "ldexp past the largest: infinity");
    check(ldexp(0x1p-1074, 2000) == 0x1p926, "ldexp in steps that each fit");
    check(ldexpl(1.0L, 100) == 0x1p100L, "ldexpl");
    check(ldexpf(1.5f, 3) == 12.0f, "ldexpf");
    check(fabs(-2.0) == 2.0, "fabs");
    /* In parentheses: the C library's own, not the compiler's built-in
     * - the ones a compiler without the built-in (TCC) calls. */
    check((fabs)(-2.0) == 2.0 && bits((fabs)(-0.0)) == 0, "the library's fabs, and of -0.0");
    check((fabsf)(-1.5f) == 1.5f && (fabsl)(-3.0L) == 3.0L && (fabsl)(4.0L) == 4.0L, "the library's fabsf and fabsl");

    check(strtoll("-9223372036854775808", NULL, 10) == LLONG_MIN, "strtoll the most negative");
    check(strtoull("18446744073709551615", NULL, 10) == ULLONG_MAX, "strtoull the largest");
    check(strtoull("0x10", NULL, 0) == 16, "strtoull base 0");

    char text[80];
    snprintf(text, sizeof text, "%.2f %.3e %g %g %.17g %5.1f|%Lg", 0.125, 12345.678, 1e-5, 100000.0, 0.1, -0.04, 2.5L);
    check(strcmp(text, "0.12 1.235e+04 1e-05 100000 0.10000000000000001  -0.0|2.5") == 0, "printf's floating point");

    const char *s = "a=b+c";
    check(strpbrk(s, "+=") == s + 1 && strpbrk(s, "xyz") == NULL, "strpbrk");
}

/* ---- the time ---- */

static int is_date(time_t when, int year, int mon, int mday, int hour, int min, int sec, int wday, int yday)
{
    struct tm *t = gmtime(&when);
    return t->tm_year == year && t->tm_mon == mon && t->tm_mday == mday && t->tm_hour == hour && t->tm_min == min
        && t->tm_sec == sec && t->tm_wday == wday && t->tm_yday == yday && t->tm_isdst == 0;
}

static long long nanoseconds(struct timespec t)
{
    return (long long)t.tv_sec * 1000000000LL + t.tv_nsec;
}

/* CPU time (journal entry 114): the time this program was on a CPU.
 * Busy, it grows with the time; asleep, it hardly does. The limits are
 * generous on purpose - a busy host or another program on the same CPU
 * takes some of the time - but they still tell the CPU time apart from
 * the time since boot, which clock() used to be. */
static void cpu_time(void)
{
    struct timespec cpu0, cpu1, wall0, wall1;
    check(clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &cpu0) == 0, "clock_gettime(CLOCK_PROCESS_CPUTIME_ID)");
    clock_t clock0 = clock();
    clock_gettime(CLOCK_MONOTONIC, &wall0);
    volatile unsigned long spins = 0;
    do {
        spins++;
        clock_gettime(CLOCK_MONOTONIC, &wall1);
    } while (nanoseconds(wall1) - nanoseconds(wall0) < 200000000LL);
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &cpu1);
    clock_t clock1 = clock();
    long long wall = nanoseconds(wall1) - nanoseconds(wall0);
    long long cpu = nanoseconds(cpu1) - nanoseconds(cpu0);
    check(cpu >= wall / 2 && cpu <= wall + 20000000LL, "busy for 200 ms: about as much CPU time");
    check((long long)(clock1 - clock0) >= wall / 2000, "clock() counts the busy time");

    struct timespec nap = {0, 200000000};
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &cpu0);
    clock0 = clock();
    nanosleep(&nap, NULL);
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &cpu1);
    check(nanoseconds(cpu1) - nanoseconds(cpu0) < 50000000LL && clock() - clock0 < 50000,
          "asleep for 200 ms: almost no CPU time");
}

/* Priorities and CPUs (journal entry 124): this program may make itself
 * less important, not more - its ceiling is the default - and may choose
 * the CPUs it runs on. Run last of the checks that care, and put back:
 * the rest of clib runs at the default on every CPU. */
/* Timers (journal entry 128): sleeps and alarms to the nanosecond the
 * kernel's one-shot timer gives, not to the 10 ms tick. */
static volatile sig_atomic_t rang;

static void ring(int signal)
{
    (void)signal;
    rang++;
}

static long long now_ns(clockid_t clock)
{
    struct timespec t;
    clock_gettime(clock, &t);
    return (long long)t.tv_sec * 1000000000LL + t.tv_nsec;
}

/* Waits `ms` milliseconds whatever signals come: to an absolute end. */
static void wait_ms(long ms)
{
    long long end = now_ns(CLOCK_MONOTONIC) + ms * 1000000LL;
    struct timespec until = { (time_t)(end / 1000000000LL), (long)(end % 1000000000LL) };
    while (clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL) == EINTR) {
    }
}

/* K191's several timers: each notifies its own way. */
static volatile int usr1_rang, called, called_value, slow_calls, seen_overrun;
static timer_t late_timer;

static void on_usr1(int signal)
{
    (void)signal;
    usr1_rang++;
}

static void on_timer(union sigval value)
{
    called++;
    called_value = value.sival_int;
}

/* Late on purpose: its first call keeps the timer thread 12 ms, so the
 * next ring of its 2 ms interval comes several intervals late - and that
 * call reads the overrun, which the ring after it sets again. */
static void slow(union sigval value)
{
    (void)value;
    int n = slow_calls++;
    if (n == 0)
        wait_ms(12);
    else if (n == 1)
        seen_overrun = timer_getoverrun(late_timer);
}

static void timer_delete_check(void)
{
    errno = 0;
    check(timer_delete((timer_t)0) == -1 && errno == EINVAL, "timer_delete of no timer: EINVAL");
    struct sigevent bad = {0};
    bad.sigev_notify = SIGEV_SIGNAL;
    bad.sigev_signo = 99;
    timer_t timer;
    errno = 0;
    check(timer_create(CLOCK_MONOTONIC, &bad, &timer) == -1 && errno == EINVAL, "timer_create with signal 99: EINVAL");
    bad.sigev_notify = SIGEV_THREAD;
    bad.sigev_notify_function = NULL;
    errno = 0;
    check(timer_create(CLOCK_MONOTONIC, &bad, &timer) == -1 && errno == EINVAL, "SIGEV_THREAD without a function: EINVAL");
}

static volatile sig_atomic_t usr2_seen;
static void on_usr2(int signal)
{
    (void)signal;
    usr2_seen = 1;
}
static void nothing_to_do(union sigval value)
{
    (void)value;
}

/* raise() beside the timer thread: the handler runs on the thread that
 * raised, before raise returns. A timer every 1 ms keeps libc's timer
 * thread coming back to the program, and before it refused signals
 * (SIGNALS_REFUSE) it sometimes took the signal itself - the handler
 * then ran there, after raise had returned (the night test of
 * 2026-12-02: "signal and raise"). */
static void raise_beside_the_timer_thread(void)
{
    signal(SIGUSR2, on_usr2);
    struct sigevent by_call = {0};
    by_call.sigev_notify = SIGEV_THREAD;
    by_call.sigev_notify_function = nothing_to_do;
    timer_t busy = 0;
    struct itimerspec every1 = { { 0, 1000000 }, { 0, 1000000 } };
    check(timer_create(CLOCK_MONOTONIC, &by_call, &busy) == 0 && timer_settime(busy, 0, &every1, NULL) == 0,
          "a timer every 1 ms");
    int missed = 0;
    long long until = now_ns(CLOCK_MONOTONIC) + 50000000;
    int raised = 0;
    while (now_ns(CLOCK_MONOTONIC) < until) {
        usr2_seen = 0;
        raise(SIGUSR2);
        missed += !usr2_seen;
        raised++;
    }
    check(timer_delete(busy) == 0, "the 1 ms timer deleted");
    signal(SIGUSR2, SIG_DFL);
    printf("clib: %d raises in 50 ms beside a 1 ms timer, %d handled late\n", raised, missed);
    check(raised > 0 && missed == 0, "raise beside the timer thread: each handler before raise returned");
}

static void several_timers(void)
{
    /* Three at once, each its own: SIGUSR1 every 4 ms, a function every
     * 5 ms with its value, and one that only counts down (SIGEV_NONE). */
    signal(SIGUSR1, on_usr1);
    usr1_rang = called = called_value = 0;
    struct sigevent by_signal = {0}, by_call = {0}, by_none = {0};
    by_signal.sigev_notify = SIGEV_SIGNAL;
    by_signal.sigev_signo = SIGUSR1;
    by_call.sigev_notify = SIGEV_THREAD;
    by_call.sigev_notify_function = on_timer;
    by_call.sigev_value.sival_int = 42;
    by_none.sigev_notify = SIGEV_NONE;
    timer_t a = 0, b = 0, c = 0;
    check(timer_create(CLOCK_MONOTONIC, &by_signal, &a) == 0 && timer_create(CLOCK_MONOTONIC, &by_call, &b) == 0
              && timer_create(CLOCK_MONOTONIC, &by_none, &c) == 0,
          "three timers: SIGEV_SIGNAL, SIGEV_THREAD, SIGEV_NONE");
    struct itimerspec every4 = { { 0, 4000000 }, { 0, 4000000 } }, every5 = { { 0, 5000000 }, { 0, 5000000 } };
    struct itimerspec in_a_second = { { 0, 0 }, { 1, 0 } }, state;
    check(timer_settime(a, 0, &every4, NULL) == 0 && timer_settime(b, 0, &every5, NULL) == 0
              && timer_settime(c, 0, &in_a_second, NULL) == 0,
          "the three set");
    wait_ms(60);
    struct itimerspec stop = { { 0, 0 }, { 0, 0 } };
    check(timer_settime(a, 0, &stop, NULL) == 0 && timer_settime(b, 0, &stop, NULL) == 0, "two stopped");
    int by_a = usr1_rang, by_b = called;
    printf("clib: in 60 ms, a timer every 4 ms rang %d times, one every 5 ms called %d times\n", by_a, by_b);
    check(by_a >= 6 && by_a <= 16, "SIGUSR1 every 4 ms: about fifteen in 60 ms");
    check(by_b >= 5 && by_b <= 13 && called_value == 42, "a function every 5 ms, given its value: about twelve");
    check(timer_gettime(c, &state) == 0 && state.it_value.tv_sec == 0 && state.it_value.tv_nsec > 800000000,
          "SIGEV_NONE: nothing rang, and it counts down");
    /* A ring the timer thread chose just before the stop may still come
     * after timer_settime returned: it chooses under the table's lock and
     * signals or calls after (POSIX: a signal already generated stays
     * pending). At most one each, so: a moment for those, then none. */
    wait_ms(10);
    int settled_a = usr1_rang, settled_b = called;
    check(settled_a <= by_a + 1 && settled_b <= by_b + 1, "stopped: at most the ring already chosen");
    wait_ms(15);
    check(usr1_rang == settled_a && called == settled_b, "stopped: no more");
    check(timer_delete(a) == 0 && timer_delete(b) == 0 && timer_delete(c) == 0, "the three deleted");
    signal(SIGUSR1, SIG_DFL);

    /* Overruns: a 2 ms timer whose first call holds the timer thread 12
     * ms rings once for the intervals it missed, and says how many. */
    struct sigevent late = {0};
    late.sigev_notify = SIGEV_THREAD;
    late.sigev_notify_function = slow;
    slow_calls = 0;
    seen_overrun = -1;
    struct itimerspec every2 = { { 0, 2000000 }, { 0, 2000000 } };
    check(timer_create(CLOCK_MONOTONIC, &late, &late_timer) == 0 && timer_settime(late_timer, 0, &every2, NULL) == 0,
          "a 2 ms timer, late");
    wait_ms(30);
    check(timer_delete(late_timer) == 0, "deleted");
    printf("clib: a 2 ms timer held 12 ms: overrun %d at its next ring\n", seen_overrun);
    check(seen_overrun >= 3, "timer_getoverrun: the intervals missed, at the ring after them");

    /* As many as there may be: 32, then EAGAIN. */
    timer_t many[33];
    int made = 0;
    while (made < 33 && timer_create(CLOCK_MONOTONIC, &by_none, &many[made]) == 0)
        made++;
    check(made == 32 && errno == EAGAIN, "32 timers, then EAGAIN");
    for (int i = 0; i < made; i++)
        timer_delete(many[i]);
}

static void timers(void)
{
    /* A 1 ms sleep takes at least 1 ms, and - the least of twenty - far
     * less than the 10 ms tick it was rounded up to before. */
    long long least = -1;
    int short_sleep = 0;
    for (int i = 0; i < 20; i++) {
        struct timespec ms = { 0, 1000000 };
        long long start = now_ns(CLOCK_MONOTONIC);
        nanosleep(&ms, NULL);
        long long took = now_ns(CLOCK_MONOTONIC) - start;
        short_sleep |= took < 1000000;
        if (least < 0 || took < least)
            least = took;
    }
    check(!short_sleep, "nanosleep(1 ms) never shorter");
    check(least < 5000000, "nanosleep(1 ms): under 5 ms, not a whole tick");
    printf("clib: nanosleep(1 ms) took %lld us at least, of twenty\n", least / 1000);

    /* poll's timeout to the nanosecond too (K191): 2 ms on a pipe with
     * nothing in it is at least 2 ms, and - the least of ten - well
     * under the tick it was rounded up to before. */
    int ends[2];
    check(pipe(ends) == 0, "a pipe to poll");
    long long poll_least = -1;
    int poll_short = 0, poll_nothing = 1;
    for (int i = 0; i < 10; i++) {
        struct pollfd nothing = { ends[0], POLLIN, 0 };
        long long start = now_ns(CLOCK_MONOTONIC);
        poll_nothing &= poll(&nothing, 1, 2) == 0;
        long long took = now_ns(CLOCK_MONOTONIC) - start;
        poll_short |= took < 2000000;
        if (poll_least < 0 || took < poll_least)
            poll_least = took;
    }
    close(ends[0]);
    close(ends[1]);
    check(poll_nothing && !poll_short, "poll(2 ms) on an empty pipe: nothing, and never shorter");
    check(poll_least < 6000000, "poll(2 ms): under 6 ms, not a whole tick");
    printf("clib: poll(2 ms) took %lld us at least, of ten\n", poll_least / 1000);

    struct timespec two = { 0, 2000000 }, left;
    long long start = now_ns(CLOCK_MONOTONIC);
    check(clock_nanosleep(CLOCK_MONOTONIC, 0, &two, &left) == 0 && now_ns(CLOCK_MONOTONIC) - start >= 2000000,
          "clock_nanosleep: 2 ms relative");
    long long end = now_ns(CLOCK_MONOTONIC) + 3000000;
    struct timespec until = { (time_t)(end / 1000000000LL), (long)(end % 1000000000LL) };
    check(clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL) == 0 && now_ns(CLOCK_MONOTONIC) >= end,
          "clock_nanosleep: until a time on CLOCK_MONOTONIC");
    end = now_ns(CLOCK_REALTIME) + 3000000;
    struct timespec until_day = { (time_t)(end / 1000000000LL), (long)(end % 1000000000LL) };
    check(clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, &until_day, NULL) == 0 && now_ns(CLOCK_REALTIME) >= end,
          "clock_nanosleep: until a time of day");
    check(clock_nanosleep(CLOCK_PROCESS_CPUTIME_ID, 0, &two, NULL) == EINVAL, "clock_nanosleep on CPU time: EINVAL");
    struct timespec bad = { 0, 1000000000 };
    check(clock_nanosleep(CLOCK_MONOTONIC, 0, &bad, NULL) == EINVAL, "clock_nanosleep: a second of nanoseconds is EINVAL");

    /* setitimer: every 5 ms, for 60 ms - about twelve - then stopped. */
    signal(SIGALRM, ring);
    rang = 0;
    struct itimerval every = { { 0, 5000 }, { 0, 5000 } }, was, now;
    check(setitimer(ITIMER_REAL, &every, &was) == 0 && was.it_value.tv_sec == 0 && was.it_value.tv_usec == 0,
          "setitimer every 5 ms; none before");
    check(getitimer(ITIMER_REAL, &now) == 0 && now.it_interval.tv_usec == 5000 && now.it_value.tv_usec > 0
              && now.it_value.tv_usec <= 5000,
          "getitimer: the interval, and up to 5 ms left");
    wait_ms(60);
    struct itimerval stop = { { 0, 0 }, { 0, 0 } };
    check(setitimer(ITIMER_REAL, &stop, &was) == 0 && was.it_interval.tv_usec == 5000, "setitimer stopped; it said its interval");
    int counted = rang;
    printf("clib: setitimer every 5 ms rang %d times in 60 ms\n", counted);
    check(counted >= 6 && counted <= 13, "setitimer every 5 ms: about twelve in 60 ms");
    wait_ms(20);
    check(rang == counted, "stopped: no more");
    check(setitimer(ITIMER_VIRTUAL, &every, NULL) == -1 && errno == EINVAL, "ITIMER_VIRTUAL: EINVAL");

    /* timer_create (K191): several timers, each its own; once in 3 ms;
     * at once for a time past. */
    timer_t timer, second;
    check(timer_create(CLOCK_MONOTONIC, NULL, &timer) == 0, "timer_create");
    check(timer_create(CLOCK_MONOTONIC, NULL, &second) == 0 && second != timer, "a second timer, of its own");
    check(timer_delete(second) == 0, "timer_delete of the second");
    rang = 0;
    struct itimerspec once = { { 0, 0 }, { 0, 3000000 } }, state;
    check(timer_settime(timer, 0, &once, NULL) == 0, "timer_settime: once, in 3 ms");
    wait_ms(30);
    check(rang == 1 && timer_gettime(timer, &state) == 0 && state.it_value.tv_nsec == 0 && state.it_value.tv_sec == 0,
          "it rang once, and is stopped");
    struct itimerspec past = { { 0, 0 }, { 1, 0 } };
    check(timer_settime(timer, TIMER_ABSTIME, &past, NULL) == 0, "timer_settime: a time long past");
    wait_ms(10);
    check(rang == 2, "a time past rings at once");
    check(timer_getoverrun(timer) == 0 && timer_delete(timer) == 0, "timer_delete");
    check(timer_create(CLOCK_REALTIME, NULL, &timer) == 0 && timer_delete(timer) == 0, "and made again, on CLOCK_REALTIME");
    signal(SIGALRM, SIG_DFL);
    timer_delete_check();
    several_timers();
    raise_beside_the_timer_thread();
}


/* threads-sched-1: what a new thread finds its policy to be. */
static int seen_policy, seen_priority, seen_runs;

static void *sched_seen(void *unused)
{
    (void)unused;
    struct sched_param param = {-1};
    pthread_getschedparam(pthread_self(), &seen_policy, &param);
    seen_priority = param.sched_priority;
    seen_runs++;
    return NULL;
}

/* threads-sched-2: a thread waiting at pthread_create's gate blocks
 * every signal. The sender sends SIGUSR1 to the process again and
 * again, blocking it itself, while the main thread - which takes it -
 * makes threads pthread_create refuses (EPERM): each waits at its gate
 * and is dropped, never the program's. The handler must run on the main
 * thread only; on any other, it ran on a gated thread. */
static pthread_t gated_main;
static int gated_stop, gated_handled, gated_wrong;
static sigset_t gated_seen_mask;

static void gated_handler(int signal)
{
    (void)signal;
    __atomic_fetch_add(&gated_handled, 1, __ATOMIC_SEQ_CST);
    if (!pthread_equal(pthread_self(), gated_main))
        __atomic_fetch_add(&gated_wrong, 1, __ATOMIC_SEQ_CST);
}

static void *gated_sender(void *unused)
{
    (void)unused;
    sigset_t usr1;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    pthread_sigmask(SIG_BLOCK, &usr1, NULL);
    while (!__atomic_load_n(&gated_stop, __ATOMIC_SEQ_CST)) {
        kill(getpid(), SIGUSR1);
        usleep(500);
    }
    return NULL;
}

/* A thread let go at its gate: the mask it starts its function with. */
static void *gated_mask_seen(void *unused)
{
    (void)unused;
    pthread_sigmask(SIG_BLOCK, NULL, &gated_seen_mask);
    return NULL;
}

static void scheduling(void)
{
    errno = 0;
    check(getpriority(PRIO_PROCESS, 0) == 0 && errno == 0, "getpriority: the default, 0");
    check(nice(5) == 5 && getpriority(PRIO_PROCESS, 0) == 5, "nice(5): priority 5");
    errno = 0;
    check(nice(-10) == -1 && errno == EPERM, "nice(-10) past the ceiling: EPERM");
    errno = 0;
    check(setpriority(PRIO_PROCESS, 0, -1) == -1 && errno == EACCES, "setpriority above the ceiling: EACCES");
    check(setpriority(PRIO_PROCESS, 0, 0) == 0 && getpriority(PRIO_PROCESS, 0) == 0, "back to 0: setpriority");
    errno = 0;
    check(getpriority(PRIO_PROCESS, 99999) == -1 && errno == ESRCH, "getpriority of nobody: ESRCH");
    errno = 0;
    check(getpriority(PRIO_PGRP, 0) == -1 && errno == EINVAL, "PRIO_PGRP: EINVAL");

    cpu_set_t all, one, read;
    check(sched_getaffinity(0, sizeof all, &all) == 0 && CPU_ISSET(0, &all), "sched_getaffinity: CPU 0 is there");
    CPU_ZERO(&one);
    CPU_SET(0, &one);
    check(sched_setaffinity(0, sizeof one, &one) == 0, "sched_setaffinity: CPU 0 alone");
    check(sched_getaffinity(0, sizeof read, &read) == 0 && CPU_COUNT(&read) == 1 && CPU_ISSET(0, &read),
          "sched_getaffinity: CPU 0 alone, read back");
    CPU_ZERO(&one);
    CPU_SET(63, &one);
    errno = 0;
    check(sched_setaffinity(0, sizeof one, &one) == -1 && errno == EINVAL, "sched_setaffinity to no CPU there: EINVAL");
    /* K258: CPUs past 64 can be named. On this machine (fewer than 100
     * CPUs) CPU 100 alone is no CPU there; with CPU 0 it is ignored. */
    CPU_ZERO(&one);
    CPU_SET(100, &one);
    errno = 0;
    check(sched_setaffinity(0, sizeof one, &one) == -1 && errno == EINVAL, "sched_setaffinity to CPU 100 alone: EINVAL");
    CPU_SET(0, &one);
    CPU_SET(CPU_SETSIZE - 1, &one);
    check(sched_setaffinity(0, sizeof one, &one) == 0 && sched_getaffinity(0, sizeof read, &read) == 0
              && CPU_COUNT(&read) == 1 && CPU_ISSET(0, &read) && !CPU_ISSET(100, &read),
          "sched_setaffinity: CPUs 0, 100 and 1023 is CPU 0, read back");
    /* A set of one word, as programs built for 64 CPUs pass: the same
     * meaning for CPUs 0-63. */
    unsigned long word = 1;
    check(sched_setaffinity(0, sizeof word, (cpu_set_t *)&word) == 0
              && sched_getaffinity(0, sizeof word, (cpu_set_t *)&word) == 0 && word == 1,
          "sched_setaffinity with an 8-byte set: CPU 0");
    errno = 0;
    check(sched_getaffinity(0, 0, &read) == -1 && errno == EINVAL, "sched_getaffinity of 0 bytes: EINVAL");
    /* A get too short for a CPU of the set is refused, not cut: kept to
     * CPU 8 (if there is one), a 1-byte buffer cannot say so. */
    if (CPU_COUNT(&all) > 8) {
        CPU_ZERO(&one);
        CPU_SET(8, &one);
        unsigned char byte = 0;
        errno = 0;
        check(sched_setaffinity(0, sizeof one, &one) == 0
                  && sched_getaffinity(0, sizeof byte, (cpu_set_t *)&byte) == -1 && errno == EINVAL,
              "sched_getaffinity too short for CPU 8: EINVAL");
    }
    check(pthread_setaffinity_np(pthread_self(), sizeof all, &all) == 0
              && pthread_getaffinity_np(pthread_self(), sizeof read, &read) == 0 && CPU_COUNT(&read) == CPU_COUNT(&all),
          "pthread_setaffinity_np: every CPU again");

    struct sched_param param = {0};
    check(sched_getscheduler(0) == SCHED_OTHER && sched_setscheduler(0, SCHED_OTHER, &param) == 0, "SCHED_OTHER");
    param.sched_priority = 10;
    errno = 0;
    check(sched_setscheduler(0, SCHED_FIFO, &param) == -1 && errno == EPERM, "SCHED_FIFO: EPERM");
    int policy = -1;
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0 && policy == SCHED_OTHER && param.sched_priority == 0,
          "pthread_getschedparam: SCHED_OTHER, 0");
    check(sched_get_priority_min(SCHED_OTHER) == 0 && sched_get_priority_max(SCHED_FIFO) == 99, "sched_get_priority_*");
    /* k253-rr-1: the slice threads of one priority take turns at - the
     * kernel's 20 ms (abi::sched::SLICE_NS). */
    struct timespec slice = {-1, -1};
    check(sched_rr_get_interval(0, &slice) == 0 && slice.tv_sec == 0 && slice.tv_nsec == 20000000,
          "sched_rr_get_interval: 20 ms");
    errno = 0;
    check(sched_rr_get_interval(0, NULL) == -1 && errno == EINVAL, "sched_rr_get_interval with no room: EINVAL");
    errno = 0;
    check(sched_rr_get_interval(999999, &slice) == -1 && errno == ESRCH, "sched_rr_get_interval of nobody: ESRCH");
    check(pthread_setschedprio(pthread_self(), 0) == 0, "pthread_setschedprio: 0 in SCHED_OTHER");
    check(pthread_setschedprio(pthread_self(), 5) == EINVAL, "pthread_setschedprio: 5 in SCHED_OTHER is EINVAL");
    check(pthread_setschedprio(pthread_self(), -1) == EINVAL, "pthread_setschedprio: -1 is EINVAL");
    check(pthread_getschedparam(pthread_self(), &policy, &param) == 0 && policy == SCHED_OTHER && param.sched_priority == 0,
          "pthread_getschedparam after pthread_setschedprio: SCHED_OTHER, 0");

    /* threads-sched-1: a new thread's policy from its attributes. */
    pthread_attr_t attr;
    int inherit = -1;
    check(pthread_attr_init(&attr) == 0 && pthread_attr_getinheritsched(&attr, &inherit) == 0
              && inherit == PTHREAD_INHERIT_SCHED,
          "pthread_attr_getinheritsched: PTHREAD_INHERIT_SCHED at first");
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0
              && pthread_attr_getinheritsched(&attr, &inherit) == 0 && inherit == PTHREAD_EXPLICIT_SCHED
              && pthread_attr_setinheritsched(&attr, 7) == EINVAL,
          "pthread_attr_setinheritsched: EXPLICIT kept, 7 EINVAL");
    struct sched_param asked = {50};
    check(pthread_attr_setschedpolicy(&attr, SCHED_RR) == 0 && pthread_attr_getschedpolicy(&attr, &policy) == 0
              && policy == SCHED_RR && pthread_attr_setschedpolicy(&attr, 9) == EINVAL
              && pthread_attr_setschedparam(&attr, &asked) == 0 && (asked.sched_priority = 0, 1)
              && pthread_attr_getschedparam(&attr, &asked) == 0 && asked.sched_priority == 50,
          "pthread_attr_set/getschedpolicy and -schedparam: SCHED_RR, 50");
    /* SCHED_RR 50 is above an ordinary program's ceiling (the default,
     * the kernel's abi::sched::CEILING): pthread_create says EPERM, and
     * the thread never runs its start function. */
    pthread_t thread;
    seen_policy = -1;
    check(pthread_create(&thread, &attr, sched_seen, NULL) == EPERM, "pthread_create with SCHED_RR 50: EPERM");
    asked.sched_priority = 5;
    check(pthread_attr_setschedpolicy(&attr, SCHED_OTHER) == 0 && pthread_attr_setschedparam(&attr, &asked) == 0
              && pthread_create(&thread, &attr, sched_seen, NULL) == EINVAL,
          "pthread_create with SCHED_OTHER 5: EINVAL");
    asked.sched_priority = 0;
    check(pthread_attr_setschedparam(&attr, &asked) == 0 && pthread_create(&thread, &attr, sched_seen, NULL) == 0
              && pthread_join(thread, NULL) == 0 && seen_policy == SCHED_OTHER && seen_priority == 0,
          "pthread_create with SCHED_OTHER 0: the thread sees SCHED_OTHER, 0");
    check(seen_runs == 1, "pthread_create: the refused threads ran nothing");

    /* threads-sched-2: let go, a gated thread has its creator's mask
     * (SIGUSR2 blocked, SIGUSR1 not), not the every-signal one it
     * waited with. */
    sigset_t usr2, before;
    sigemptyset(&usr2);
    sigaddset(&usr2, SIGUSR2);
    pthread_sigmask(SIG_BLOCK, &usr2, &before);
    sigemptyset(&gated_seen_mask);
    check(pthread_create(&thread, &attr, gated_mask_seen, NULL) == 0 && pthread_join(thread, NULL) == 0
              && sigismember(&gated_seen_mask, SIGUSR2) && !sigismember(&gated_seen_mask, SIGUSR1)
              && !sigismember(&gated_seen_mask, SIGTERM),
          "a gated thread starts with its creator's mask");
    pthread_sigmask(SIG_SETMASK, &before, NULL);

    /* And while it waits, no handler runs on it (`gated_handler`). */
    struct sched_param high = {50};
    pthread_t sender;
    gated_main = pthread_self();
    gated_stop = gated_handled = gated_wrong = 0;
    signal(SIGUSR1, gated_handler);
    int refused = 0;
    if (pthread_attr_setschedpolicy(&attr, SCHED_RR) == 0 && pthread_attr_setschedparam(&attr, &high) == 0
        && pthread_create(&sender, NULL, gated_sender, NULL) == 0) {
        for (int i = 0; i < 20; i++)
            refused += pthread_create(&thread, &attr, sched_seen, NULL) == EPERM;
        long long until = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
        while (__atomic_load_n(&gated_handled, __ATOMIC_SEQ_CST) == 0 && now_ns(CLOCK_MONOTONIC) < until)
            usleep(1000);
        __atomic_store_n(&gated_stop, 1, __ATOMIC_SEQ_CST);
        pthread_join(sender, NULL);
    }
    /* Ignored a moment first: a SIGUSR1 still on its way must not end
     * the program once it is back at its default. */
    signal(SIGUSR1, SIG_IGN);
    usleep(20000);
    signal(SIGUSR1, SIG_DFL);
    check(refused == 20 && __atomic_load_n(&gated_handled, __ATOMIC_SEQ_CST) > 0
              && __atomic_load_n(&gated_wrong, __ATOMIC_SEQ_CST) == 0 && seen_runs == 1,
          "a process signal sent while threads wait at the gate: handled, never on them");
    pthread_attr_destroy(&attr);

    /* mlock and friends: nothing is paged out, so arguments only. */
    errno = 0;
    check(mlockall(MCL_CURRENT) == 0 && mlockall(MCL_CURRENT | MCL_FUTURE | MCL_ONFAULT) == 0 && munlockall() == 0,
          "mlockall(MCL_CURRENT): 0");
    check(mlockall(0) == -1 && errno == EINVAL, "mlockall(0): EINVAL");
    errno = 0;
    check(mlockall(MCL_ONFAULT) == -1 && errno == EINVAL && (errno = 0, mlockall(8) == -1) && errno == EINVAL,
          "mlockall(MCL_ONFAULT alone, 8): EINVAL");
    check(mlock(&attr, sizeof attr) == 0 && munlock(&attr, sizeof attr) == 0, "mlock of a stack variable: 0");
    errno = 0;
    check(mlock((void *)~(uintptr_t)4095, 8192) == -1 && errno == EINVAL, "mlock of a range that wraps: EINVAL");
}

/* libintl.h (webkit-1): no catalogs, so each message is its own
 * translation; the domain and the directories given are kept. */
static void message_catalogs(void)
{
    const char *hello = "hello";
    check(gettext(hello) == hello && dgettext("glib20", hello) == hello && dcgettext("x", hello, LC_MESSAGES) == hello,
          "gettext: the message itself");
    const char *one = "a file", *many = "files";
    check(ngettext(one, many, 1) == one && ngettext(one, many, 0) == many && ngettext(one, many, 2) == many &&
              ngettext(one, many, 0xffffffffUL) == many && dngettext("d", one, many, 1) == one &&
              dcngettext("d", one, many, 5, LC_MESSAGES) == many,
          "ngettext: the singular for 1 only");
    check(strcmp(textdomain(NULL), "messages") == 0, "textdomain: \"messages\" at first");
    char name[] = "glib20";
    char *set = textdomain(name);
    name[0] = 'X';
    check(set != NULL && strcmp(set, "glib20") == 0 && strcmp(textdomain(NULL), "glib20") == 0,
          "textdomain: a copy of the name kept");
    check(strcmp(textdomain(""), "messages") == 0 && strcmp(textdomain(NULL), "messages") == 0,
          "textdomain: \"\" goes back to \"messages\"");
    check(strcmp(textdomain("glib20"), "glib20") == 0 && strcmp(textdomain("messages"), "messages") == 0 &&
              strcmp(textdomain(NULL), "messages") == 0,
          "textdomain: \"messages\" by name");
    errno = 0;
    check(bindtextdomain("webkit-intl-test", NULL) == NULL && errno == 0, "bindtextdomain: no directory bound yet");
    char dir[] = "/share/locale";
    char *bound = bindtextdomain("webkit-intl-test", dir);
    dir[1] = 'X';
    check(bound != NULL && strcmp(bound, "/share/locale") == 0 &&
              strcmp(bindtextdomain("webkit-intl-test", NULL), "/share/locale") == 0,
          "bindtextdomain: a copy of the directory kept");
    check(strcmp(bindtextdomain("webkit-intl-test", "/other"), "/other") == 0 &&
              strcmp(bindtextdomain("webkit-intl-test", NULL), "/other") == 0,
          "bindtextdomain: bound again");
    errno = 0;
    check(bindtextdomain(NULL, "/x") == NULL && errno == EINVAL, "bindtextdomain: no domain, EINVAL");
    errno = 0;
    check(bindtextdomain("", "/x") == NULL && errno == EINVAL, "bindtextdomain: an empty domain, EINVAL");
    /* 64 domains at most: fill what is left, then one more is refused. */
    int taken = 0;
    char domain[32];
    for (int i = 0; i < 80; i++) {
        snprintf(domain, sizeof domain, "webkit-intl-%d", i);
        if (bindtextdomain(domain, "/d") != NULL)
            taken++;
    }
    errno = 0;
    check(taken == 63 && bindtextdomain("webkit-intl-past", "/d") == NULL && errno == ENOMEM,
          "bindtextdomain: 64 domains (one bound before), then ENOMEM");
    check(strcmp(bindtextdomain("webkit-intl-test", NULL), "/other") == 0, "bindtextdomain: bindings kept when full");
    check(strcmp(bind_textdomain_codeset("glib20", "UTF-8"), "UTF-8") == 0 &&
              strcmp(bind_textdomain_codeset("glib20", "utf-8"), "UTF-8") == 0 &&
              strcmp(bind_textdomain_codeset("glib20", NULL), "UTF-8") == 0,
          "bind_textdomain_codeset: UTF-8");
    errno = 0;
    check(bind_textdomain_codeset("glib20", "ISO-8859-1") == NULL && errno == EINVAL,
          "bind_textdomain_codeset: another encoding, EINVAL");
    errno = 0;
    check(bind_textdomain_codeset(NULL, "UTF-8") == NULL && errno == EINVAL, "bind_textdomain_codeset: no domain, EINVAL");
    errno = 0;
    check(bind_textdomain_codeset("", "UTF-8") == NULL && errno == EINVAL,
          "bind_textdomain_codeset: an empty domain, EINVAL");
    /* sys/poll.h is poll.h. */
    struct pollfd none = {-1, POLLIN, 0};
    check(poll(&none, 1, 0) == 0 && none.revents == 0, "sys/poll.h: poll, a negative descriptor ignored");
}

/* A file's times as set (libc-conf-1): utimensat and futimens give 0
 * only when stat then says what was set - on the disk (TaajFS keeps
 * times) and in /tmp (the file service's memory, which keeps what is
 * set until the file changes) - and ENOTSUP for a time of 0, which
 * STAT cannot tell from "not kept". Never a 0 that changed nothing. */
static void file_times(void)
{
    const char *names[] = {"clibtimes", "/tmp/clibtimes"};
    for (int n = 0; n < 2; n++) {
        const char *name = names[n];
        unlink(name);
        int fd = open(name, O_RDWR | O_CREAT | O_TRUNC, 0644);
        check(fd >= 0, "times: a file made");
        if (fd < 0)
            continue;
        struct timespec set[2] = {{1000000, 500}, {2000000, 250}};
        struct stat st;
        check(futimens(fd, set) == 0 && fstat(fd, &st) == 0 && st.st_atim.tv_sec == 1000000 && st.st_atim.tv_nsec == 500
                  && st.st_mtim.tv_sec == 2000000 && st.st_mtim.tv_nsec == 250,
              "times: futimens, and fstat says them");
        struct timespec later[2] = {{3000000, 0}, {0, UTIME_OMIT}};
        check(utimensat(AT_FDCWD, name, later, 0) == 0 && stat(name, &st) == 0 && st.st_atim.tv_sec == 3000000
                  && st.st_mtim.tv_sec == 2000000 && st.st_mtim.tv_nsec == 250,
              "times: utimensat, one left as it was");
        struct timespec zero[2] = {{0, 0}, {0, 0}};
        errno = 0;
        check(futimens(fd, zero) == -1 && errno == ENOTSUP, "times: 1970's first nanosecond: ENOTSUP, not a 0 stat contradicts");
        check(fstat(fd, &st) == 0 && st.st_atim.tv_sec == 3000000, "times: a refused change changed nothing");
        struct timespec omit[2] = {{0, UTIME_OMIT}, {0, UTIME_OMIT}};
        check(futimens(fd, omit) == 0, "times: both left as they are: 0");
        /* A write after: modified now, never back before the time set
         * (/tmp's store keeps the clock's time of each change). */
        check(write(fd, "x", 1) == 1 && fstat(fd, &st) == 0 && st.st_mtim.tv_sec > 2000000, "times: a write after them is later");
        close(fd);
        unlink(name);
    }
}

/* GLib's further needs (webkit-1): creat, netinet/in.h's byte order
 * calls and address macros, PF_UNIX, getservbyname. */
static void glib_gaps(void)
{
    unlink("clibcreat");
    int fd = creat("clibcreat", 0644);
    check(fd >= 0 && write(fd, "abc", 3) == 3, "creat: made, and open for writing");
    char byte;
    check(fd >= 0 && read(fd, &byte, 1) == -1 && errno == EBADF, "creat: not open for reading");
    close(fd);
    fd = creat("clibcreat", 0644);
    struct stat st;
    check(fd >= 0 && fstat(fd, &st) == 0 && st.st_size == 0, "creat: an existing file truncated");
    close(fd);
    unlink("clibcreat");
    check(creat("no-such-dir/x", 0644) == -1 && errno == ENOENT, "creat: no directory, ENOENT");

    /* The byte order calls, from <netinet/in.h> alone (clib includes
     * arpa/inet.h too; the prototypes agree). */
    check(ntohl(htonl(0x01020304u)) == 0x01020304u && ntohs(htons(0x0102)) == 0x0102, "netinet/in.h: hton/ntoh");
    unsigned char be[4] = {224, 0, 0, 1};
    uint32_t net;
    memcpy(&net, be, 4);
    check(IN_MULTICAST(ntohl(net)) && IN_MULTICAST(0xefffffffu) && !IN_MULTICAST(0xdfffffffu) && !IN_MULTICAST(0xf0000000u) &&
              !IN_MULTICAST(INADDR_LOOPBACK),
          "IN_MULTICAST: 224.0.0.0/4 only");
    struct in6_addr a;
    memset(&a, 0, sizeof a);
    a.s6_addr[0] = 0xff;
    const unsigned char scopes[] = {0x1, 0x2, 0x5, 0x8, 0xe, 0x3};
    int right = 1;
    for (unsigned i = 0; i < sizeof scopes; i++) {
        a.s6_addr[1] = (unsigned char)(0x10 | scopes[i]); /* a transient flag set: only the scope counts */
        int node = IN6_IS_ADDR_MC_NODELOCAL(&a), link = IN6_IS_ADDR_MC_LINKLOCAL(&a), site = IN6_IS_ADDR_MC_SITELOCAL(&a);
        int org = IN6_IS_ADDR_MC_ORGLOCAL(&a), global = IN6_IS_ADDR_MC_GLOBAL(&a);
        right &= node == (scopes[i] == 0x1) && link == (scopes[i] == 0x2) && site == (scopes[i] == 0x5) &&
                 org == (scopes[i] == 0x8) && global == (scopes[i] == 0xe);
    }
    a.s6_addr[0] = 0xfe;
    a.s6_addr[1] = 0x0e;
    right &= !IN6_IS_ADDR_MC_GLOBAL(&a) && !IN6_IS_ADDR_MC_LINKLOCAL(&a);
    check(right, "IN6_IS_ADDR_MC_*: multicast, by scope");
    struct in6_addr compat = IN6ADDR_ANY_INIT;
    int v4compat = !IN6_IS_ADDR_V4COMPAT(&compat);
    compat.s6_addr[15] = 1;
    v4compat &= !IN6_IS_ADDR_V4COMPAT(&compat);
    compat.s6_addr[15] = 2;
    v4compat &= IN6_IS_ADDR_V4COMPAT(&compat);
    compat.s6_addr[15] = 1;
    compat.s6_addr[12] = 10;
    v4compat &= IN6_IS_ADDR_V4COMPAT(&compat);
    compat.s6_addr[10] = 0xff;
    compat.s6_addr[11] = 0xff;
    v4compat &= !IN6_IS_ADDR_V4COMPAT(&compat) && IN6_IS_ADDR_V4MAPPED(&compat);
    check(v4compat, "IN6_IS_ADDR_V4COMPAT: not ::, ::1 or mapped");
    check(IPV6_JOIN_GROUP == IPV6_ADD_MEMBERSHIP && IPV6_LEAVE_GROUP == IPV6_DROP_MEMBERSHIP && PF_UNIX == AF_UNIX &&
              PF_LOCAL == AF_UNIX,
          "POSIX's other names");

    /* getservbyname: getaddrinfo's services, the same ports. */
    const char *names[] = {"ftp", "ssh", "telnet", "smtp", "domain", "http", "ntp", "https"};
    int agree = 1;
    for (unsigned i = 0; i < sizeof names / sizeof names[0]; i++) {
        struct servent *tcp = getservbyname(names[i], "tcp"), *udp = getservbyname(names[i], "udp");
        struct servent *any = getservbyname(names[i], NULL);
        struct addrinfo hints, *found = NULL;
        memset(&hints, 0, sizeof hints);
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        hints.ai_flags = AI_NUMERICHOST;
        int code = getaddrinfo("127.0.0.1", names[i], &hints, &found);
        int port = code == 0 ? ntohs(((struct sockaddr_in *)found->ai_addr)->sin_port) : -1;
        if (found)
            freeaddrinfo(found);
        agree &= tcp && udp && any == tcp && strcmp(tcp->s_name, names[i]) == 0 && strcmp(tcp->s_proto, "tcp") == 0 &&
                 strcmp(udp->s_proto, "udp") == 0 && tcp->s_aliases && !tcp->s_aliases[0] &&
                 ntohs((uint16_t)tcp->s_port) == port && udp->s_port == tcp->s_port && port > 0;
    }
    check(agree, "getservbyname: getaddrinfo's services and ports, TCP and UDP");
    /* remove: a directory too (POSIX: as rmdir), and not one with
     * something in it. */
    remove("clibremove/f"); /* what a run stopped part way left */
    rmdir("clibremove");
    mkdir("clibremove", 0755);
    fd = open("clibremove/f", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    close(fd);
    check(remove("clibremove") == -1 && errno == ENOTEMPTY, "remove: a directory with a file, ENOTEMPTY");
    check(remove("clibremove/f") == 0 && remove("clibremove") == 0 && access("clibremove", F_OK) == -1,
          "remove: a file, then its directory");
    check(remove("clibremove") == -1 && errno == ENOENT, "remove: gone, ENOENT");

    /* strftime: no zone to tell when tm_isdst is negative (GDate's). */
    struct tm unknown;
    memset(&unknown, 0, sizeof unknown);
    unknown.tm_year = 101;
    unknown.tm_mday = 1;
    unknown.tm_isdst = -1;
    char zone[32];
    check(strftime(zone, sizeof zone, "[%z][%Z]%Y", &unknown) == 8 && strcmp(zone, "[][]2001") == 0,
          "strftime: %z and %Z empty with tm_isdst < 0");
    unknown.tm_isdst = 0;
    check(strftime(zone, sizeof zone, "%z", &unknown) == 5, "strftime: %z with tm_isdst 0 an offset");

    check(!getservbyname("gopher", "tcp") && !getservbyname("80", "tcp") && !getservbyname("http", "sctp") &&
              !getservbyname(NULL, "tcp") && !getservbyname("HTTP", "tcp") && !getservbyname("", NULL),
          "getservbyname: no other names or protocols");
}

/* inttypes.h's imaxabs and imaxdiv (webkit-1, for libxkbcommon): C99's
 * llabs and lldiv for intmax_t, the quotient rounded towards zero. */
static void intmax_arithmetic(void)
{
    volatile intmax_t big = INTMAX_MAX, small = INTMAX_MIN + 1, seven = 7, minus_seven = -7, two = 2;
    check(imaxabs(minus_seven) == 7 && imaxabs(seven) == 7 && imaxabs(0) == 0, "imaxabs");
    check(imaxabs(small) == INTMAX_MAX && imaxabs(big) == INTMAX_MAX, "imaxabs at the ends it is defined for");
    imaxdiv_t d = imaxdiv(minus_seven, two);
    check(d.quot == -3 && d.rem == -1, "imaxdiv(-7, 2): {-3, -1}, towards zero");
    d = imaxdiv(seven, -two);
    check(d.quot == -3 && d.rem == 1, "imaxdiv(7, -2): {-3, 1}");
    d = imaxdiv(big, two);
    check(d.quot == INTMAX_MAX / 2 && d.rem == 1 && d.quot * 2 + d.rem == INTMAX_MAX, "imaxdiv of INTMAX_MAX");
    d = imaxdiv(small - 1, seven);
    check(d.quot * 7 + d.rem == INTMAX_MIN && d.rem <= 0 && d.rem > -7, "imaxdiv of INTMAX_MIN");
    check(sizeof(imaxdiv_t) == 2 * sizeof(intmax_t), "imaxdiv_t is two intmax_t");
}

/* taaj/futex.h and taaj_threads_peak (webkit-1's docs/design/jsc.md
 * §4-5): libpas's lock on the kernel's private futexes, and the most
 * threads the process has had at once. */
static unsigned futex_word;
static atomic_int futex_waiting;

static void *futex_sleeper(void *unused)
{
    (void)unused;
    atomic_store(&futex_waiting, 1);
    while (__atomic_load_n(&futex_word, __ATOMIC_SEQ_CST) == 0)
        taaj_futex_wait(&futex_word, 0, NULL);
    return NULL;
}

static void *futex_holder(void *release)
{
    while (__atomic_load_n((unsigned *)release, __ATOMIC_SEQ_CST) == 0)
        taaj_futex_wait(release, 0, NULL);
    return NULL;
}

static void futexes_and_thread_peak(void)
{
    unsigned word = 5;
    errno = 0;
    check(taaj_futex_wait(&word, 4, NULL) == -1 && errno == EAGAIN, "taaj_futex_wait: EAGAIN when the word is not the value");
    struct timespec ten_ms = {0, 10000000}, start, end;
    clock_gettime(CLOCK_MONOTONIC, &start);
    errno = 0;
    int waited = taaj_futex_wait(&word, 5, &ten_ms);
    clock_gettime(CLOCK_MONOTONIC, &end);
    long long ns = (end.tv_sec - start.tv_sec) * 1000000000LL + (end.tv_nsec - start.tv_nsec);
    check(waited == -1 && errno == ETIMEDOUT && ns >= 10000000, "taaj_futex_wait: ETIMEDOUT, not before the timeout");
    struct timespec zero = {0, 0}, negative = {-1, 0}, too_many = {0, 1000000000};
    errno = 0;
    check(taaj_futex_wait(&word, 5, &zero) == -1 && errno == ETIMEDOUT, "taaj_futex_wait: a zero timeout ends at once");
    errno = 0;
    check(taaj_futex_wait(&word, 5, &negative) == -1 && errno == EINVAL, "taaj_futex_wait: a negative timeout EINVAL");
    errno = 0;
    check(taaj_futex_wait(&word, 5, &too_many) == -1 && errno == EINVAL, "taaj_futex_wait: tv_nsec of a second EINVAL");
    unsigned pair[2] = {0, 0};
    errno = 0;
    check(taaj_futex_wait((const unsigned *)((char *)pair + 1), 0, &zero) == -1 && errno == EINVAL,
          "taaj_futex_wait: a word not 4-byte aligned EINVAL");
    errno = 0;
    check(taaj_futex_wait(NULL, 0, &zero) == -1 && errno == EFAULT, "taaj_futex_wait: a null word EFAULT");
    check(taaj_futex_wake(&word, 1) == 0 && taaj_futex_wake(&word, 0) == 0, "taaj_futex_wake: nobody waiting, 0 woken");
    errno = 0;
    check(taaj_futex_wake(&word, -1) == -1 && errno == EINVAL, "taaj_futex_wake: a count below 0 EINVAL");
    errno = 0;
    check(taaj_futex_wake(NULL, 1) == -1 && errno == EFAULT, "taaj_futex_wake: a null word EFAULT");
    /* A sleeper woken: it says it is about to wait, and is given 50 ms
     * to be asleep; a round where it was not yet is tried again. */
    int woken_one = 0, joined = 1;
    for (int round = 0; round < 5 && !woken_one; round++) {
        __atomic_store_n(&futex_word, 0, __ATOMIC_SEQ_CST);
        atomic_store(&futex_waiting, 0);
        pthread_t sleeper;
        if (pthread_create(&sleeper, NULL, futex_sleeper, NULL) != 0) {
            joined = 0;
            break;
        }
        while (!atomic_load(&futex_waiting))
            sched_yield();
        usleep(50000);
        __atomic_store_n(&futex_word, 1, __ATOMIC_SEQ_CST);
        woken_one = taaj_futex_wake(&futex_word, 1) == 1;
        joined &= pthread_join(sleeper, NULL) == 0;
    }
    check(woken_one && joined, "taaj_futex_wake: a sleeping thread woken, 1 told");
    /* Three threads at once: the peak counts them and the first. */
    unsigned release = 0;
    pthread_t held[3];
    int made = 0;
    for (; made < 3; made++)
        if (pthread_create(&held[made], NULL, futex_holder, &release) != 0)
            break;
    unsigned peak = taaj_threads_peak();
    __atomic_store_n(&release, 1, __ATOMIC_SEQ_CST);
    taaj_futex_wake(&release, 3);
    for (int i = 0; i < made; i++)
        pthread_join(held[i], NULL);
    check(made == 3 && peak >= 4 && peak <= 64, "taaj_threads_peak: at least the 3 threads and the first, at most libc's 64");
    check(taaj_threads_peak() >= peak, "taaj_threads_peak: never goes down");
}

/* Random bytes the kernel could not give (webkit-1, from the
 * JavaScriptCore review): getrandom and getentropy fail whole, never
 * with some bytes, and arc4random, which cannot say it failed, ends the
 * program rather than hand back bytes the kernel did not fill. A buffer
 * whose last page is read-only is a failure every run can make. */

/* `pages` pages, the last made read-only: NULL if that could not be. */
static unsigned char *random_trap(size_t pages)
{
    size_t size = pages * 4096;
    unsigned char *at = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (at == MAP_FAILED)
        return NULL;
    memset(at, 0x5a, size);
    if (mprotect(at + size - 4096, 4096, PROT_READ) != 0) {
        munmap(at, size);
        return NULL;
    }
    return at;
}

/* `clib random-unfilled N`: arc4random_buf (N 0), arc4random_buf past a
 * megabyte (1), each into a buffer whose last page is read-only. Never
 * returns if the library is right. */
static int random_unfilled(const char *which)
{
    size_t pages = strcmp(which, "1") == 0 ? (1 << 20) / 4096 + 1 : 2;
    unsigned char *at = random_trap(pages);
    if (at == NULL)
        return 2;
    arc4random_buf(at, pages * 4096);
    return 0; /* the bytes were not all filled, and it returned */
}

static void random_failures(void)
{
    unsigned char *two = random_trap(2);
    check(two != NULL, "random: a buffer whose second page is read-only");
    if (two != NULL) {
        errno = 0;
        check(getrandom(two, 8192, 0) == -1 && errno == EFAULT, "random: getrandom into a read-only page: -1, EFAULT");
        errno = 0;
        check(getentropy(two + 8192 - 200, 200) == -1 && errno == EFAULT, "random: getentropy into a read-only page: -1, EFAULT");
        check(getentropy(two + 4096 - 200, 200) == 0, "random: getentropy up to the read-only page: 0");
        munmap(two, 8192);
    }
    /* Past RANDOM_MAX (a megabyte) the kernel is asked piece by piece:
     * the second piece failing is still a failure, not a short count. */
    size_t big = (1 << 20) + 4096;
    unsigned char *mega = random_trap(big / 4096);
    check(mega != NULL, "random: a megabyte and a page, the last read-only");
    if (mega != NULL) {
        errno = 0;
        check(getrandom(mega, big, 0) == -1 && errno == EFAULT, "random: getrandom whose second piece fails: -1, EFAULT");
        check(getrandom(mega, big - 4096, 0) == (ssize_t)(big - 4096), "random: getrandom of the megabyte before it: all");
        munmap(mega, big);
    }

    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    check(named > 0, "random: /proc/self/exe");
    if (named <= 0)
        return;
    self[named] = '\0';
    static const char *const cases[] = {"0", "1"};
    static const char *const what[] = {"random: arc4random_buf into a read-only page ends the program (SIGABRT)",
                                       "random: arc4random_buf whose second piece fails ends the program (SIGABRT)"};
    for (int n = 0; n < 2; n++) {
        /* Its standard error (the reason) goes to a pipe, read here. */
        int err[2];
        if (pipe(err) != 0) {
            check(0, what[n]);
            continue;
        }
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, err[1], 2);
        char *argv[] = {self, "random-unfilled", (char *)cases[n], NULL};
        pid_t child;
        int status = -1;
        int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
        posix_spawn_file_actions_destroy(&actions);
        close(err[1]);
        char said[200];
        size_t length = 0;
        ssize_t got;
        while (error == 0 && length + 1 < sizeof said && (got = read(err[0], said + length, sizeof said - 1 - length)) > 0)
            length += (size_t)got;
        said[length] = '\0';
        close(err[0]);
        if (error == 0 && waitpid(child, &status, 0) != child)
            status = -1;
        int ended = error == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT;
        check(ended && strstr(said, "arc4random: the buffer is not this program's writable memory") != NULL, what[n]);
        if (!ended)
            printf("clib: random-unfilled %s: error %d, status %#x, said \"%s\"\n", cases[n], error, status, said);
    }
    uint32_t x = arc4random(), y = arc4random();
    unsigned char a[16] = {0}, b[16] = {0};
    arc4random_buf(a, sizeof a);
    arc4random_buf(b, sizeof b);
    check(x != y || memcmp(a, b, sizeof a) != 0, "random: arc4random and arc4random_buf still give bytes after");
}

/* taaj_names_held, and a tree of its own that keeps only the names
 * libc's BOX_KEEPS lists (box-allowlist-1: until then a program given
 * a Root kept every name but a list of file services that missed /mnt's
 * and /efi's - a way out of its tree). */
static const char *const box_keeps[] = {"init", "imaged", "swap", "net", "jit"};

static int held_in(const char *list, ssize_t length, const char *name)
{
    for (ssize_t at = 0; at < length; at += (ssize_t)strlen(list + at) + 1)
        if (strcmp(list + at, name) == 0)
            return 1;
    return 0;
}

/* `clib held-boxed`, started in a tree of its own: 0 if every name it
 * holds is one a box keeps and /mnt is not there, else which check
 * failed. */
static int held_boxed(void)
{
    char names[4096];
    ssize_t n = taaj_names_held(names, sizeof names);
    if (n < 0)
        return 1;
    for (ssize_t at = 0; at < n; at += (ssize_t)strlen(names + at) + 1) {
        int kept = 0;
        for (size_t i = 0; i < sizeof box_keeps / sizeof *box_keeps; i++)
            kept |= strcmp(names + at, box_keeps[i]) == 0;
        if (!kept) {
            printf("clib: held-boxed: still holds %s\n", names + at);
            return 2;
        }
    }
    errno = 0;
    if (access("/mnt", F_OK) == 0 || errno != ENOENT)
        return 3;
    return 0;
}

static void held(void)
{
    char names[4096];
    ssize_t n = taaj_names_held(names, sizeof names);
    check(n > 0 && names[n - 1] == '\0' && held_in(names, n, "files"), "held: taaj_names_held lists \"files\", each name ending in a zero byte");
    errno = 0;
    check(taaj_names_held(names, 1) == -1 && errno == ERANGE, "held: taaj_names_held with too little room: -1, ERANGE");
    if (n > 0) {
        printf("clib: held:");
        for (ssize_t at = 0; at < n; at += (ssize_t)strlen(names + at) + 1)
            printf(" %s", names + at);
        printf("\n");
    }
    /* The starter holds mnt where the machine has a FAT volume; the
     * box must not, whether it does or not - and tmp, proc, dev and
     * packages it always holds. */
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    check(named > 0, "held: /proc/self/exe");
    if (named <= 0)
        return;
    self[named] = '\0';
    mkdir("/tmp/held-box", 0755);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addroot_np(&actions, "/tmp/held-box");
    char *argv[] = {self, "held-boxed", NULL};
    pid_t child;
    int status = -1;
    int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    if (error == 0 && waitpid(child, &status, 0) != child)
        status = -1;
    int fine = error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0;
    check(fine, "held: a child in a tree of its own holds only init, imaged, swap, net, jit; no /mnt");
    if (!fine)
        printf("clib: held-boxed: error %d, status %#x\n", error, status);
    rmdir("/tmp/held-box");
}

static void clocks_and_dates(void)
{
    time_t first = time(NULL);
    time_t stored = -1;
    check(first >= 0 && time(&stored) >= first && stored >= first, "time");
    struct timeval tv;
    check(gettimeofday(&tv, NULL) == 0 && tv.tv_sec >= first && tv.tv_usec >= 0 && tv.tv_usec < 1000000, "gettimeofday");
    /* sys/time.h's BSD macros. */
    struct timeval early = {5, 999999}, late = {6, 1}, same = {6, 1}, sum, difference;
    check(timercmp(&early, &late, <) && timercmp(&late, &early, >) && timercmp(&late, &same, ==) &&
              timercmp(&early, &late, !=) && timercmp(&late, &same, <=) && timercmp(&late, &same, >=) &&
              !timercmp(&late, &same, <) && !timercmp(&early, &late, >=),
          "timercmp: seconds first, then microseconds, with each operator");
    struct timeval a = {1, 500000}, b = {1, 600000};
    check(timercmp(&a, &b, <) && !timercmp(&b, &a, <), "timercmp: the same second");
    timeradd(&early, &late, &sum);
    check(sum.tv_sec == 12 && sum.tv_usec == 0, "timeradd: a carry into the seconds");
    timeradd(&a, &a, &sum);
    check(sum.tv_sec == 3 && sum.tv_usec == 0, "timeradd: exactly a second carried");
    timersub(&late, &early, &difference);
    check(difference.tv_sec == 0 && difference.tv_usec == 2, "timersub: a borrow from the seconds");
    timersub(&early, &late, &difference);
    check(difference.tv_sec == -1 && difference.tv_usec == 999998, "timersub: below zero, tv_usec still 0..999999");
    struct timeval unset = {0, 0}, tiny = {0, 1};
    check(timerisset(&a) && !timerisset(&unset) && timerisset(&tiny), "timerisset");
    timerclear(&a);
    check(a.tv_sec == 0 && a.tv_usec == 0 && !timerisset(&a), "timerclear");
    struct timeb tb;
    memset(&tb, 0x55, sizeof tb);
    check(ftime(&tb) == 0 && tb.time >= first && tb.time <= time(NULL) && tb.millitm < 1000 && tb.timezone == 0 &&
              tb.dstflag == 0,
          "ftime: time()'s second, milliseconds, no zone");
    check(_POSIX_VDISABLE == 0 && pathconf("/", _PC_VDISABLE) == _POSIX_VDISABLE,
          "_POSIX_VDISABLE: '\\0', as pathconf(_PC_VDISABLE)");
    check(is_date(0, 70, 0, 1, 0, 0, 0, 4, 0), "gmtime of 0: Thursday 1 January 1970");
    check(is_date(951782400, 100, 1, 29, 0, 0, 0, 2, 59), "gmtime of 29 February 2000");
    check(is_date(68169600, 72, 1, 29, 0, 0, 0, 2, 59), "gmtime of 29 February 1972");
    check(is_date(4102444799, 199, 11, 31, 23, 59, 59, 4, 364), "gmtime of the last second of 2099");
    check(is_date(-1, 69, 11, 31, 23, 59, 59, 3, 364), "gmtime of the second before 1970");
    struct tm out;
    time_t zero = 0;
    check(localtime_r(&zero, &out) == &out && out.tm_year == 70, "localtime_r");
}

/* ---- files and the process ---- */

/* The byte a big test file has at `i`: not the same on every page. */
static unsigned char mapped_byte(size_t i)
{
    return (unsigned char)(i % 251 + 1);
}

/* A file at `path` of `size` bytes of mapped_byte. 0, or -1. */
static int big_file(const char *path, size_t size)
{
    static unsigned char piece[65536];
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0)
        return -1;
    for (size_t done = 0; done < size;) {
        size_t n = size - done < sizeof piece ? size - done : sizeof piece;
        for (size_t i = 0; i < n; i++)
            piece[i] = mapped_byte(done + i);
        if (write(fd, piece, n) != (ssize_t)n) {
            close(fd);
            return -1;
        }
        done += n;
    }
    return close(fd);
}

/* Whether `length` bytes at `mapped` are the first `file` bytes of a
 * big file, then zeros. */
static int big_as_mapped(const unsigned char *mapped, size_t length, size_t file)
{
    for (size_t i = 0; i < length; i++)
        if (mapped[i] != (i < file ? mapped_byte(i) : 0))
            return 0;
    return 1;
}

/* A private mapping too big for the file service's shared copies (MAP:
 * 4 MiB at most) is filled by READ_INTO, and pread after it (mmap.c,
 * rustc-startup-1). Past the end of the file - the rest of its last
 * page, and whole pages after it - are zeros, as when pread did it all;
 * and a file that shrank gives the new bytes, then zeros, nothing of
 * what an earlier mapping had there. The file is on the disk, as
 * rustc's are, and 1 MiB (the test disk has little room; /tmp's files
 * are 1 MiB at most): the mapping is what must be over 4 MiB. More
 * than one READ_INTO piece is rustc64-test's (core's 68 MB). */
static void big_mappings(void)
{
    const char *path = "clibbig";
    long page = sysconf(_SC_PAGESIZE);
    /* Ending inside a page. */
    size_t file = (1u << 20) + (size_t)page + 100;
    /* The mapping: past MAP's 4 MiB, nearly all of it past the file. */
    size_t length = (4u << 20) + 2 * (size_t)page;
    if (big_file(path, file) != 0) {
        check(0, "a 1 MiB file to map");
        unlink(path);
        return;
    }
    int fd = open(path, O_RDONLY);
    unsigned char *first = fd >= 0 ? mmap(NULL, length, PROT_READ, MAP_PRIVATE, fd, 0) : MAP_FAILED;
    check(first != MAP_FAILED && big_as_mapped(first, length, file),
          "mmap over 4 MiB: the file's bytes, then zeros to its page's end and in whole pages past it");
    if (fd >= 0)
        close(fd);

    /* Shrunk to a page boundary under the first mapping, which keeps
     * what it had. */
    size_t shrunk = 1u << 20;
    check(truncate(path, (off_t)shrunk) == 0, "truncate the big file to 1 MiB");
    fd = open(path, O_RDONLY);
    unsigned char *second = fd >= 0 ? mmap(NULL, length, PROT_READ, MAP_PRIVATE, fd, 0) : MAP_FAILED;
    check(second != MAP_FAILED && big_as_mapped(second, length, shrunk),
          "mmap of the shrunk file: its 1 MiB, then zeros - nothing of the earlier copy");
    check(first != MAP_FAILED && big_as_mapped(first, length, file), "the earlier mapping unchanged");
    /* Written privately: the page is this program's, not the file's. */
    unsigned char *third = fd >= 0 ? mmap(NULL, length, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0) : MAP_FAILED;
    if (third != MAP_FAILED)
        third[shrunk + 1] = 7;
    check(third != MAP_FAILED && third[shrunk + 1] == 7 && third[shrunk - 1] == mapped_byte(shrunk - 1)
              && second != MAP_FAILED && second[shrunk + 1] == 0,
          "a writable private mapping over 4 MiB: its own copy");
    if (fd >= 0)
        close(fd);
    if (first != MAP_FAILED)
        munmap(first, length);
    if (second != MAP_FAILED)
        munmap(second, length);
    if (third != MAP_FAILED)
        munmap(third, length);
    unlink(path);
}

static void files(void)
{
    char where[PATH_MAX];
    check(getcwd(where, sizeof where) == where && strcmp(where, "/") == 0, "getcwd: started at the root");
    errno = 0;
    check(getcwd(where, 1) == NULL && errno == ERANGE, "getcwd with too little room");
    char *mine = getcwd(NULL, 0);
    check(mine != NULL && strcmp(mine, "/") == 0, "getcwd into malloc's memory");
    free(mine);

    char *path = realpath("docs/../welcome", NULL);
    check(path != NULL && strcmp(path, "/welcome") == 0, "realpath works out ..");
    free(path);
    check(realpath("docs", where) == where && strcmp(where, "/docs") == 0, "realpath of a directory");
    errno = 0;
    check(realpath("nofile", where) == NULL && errno == ENOENT, "realpath of nothing: ENOENT");

    int descriptor = open("welcome", O_RDONLY);
    FILE *stream = descriptor >= 0 ? fdopen(descriptor, "r") : NULL;
    char line[64] = "";
    check(stream != NULL && fgets(line, sizeof line, stream) != NULL && strcmp(line, "Hello from the host\n") == 0,
          "fdopen and read a line");
    check(stream != NULL && fclose(stream) == 0, "fclose a stream fdopen made");
    /* fopen's other letters (J23: NASM opens its sources "rt"). */
    stream = fopen("welcome", "rt");
    check(stream != NULL && fgets(line, sizeof line, stream) != NULL && strcmp(line, "Hello from the host\n") == 0,
          "fopen \"rt\": text, the same as binary");
    if (stream)
        fclose(stream);
    stream = fopen("welcome", "re");
    check(stream != NULL && (fcntl(fileno(stream), F_GETFD) & FD_CLOEXEC), "fopen \"re\": closed on exec");
    if (stream)
        fclose(stream);
    errno = 0;
    check(fopen("welcome", "rq") == NULL && errno == EINVAL, "fopen with a letter it does not know: EINVAL");

    check(getenv("PATH") == NULL, "getenv: no environment");
    /* execvp runs a program in this one's place, keeping the pid (J57;
     * cexec.c checks the rest): one that is not there leaves this
     * program running, with ENOENT. */
    char *arguments[] = {"no-such-program", NULL};
    errno = 0;
    check(execvp("no-such-program", arguments) == -1 && errno == ENOENT, "execvp of nothing: ENOENT");
}

/* Reads answered from the file service's shared object while the file
 * is as it was opened (fs-pages-2): from a descriptor's second read on,
 * and its end at once. Every change to the file - a write through
 * another descriptor, a truncate, a rename over its name, a second name -
 * is seen by the next read, as when every read was asked. */
static int read_is(int fd, off_t at, const char *want, size_t length)
{
    char got[32] = "";
    return length < sizeof got && pread(fd, got, sizeof got, at) == (ssize_t)length && memcmp(got, want, length) == 0;
}

static void shared_reads(void)
{
    const char *name = "shared-read";
    int w = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(w >= 0 && write(w, "abcdefgh", 8) == 8, "shared reads: a file of 8 bytes written");
    int r = open(name, O_RDONLY);
    char got[8] = "";
    check(r >= 0 && read(r, got, 4) == 4 && memcmp(got, "abcd", 4) == 0, "shared reads: the first read, asked");
    check(read(r, got, 4) == 4 && memcmp(got, "efgh", 4) == 0, "shared reads: the second, from the object");
    check(read(r, got, 4) == 0, "shared reads: the end");
    check(read_is(r, 0, "abcdefgh", 8), "shared reads: pread from the object");
    check(lseek(r, 2, SEEK_SET) == 2 && read(r, got, 3) == 3 && memcmp(got, "cde", 3) == 0, "shared reads: after lseek");
    check(pwrite(w, "XY", 2, 0) == 2 && read_is(r, 0, "XYcdefgh", 8), "shared reads: a write through another descriptor is seen");
    check(pwrite(w, "ijk", 3, 8) == 3 && read_is(r, 6, "ghijk", 5), "shared reads: and bytes it added");

    int r2 = open(name, O_RDONLY);
    check(r2 >= 0 && read_is(r2, 0, "XYcdefghijk", 11) && read_is(r2, 1, "Ycdefghijk", 10), "shared reads: a new descriptor's object");
    check(ftruncate(w, 3) == 0 && read_is(r2, 0, "XYc", 3), "shared reads: a truncate is seen");

    int r3 = open(name, O_RDONLY);
    check(r3 >= 0 && read_is(r3, 0, "XYc", 3) && read_is(r3, 0, "XYc", 3), "shared reads: before a rename over the name");
    int n = open("shared-new", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(n >= 0 && write(n, "NEW!", 4) == 4 && close(n) == 0 && rename("shared-new", name) == 0, "shared reads: another file renamed over it");
    check(read_is(r3, 0, "XYc", 3), "shared reads: the open file is still the old one");
    int r4 = open(name, O_RDONLY);
    check(r4 >= 0 && read_is(r4, 0, "NEW!", 4) && read_is(r4, 0, "NEW!", 4), "shared reads: the new file, from its object");
    check(link(name, "shared-link") == 0, "shared reads: a second name");
    int l = open("shared-link", O_WRONLY);
    check(l >= 0 && pwrite(l, "n", 1, 0) == 1 && read_is(r4, 0, "nEW!", 4), "shared reads: a write through the second name is seen");
    if (l >= 0)
        close(l);
    int r5 = open(name, O_RDONLY);
    check(r5 >= 0 && read_is(r5, 0, "nEW!", 4) && read_is(r5, 0, "nEW!", 4), "shared reads: a file with two names, asked each time");
    int e = open("shared-empty", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(e >= 0 && read(e, got, 4) == 0 && write(e, "z", 1) == 1 && read_is(e, 0, "z", 1), "shared reads: an empty file's end, then a byte written");
    int fds[] = {w, r, r2, r3, r4, r5, e};
    for (size_t i = 0; i < sizeof fds / sizeof fds[0]; i++)
        if (fds[i] >= 0)
            close(fds[i]);
    check(unlink(name) == 0 && unlink("shared-link") == 0 && unlink("shared-empty") == 0, "shared reads: the files removed");
}

/* fs-meta-1: a writer's stat answered from its own writes' answers, and
 * a small file read whole from its open's answer - each still the truth
 * after a rename, another writer, a size at the limit and past it. */
static void meta_answers(void)
{
    struct stat st, fst;
    int w = open("meta-a", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(w >= 0 && write(w, "0123456789", 10) == 10 && stat("meta-a", &st) == 0 && st.st_size == 10, "meta: a writer's stat after its write");
    check(write(w, "abcde", 5) == 5 && stat("meta-a", &st) == 0 && st.st_size == 15, "meta: and after its next");
    check(fstat(w, &fst) == 0 && fst.st_mtime == st.st_mtime && fst.st_ino == st.st_ino, "meta: the same time and file as fstat says");
    check(rename("meta-a", "meta-b") == 0 && write(w, "XYZWV", 5) == 5, "meta: renamed while open, written again");
    check(stat("meta-a", &st) == -1 && errno == ENOENT, "meta: the old name is gone");
    check(stat("meta-b", &st) == 0 && st.st_size == 20, "meta: the new name has every write");
    int other = open("meta-b", O_WRONLY | O_APPEND);
    check(other >= 0 && write(other, "!", 1) == 1 && stat("meta-b", &st) == 0 && st.st_size == 21, "meta: another writer's write is seen");
    check(write(w, "q", 1) == 1 && stat("meta-b", &st) == 0 && st.st_size == 21, "meta: a write in place keeps the size");
    if (other >= 0)
        close(other);
    if (w >= 0)
        close(w);

    static char page[4097], got[4097];
    for (size_t i = 0; i < sizeof page; i++)
        page[i] = (char)('a' + i % 23);
    for (size_t size = 4095; size <= 4097; size++) {
        int f = open("meta-page", O_WRONLY | O_CREAT | O_TRUNC, 0644);
        check(f >= 0 && write(f, page, size) == (ssize_t)size && close(f) == 0, "meta: a file near a page written");
        int r = open("meta-page", O_RDONLY);
        memset(got, 0, sizeof got);
        check(r >= 0 && read(r, got, sizeof got) == (ssize_t)size && memcmp(got, page, size) == 0 && read(r, got, 1) == 0, "meta: read whole, then its end");
        int c = open("meta-page", O_WRONLY);
        check(c >= 0 && pwrite(c, "#", 1, 7) == 1 && close(c) == 0, "meta: changed through another descriptor");
        check(pread(r, got, 2, 7) == 2 && got[0] == '#', "meta: the change is seen by the open reader");
        if (r >= 0)
            close(r);
    }
    check(unlink("meta-b") == 0 && unlink("meta-page") == 0, "meta: the files removed");
}

/* fs-cache-1: a small file closed after a read is kept open by the file
 * client, and an open of it again takes it back with no message - only
 * while nothing about it changed. Each change by another descriptor (a
 * write, an emptying, a rename away, one onto it, a removal, a mode) is
 * seen by the next open; a lock asked keeps it from being kept; and any
 * wait, or a request that goes to the service, lets every kept one go. */
int __taaj_test_parked(void);

static int whole_is(const char *name, const char *want)
{
    char got[64];
    int fd = open(name, O_RDONLY);
    if (fd < 0)
        return 0;
    ssize_t n = read(fd, got, sizeof got);
    close(fd);
    return n == (ssize_t)strlen(want) && memcmp(got, want, (size_t)n) == 0;
}

static int write_whole(const char *name, const char *text)
{
    int fd = open(name, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    int ok = fd >= 0 && write(fd, text, strlen(text)) == (ssize_t)strlen(text);
    if (fd >= 0)
        ok = close(fd) == 0 && ok;
    return ok;
}

static void parked_files(void)
{
    struct stat st;
    check(write_whole("park-a", "one"), "parked: a small file written");
    check(whole_is("park-a", "one") && whole_is("park-a", "one"), "parked: read whole twice");
    check(__taaj_test_parked() == 1, "parked: the closed file kept open");
    check(whole_is("park-a", "one") && __taaj_test_parked() == 1, "parked: taken back and kept again");
    usleep(1);
    check(__taaj_test_parked() == 0, "parked: a wait lets it go");
    check(whole_is("park-a", "one") && __taaj_test_parked() == 1, "parked: kept again");
    check(stat("park-none", &st) == -1 && errno == ENOENT && __taaj_test_parked() == 0, "parked: a request to the service lets it go");

    /* Changes made through other descriptors, each seen at the next open. */
    check(whole_is("park-a", "one"), "parked: kept again before a write");
    int w = open("park-a", O_WRONLY);
    check(w >= 0 && pwrite(w, "TWO", 3, 0) == 3, "parked: written through another descriptor");
    check(whole_is("park-a", "TWO"), "parked: the write is seen");
    check(w >= 0 && ftruncate(w, 1) == 0 && whole_is("park-a", "T"), "parked: emptying is seen");
    if (w >= 0)
        close(w);
    check(whole_is("park-a", "T") && write_whole("park-c", "three") && rename("park-c", "park-a") == 0, "parked: another file renamed onto it");
    check(whole_is("park-a", "three"), "parked: the file renamed onto it is read");
    check(whole_is("park-a", "three") && rename("park-a", "park-b") == 0, "parked: renamed away");
    int gone = open("park-a", O_RDONLY);
    check(gone == -1 && errno == ENOENT, "parked: the old name is gone");
    if (gone >= 0)
        close(gone);
    check(whole_is("park-b", "three") && whole_is("park-b", "three"), "parked: the new name is read");
    check(whole_is("park-b", "three") && chmod("park-b", 0600) == 0, "parked: its mode changed");
    int r = open("park-b", O_RDONLY);
    check(r >= 0 && fstat(r, &st) == 0 && (st.st_mode & 0777) == 0600, "parked: the new mode is what fstat says");
    if (r >= 0)
        close(r);
    check(whole_is("park-b", "three") && unlink("park-b") == 0, "parked: removed");
    gone = open("park-b", O_RDONLY);
    check(gone == -1 && errno == ENOENT, "parked: a removed file is not taken back");
    if (gone >= 0)
        close(gone);

    /* Two open at once, a copy made with dup, a lock. */
    check(write_whole("park-d", "dd"), "parked: another file");
    usleep(1);
    int a = open("park-d", O_RDONLY), b = open("park-d", O_RDONLY);
    check(a >= 0 && b >= 0, "parked: opened twice");
    int copy = a >= 0 ? dup(a) : -1;
    if (a >= 0)
        close(a);
    check(__taaj_test_parked() == 0, "parked: not while a copy is open");
    if (copy >= 0)
        close(copy);
    if (b >= 0)
        close(b);
    check(__taaj_test_parked() == 2, "parked: both kept once all are closed");
    usleep(1);
    int l = open("park-d", O_RDONLY);
    check(l >= 0 && flock(l, LOCK_SH) == 0, "parked: a lock asked");
    if (l >= 0)
        close(l);
    check(__taaj_test_parked() == 0, "parked: a file a lock was asked on is closed");
    check(unlink("park-d") == 0, "parked: the files removed");

    /* Another program's changes, each made while this one goes on taking
     * the kept file back without a wait (a wait, or a request of its own,
     * would let it go): written in place, another file renamed onto it,
     * removed. The next open after each sees it - a file taken back after
     * the rename would read the old file's bytes, one after the removal
     * would open at all. */
    int go[2];
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    check(named > 0 && pipe(go) == 0 && write_whole("park-x", "before"), "parked: a file for another program to change");
    if (named <= 0)
        return;
    self[named] = '\0';
    char *argv[] = {self, "park-writer", "park-x", NULL};
    posix_spawn_file_actions_t actions;
    pid_t child = -1;
    int started = posix_spawn_file_actions_init(&actions) == 0 && posix_spawn_file_actions_adddup2(&actions, go[0], 0) == 0
                  && posix_spawn_file_actions_addclose(&actions, go[1]) == 0 && posix_spawn(&child, self, &actions, NULL, argv, environ) == 0;
    posix_spawn_file_actions_destroy(&actions);
    close(go[0]);
    check(started, "parked: the other program started");
    static const struct {
        char step;
        const char *want; /* NULL: the open fails, ENOENT */
        const char *what;
    } steps[] = {
        {'w', "changed", "parked: another program's write in place is read"},
        {'r', "renamed", "parked: the file another program renamed onto it is read"},
        {'u', NULL, "parked: another program's removal is seen"},
    };
    long taken = 0;
    for (size_t i = 0; started && i < sizeof steps / sizeof steps[0]; i++) {
        const char *before = i == 0 ? "before" : steps[i - 1].want;
        check(whole_is("park-x", before) && whole_is("park-x", before) && __taaj_test_parked() == 1, "parked: kept before another program's change");
        struct timespec from, now;
        clock_gettime(CLOCK_MONOTONIC, &from);
        check(write(go[1], &steps[i].step, 1) == 1, "parked: the other program told to change it");
        int seen = 0;
        for (;;) {
            int gone_now = 0;
            if (steps[i].want == NULL) {
                int fd = open("park-x", O_RDONLY);
                gone_now = fd == -1 && errno == ENOENT;
                if (fd >= 0)
                    close(fd);
            }
            if (steps[i].want != NULL ? whole_is("park-x", steps[i].want) : gone_now) {
                seen = 1;
                break;
            }
            taken++;
            clock_gettime(CLOCK_MONOTONIC, &now);
            if (now.tv_sec - from.tv_sec > 10)
                break;
        }
        check(seen, steps[i].what);
    }
    close(go[1]);
    int status = -1;
    check(started && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0, "parked: the other program made its changes");
    printf("clib: parked: taken back %ld times while another program changed its file\n", taken);
    unlink("park-x");
    unlink("park-x.new");
}

/* `clib park-writer PATH` (parked_files): for each step told on standard
 * input, PATH changed by this other program - 'w' written in place, 'r'
 * another file renamed onto it, 'u' removed - until the end of input. */
static int park_writer_child(const char *path)
{
    char step, other[PATH_MAX];
    snprintf(other, sizeof other, "%s.new", path);
    while (read(0, &step, 1) == 1) {
        int fd;
        switch (step) {
        case 'w':
            fd = open(path, O_WRONLY | O_TRUNC);
            if (fd < 0 || write(fd, "changed", 7) != 7 || close(fd) != 0)
                return 3;
            break;
        case 'r':
            if (!write_whole(other, "renamed") || rename(other, path) != 0)
                return 4;
            break;
        case 'u':
            if (unlink(path) != 0)
                return 5;
            break;
        default:
            return 2;
        }
    }
    return 0;
}

/* ---- what C++'s library needs ---- */

static int constructed;
__attribute__((constructor)) static void before_main(void)
{
    constructed = 1;
}

/* Run by exit, newest first: the second registered prints the start of
 * the line, the first its end. */
static void handler_first(void)
{
    printf("newest first\n");
}

static void handler_second(void)
{
    printf("library: atexit ran its handlers, ");
}

static void for_cxx(void)
{
    check(constructed == 1, "a constructor ran before main");
    check(atexit(handler_first) == 0 && atexit(handler_second) == 0, "atexit");

    int n = 0, got;
    char word[16];
    double weight = 0;
    unsigned hex = 0;
    got = sscanf("12 apples 3.5 ff", "%d %15s %lf %x", &n, word, &weight, &hex);
    check(got == 4 && n == 12 && strcmp(word, "apples") == 0 && weight == 3.5 && hex == 255, "sscanf");
    long double big = 0;
    char rest[8];
    /* 1e300 would not do: strtold goes through a double, which is
     * not the nearest long double to it - and TCC, parsing a 1e300L
     * here with the same strtold, would then write this file differently
     * on TheTaaJ than on the host. 2^-20 is exact in both. */
    got = sscanf("x=9.5367431640625e-7,abc", "x=%Lf,%[a-c]", &big, rest);
    check(got == 2 && big == 0x1p-20L && strcmp(rest, "abc") == 0, "sscanf: %Lf and %[");
    check(sscanf("", "%d", &n) == EOF && sscanf("z", "%d", &n) == 0, "sscanf: nothing, and no match");

    char *text = NULL;
    check(asprintf(&text, "%s %d %.2f", "pi", 3, 3.14159) == 9 && strcmp(text, "pi 3 3.14") == 0, "asprintf");
    free(text);

    struct tm t = {0};
    t.tm_year = 126; /* 2026 */
    t.tm_mon = 10;   /* November */
    t.tm_mday = 22;
    t.tm_hour = 17;
    t.tm_min = 5;
    time_t when = mktime(&t);
    check(when == 1795367100 && t.tm_wday == 0 && t.tm_yday == 325, "mktime");
    char date[64];
    check(strftime(date, sizeof date, "%A %d %B %Y, %H:%M, week %V, day %j", &t) > 0
              && strcmp(date, "Sunday 22 November 2026, 17:05, week 47, day 326") == 0,
          "strftime");
    /* %s, seconds since the epoch, both ways (netsurf-1): written from
     * the same local time mktime read, and read back to it. */
    check(strftime(date, sizeof date, "%s", &t) > 0 && strcmp(date, "1795367100") == 0, "strftime %s");
    struct tm back = {0};
    const char *after = strptime("1795367100 rest", "%s", &back);
    check(after && strcmp(after, " rest") == 0 && back.tm_year == 126 && back.tm_mon == 10 && back.tm_mday == 22
              && back.tm_hour == 17 && back.tm_min == 5 && back.tm_sec == 0 && back.tm_wday == 0,
          "strptime %s");
    check(!strptime("99999999999999999999", "%s", &back) && !strptime("x", "%s", &back), "strptime %s refuses");
    t.tm_mday = 32; /* 32 November is 2 December */
    mktime(&t);
    check(t.tm_mon == 11 && t.tm_mday == 2, "mktime puts days out of range right");

    check(sqrt(2.0) == 1.4142135623730951 && sqrt(-1.0) != sqrt(-1.0), "sqrt");
    check(floor(-2.5) == -3.0 && ceil(-2.5) == -2.0 && round(-2.5) == -3.0 && rint(2.5) == 2.0, "rounding");
    check(fmod(7.5, 2.0) == 1.5 && remainder(7.5, 2.0) == -0.5, "fmod and remainder");
    int exponent;
    check(frexp(48.0, &exponent) == 0.75 && exponent == 6, "frexp");
    check(isnan(nan("")) && isinf(HUGE_VAL) && fpclassify(1e-310) == FP_SUBNORMAL && signbit(-0.0), "classifying");

    void *aligned = aligned_alloc(256, 100);
    check(aligned != NULL && ((uintptr_t)aligned & 255) == 0, "aligned_alloc");
    free(aligned);

    /* "" is the environment's locale, C.UTF-8 when it names none (J87);
     * "C" back again; a language TheTaaJ does not have, refused. */
    check(strcmp(setlocale(LC_ALL, ""), "C.UTF-8") == 0 && MB_CUR_MAX == 4 && strcmp(setlocale(LC_ALL, "C"), "C") == 0 &&
              MB_CUR_MAX == 1 && setlocale(LC_ALL, "fr_FR") == NULL,
          "setlocale");
    check(strcmp(localeconv()->decimal_point, ".") == 0 && strcoll("a", "b") < 0, "localeconv and strcoll");
    /* Locale objects (entry 104): one for "C", "POSIX" and "", none
     * for another name; a thread's own locale and back. */
    locale_t c = newlocale(LC_ALL_MASK, "C", 0), user = newlocale(LC_NUMERIC_MASK, "", 0);
    check(c != 0 && user != 0 && newlocale(LC_ALL_MASK, "POSIX", c) != 0, "newlocale of C, POSIX and \"\"");
    errno = 0;
    check(newlocale(LC_ALL_MASK, "fr_FR", 0) == 0 && errno == ENOENT, "newlocale of a locale there is not: ENOENT");
    errno = 0;
    check(newlocale(1 << 20, "C", 0) == 0 && errno == EINVAL, "newlocale with a mask of no part: EINVAL");
    check(uselocale(0) == LC_GLOBAL_LOCALE && uselocale(c) == LC_GLOBAL_LOCALE && uselocale(0) == c
              && uselocale(LC_GLOBAL_LOCALE) == c && uselocale(0) == LC_GLOBAL_LOCALE,
          "uselocale: a thread's locale and back to the program's");
    freelocale(user);
    freelocale(c);
}

static int caught;
static void on_signal(int signal)
{
    caught = signal;
}

static int once_calls;
/* A second thread's work: its argument plus one. */
static void *plus_one(void *argument)
{
    return (void *)((long)argument + 1);
}

static void once_function(void)
{
    once_calls++;
}

/* Regular expressions (J86): what grep, sed and awk need. */
static void text(void)
{
    regex_t re;
    regmatch_t parts[3];
    check(regcomp(&re, "([a-z]+)-([0-9]+)", REG_EXTENDED) == 0 && re.re_nsub == 2, "regcomp, extended, two groups");
    check(regexec(&re, "id: abc-123.", 3, parts, 0) == 0 && parts[0].rm_so == 4 && parts[0].rm_eo == 11 &&
              parts[1].rm_so == 4 && parts[1].rm_eo == 7 && parts[2].rm_so == 8 && parts[2].rm_eo == 11,
          "regexec says where the match and each group are");
    check(regexec(&re, "no digits-here", 0, NULL, 0) == REG_NOMATCH, "regexec: no match");
    regfree(&re);
    check(regcomp(&re, "^a\\(b*\\)c$", 0) == 0 && regexec(&re, "abbbc", 2, parts, 0) == 0 && parts[1].rm_eo - parts[1].rm_so == 3,
          "regcomp, basic: \\( \\) and anchors");
    regfree(&re);
    check(regcomp(&re, "hello", REG_ICASE | REG_NOSUB) == 0 && regexec(&re, "Say HeLLo", 0, NULL, 0) == 0, "REG_ICASE");
    regfree(&re);
    char message[64];
    int bad = regcomp(&re, "a(b", REG_EXTENDED);
    check(bad == REG_EPAREN && regerror(bad, &re, message, sizeof message) > 1 && message[0] != 0,
          "regcomp refuses an open parenthesis, and regerror says why");

    /* iconv is not here: its tables are 200 KiB, which every boot
     * test's disk would have to hold. libc-test's functional/iconv_open
     * and regression/iconv-roundtrips check it, on both CPUs. */
}

/* ---- C11 threads, nftw, syslog, ioctl (J86) ---- */

static int c11_count;
static mtx_t c11_lock;

static int c11_add(void *times)
{
    for (int i = 0; i < *(int *)times; i++) {
        mtx_lock(&c11_lock);
        c11_count++;
        mtx_unlock(&c11_lock);
    }
    return 42;
}

/* Holds the lock until told to let go: the main thread's mtx_timedlock
 * must time out meanwhile. */
static mtx_t c11_held;
static cnd_t c11_told;
static int c11_go, c11_holding;

static int c11_hold(void *unused)
{
    (void)unused;
    mtx_lock(&c11_held);
    mtx_lock(&c11_lock);
    c11_holding = 1;
    cnd_broadcast(&c11_told);
    while (!c11_go)
        cnd_wait(&c11_told, &c11_lock);
    mtx_unlock(&c11_lock);
    mtx_unlock(&c11_held);
    return 0;
}

/* Holds timed_mutex for 30 ms, then lets it go: the main thread's
 * pthread_mutex_timedlock waits for it, and gets it (mesa-1). */
static pthread_mutex_t timed_mutex = PTHREAD_MUTEX_INITIALIZER;
static int timed_holding;

static void *timed_hold(void *unused)
{
    (void)unused;
    pthread_mutex_lock(&timed_mutex);
    __atomic_store_n(&timed_holding, 1, __ATOMIC_RELEASE);
    struct timespec nap = {0, 30 * 1000000};
    nanosleep(&nap, NULL);
    pthread_mutex_unlock(&timed_mutex);
    return NULL;
}

static int c11_once_runs;
static void c11_once(void)
{
    c11_once_runs++;
}

static int c11_freed;
static void c11_free(void *value)
{
    if (value != NULL)
        c11_freed++;
}

static int c11_tss_thread(void *key)
{
    return tss_set(*(tss_t *)key, &c11_freed) == thrd_success ? 0 : 1;
}

static int walk_files, walk_dirs, walk_depth_ok;
static int walk_one(const char *path, const struct stat *st, int type, struct FTW *ftw)
{
    (void)st;
    if (type == FTW_F)
        walk_files++;
    if (type == FTW_DP)
        walk_dirs++;
    /* Depth first: clibwalk itself, at level 0, comes last. */
    if (type == FTW_DP && ftw->level == 0 && strcmp(path + ftw->base, "clibwalk") == 0 && walk_files == 2)
        walk_depth_ok = 1;
    return 0;
}

static int ftw_entries;
static int ftw_one(const char *path, const struct stat *st, int type)
{
    (void)path, (void)st, (void)type;
    ftw_entries++;
    return 0;
}

static void more_headers(void)
{
    /* Threads: two adding 1000 each under one mutex, and what they
     * return coming back through thrd_join. */
    check(mtx_init(&c11_lock, mtx_plain) == thrd_success, "mtx_init");
    thrd_t a, b;
    int times = 1000, ra = 0, rb = 0;
    check(thrd_create(&a, c11_add, &times) == thrd_success && thrd_create(&b, c11_add, &times) == thrd_success &&
              thrd_join(a, &ra) == thrd_success && thrd_join(b, &rb) == thrd_success,
          "thrd_create and thrd_join");
    check(ra == 42 && rb == 42 && c11_count == 2000, "two C11 threads, one mutex: every addition, and their results");
    check(thrd_equal(thrd_current(), thrd_current()) && !thrd_equal(thrd_current(), a), "thrd_current and thrd_equal");

    /* A recursive mutex is taken twice; a plain one, held, is busy. */
    mtx_t again;
    check(mtx_init(&again, mtx_plain | mtx_recursive) == thrd_success && mtx_lock(&again) == thrd_success &&
              mtx_trylock(&again) == thrd_success && mtx_unlock(&again) == thrd_success && mtx_unlock(&again) == thrd_success,
          "a recursive mutex, taken twice");
    mtx_destroy(&again);

    /* mtx_timedlock times out while another thread holds the lock, and
     * cnd_timedwait times out with nobody to signal. */
    check(mtx_init(&c11_held, mtx_timed) == thrd_success && cnd_init(&c11_told) == thrd_success, "mtx_init timed, cnd_init");
    thrd_t holder;
    thrd_create(&holder, c11_hold, NULL);
    mtx_lock(&c11_lock);
    while (!c11_holding)
        cnd_wait(&c11_told, &c11_lock);
    mtx_unlock(&c11_lock);
    struct timespec start, deadline;
    timespec_get(&start, TIME_UTC);
    deadline = start;
    deadline.tv_nsec += 50 * 1000000;
    if (deadline.tv_nsec >= 1000000000) {
        deadline.tv_sec++;
        deadline.tv_nsec -= 1000000000;
    }
    int timed = mtx_timedlock(&c11_held, &deadline);
    struct timespec now;
    timespec_get(&now, TIME_UTC);
    long waited = (now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
    check(timed == thrd_timedout && waited >= 50, "mtx_timedlock times out while another thread holds it");
    mtx_lock(&c11_lock);
    c11_go = 1;
    cnd_broadcast(&c11_told);
    mtx_unlock(&c11_lock);
    thrd_join(holder, NULL);
    check(mtx_trylock(&c11_held) == thrd_success && mtx_unlock(&c11_held) == thrd_success, "the mutex is free once let go");
    timespec_get(&deadline, TIME_UTC);
    deadline.tv_nsec += 20 * 1000000;
    if (deadline.tv_nsec >= 1000000000) {
        deadline.tv_sec++;
        deadline.tv_nsec -= 1000000000;
    }
    mtx_lock(&c11_lock);
    check(cnd_timedwait(&c11_told, &c11_lock, &deadline) == thrd_timedout, "cnd_timedwait times out");
    mtx_unlock(&c11_lock);

    /* pthread_mutex_timedlock (mesa-1): a free mutex is taken at once,
     * whatever the deadline - even one that is not a time; its owner
     * gets EDEADLK; a bad deadline is EINVAL when there is waiting to
     * do; and a mutex let go before the deadline is taken, woken - not
     * at the deadline. */
    {
        struct timespec bad = {0, 2000000000L};
        check(pthread_mutex_timedlock(&timed_mutex, &bad) == 0, "pthread_mutex_timedlock takes a free mutex at once");
        check(pthread_mutex_timedlock(&timed_mutex, &bad) == EDEADLK, "and says EDEADLK to its owner");
        pthread_mutex_unlock(&timed_mutex);
        pthread_t holder_thread;
        check(pthread_create(&holder_thread, NULL, timed_hold, NULL) == 0, "a thread to hold the mutex");
        while (!__atomic_load_n(&timed_holding, __ATOMIC_ACQUIRE))
            sched_yield();
        check(pthread_mutex_timedlock(&timed_mutex, &bad) == EINVAL, "a deadline that is not a time, held: EINVAL");
        struct timespec begin, later;
        clock_gettime(CLOCK_REALTIME, &begin);
        later = begin;
        later.tv_sec += 5;
        int taken = pthread_mutex_timedlock(&timed_mutex, &later);
        struct timespec end;
        clock_gettime(CLOCK_REALTIME, &end);
        long took = (end.tv_sec - begin.tv_sec) * 1000 + (end.tv_nsec - begin.tv_nsec) / 1000000;
        check(taken == 0 && took < 4000, "pthread_mutex_timedlock gets a mutex let go before its deadline");
        pthread_mutex_unlock(&timed_mutex);
        pthread_join(holder_thread, NULL);
    }

    /* call_once runs once; a thread's tss value is given to its
     * destructor as the thread ends. */
    static once_flag flag = ONCE_FLAG_INIT;
    call_once(&flag, c11_once);
    call_once(&flag, c11_once);
    check(c11_once_runs == 1, "call_once");
    tss_t key;
    thrd_t keeper;
    int kept = 1;
    check(tss_create(&key, c11_free) == thrd_success && tss_set(key, &kept) == thrd_success && tss_get(key) == &kept,
          "tss_create, tss_set, tss_get");
    check(thrd_create(&keeper, c11_tss_thread, &key) == thrd_success && thrd_join(keeper, NULL) == thrd_success && c11_freed == 1,
          "a thread's tss value goes to its destructor as it ends");
    tss_delete(key);
    struct timespec nap = {0, 1000000};
    check(thrd_sleep(&nap, NULL) == 0, "thrd_sleep");

    /* nftw: clibwalk/one, clibwalk/deep/two - two files and two
     * directories, the directories after what is in them (FTW_DEPTH). */
    mkdir("clibwalk", 0755);
    mkdir("clibwalk/deep", 0755);
    FILE *one = fopen("clibwalk/one", "w"), *two = fopen("clibwalk/deep/two", "w");
    if (one)
        fclose(one);
    if (two)
        fclose(two);
    check(nftw("clibwalk", walk_one, 8, FTW_DEPTH | FTW_PHYS) == 0 && walk_files == 2 && walk_dirs == 2 && walk_depth_ok,
          "nftw: every file and directory, depth first");
    check(ftw("clibwalk", ftw_one, 8) == 0 && ftw_entries == 4, "ftw");
    unlink("clibwalk/deep/two");
    unlink("clibwalk/one");
    rmdir("clibwalk/deep");
    check(rmdir("clibwalk") == 0, "the walked tree is gone again");

    /* ioctl: FIONBIO on a file, as fcntl would; a terminal's question on
     * a pipe, which is not one; a descriptor not open. And fcntl's
     * F_GETFL of a pipe's ends. */
    int on = 1, off = 0;
    int file = open("clibioctl", O_CREAT | O_RDWR, 0644);
    check(file >= 0 && ioctl(file, FIONBIO, &on) == 0 && (fcntl(file, F_GETFL) & O_NONBLOCK) &&
              ioctl(file, FIONBIO, &off) == 0 && !(fcntl(file, F_GETFL) & O_NONBLOCK),
          "ioctl FIONBIO");
    close(file);
    unlink("clibioctl");
    int ends[2];
    struct winsize size;
    check(pipe(ends) == 0 && (fcntl(ends[0], F_GETFL) & O_ACCMODE) == O_RDONLY && (fcntl(ends[1], F_GETFL) & O_ACCMODE) == O_WRONLY,
          "fcntl F_GETFL of a pipe's two ends");
    errno = 0;
    check(ioctl(ends[0], TIOCGWINSZ, &size) == -1 && errno == ENOTTY, "ioctl TIOCGWINSZ of a pipe: ENOTTY");
    close(ends[0]);
    close(ends[1]);
    errno = 0;
    check(ioctl(99, FIONBIO, &on) == -1 && errno == EBADF, "ioctl of a descriptor not open: EBADF");

    /* syslog: a line in the system log - the boot test looks for it -
     * with the process's number, the level's word, and %m. */
    openlog("clib", LOG_PID, LOG_USER);
    errno = ENOENT;
    syslog(LOG_ERR, "syslog says: %m");
    check(errno == ENOENT, "syslog leaves errno as it was");
    int before = setlogmask(LOG_UPTO(LOG_WARNING));
    syslog(LOG_DEBUG, "syslog: this line is masked and must not be in the log");
    check(setlogmask(0) == LOG_UPTO(LOG_WARNING) && before == 0xff, "setlogmask");
    setlogmask(before);
    closelog();
}

/* complex.h, and long double's functions on both CPUs (J86). Volatile,
 * so the compiler cannot work the answers out itself. */
static int close_to(long double x, long double y, long double within)
{
    return fabsl(x - y) <= within;
}

static void complex_numbers(void)
{
#if CLIB_COMPLEX
    volatile double complex z = 3.0 + 4.0 * I, w = 1.0 - 2.0 * I;
    check(cabs(z) == 5.0 && creal(conj(z)) == 3.0 && cimag(conj(z)) == -4.0, "cabs, conj");
    double complex q = z / w; /* (3+4i)/(1-2i) = -1+2i */
    check(close_to(creal(q), -1.0, 1e-15) && close_to(cimag(q), 2.0, 1e-15), "double complex division");
    volatile double complex half_turn = I * 3.14159265358979323846;
    double complex e = cexp(half_turn);
    check(close_to(creal(e), -1.0, 1e-15) && close_to(cimag(e), 0.0, 1e-15), "cexp: e to the i pi is -1");
    volatile double complex minus_four = -4.0;
    double complex root = csqrt(minus_four);
    check(creal(root) == 0.0 && cimag(root) == 2.0, "csqrt of -4 is 2i");
    double complex back = cexp(clog(z));
    check(close_to(creal(back), 3.0, 1e-14) && close_to(cimag(back), 4.0, 1e-14), "clog undoes cexp");
    volatile float complex zf = 3.0f + 4.0f * I, wf = 1.0f - 2.0f * I;
    float complex qf = zf / wf;
    check(close_to(crealf(qf), -1.0f, 1e-6f) && close_to(cimagf(qf), 2.0f, 1e-6f), "float complex division");
    volatile long double complex zl = 3.0L + 4.0L * I, wl = 1.0L - 2.0L * I;
    long double complex ml = zl * wl, ql = zl / wl;
    check(creall(ml) == 11.0L && cimagl(ml) == -2.0L, "long double complex multiplication");
    check(close_to(creall(ql), -1.0L, 1e-18L) && close_to(cimagl(ql), 2.0L, 1e-18L), "long double complex division");
    volatile long double complex infinite = INFINITY + 1.0L * I, zero = 0.0L;
    long double complex big = infinite * wl, by_zero = wl / zero;
    check(isinf(creall(big)) || isinf(cimagl(big)), "infinity times a number is infinite (Annex G)");
    check(isinf(creall(by_zero)) || isinf(cimagl(by_zero)), "a number over zero is infinite (Annex G)");
    check(close_to(cabsl(zl), 5.0L, 1e-18L), "cabsl");

#else
    skip(11, "complex numbers", "this compiler has none");
#endif

    /* Long double's own functions: on AArch64 these did not link before
     * (the J86 journal entry). There logl, expl, powl and thirteen others
     * are FreeBSD's and Arm's 113-bit code since J106 (musl computed
     * them in double); atan2l, sqrtl and hypotl are musl's own. */
    /* The constants in hexadecimal - the x87's nearest to ln 2, e, pi and
     * the square root of 2 - and the tolerances powers of two: exact in
     * both long doubles. A decimal one is read by the compiler with its
     * own long double, and TCC's cross compiler on the host (80 bits)
     * would write other bytes than TCC on AArch64 (128): the TCC test
     * holds the two to the same bytes. */
    /* Against the x87's constants: they are right to 64 bits only. */
    const long double as_double = 0x1p-59L; /* 1.7e-18 */
    volatile long double two = 2.0L, one = 1.0L;
    check(logl(one) == 0.0L && close_to(logl(two), 0xb.17217f7d1cf79acp-4L, as_double), "logl");
    check(close_to(expl(one), 0xa.df85458a2bb4a9bp-2L, as_double), "expl");
    check(close_to(atan2l(one, one) * 4.0L, 0xc.90fdaa22168c235p-2L, 0x1p-59L), "atan2l");
    check(sqrtl(two * two) == 2.0L && hypotl(3.0L, 4.0L) == 5.0L, "sqrtl, hypotl");
    check(close_to(powl(two, 0.5L), 0xb.504f333f9de6484p-3L, as_double), "powl");
#if LDBL_MANT_DIG == 113
    /* To 113 bits (J106): what holds only if each is right to its last
     * bits - in double they were out by 2^-53 of the answer. No constant
     * past the x87's 64 bits: TCC's cross compiler on the host reads them
     * in 80 bits (above). */
    volatile long double three = 3.0L;
    const long double to113 = 0x1p-106L;
    check(close_to(expl(logl(three)), three, 3 * to113), "expl(logl(3)) to 113 bits");
    check(close_to(powl(two, 0.5L) * powl(two, 0.5L), two, 2 * to113), "powl to 113 bits");
    check(close_to(coshl(one) + sinhl(one), expl(one), 3 * to113), "coshl + sinhl = expl to 113 bits");
    check(close_to(log2l(expl(one)) * logl(two), one, to113), "log2l and logl to 113 bits");
    check(close_to(tgammal(three + one), 6.0L, 6 * to113) && close_to(expl(lgammal(three + one)), 6.0L, 6 * to113), "tgammal, lgammal to 113 bits");
    check(close_to(erfl(one / 1024) + erfcl(one / 1024), one, to113), "erfl + erfcl to 113 bits");
#else
    skip(6, "long double to 113 bits", "long double here is not 113 bits");
#endif
}

extern char **environ;

/* Whether this program may start programs: `with programs` gives it the
 * right, `with files` does not (the boot tests use the first, the TCC
 * test the second). Asked by starting one - sh, which does nothing. */
static int may_start_programs(void)
{
    char *arguments[] = {"sh", "-c", "true", NULL};
    pid_t child;
    if (posix_spawnp(&child, "sh", NULL, NULL, arguments, environ) != 0)
        return 0;
    int status;
    return waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

/* wordexp (J86): words as the shell expands them. */
static int fields_are(const wordexp_t *we, size_t first, const char *const *wanted, size_t count)
{
    if (we->we_wordc != count || we->we_wordv[first + count] != NULL)
        return 0;
    for (size_t n = 0; n < count; n++)
        if (we->we_wordv[first + n] == NULL || strcmp(we->we_wordv[first + n], wanted[n]) != 0)
            return 0;
    return 1;
}

static void words(void)
{
    setenv("CLIBWORD", "two words", 1);
    setenv("HOME", "/home/ada", 1);
    unsetenv("CLIBNOSUCH");
    wordexp_t we;
    static const char *const plain[] = {"a", "two", "words", "c  d", "/home/ada/x", "3"};
    check(wordexp("a $CLIBWORD 'c  d' ~/x $((1+2))", &we, 0) == 0 && fields_are(&we, 0, plain, 6),
          "wordexp: a variable split, quotes kept, ~, arithmetic");
    wordfree(&we);

    /* Two nulls first, then one call's fields and another's after. */
    we.we_offs = 2;
    static const char *const both[] = {"one", "two", "three"};
    check(wordexp("one", &we, WRDE_DOOFFS) == 0 && wordexp("two three", &we, WRDE_DOOFFS | WRDE_APPEND) == 0 &&
              we.we_wordv[0] == NULL && we.we_wordv[1] == NULL && fields_are(&we, 2, both, 3),
          "wordexp: WRDE_DOOFFS and WRDE_APPEND");
    static const char *const again[] = {"four"};
    check(wordexp("four", &we, WRDE_DOOFFS | WRDE_REUSE) == 0 && fields_are(&we, 2, again, 1), "wordexp: WRDE_REUSE");
    wordfree(&we);
    check(we.we_wordv == NULL && we.we_wordc == 0, "wordfree");

    check(wordexp("a|b", &we, 0) == WRDE_BADCHAR && wordexp("x; y", &we, 0) == WRDE_BADCHAR, "wordexp refuses | and ;");
    check(wordexp("${CLIBWORD} 'a|b'", &we, WRDE_NOCMD) == 0 && we.we_wordc == 3, "wordexp: ${NAME} and a quoted | are words");
    wordfree(&we);
    check(wordexp("$(echo x)", &we, WRDE_NOCMD) == WRDE_CMDSUB, "wordexp: WRDE_NOCMD refuses $( )");
    check(wordexp("$CLIBNOSUCH", &we, WRDE_UNDEF) == WRDE_BADVAL, "wordexp: WRDE_UNDEF refuses a variable not set");
    check(wordexp("'open", &we, 0) == WRDE_SYNTAX, "wordexp: a quote left open");

    /* Wildcards, against files made for it. */
    mkdir("clibglob", 0755);
    FILE *a = fopen("clibglob/a.c", "w"), *b = fopen("clibglob/b.c", "w"), *h = fopen("clibglob/c.h", "w");
    if (a)
        fclose(a);
    if (b)
        fclose(b);
    if (h)
        fclose(h);
    static const char *const sources[] = {"clibglob/a.c", "clibglob/b.c"};
    check(wordexp("clibglob/*.c", &we, 0) == 0 && fields_are(&we, 0, sources, 2), "wordexp: wildcards");
    wordfree(&we);
    unlink("clibglob/a.c");
    unlink("clibglob/b.c");
    unlink("clibglob/c.h");
    rmdir("clibglob");

    /* A command substitution: sh runs it, as for system() - if this
     * program may start one. */
    if (may_start_programs()) {
        static const char *const said[] = {"hi", "there"};
        check(wordexp("$(echo hi there)", &we, 0) == 0 && fields_are(&we, 0, said, 2), "wordexp: command substitution, by sh");
        wordfree(&we);
    } else {
        skip(1, "wordexp's command substitution", "this program may not start programs");
    }
}

/* Big reads (fread-big-1): a read of more than a message goes through
 * the open file's window, one READ_INTO_AT, where it was a READ of a
 * message at a time. The bytes are the file's wherever the read starts
 * and ends; small reads, pipes and devices read as before. */
#define BIG_FILE (300000 + 123)

static unsigned char big_byte(long at)
{
    return (unsigned char)(at * 7 + at / 4093);
}

static int big_matches(const unsigned char *got, long from, long count)
{
    for (long i = 0; i < count; i++)
        if (got[i] != big_byte(from + i))
            return 0;
    return 1;
}

static void big_reads(void)
{
    unsigned char *buffer = malloc(BIG_FILE + 2000);
    check(buffer != NULL, "memory for the big reads");
    if (buffer == NULL)
        return;
    for (long i = 0; i < BIG_FILE; i++)
        buffer[i] = big_byte(i);
    int fd = open("clibbig", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(fd >= 0 && write(fd, buffer, BIG_FILE) == BIG_FILE, "a file of 300 KB for the big reads");
    if (fd < 0) {
        free(buffer);
        return;
    }
    memset(buffer, 0, BIG_FILE + 2000);
    check(lseek(fd, 0, SEEK_SET) == 0 && read(fd, buffer, BIG_FILE + 1000) == BIG_FILE && big_matches(buffer, 0, BIG_FILE),
          "read of more than the file: all of it, in one call, byte for byte");
    check(lseek(fd, 0, SEEK_CUR) == BIG_FILE && read(fd, buffer, 100000) == 0, "and then the end: nothing");
    memset(buffer, 0, BIG_FILE);
    check(lseek(fd, 70001, SEEK_SET) == 70001 && read(fd, buffer, 100000) == 100000 && big_matches(buffer, 70001, 100000),
          "a big read after lseek: from there, inside the blocks");
    check(lseek(fd, BIG_FILE - 1000, SEEK_SET) == BIG_FILE - 1000 && read(fd, buffer, 65536) == 1000 && big_matches(buffer, BIG_FILE - 1000, 1000),
          "a big read across the end: what is left");
    memset(buffer, 0, BIG_FILE);
    check(pread(fd, buffer, 50000, 12345) == 50000 && big_matches(buffer, 12345, 50000) && lseek(fd, 0, SEEK_CUR) == BIG_FILE,
          "pread of 50 KB: the bytes from there, the offset not moved");
    check(read(fd, buffer, 100) == 0 && pread(fd, buffer, 100, 0) == 100 && big_matches(buffer, 0, 100), "a small read and pread: as before");
    close(fd);

    /* fread: a small one fills the stream's buffer; a big one after it
     * takes what the buffer holds, then reads straight into the
     * caller's memory. */
    FILE *stream = fopen("clibbig", "r");
    check(stream != NULL, "fopen for fread");
    if (stream != NULL) {
        memset(buffer, 0, BIG_FILE + 2000);
        size_t first = fread(buffer, 1, 10, stream);
        size_t rest = fread(buffer + 10, 1, BIG_FILE + 500, stream);
        check(first == 10 && rest == BIG_FILE - 10 && big_matches(buffer, 0, BIG_FILE), "fread of 10 bytes, then of more than the rest: every byte, in order");
        check(feof(stream) && !ferror(stream), "and the end said");
        fclose(stream);
    }
    unlink("clibbig");

    /* A short file read with a big count. */
    fd = open("clibshort", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(fd >= 0 && write(fd, "a hundred bytes? no: thirty-two.", 32) == 32 && lseek(fd, 0, SEEK_SET) == 0 && read(fd, buffer, 200000) == 32 &&
              memcmp(buffer, "a hundred bytes? no: thirty-two.", 32) == 0,
          "a short file read with a big count: what it holds");
    if (fd >= 0)
        close(fd);
    unlink("clibshort");

    /* A pipe and devices: no window - a pipe is not a file, /dev's are
     * served as files - and a big count reads what there is. */
    int ends[2];
    check(pipe(ends) == 0 && write(ends[1], "through the pipe", 16) == 16 && read(ends[0], buffer, 200000) == 16 && memcmp(buffer, "through the pipe", 16) == 0,
          "a big read of a pipe: what was written");
    close(ends[0]);
    close(ends[1]);
    fd = open("/dev/zero", O_RDONLY);
    memset(buffer, 0xaa, 100000);
    ssize_t zeros = fd >= 0 ? read(fd, buffer, 100000) : -1;
    int all_zero = zeros > 0;
    for (ssize_t i = 0; i < zeros; i++)
        all_zero &= buffer[i] == 0;
    check(all_zero, "a big read of /dev/zero: zeros");
    if (fd >= 0)
        close(fd);
    fd = open("/dev/urandom", O_RDONLY);
    check(fd >= 0 && read(fd, buffer, 100000) > 0, "a big read of /dev/urandom: some bytes");
    if (fd >= 0)
        close(fd);
    free(buffer);
}

/* Time zones (J103): TZ as POSIX writes it. */
/* What Rust's std (J15) asks of the C library, each checked here too:
 * readv and writev, posix_memalign, a condition's monotonic clock,
 * setgroups, sysconf's host name length, the socket options getsockopt
 * says and TCP_NODELAY, and posix_spawn's attributes. */
/* What CPython needs (K264): clock_getres, times, linkat following a
 * symbolic link (os.link's default), and names it counts on. */
static void for_python(void)
{
    struct timespec step = {7, 7};
    check(clock_getres(CLOCK_MONOTONIC, &step) == 0 && step.tv_sec == 0 && step.tv_nsec == 1, "clock_getres: a nanosecond");
    check(clock_getres(CLOCK_PROCESS_CPUTIME_ID, NULL) == 0, "clock_getres with no timespec");
    errno = 0;
    check(clock_getres(99, &step) == -1 && errno == EINVAL, "clock_getres of no clock: EINVAL");

    long tick = sysconf(_SC_CLK_TCK);
    struct tms before, after;
    clock_t start = times(&before);
    long long until = now_ns(CLOCK_MONOTONIC) + 100000000LL;
    while (now_ns(CLOCK_MONOTONIC) < until)
        ;
    clock_t end = times(&after);
    /* 100 ms busy: a tenth of a second's ticks - more if this thread
     * waited for a CPU after the loop (a busy machine). */
    check(tick > 0 && end - start >= tick / 10 - 1 && end - start <= tick / 5, "times: the ticks since it was last asked");
    check(after.tms_utime - before.tms_utime >= tick / 20 && after.tms_utime - before.tms_utime <= tick / 10 + 2,
          "times: the processor time used busy");
    /* tms_cutime is what the children waited for used (J122): this
     * program has waited for some by now, so only its sign is known. */
    check(after.tms_stime == 0 && after.tms_cutime >= 0 && after.tms_cstime == 0, "times: no system time kept, children's time not negative");
    check(times(NULL) >= end, "times(NULL)");

    check(strcmp(nl_langinfo(CRNCYSTR), "-") == 0 && strcmp(nl_langinfo(YESEXPR), "^[yY]") == 0 &&
              strcmp(nl_langinfo(NOEXPR), "^[nN]") == 0,
          "nl_langinfo: CRNCYSTR, YESEXPR, NOEXPR");
    check(RLIM_NLIMITS > RLIMIT_AS && RLIM_NLIMITS > RLIMIT_NOFILE, "RLIM_NLIMITS counts the limits");
    check(INADDR_BROADCAST == 0xffffffffU && MAXPATHLEN == PATH_MAX && MIN(3, 4) == 3 && howmany(10, 4) == 3,
          "INADDR_BROADCAST, sys/param.h");

    /* linkat: AT_SYMLINK_FOLLOW links the file a chain of links leads
     * to; with no flags, the link itself. */
    int file = open("clibpy", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(file >= 0 && write(file, "target", 6) == 6, "a file to link to");
    if (file >= 0)
        close(file);
    mkdir("clibpydir", 0755);
    check(symlink("../clibpy", "clibpydir/up") == 0 && symlink("clibpydir/up", "clibpylink") == 0, "two links, one through the other");
    struct stat found;
    check(linkat(AT_FDCWD, "clibpylink", AT_FDCWD, "clibpyhard", AT_SYMLINK_FOLLOW) == 0 && lstat("clibpyhard", &found) == 0 &&
              S_ISREG(found.st_mode) && found.st_size == 6,
          "linkat AT_SYMLINK_FOLLOW: through both links to the file");
    check(stat("clibpy", &found) == 0 && found.st_nlink == 2, "and the file has two names");
    check(linkat(AT_FDCWD, "clibpylink", AT_FDCWD, "clibpysame", 0) == 0 && lstat("clibpysame", &found) == 0 && S_ISLNK(found.st_mode),
          "linkat with no flags: the link itself");
    check(symlink("clibpynowhere", "clibpydangling") == 0, "a link to nothing");
    {
        char target[64];
        ssize_t n = readlink("clibpydangling", target, sizeof target);
        check(n == 13 && memcmp(target, "clibpynowhere", 13) == 0, "readlink of a link to nothing: what it names");
        errno = 0;
        check(readlink("clibpy", target, sizeof target) == -1 && errno == EINVAL, "readlink of a file: EINVAL");
        errno = 0;
        check(readlink("clibpynothere", target, sizeof target) == -1 && errno == ENOENT,
              "readlink of nothing: ENOENT (k264-1: it said EINVAL)");
    }
    errno = 0;
    check(linkat(AT_FDCWD, "clibpydangling", AT_FDCWD, "clibpyx", AT_SYMLINK_FOLLOW) == -1 && errno == ENOENT,
          "linkat AT_SYMLINK_FOLLOW of a link to nothing: ENOENT");
    check(symlink("clibpyloop2", "clibpyloop1") == 0 && symlink("clibpyloop1", "clibpyloop2") == 0, "two links to each other");
    errno = 0;
    check(linkat(AT_FDCWD, "clibpyloop1", AT_FDCWD, "clibpyx", AT_SYMLINK_FOLLOW) == -1 && errno == ELOOP,
          "linkat AT_SYMLINK_FOLLOW round a loop: ELOOP");
    errno = 0;
    check(linkat(AT_FDCWD, "clibpy", AT_FDCWD, "clibpyx", 0x8000) == -1 && errno == EINVAL, "linkat with an unknown flag: EINVAL");
    unlink("clibpyloop1");
    unlink("clibpyloop2");
    unlink("clibpydangling");
    unlink("clibpysame");
    unlink("clibpyhard");
    unlink("clibpylink");
    unlink("clibpydir/up");
    rmdir("clibpydir");
    check(unlink("clibpy") == 0 && access("clibpy", F_OK) == -1, "the files for linkat are gone again");

    /* posix_spawn_file_actions_addclosefrom_np (subprocess's close_fds):
     * a child shell writes to descriptor 9, which it has without the
     * action and has not with it. */
    if (!may_start_programs())
        return;
    int nine = open("clibpyfd", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(nine >= 0 && dup2(nine, 9) == 9, "a file as descriptor 9");
    if (nine >= 0 && nine != 9)
        close(nine);
    char *arguments[] = {"sh", "-c", "echo given >&9", NULL};
    for (int closing = 0; closing <= 1; closing++) {
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        check(!closing || posix_spawn_file_actions_addclosefrom_np(&actions, 3) == 0, "posix_spawn_file_actions_addclosefrom_np");
        pid_t child;
        int status = -1;
        check(posix_spawnp(&child, "sh", &actions, NULL, arguments, environ) == 0 && waitpid(child, &status, 0) == child,
              "a shell started to write to descriptor 9");
        posix_spawn_file_actions_destroy(&actions);
        check(closing ? WIFEXITED(status) && WEXITSTATUS(status) != 0 : WIFEXITED(status) && WEXITSTATUS(status) == 0,
              closing ? "with descriptors from 3 closed it has no 9" : "without, it has 9");
    }
    close(9);
    char given[16] = {0};
    int back = open("clibpyfd", O_RDONLY);
    check(back >= 0 && read(back, given, sizeof given - 1) == 6 && strcmp(given, "given\n") == 0, "only the first shell wrote");
    if (back >= 0)
        close(back);
    unlink("clibpyfd");
}

/* spawn-stdin-1: a new program's standard descriptors given files, as
 * Python's subprocess gives them (stdin=DEVNULL, stdin= a file, stdout=
 * a file, the standard descriptors remapped - k264-1's journal found
 * each failing with EIO). The child is this program again, as
 * `clib stdio-child`: it reads its standard input to the end, writes
 * "in[N]:" and what it read to standard output and "e" to standard
 * error (stdio_child below). */
static int stdio_child(void)
{
    char got[256];
    size_t length = 0;
    for (;;) {
        ssize_t n = read(0, got + length, sizeof got - length);
        if (n <= 0)
            break;
        length += (size_t)n;
        if (length == sizeof got)
            break;
    }
    char line[300];
    int head = snprintf(line, sizeof line, "in[%zu]:", length);
    memcpy(line + head, got, length);
    /* "e" whatever became of the line: a start with standard output
     * the wrong way round (spawn_standard_files' 7) says it so. */
    int wrote = write(1, line, (size_t)head + length) == (ssize_t)((size_t)head + length);
    return write(2, "e", 1) != 1 ? 3 : wrote ? 0 : 2;
}

/* Starts `clib stdio-child` with `actions`: posix_spawn's answer, and
 * the child's exit status in *status (-1 if it did not start). Its
 * standard output, if `output` is a pipe's write end given in the
 * actions, is read from `reading` into `got` (at most `room` - 1 bytes,
 * ended by a 0) after this program's copy of the write end is closed. */
static int spawn_stdio_child(const char *self, posix_spawn_file_actions_t *actions, int *status, int output, int reading,
                             char *got, size_t room)
{
    char *argv[] = {(char *)self, "stdio-child", NULL};
    pid_t child = -1;
    *status = -1;
    int error = posix_spawn(&child, self, actions, NULL, argv, environ);
    if (output >= 0)
        close(output);
    if (reading >= 0) {
        size_t length = 0;
        ssize_t n;
        while (error == 0 && length + 1 < room && (n = read(reading, got + length, room - 1 - length)) > 0)
            length += (size_t)n;
        got[length] = '\0';
        close(reading);
    }
    if (error == 0 && waitpid(child, status, 0) != child)
        *status = -1;
    if (error != 0)
        printf("clib: posix_spawn of stdio-child: error %d (%s)\n", error, strerror(error));
    return error;
}

/* The whole of a small file, ended by a 0; "" if it cannot be read. */
static void file_text(const char *path, char *text, size_t room)
{
    text[0] = '\0';
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return;
    ssize_t n = read(fd, text, room - 1);
    text[n > 0 ? n : 0] = '\0';
    close(fd);
}

/* posix_spawn_file_actions_init, and the child's standard error
 * /dev/null (`quiet`) unless an action after says otherwise: its "e"
 * not on the screen, among the boot's lines. */
static void quiet_actions(posix_spawn_file_actions_t *actions, int quiet)
{
    posix_spawn_file_actions_init(actions);
    if (quiet >= 0)
        posix_spawn_file_actions_adddup2(actions, quiet, 2);
}

static void spawn_standard_files(void)
{
    enum { CHECKS = 29 };
    if (!may_start_programs()) {
        skip(CHECKS, "standard descriptors given files", "this program may not start programs");
        return;
    }
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0) {
        skip(CHECKS, "standard descriptors given files", "no /proc/self/exe");
        return;
    }
    self[named] = '\0';
    int input = open("/tmp/clib-stdin", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(input >= 0 && write(input, "from a file\n", 12) == 12 && close(input) == 0, "a file to be standard input");
    char got[300];
    int status, error, out[2];
    int quiet = open("/dev/null", O_WRONLY);
    posix_spawn_file_actions_t actions;

    /* 1. A file opened here, dup2'd onto 0 (subprocess's stdin= a file);
     * standard output a pipe. The file in /tmp opened to read, the same
     * opened to read and write (tempfile.TemporaryFile's "w+b", which
     * test_subprocess gives as stdin=), then one on the disk (the
     * current directory, as for_python's). */
    input = open("clibstdin", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(input >= 0 && write(input, "from a file\n", 12) == 12 && close(input) == 0, "a file on the disk to be standard input");
    const struct {
        const char *path;
        int flags;
        const char *what;
    } files[] = {
        {"/tmp/clib-stdin", O_RDONLY, "a file of /tmp opened O_RDONLY"},
        {"/tmp/clib-stdin", O_RDWR, "a file of /tmp opened O_RDWR"},
        {"clibstdin", O_RDONLY, "a file on the disk opened O_RDONLY"},
        {"clibstdin", O_RDWR, "a file on the disk opened O_RDWR"},
    };
    char what[160];
    for (size_t n = 0; n < sizeof files / sizeof files[0]; n++) {
        input = open(files[n].path, files[n].flags | O_CLOEXEC);
        check(input >= 0 && pipe(out) == 0, "a file to read and a pipe for the child's output");
        quiet_actions(&actions, quiet);
        posix_spawn_file_actions_adddup2(&actions, input, 0);
        posix_spawn_file_actions_adddup2(&actions, out[1], 1);
        error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
        posix_spawn_file_actions_destroy(&actions);
        close(input);
        snprintf(what, sizeof what, "%s, dup2'd onto standard input: posix_spawn says 0 and the child reads it", files[n].what);
        check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[12]:from a file\n") == 0, what);
    }
    unlink("clibstdin");

    /* 2. The same file, read part way here first: the child reads on
     * from where the descriptor had got to, as Unix's shared offset. */
    input = open("/tmp/clib-stdin", O_RDWR);
    char five[5];
    check(input >= 0 && read(input, five, 5) == 5 && pipe(out) == 0, "the file read 5 bytes in");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_adddup2(&actions, input, 0);
    posix_spawn_file_actions_adddup2(&actions, out[1], 1);
    error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    close(input);
    check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[7]:a file\n") == 0,
          "a file read part way: the child reads the rest");

    /* 3. /dev/null dup2'd onto 0: opened O_RDONLY, and O_RDWR as
     * subprocess's stdin=DEVNULL opens it. The child reads nothing. */
    for (int writes = 0; writes <= 1; writes++) {
        input = open("/dev/null", writes ? O_RDWR : O_RDONLY);
        check(input >= 0 && pipe(out) == 0, "/dev/null opened");
        quiet_actions(&actions, quiet);
        posix_spawn_file_actions_adddup2(&actions, input, 0);
        posix_spawn_file_actions_adddup2(&actions, out[1], 1);
        error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
        posix_spawn_file_actions_destroy(&actions);
        close(input);
        check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[0]:") == 0,
              writes ? "/dev/null opened O_RDWR, dup2'd onto standard input: the child reads end of file"
                     : "/dev/null opened O_RDONLY, dup2'd onto standard input: the child reads end of file");
    }

    /* 4. /dev/null by posix_spawn_file_actions_addopen onto 0. */
    check(pipe(out) == 0, "a pipe for the child's output");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDWR, 0);
    posix_spawn_file_actions_adddup2(&actions, out[1], 1);
    error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[0]:") == 0,
          "/dev/null opened onto standard input by an action: end of file");

    /* 5. Standard output and error to files (stdout= and stderr= a
     * file; two files, as two streams to one file need not keep the
     * order the child wrote in), standard input a file. */
    input = open("/tmp/clib-stdin", O_RDONLY);
    int output = open("/tmp/clib-stdout", O_RDWR | O_CREAT | O_TRUNC, 0644);
    int errors = open("/tmp/clib-stderr", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    check(input >= 0 && output >= 0 && errors >= 0, "a file to read and two to write");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_adddup2(&actions, input, 0);
    posix_spawn_file_actions_adddup2(&actions, output, 1);
    posix_spawn_file_actions_adddup2(&actions, errors, 2);
    error = spawn_stdio_child(self, &actions, &status, -1, -1, got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    close(input);
    close(output);
    close(errors);
    file_text("/tmp/clib-stdout", got, sizeof got);
    check(error == 0, "posix_spawn with files as standard input, output and error: 0");
    check(WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[12]:from a file\n") == 0,
          "the child wrote its standard output to a file");
    file_text("/tmp/clib-stderr", got, sizeof got);
    check(strcmp(got, "e") == 0, "and its standard error to another");

    /* 6. Standard input and output swapped by the actions (subprocess's
     * remapped descriptors, test_swap_fds: files opened to read and
     * write): the file to read dup2'd onto 1, the file to write onto 0,
     * then 0 and 1 swapped through 9. */
    input = open("/tmp/clib-stdin", O_RDWR);
    output = open("/tmp/clib-stdout", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(input >= 0 && output >= 0 && pipe(out) == 0, "the files again, and a pipe for standard error");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_adddup2(&actions, input, 1);
    posix_spawn_file_actions_adddup2(&actions, output, 0);
    posix_spawn_file_actions_adddup2(&actions, 0, 9);
    posix_spawn_file_actions_adddup2(&actions, 1, 0);
    posix_spawn_file_actions_adddup2(&actions, 9, 1);
    posix_spawn_file_actions_addclose(&actions, 9);
    posix_spawn_file_actions_adddup2(&actions, out[1], 2);
    error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    close(input);
    close(output);
    check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "e") == 0,
          "standard input and output swapped: started, its standard error the pipe");
    file_text("/tmp/clib-stdout", got, sizeof got);
    check(strcmp(got, "in[12]:from a file\n") == 0, "standard input and output swapped: read the one, wrote the other");

    /* 7. Descriptors the wrong way round - a pipe's write end as
     * standard input, a file opened only to read as standard output:
     * Unix starts the child, whose read or write there fails. Here it
     * starts too, without them (it reads end of file), where the
     * request init could not carry out said EIO. */
    int in[2];
    input = open("/tmp/clib-stdin", O_RDONLY);
    check(input >= 0 && pipe(in) == 0 && pipe(out) == 0, "a pipe and a file opened to read");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_adddup2(&actions, in[1], 0);
    posix_spawn_file_actions_adddup2(&actions, input, 1);
    posix_spawn_file_actions_adddup2(&actions, out[1], 2);
    error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    close(input);
    close(in[0]);
    close(in[1]);
    check(error == 0 && WIFEXITED(status) && strcmp(got, "e") == 0,
          "a write end as standard input, a read-only file as standard output: started");

    /* 8. Unchanged: a pipe as standard input (as before). */
    check(pipe(in) == 0 && write(in[1], "piped", 5) == 5 && close(in[1]) == 0 && pipe(out) == 0, "a pipe to read");
    quiet_actions(&actions, quiet);
    posix_spawn_file_actions_adddup2(&actions, in[0], 0);
    posix_spawn_file_actions_adddup2(&actions, out[1], 1);
    error = spawn_stdio_child(self, &actions, &status, out[1], out[0], got, sizeof got);
    posix_spawn_file_actions_destroy(&actions);
    close(in[0]);
    check(error == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0 && strcmp(got, "in[5]:piped") == 0,
          "a pipe as standard input, as before");
    unlink("/tmp/clib-stdin");
    unlink("/tmp/clib-stdout");
    unlink("/tmp/clib-stderr");
    if (quiet >= 0)
        close(quiet);
}

static void for_rust_std(void)
{
    /* writev three buffers, readv them back into two. */
    int fd = open("/tmp/clib-iov", O_RDWR | O_CREAT | O_TRUNC, 0644);
    check(fd >= 0, "a file for readv and writev");
    if (fd >= 0) {
        struct iovec out[3] = {{"abc", 3}, {"", 0}, {"defgh", 5}};
        check(writev(fd, out, 3) == 8, "writev writes each buffer in turn");
        char one[5] = {0}, two[8] = {0};
        struct iovec in[2] = {{one, 4}, {two, 8}};
        check(lseek(fd, 0, SEEK_SET) == 0 && readv(fd, in, 2) == 8, "readv reads them back, a short read ending it");
        check(memcmp(one, "abcd", 4) == 0 && memcmp(two, "efgh", 4) == 0, "readv fills each buffer in turn");
        errno = 0;
        check(writev(fd, out, 0) == -1 && errno == EINVAL, "writev of no buffers: EINVAL");
        close(fd);
        unlink("/tmp/clib-iov");
    }

    /* posix_memalign: aligned, errno untouched; a bad alignment refused. */
    void *block = NULL;
    errno = 12345;
    check(posix_memalign(&block, 4096, 100) == 0 && ((uintptr_t)block & 4095) == 0 && errno == 12345,
          "posix_memalign: a page-aligned block, errno left alone");
    free(block);
    block = (void *)1;
    check(posix_memalign(&block, 12, 100) == EINVAL && block == (void *)1, "posix_memalign refuses an alignment not a power of two");

    /* A condition whose deadlines are on the monotonic clock. */
    pthread_condattr_t attr;
    clockid_t clock = -1;
    check(pthread_condattr_init(&attr) == 0 && pthread_condattr_setclock(&attr, CLOCK_MONOTONIC) == 0 &&
              pthread_condattr_getclock(&attr, &clock) == 0 && clock == CLOCK_MONOTONIC,
          "pthread_condattr_setclock CLOCK_MONOTONIC");
    check(pthread_condattr_setclock(&attr, CLOCK_PROCESS_CPUTIME_ID) == EINVAL, "and refuses another clock");
    pthread_cond_t cond;
    pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
    struct timespec now, after;
    check(pthread_cond_init(&cond, &attr) == 0, "a condition on the monotonic clock");
    clock_gettime(CLOCK_MONOTONIC, &now);
    struct timespec deadline = now;
    deadline.tv_nsec += 30000000;
    if (deadline.tv_nsec >= 1000000000) {
        deadline.tv_sec++;
        deadline.tv_nsec -= 1000000000;
    }
    pthread_mutex_lock(&mutex);
    int waited = pthread_cond_timedwait(&cond, &mutex, &deadline);
    pthread_mutex_unlock(&mutex);
    clock_gettime(CLOCK_MONOTONIC, &after);
    long long took = (after.tv_sec - now.tv_sec) * 1000000000LL + (after.tv_nsec - now.tv_nsec);
    check(waited == ETIMEDOUT && took >= 30000000LL && took < 5000000000LL, "its timed wait ends at a monotonic deadline");
    pthread_cond_destroy(&cond);
    pthread_condattr_destroy(&attr);

    /* No groups, and the host name's length. */
    gid_t group = 1;
    check(setgroups(0, NULL) == 0, "setgroups: none, which is what there is");
    errno = 0;
    check(setgroups(1, &group) == -1 && errno == EPERM, "setgroups: any group refused (EPERM)");
    check(sysconf(_SC_HOST_NAME_MAX) == 64, "sysconf _SC_HOST_NAME_MAX");
    check(sysconf(_SC_TTY_NAME_MAX) == TTY_NAME_MAX && TTY_NAME_MAX > (long)sizeof "/dev/tty",
          "sysconf _SC_TTY_NAME_MAX: room for ttyname_r's name");
    check(sysconf(_SC_IOV_MAX) == IOV_MAX, "sysconf _SC_IOV_MAX: sys/uio.h's IOV_MAX");

    /* Socket options: what getsockopt says, and TCP_NODELAY - if this
     * program may make sockets at all. */
    int udp = socket(AF_INET, SOCK_DGRAM, 0);
    if (udp >= 0) {
        int value = -1;
        socklen_t length = sizeof value;
        check(getsockopt(udp, SOL_SOCKET, SO_TYPE, &value, &length) == 0 && value == SOCK_DGRAM && length == sizeof value,
              "getsockopt SO_TYPE: a datagram socket");
        value = -1;
        check(getsockopt(udp, SOL_SOCKET, SO_ERROR, &value, &length) == 0 && value == 0, "getsockopt SO_ERROR: none");
        value = -1;
        check(getsockopt(udp, SOL_SOCKET, SO_ACCEPTCONN, &value, &length) == 0 && value == 0,
              "getsockopt SO_ACCEPTCONN: a datagram socket never listens");
        errno = 0;
        check(setsockopt(udp, SOL_SOCKET, SO_ACCEPTCONN, &value, sizeof value) == -1 && errno == ENOPROTOOPT,
              "setsockopt SO_ACCEPTCONN: it is only read (ENOPROTOOPT)");
        errno = 0;
        check(getsockopt(udp, SOL_SOCKET, SO_RCVTIMEO, &value, &length) == -1 && errno == ENOPROTOOPT,
              "getsockopt of an option not here: ENOPROTOOPT");
        close(udp);
    }
    int tcp = socket(AF_INET, SOCK_STREAM, 0);
    if (tcp >= 0) {
        int on = 1, off = 0, value = -1;
        socklen_t length = sizeof value;
        check(setsockopt(tcp, IPPROTO_TCP, TCP_NODELAY, &on, sizeof on) == 0, "setsockopt TCP_NODELAY on");
        errno = 0;
        check(setsockopt(tcp, IPPROTO_TCP, TCP_NODELAY, &off, sizeof off) == -1 && errno == ENOPROTOOPT,
              "and off refused: nothing is delayed here");
        check(getsockopt(tcp, IPPROTO_TCP, TCP_NODELAY, &value, &length) == 0 && value == 1, "getsockopt TCP_NODELAY: on");
        close(tcp);
    }

    /* posix_spawn's attributes: what a new program is anyway is taken. */
    posix_spawnattr_t spawn;
    short flags = 0;
    sigset_t set;
    sigemptyset(&set);
    check(posix_spawnattr_init(&spawn) == 0 && posix_spawnattr_setsigmask(&spawn, &set) == 0 &&
              posix_spawnattr_setsigdefault(&spawn, &set) == 0 &&
              posix_spawnattr_setflags(&spawn, POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSID) == 0 &&
              posix_spawnattr_getflags(&spawn, &flags) == 0 &&
              flags == (POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSID),
          "posix_spawnattr: flags, a mask and a default set kept");
    check(posix_spawnattr_setflags(&spawn, 0x4000) == EINVAL, "posix_spawnattr_setflags refuses a flag it does not know");
    pid_t group_got = -1;
    check(posix_spawnattr_setpgroup(&spawn, 0) == 0 && posix_spawnattr_getpgroup(&spawn, &group_got) == 0 && group_got == 0,
          "posix_spawnattr_setpgroup");
    posix_spawnattr_destroy(&spawn);

    /* The scheduling attributes (spawn-sched-1). */
    posix_spawnattr_t sched;
    int policy_got = -1;
    struct sched_param param = {50}, param_got = {-1};
    check(posix_spawnattr_init(&sched) == 0 && posix_spawnattr_getschedpolicy(&sched, &policy_got) == 0 &&
              policy_got == SCHED_OTHER && posix_spawnattr_getschedparam(&sched, &param_got) == 0 &&
              param_got.sched_priority == 0,
          "posix_spawnattr: SCHED_OTHER, 0 at first");
    check(posix_spawnattr_setschedpolicy(&sched, SCHED_RR) == 0 && posix_spawnattr_setschedparam(&sched, &param) == 0 &&
              posix_spawnattr_getschedpolicy(&sched, &policy_got) == 0 && policy_got == SCHED_RR &&
              posix_spawnattr_getschedparam(&sched, &param_got) == 0 && param_got.sched_priority == 50,
          "posix_spawnattr: SCHED_RR and 50 kept");
    check(posix_spawnattr_setschedpolicy(&sched, 9) == EINVAL && posix_spawnattr_getschedpolicy(&sched, &policy_got) == 0 &&
              policy_got == SCHED_RR,
          "posix_spawnattr_setschedpolicy refuses policy 9, keeping SCHED_RR");
    /* spawn-sched-2: nowhere to write is EINVAL, as getschedparam's. */
    check(posix_spawnattr_getschedpolicy(&sched, NULL) == EINVAL && posix_spawnattr_getschedparam(&sched, NULL) == EINVAL,
          "posix_spawnattr_getschedpolicy and -getschedparam: NULL is EINVAL");
    check(posix_spawnattr_setflags(&sched, POSIX_SPAWN_SETSCHEDULER | POSIX_SPAWN_SETSCHEDPARAM) == 0,
          "posix_spawnattr_setflags takes the scheduling flags");
    if (may_start_programs()) {
        char *arguments[] = {"sh", "-c", "true", NULL};
        pid_t child = -1;
        int status = -1;
        /* Real time is above an ordinary program's ceiling: refused
         * before anything starts. */
        check(posix_spawnp(&child, "sh", NULL, &sched, arguments, environ) == EPERM, "posix_spawn with SCHED_RR 50: EPERM");
        param.sched_priority = 5;
        check(posix_spawnattr_setschedpolicy(&sched, SCHED_OTHER) == 0 && posix_spawnattr_setschedparam(&sched, &param) == 0 &&
                  posix_spawnp(&child, "sh", NULL, &sched, arguments, environ) == EINVAL,
              "posix_spawn with SCHED_OTHER 5: EINVAL");
        /* SETSCHEDPARAM alone: this program's policy, SCHED_OTHER, which takes 0 only. */
        param.sched_priority = 50;
        check(posix_spawnattr_setflags(&sched, POSIX_SPAWN_SETSCHEDPARAM) == 0 && posix_spawnattr_setschedparam(&sched, &param) == 0 &&
                  posix_spawnp(&child, "sh", NULL, &sched, arguments, environ) == EINVAL,
              "posix_spawn with SETSCHEDPARAM 50 from a SCHED_OTHER program: EINVAL");
        /* spawn-sched-2: SETSCHEDPARAM 0 alone from a niced SCHED_OTHER
         * program - the child keeps the nice, as on Linux (glibc's child
         * calls sched_setparam, which leaves a SCHED_OTHER nice as it is).
         * Here that is the stopped start: given 5 before its first
         * instruction. The child's priority is read on its handle before
         * it is waited for (an ended process keeps it). */
        param.sched_priority = 0;
        child = -1;
        errno = 0;
        check(nice(5) == 5 && posix_spawnattr_setschedparam(&sched, &param) == 0 &&
                  posix_spawnp(&child, "sh", NULL, &sched, arguments, environ) == 0 && getpriority(PRIO_PROCESS, child) == 5 &&
                  errno == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "posix_spawn with SETSCHEDPARAM 0 from a program at nice 5: the child at 5, and it ran");
        check(setpriority(PRIO_PROCESS, 0, 0) == 0 && getpriority(PRIO_PROCESS, 0) == 0, "posix_spawn checks: back to nice 0");
        param.sched_priority = 0;
        check(posix_spawnattr_setflags(&sched, POSIX_SPAWN_SETSCHEDULER) == 0 && posix_spawnattr_setschedparam(&sched, &param) == 0 &&
                  posix_spawnp(&child, "sh", NULL, &sched, arguments, environ) == 0 && waitpid(child, &status, 0) == child &&
                  WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "posix_spawn with SCHED_OTHER 0: started, and it ran");
    }
    posix_spawnattr_destroy(&sched);
}

static void zones(void)
{
    char text[64];
    time_t zero = 0;
    struct tm t;
    setenv("TZ", "IST-5:30", 1);
    tzset();
    check(localtime_r(&zero, &t) && t.tm_hour == 5 && t.tm_min == 30 && t.tm_isdst == 0 && timezone == -19800 && daylight == 0 &&
              strcmp(tzname[0], "IST") == 0,
          "TZ=IST-5:30: localtime, timezone, tzname");
    check(strftime(text, sizeof text, "%H:%M %z %Z", &t) && strcmp(text, "05:30 +0530 IST") == 0, "strftime %z %Z");
    setenv("TZ", "EST5EDT,M3.2.0,M11.1.0", 1);
    tzset();
    time_t july = 1720000000; /* 2024-07-03 09:46:40 UTC */
    check(localtime_r(&july, &t) && t.tm_hour == 5 && t.tm_isdst == 1 && daylight == 1 && strcmp(tzname[1], "EDT") == 0,
          "TZ with daylight time: summer");
    struct tm spring = {0, 30, 2, 10, 2, 124, 0, 0, -1}; /* 2024-03-10 02:30: never happens */
    check(mktime(&spring) == 1710055800 && spring.tm_hour == 3 && spring.tm_isdst == 1, "mktime of the hour that never happens");
    struct tm back = {0, 30, 1, 3, 10, 124, 0, 0, 0}; /* 2024-11-03 01:30 EST: the second time */
    check(mktime(&back) == 1730615400 && back.tm_isdst == 0, "mktime of the hour that happens twice, standard time's");
    /* A zone file (/share/zoneinfo, tools/put-zoneinfo.sh), if the disk
     * has them: India's history, and New York's. */
    if (access("/share/zoneinfo/Asia/Kolkata", R_OK) == 0) {
        setenv("TZ", "Asia/Kolkata", 1);
        tzset();
        time_t war = -800000000; /* 1944-08-25: India's summer time then */
        check(localtime_r(&zero, &t) && t.tm_hour == 5 && t.tm_min == 30 && localtime_r(&war, &t) && t.tm_isdst == 1 &&
                  daylight == 1 && strcmp(tzname[0], "IST") == 0,
              "TZ=Asia/Kolkata: a zone file, with its history");
        setenv("TZ", ":America/New_York", 1);
        tzset();
        check(localtime_r(&july, &t) && t.tm_hour == 5 && t.tm_isdst == 1 && strftime(text, sizeof text, "%Z %z", &t) &&
                  strcmp(text, "EDT -0400") == 0,
              "TZ=:America/New_York: a zone file, and its footer's rules");
        setenv("TZ", "No/Such_Zone", 1);
        check(localtime_r(&zero, &t) && t.tm_hour == 0, "a zone there is no file for: UTC");
    } else {
        skip(3, "zone files", "no /share/zoneinfo on this disk");
    }
    unsetenv("TZ");
    tzset();
    check(localtime_r(&zero, &t) && t.tm_hour == 0 && strcmp(tzname[0], "UTC") == 0, "no TZ: UTC");
}

static void for_llvm(void)
{
    /* What a file and a directory are. */
    struct stat a, b, d;
    check(stat("welcome", &a) == 0 && S_ISREG(a.st_mode) && a.st_size == 20, "stat of a file");
    check(stat("/welcome", &b) == 0 && a.st_ino == b.st_ino && a.st_ino != 0, "two paths to one file: one number");
    check(stat("docs", &d) == 0 && S_ISDIR(d.st_mode) && d.st_ino != a.st_ino, "stat of a directory");
    errno = 0;
    check(stat("nofile", &a) == -1 && errno == ENOENT, "stat of nothing: ENOENT");
    int fd = open("welcome", O_RDONLY);
    check(fd >= 0 && fstat(fd, &a) == 0 && a.st_ino == b.st_ino, "fstat of an open file");
    check(fstat(1, &a) == 0 && S_ISCHR(a.st_mode), "fstat of standard output: a character device");

    /* dup2 and fcntl. */
    char c = 0;
    check(fd >= 0 && dup2(fd, 20) == 20 && read(20, &c, 1) == 1 && c == 'H', "dup2, and reading the copy");
    errno = 0;
    check(fcntl(20, F_GETFL) == O_RDONLY && fcntl(20, F_SETLK, &(struct flock){.l_type = F_RDLCK}) == 0
              && fcntl(20, F_SETLK, &(struct flock){.l_type = F_WRLCK}) == -1 && errno == EBADF
              && fcntl(20, F_SETLK, &(struct flock){.l_type = F_UNLCK}) == 0,
          "fcntl: the flags; a read lock on a file open to read, not a write lock (EBADF)");
    close(20);

    /* A file mapped: a copy of its bytes. */
    char *mapped = fd >= 0 ? mmap(NULL, 20, PROT_READ, MAP_PRIVATE, fd, 0) : MAP_FAILED;
    check(mapped != MAP_FAILED && memcmp(mapped, "Hello from the host\n", 20) == 0, "mmap of a file");
    check(mapped != MAP_FAILED && munmap(mapped, 20) == 0, "munmap");
    check(mmap(NULL, 4096, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == MAP_FAILED && errno == EACCES,
          "mmap: no executable memory");
    if (fd >= 0)
        close(fd);
    big_mappings();

    /* A directory made, gone into, a file made and cut, read back,
     * listed, and all of it removed. */
    check(mkdir("clibtmp", 0755) == 0, "mkdir");
    check(mkdir("clibtmp", 0755) == -1 && errno == EEXIST, "mkdir of one there: EEXIST");
    /* The root is there too (office-wg-1: it was EINVAL, and WordGrinder,
     * making its settings' directories from the root on, gave up). */
    check(mkdir("/", 0755) == -1 && errno == EEXIST, "mkdir of the root: EEXIST");
    check(mkdir("clibtmp/..", 0755) == -1 && errno == EEXIST, "mkdir of the root by another name: EEXIST");
    char where[64] = "";
    check(chdir("clibtmp") == 0 && getcwd(where, sizeof where) && strcmp(where, "/clibtmp") == 0, "chdir, and getcwd after it");
    FILE *made = fopen("note", "w");
    check(made && fputs("0123456789", made) >= 0 && fclose(made) == 0, "a file in the new directory");
    check(truncate("note", 4) == 0 && stat("note", &a) == 0 && a.st_size == 4, "truncate shortens");
    check(truncate("note", 8) == 0 && stat("note", &a) == 0 && a.st_size == 8, "truncate lengthens");
    char back[16] = "";
    fd = open("note", O_RDONLY);
    check(fd >= 0 && read(fd, back, sizeof back) == 8 && memcmp(back, "0123\0\0\0\0", 8) == 0,
          "truncate kept the start and added zeros");
    if (fd >= 0)
        close(fd);

    /* Change times, for make: what changed later is newer, a touch
     * makes a file newer, and a time can be set to a given one. The
     * whole st_mtim is compared, as make does: two changes in the same
     * second differ only in the nanoseconds (TaajFS version 6). */
    struct stat note, later;
    made = fopen("later", "w");
    check(made && fputs("x", made) >= 0 && fclose(made) == 0, "a second file");
    check(stat("note", &note) == 0 && stat("later", &later) == 0 && newer(&later, &note) && note.st_mtime >= 1,
          "the file written later has the later st_mtime");
    check(utimensat(AT_FDCWD, "note", NULL, 0) == 0 && stat("note", &note) == 0 && newer(&note, &later),
          "utimensat with no times makes a file newer");
    struct timespec now[2] = {{0, UTIME_OMIT}, {0, UTIME_NOW}};
    check(utimensat(AT_FDCWD, "later", now, 0) == 0 && stat("later", &later) == 0 && newer(&later, &note),
          "utimensat with UTIME_NOW");
    struct timespec omit[2] = {{0, UTIME_OMIT}, {0, UTIME_OMIT}};
    struct stat unchanged = later;
    check(utimensat(AT_FDCWD, "later", omit, 0) == 0 && stat("later", &later) == 0 && !newer(&later, &unchanged) && !newer(&unchanged, &later),
          "UTIME_OMIT changes nothing");
    struct timespec given[2] = {{5, 0}, {5, 0}};
    errno = 0;
    check(utimensat(AT_FDCWD, "later", given, 0) == 0 && stat("later", &later) == 0 && later.st_mtime == 5 && later.st_atime == 5,
          "a stamp set to a time (TaajFS version 8)");
    errno = 0;
    check(utimensat(AT_FDCWD, "nothere", NULL, 0) == -1 && errno == ENOENT, "touching nothing: ENOENT");
    check(utime("note", NULL) == 0 && stat("note", &note) == 0 && newer(&note, &later), "utime with no times");
    fd = open("later", O_RDONLY);
    check(fd >= 0 && futimens(fd, NULL) == 0 && stat("later", &later) == 0 && newer(&later, &note), "futimens");
    if (fd >= 0)
        close(fd);
    check(stat("note", &note) == 0 && note.st_size == 8, "and a touch changes nothing in the file");
    check(unlink("later") == 0, "unlink");

    check(chdir("..") == 0, "chdir ..");
    DIR *dir = opendir("clibtmp");
    int names = 0, found = 0;
    for (struct dirent *e; dir && (e = readdir(dir)) != NULL; names++)
        found += strcmp(e->d_name, "note") == 0 && e->d_type == DT_REG;
    check(dir && names == 3 && found == 1 && closedir(dir) == 0, "opendir and readdir: ., .. and the file");
    check(rmdir("clibtmp") == -1 && errno == ENOTEMPTY, "rmdir of a directory with something in it");
    check(unlink("clibtmp/note") == 0 && rmdir("clibtmp") == 0 && access("clibtmp", F_OK) == -1, "rmdir");

    /* Signals: a handler, the default for an ignored one, blocking. */
    caught = 0;
    check(signal(SIGUSR1, on_signal) == SIG_DFL && raise(SIGUSR1) == 0 && caught == SIGUSR1, "signal and raise");
    sigset_t block;
    sigemptyset(&block);
    sigaddset(&block, SIGUSR1);
    caught = 0;
    sigprocmask(SIG_BLOCK, &block, NULL);
    raise(SIGUSR1);
    int waited = caught == 0;
    sigprocmask(SIG_UNBLOCK, &block, NULL);
    check(waited && caught == SIGUSR1, "a blocked signal waits until it is unblocked");
    check(raise(SIGCHLD) == 0 && kill(getpid() + 1000, SIGTERM) == -1 && errno == ESRCH, "the defaults, and kill");
    /* killpg (k261-macros-1): each process is a group of its own, so
     * the caller's group is the caller; negative groups are EINVAL. */
    check(killpg(-1, SIGUSR1) == -1 && errno == EINVAL, "killpg of a negative group: EINVAL");
    check(killpg(0, 0) == 0 && killpg(getpid(), 0) == 0 && kill(-getpid(), 0) == 0,
          "killpg 0 and killpg/kill -own number: the caller's own group is there");
    check(killpg(getpid() + 1000, SIGTERM) == -1 && errno == ESRCH && kill(-(getpid() + 1000), 0) == -1 &&
              errno == ESRCH && kill(INT_MIN, 0) == -1 && errno == ESRCH,
          "killpg and kill of a group that is no process's: ESRCH");
    check(killpg(0, NSIG) == -1 && errno == EINVAL, "killpg of a signal that is none: EINVAL");
    {
        sigset_t pending;
        caught = 0;
        sigprocmask(SIG_BLOCK, &block, NULL);
        int sent = killpg(getpid(), SIGUSR1) == 0;
        sigemptyset(&pending);
        int waiting = sigpending(&pending) == 0 && sigismember(&pending, SIGUSR1) && caught == 0;
        sigprocmask(SIG_UNBLOCK, &block, NULL);
        check(sent && waiting && caught == SIGUSR1, "killpg of its own group: the signal reaches the caller");
    }
    check(strcmp(strsignal(SIGSEGV), "bad memory access") == 0, "strsignal");

    /* pthreads (threads.c, beside the threads test, checks them with
     * many threads at once). */
    pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
    check(pthread_mutex_lock(&mutex) == 0 && pthread_mutex_trylock(&mutex) == EBUSY
              && pthread_mutex_lock(&mutex) == EDEADLK && pthread_mutex_unlock(&mutex) == 0,
          "a mutex: held, and the deadlock reported");
    pthread_mutexattr_t attr;
    pthread_mutex_t recursive;
    pthread_mutexattr_init(&attr);
    pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&recursive, &attr);
    check(pthread_mutex_lock(&recursive) == 0 && pthread_mutex_lock(&recursive) == 0
              && pthread_mutex_unlock(&recursive) == 0 && pthread_mutex_unlock(&recursive) == 0
              && pthread_mutex_unlock(&recursive) == EPERM,
          "a recursive mutex counts");
    pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, once_function);
    pthread_once(&once, once_function);
    check(once_calls == 1, "pthread_once");
    pthread_key_t key;
    int value = 5;
    check(pthread_key_create(&key, NULL) == 0 && pthread_setspecific(key, &value) == 0 && pthread_getspecific(key) == &value,
          "a thread's key");
    pthread_t thread;
    void *result = NULL;
    check(pthread_create(&thread, NULL, plus_one, (void *)41L) == 0 && pthread_join(thread, &result) == 0
              && (long)result == 42 && pthread_equal(pthread_self(), pthread_self()) && !pthread_equal(pthread_self(), thread),
          "a second thread, joined, with its answer");

    /* The rest. */
    /* The page size is the kernel's, asked at run time (K161): 4 KiB at
     * least, a power of two, and the same however it is asked. */
    long page = sysconf(_SC_PAGESIZE);
    check(page >= 4096 && (page & (page - 1)) == 0 && getpagesize() == page && sysconf(_SC_NPROCESSORS_ONLN) >= 1 && sysconf(_SC_NPROCESSORS_CONF) == sysconf(_SC_NPROCESSORS_ONLN), "sysconf");
    struct timespec before, after, nap = {0, 20000000};
    clock_gettime(CLOCK_MONOTONIC, &before);
    check(nanosleep(&nap, NULL) == 0, "nanosleep");
    clock_gettime(CLOCK_MONOTONIC, &after);
    long slept = (after.tv_sec - before.tv_sec) * 1000000000L + (after.tv_nsec - before.tv_nsec);
    check(slept >= 20000000, "nanosleep sleeps at least that long");
    /* Made at random as the program started, its lowest byte 0 - not the
     * fixed value it has before (K26). */
    check(__stack_chk_guard != 0 && (__stack_chk_guard & 0xff) == 0 && __stack_chk_guard != (uintptr_t)0x595e9fbd94fda700u,
          "the stack protector's guard is made at random");
    srand(1);
    int first = rand();
    srand(1);
    check(rand() == first && first == 16838, "rand: the C standard's own sequence");
}

/* 16 bytes of room, and `length` written into it: past the end, the
 * copy of the guard the function keeps above its locals. The length is
 * volatile and the room's address is kept where anyone could read it, so
 * the compiler can neither see the overflow coming nor leave the writes
 * out. (No inline assembly: tcc compiles this too, on both CPUs.) */
char *volatile clib_room;

static __attribute__((noinline)) void smash(volatile size_t length)
{
    char room[16];
    clib_room = room;
    memset(clib_room, 'x', length);
}

/* Extended attributes (J111): given, read back, listed, refused as
 * Linux refuses them, and taken away - by path, by descriptor, and on a
 * symbolic link itself, which has none. */
static void attributes(void)
{
    char value[64], names[64];
    int file = open("clibattr", O_CREAT | O_RDWR | O_TRUNC, 0644);
    check(file >= 0 && write(file, "x", 1) == 1, "a file for attributes");
    check(setxattr("clibattr", "user.colour", "blue", 4, 0) == 0, "setxattr");
    check(getxattr("clibattr", "user.colour", NULL, 0) == 4, "getxattr with size 0: how many bytes");
    check(getxattr("clibattr", "user.colour", value, sizeof value) == 4 && memcmp(value, "blue", 4) == 0, "getxattr");
    errno = 0;
    check(getxattr("clibattr", "user.colour", value, 2) == -1 && errno == ERANGE, "getxattr into too little: ERANGE");
    errno = 0;
    check(getxattr("clibattr", "user.none", value, sizeof value) == -1 && errno == ENODATA, "getxattr of none: ENODATA");
    errno = 0;
    check(setxattr("clibattr", "user.colour", "red", 3, XATTR_CREATE) == -1 && errno == EEXIST, "XATTR_CREATE of one there: EEXIST");
    errno = 0;
    check(setxattr("clibattr", "user.none", "x", 1, XATTR_REPLACE) == -1 && errno == ENODATA, "XATTR_REPLACE of none: ENODATA");
    check(setxattr("clibattr", "user.colour", "green", 5, XATTR_REPLACE) == 0 &&
              getxattr("clibattr", "user.colour", value, sizeof value) == 5 && memcmp(value, "green", 5) == 0,
          "XATTR_REPLACE");
    check(fsetxattr(file, "user.n", "12345", 5, 0) == 0 && fgetxattr(file, "user.n", value, sizeof value) == 5, "fsetxattr, fgetxattr");
    static const char listed[] = "user.colour\0user.n";
    check(listxattr("clibattr", NULL, 0) == (ssize_t)sizeof listed, "listxattr with size 0: how many bytes");
    check(flistxattr(file, names, sizeof names) == (ssize_t)sizeof listed && memcmp(names, listed, sizeof listed) == 0,
          "flistxattr: every name, each ending in a zero byte");
    /* One byte past XATTR_SIZE_MAX - what one request to the file
     * service carries (8 KiB since taajfs-attrs-2; 4079 before, when this
     * was 5000 bytes, which now fit). */
    static char big[XATTR_SIZE_MAX + 1];
    errno = 0;
    check(setxattr("clibattr", "user.big", big, sizeof big, 0) == -1 && errno == E2BIG, "a value past XATTR_SIZE_MAX: E2BIG");
    /* A file's attributes hold 69424 bytes in all (TaajFS version 24, and
     * /tmp the same; taajfs-attrs-2): values of XATTR_SIZE_MAX (8192) fill
     * them at the ninth, which is refused. Before version 24 one block of
     * 4 KiB held them all, and a value of 4070 was enough; with
     * XATTR_SIZE_MAX 8192 that one is taken (live-links-1's refresh: this
     * check and the removal's below failed in boot64-test). Each given is
     * taken away again. */
    char bigname[16];
    int given = 0;
    errno = 0;
    while (given < 12) {
        snprintf(bigname, sizeof bigname, "user.big%d", given);
        if (setxattr("clibattr", bigname, big, XATTR_SIZE_MAX, 0) != 0)
            break;
        given++;
    }
    check(given >= 8 && given < 12 && errno == ENOSPC, "more than a file's attributes hold: ENOSPC");
    int taken = 0;
    for (int i = 0; i < given; i++) {
        snprintf(bigname, sizeof bigname, "user.big%d", i);
        taken += removexattr("clibattr", bigname) == 0;
    }
    check(taken == given, "the values that filled them taken away again");
    check(symlink("clibattr", "clibattrlink") == 0, "a symbolic link to it");
    check(getxattr("clibattrlink", "user.n", value, sizeof value) == 5, "getxattr through a symbolic link");
    errno = 0;
    check(llistxattr("clibattrlink", names, sizeof names) == 0 && lgetxattr("clibattrlink", "user.n", value, sizeof value) == -1 &&
              errno == ENODATA,
          "the link itself has none");
    errno = 0;
    check(lsetxattr("clibattrlink", "user.n", "1", 1, 0) == -1 && errno == EPERM, "lsetxattr on a link: EPERM");
    check(removexattr("clibattr", "user.colour") == 0 && fremovexattr(file, "user.n") == 0 && listxattr("clibattr", names, sizeof names) == 0,
          "removexattr, fremovexattr");
    errno = 0;
    check(removexattr("clibattr", "user.colour") == -1 && errno == ENODATA, "removexattr of none: ENODATA");
    close(file);
    unlink("clibattrlink");
    check(unlink("clibattr") == 0, "the file with attributes is gone again");
}

/* unlink takes a symbolic link itself, never what it names (K260: a
 * link to nothing - git's probe at `git init` - was left behind, ENOENT,
 * and one to a directory refused, EISDIR, when unlinkat followed it). */
static void unlinking_links(void)
{
    struct stat st;
    int file = open("clibkept", O_CREAT | O_RDWR | O_TRUNC, 0644);
    check(file >= 0 && write(file, "kept", 4) == 4 && close(file) == 0, "a file a link names");
    check(mkdir("clibdir", 0755) == 0, "a directory a link names");
    check(symlink("clibkept", "cliblink") == 0 && unlink("cliblink") == 0, "unlink of a link to a file");
    check(lstat("cliblink", &st) == -1 && stat("clibkept", &st) == 0 && st.st_size == 4, "the link is gone, the file is not");
    check(symlink("clibnowhere", "cliblink") == 0 && unlink("cliblink") == 0, "unlink of a link to nothing");
    check(lstat("cliblink", &st) == -1 && errno == ENOENT, "that link is gone too");
    check(symlink("clibdir", "cliblink") == 0, "a link to a directory");
    errno = 0;
    check(unlinkat(AT_FDCWD, "cliblink", AT_REMOVEDIR) == -1 && errno == ENOTDIR, "rmdir of it (AT_REMOVEDIR): ENOTDIR");
    check(lstat("cliblink", &st) == 0 && S_ISLNK(st.st_mode) && stat("clibdir", &st) == 0 && S_ISDIR(st.st_mode),
          "and nothing was removed");
    check(unlink("cliblink") == 0 && lstat("cliblink", &st) == -1 && stat("clibdir", &st) == 0, "unlink takes the link, not the directory");
    /* The kind is checked in the removal's own request (fs-small-1):
     * the same errors as when unlink looked first, nothing removed. */
    errno = 0;
    check(unlink("clibdir") == -1 && errno == EISDIR && stat("clibdir", &st) == 0 && S_ISDIR(st.st_mode), "unlink of a directory: EISDIR, still there");
    errno = 0;
    check(rmdir("clibkept") == -1 && errno == ENOTDIR && stat("clibkept", &st) == 0 && st.st_size == 4, "rmdir of a file: ENOTDIR, still there");
    errno = 0;
    check(unlink("clibnowhere") == -1 && errno == ENOENT && rmdir("clibnowhere") == -1 && errno == ENOENT, "neither of nothing: ENOENT");
    errno = 0;
    check(unlink("clibkept/x") == -1 && errno == ENOTDIR, "through a file: ENOTDIR");
    check(rmdir("clibdir") == 0 && unlink("clibkept") == 0, "the directory and the file are gone again");
}

/* ---- job control (K45): stopped and continued children ---- */

/* The child's side: says 'r', then, for "wait", waits for signals until
 * one ends it. For "blocked": SIGTSTP blocked first; after a byte on
 * standard input, 'b' if a SIGTSTP is pending by then (else 'n'), then
 * unblocks it - which must stop it here - and says 'u' once continued. */
static int masks_exec_child(void);
static int masks_report(void);

static volatile sig_atomic_t pipes_caught;
static void count_pipe(int signal)
{
    (void)signal;
    pipes_caught++;
}

static void *ignore_pipe_later(void *unused)
{
    (void)unused;
    usleep(100000);
    signal(SIGPIPE, SIG_IGN);
    return NULL;
}

static int eintr_stdin_child(void);

static int job_child(const char *what)
{
    /* eintr-1: "nap" says 'r' and ends 600 ms later; "eintr-stdin"
     * reads its standard input until a signal interrupts it. */
    if (strcmp(what, "nap") == 0) {
        write(1, "r", 1);
        struct timespec nap = {0, 600000000L};
        while (nanosleep(&nap, &nap) != 0) {
        }
        return 0;
    }
    if (strcmp(what, "eintr-stdin") == 0)
        return eintr_stdin_child();
    /* sigmask-thread-1's: "exit" says 'r' and ends; "exec-mask" execs
     * from a thread with SIGUSR2 blocked; "mask-report" is the program
     * that exec starts. */
    if (strcmp(what, "exit") == 0) {
        write(1, "r", 1);
        return 0;
    }
    /* k264-1: writes to its output once the reader is gone (it says 'r',
     * then waits for 'g'). "pipe-ignore" ignores SIGPIPE: exit 0 if the
     * write failed with EPIPE. "pipe-catch" catches it: 0 if the handler
     * ran and then the write said EPIPE. "pipe-default": ended by it. */
    /* "pipe-writev" (k264-1's review): SIGPIPE caught; a writev of 4 KiB
     * and 1 MiB, whose reader takes the 4 KiB and goes - the writev says
     * the 4096 and what of the second buffer the stream took (k264-3),
     * with no SIGPIPE (Linux's partial write); the next write meets the
     * closed reader: the handler once, and EPIPE. Exit 0 if so. */
    /* "pipe-late-ignore" (k264-1's review): SIGPIPE at its default while
     * a write of 1 MiB waits for room; another thread ignores it 100 ms
     * in; the reader goes at 500 ms. The write says what went before
     * the reader did (k264-3: it said EPIPE, as if nothing had); the
     * next write meets the gone reader, and what SIGPIPE does is read
     * then: EPIPE, and the program goes on. Exit 0. */
    if (strcmp(what, "pipe-late-ignore") == 0) {
        static char big[1 << 20];
        pthread_t later;
        write(1, "r", 1);
        if (pthread_create(&later, NULL, ignore_pipe_later, NULL) != 0)
            return 6;
        errno = 0;
        ssize_t went = write(1, big, sizeof big);
        pthread_join(later, NULL);
        if (went <= 0 || went >= (ssize_t)sizeof big)
            return 7;
        errno = 0;
        return write(1, big, 1) == -1 && errno == EPIPE ? 0 : 10;
    }
    /* "pipe-part" (k264-3): SIGPIPE caught; one write of 1 MiB whose
     * reader takes 4 KiB and goes. It says how many bytes went - at
     * least the 4 KiB, not all - with no SIGPIPE, as a writev's later
     * buffer (Linux's partial write; it said -1, EPIPE); the next write
     * meets the closed reader: the handler once, and EPIPE. Exit 0. */
    if (strcmp(what, "pipe-part") == 0) {
        static char big[1 << 20];
        memset(big, 'p', sizeof big);
        signal(SIGPIPE, count_pipe);
        write(1, "r", 1);
        ssize_t went = write(1, big, sizeof big);
        if (went < 4096 || went >= (ssize_t)sizeof big || pipes_caught != 0)
            return 11;
        errno = 0;
        return write(1, "x", 1) == -1 && errno == EPIPE && pipes_caught == 1 ? 0 : 12;
    }
    /* "socket-own" (k264-3): a connection on 127.0.0.1 of its own, shut
     * for writing, sent on with SIGPIPE at its default: it must end by
     * SIGPIPE, as a pipe's writer does (exit 13 if the send came back;
     * 14 if it may make no sockets - the parent then says so). */
    if (strcmp(what, "socket-own") == 0) {
        struct sockaddr_in here;
        memset(&here, 0, sizeof here);
        here.sin_family = AF_INET;
        here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        socklen_t length = sizeof here;
        int l = socket(AF_INET, SOCK_STREAM, 0);
        int c = socket(AF_INET, SOCK_STREAM, 0);
        int a = -1;
        if (l >= 0 && c >= 0 && bind(l, (struct sockaddr *)&here, sizeof here) == 0 && listen(l, 1) == 0
            && getsockname(l, (struct sockaddr *)&here, &length) == 0 && connect(c, (struct sockaddr *)&here, sizeof here) == 0)
            a = accept(l, NULL, NULL);
        write(1, "r", 1);
        if (a < 0 || shutdown(c, SHUT_WR) != 0)
            return 14;
        send(c, "x", 1, 0);
        return 13;
    }
    /* "pipe-own" (k264-2): a pipe() of its own, its read end
     * closed, written to with SIGPIPE at its default: it must end by
     * SIGPIPE there (exit 8 if the write came back). */
    if (strcmp(what, "pipe-own") == 0) {
        int own[2];
        if (pipe(own) != 0)
            return 9;
        close(own[0]);
        write(1, "r", 1);
        write(own[1], "x", 1);
        return 8;
    }
    if (strcmp(what, "pipe-writev") == 0) {
        static char small[4096], big[1 << 20];
        memset(small, 's', sizeof small);
        signal(SIGPIPE, count_pipe);
        write(1, "r", 1);
        struct iovec two[2] = {{small, sizeof small}, {big, sizeof big}};
        ssize_t went = writev(1, two, 2);
        /* At least the first buffer; and of the second what the stream
         * took before the reader went (k264-3: it was all of the second
         * or none of it, so exactly 4096 here), never all. */
        if (went < (ssize_t)sizeof small || went >= (ssize_t)(sizeof small + sizeof big) || pipes_caught != 0)
            return 4;
        errno = 0;
        if (write(1, "x", 1) != -1 || errno != EPIPE || pipes_caught != 1)
            return 5;
        return 0;
    }
    if (strncmp(what, "pipe-", 5) == 0) {
        if (strcmp(what, "pipe-ignore") == 0)
            signal(SIGPIPE, SIG_IGN);
        if (strcmp(what, "pipe-catch") == 0)
            signal(SIGPIPE, count_pipe);
        write(1, "r", 1);
        char go = 0;
        while (read(0, &go, 1) != 1) {
        }
        errno = 0;
        ssize_t wrote = write(1, "x", 1);
        if (wrote == -1 && errno == EPIPE)
            return strcmp(what, "pipe-catch") == 0 && pipes_caught != 1 ? 3 : 0;
        return wrote == 1 ? 1 : 2;
    }
    if (strcmp(what, "exec-mask") == 0)
        return masks_exec_child();
    if (strcmp(what, "mask-report") == 0)
        return masks_report();
    if (strcmp(what, "blocked") == 0) {
        sigset_t tstp;
        sigemptyset(&tstp);
        sigaddset(&tstp, SIGTSTP);
        sigprocmask(SIG_BLOCK, &tstp, NULL);
        write(1, "r", 1);
        char go;
        while (read(0, &go, 1) != 1) {
        }
        sigset_t pending;
        int waited = 0;
        do {
            sigpending(&pending);
            if (!sigismember(&pending, SIGTSTP))
                usleep(10000);
        } while (!sigismember(&pending, SIGTSTP) && ++waited < 500);
        write(1, sigismember(&pending, SIGTSTP) ? "b" : "n", 1);
        sigprocmask(SIG_UNBLOCK, &tstp, NULL);
        write(1, "u", 1);
    } else {
        write(1, "r", 1);
    }
    for (;;)
        pause();
}

/* Starts this program as `clib job-child WHAT`, its standard output
 * into a pipe (*output) and, if `input`, its standard input from one
 * (*input); waits for its 'r'. -1 if it could not be started. */
static pid_t start_job_child(const char *what, int *output, int *input)
{
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0)
        return -1;
    self[named] = '\0';
    int out[2], in[2] = {-1, -1};
    if (pipe(out) != 0 || (input && pipe(in) != 0))
        return -1;
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, out[1], 1);
    if (input)
        posix_spawn_file_actions_adddup2(&actions, in[0], 0);
    char *argv[] = {self, "job-child", (char *)what, NULL};
    pid_t child = -1;
    int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(out[1]);
    if (input) {
        close(in[0]);
        *input = in[1];
    }
    char ready = 0;
    if (error != 0 || read(out[0], &ready, 1) != 1 || ready != 'r') {
        close(out[0]);
        return -1;
    }
    *output = out[0];
    return child;
}

/* waitpid(child, status, WNOHANG | news) until it says something: a
 * signal's stop or continue comes a little after kill returns, and
 * WNOHANG must not wait for it (waitpid-events-2). The child, or 0 if
 * two seconds went by with nothing; -1 for an error. */
static pid_t poll_change(pid_t child, int *status, int news)
{
    for (int i = 0; i < 200; i++) {
        pid_t got = waitpid(child, status, WNOHANG | news);
        if (got != 0)
            return got;
        usleep(10000);
    }
    return 0;
}

/* k264-1: a write to an output whose reader has gone. SIGPIPE's default
 * ends the writer (as SIGPIPE); ignored, the write fails with EPIPE and
 * the program goes on; caught, its handler runs and the write fails with
 * EPIPE. (It ended the writer whatever it had asked: CPython, which
 * ignores SIGPIPE, could not say BrokenPipeError.) */
static void broken_pipes(void)
{
    const char *modes[] = {"pipe-default", "pipe-ignore", "pipe-catch", "pipe-writev", "pipe-late-ignore", "pipe-part"};
    for (int i = 0; i < 6; i++) {
        /* Started here, not by start_job_child: every descriptor from 3
         * up closed in the child, or it would hold the pipe's read end
         * itself (it inherits what is not close-on-exec), and its write
         * would find a reader. */
        char self[PATH_MAX];
        ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
        int out[2], in[2], status = 0;
        if (named <= 0 || pipe(out) != 0 || pipe(in) != 0) {
            check(0, "a child to write to a pipe nobody reads");
            continue;
        }
        self[named] = '\0';
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, out[1], 1);
        posix_spawn_file_actions_adddup2(&actions, in[0], 0);
        posix_spawn_file_actions_addclosefrom_np(&actions, 3);
        char *argv[] = {self, "job-child", (char *)modes[i], NULL};
        pid_t child = -1;
        int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
        posix_spawn_file_actions_destroy(&actions);
        close(out[1]);
        close(in[0]);
        char ready = 0;
        if (error != 0 || read(out[0], &ready, 1) != 1 || ready != 'r') {
            check(0, "a child to write to a pipe nobody reads");
            close(out[0]);
            close(in[1]);
            continue;
        }
        if (i == 3 || i == 5) {
            /* The writev's first buffer, all of it - or the first 4 KiB
             * of the one write; then gone. */
            static char taken[4096];
            size_t have = 0;
            while (have < sizeof taken) {
                ssize_t n = read(out[0], taken + have, sizeof taken - have);
                if (n <= 0)
                    break;
                have += (size_t)n;
            }
        }
        if (i == 4)
            usleep(500000); /* the child's write waits; it ignores SIGPIPE at 100 ms */
        close(out[0]);
        /* Some children (the writev, the late ignore, the part written)
         * never wait for "g": they end as soon as the reader goes, and
         * then this write has no reader. Since every stream sends
         * SIGPIPE (k264-2), at its default that ended this program, with
         * -1002 and none of the checks after it said (m4-all-1's first
         * test64: intremap64's bridge boot). Ignored here only, around
         * the write: an ignored signal is inherited by what is spawned,
         * and the children's own SIGPIPE is what they check. */
        struct sigaction ignore_pipe = {0}, old_pipe;
        ignore_pipe.sa_handler = SIG_IGN;
        sigaction(SIGPIPE, &ignore_pipe, &old_pipe);
        write(in[1], "g", 1);
        sigaction(SIGPIPE, &old_pipe, NULL);
        close(in[1]);
        pid_t got = waitpid(child, &status, 0);
        if (i == 0)
            check(got == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGPIPE,
                  "a write nobody reads, SIGPIPE at its default: the writer ends by SIGPIPE");
        else if (i == 1)
            check(got == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "a write nobody reads, SIGPIPE ignored: EPIPE, and the writer goes on");
        else if (i == 2)
            check(got == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "a write nobody reads, SIGPIPE caught: the handler, then EPIPE");
        else if (i == 4)
            check(got == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "SIGPIPE ignored while a write waits for room: the count when the reader goes, then EPIPE, not the end");
        else if (i == 5)
            check(got == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "one write whose reader goes after 4 KiB: what went, no SIGPIPE; the next write SIGPIPE and EPIPE");
        else
            check(got == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
                  "a writev whose reader goes after its first buffer: what went, no SIGPIPE; the next write SIGPIPE and EPIPE");
    }
}

/* k264-2: the same rule for every stream, not only the standard
 * output a program was given - a pipe() of its own, any descriptor
 * dup'ed from its write end, and a socket whose connection is ended
 * (send, sendto, write). It was EPIPE alone there, SIGPIPE never
 * raised: a program that ignores nothing went on writing into nowhere,
 * and MSG_NOSIGNAL meant nothing. */
static void broken_pipe_ends(void)
{
    int output = -1, status = 0;
    pid_t child = start_job_child("pipe-own", &output, NULL);
    if (child > 0) {
        check(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGPIPE,
              "a write to a pipe() of its own nobody reads, SIGPIPE at its default: ended by SIGPIPE");
        close(output);
    }
    /* k264-3: the same for a socket, at SIGPIPE's default - the one case
     * the checks below cannot make in this program, which it would end. */
    child = start_job_child("socket-own", &output, NULL);
    if (child > 0) {
        pid_t got = waitpid(child, &status, 0);
        if (got == child && WIFEXITED(status) && WEXITSTATUS(status) == 14)
            printf("clib: a socket's SIGPIPE at its default not checked: the child may make no sockets\n");
        else
            check(got == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGPIPE,
                  "a send on a shut connection of its own, SIGPIPE at its default: ended by SIGPIPE");
        close(output);
    }
    int ends[2];
    check(pipe(ends) == 0, "a pipe whose reader goes");
    close(ends[0]);
    int copy = dup(ends[1]);
    signal(SIGPIPE, SIG_IGN);
    errno = 0;
    check(write(ends[1], "x", 1) == -1 && errno == EPIPE, "SIGPIPE ignored: a pipe() nobody reads, EPIPE");
    signal(SIGPIPE, count_pipe);
    pipes_caught = 0;
    errno = 0;
    check(write(ends[1], "x", 1) == -1 && errno == EPIPE && pipes_caught == 1, "SIGPIPE caught: the handler once, then EPIPE");
    errno = 0;
    check(copy >= 0 && write(copy, "x", 1) == -1 && errno == EPIPE && pipes_caught == 2, "the same through a dup of the write end");
    char two[2] = {'a', 'b'};
    struct iovec parts[2] = {{two, 1}, {two + 1, 1}};
    errno = 0;
    check(writev(ends[1], parts, 2) == -1 && errno == EPIPE && pipes_caught == 3,
          "a writev to it: -1, the handler once, EPIPE");
    sigset_t pipe_only;
    sigemptyset(&pipe_only);
    sigaddset(&pipe_only, SIGPIPE);
    sigprocmask(SIG_BLOCK, &pipe_only, NULL);
    errno = 0;
    sigset_t pending;
    check(write(ends[1], "x", 1) == -1 && errno == EPIPE && pipes_caught == 3 && sigpending(&pending) == 0 &&
              sigismember(&pending, SIGPIPE),
          "SIGPIPE blocked: EPIPE, and SIGPIPE pending");
    sigprocmask(SIG_UNBLOCK, &pipe_only, NULL);
    check(pipes_caught == 4, "unblocked: its handler runs");
    signal(SIGPIPE, SIG_DFL);
    if (copy >= 0)
        close(copy);
    close(ends[1]);

    /* Sockets: a connection this end has shut (shutdown SHUT_WR) - send
     * after it is a broken pipe on Linux too - if this program may make
     * sockets at all. */
    int l = socket(AF_INET, SOCK_STREAM, 0);
    if (l < 0)
        return;
    struct sockaddr_in here;
    memset(&here, 0, sizeof here);
    here.sin_family = AF_INET;
    here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    socklen_t length = sizeof here;
    int c = socket(AF_INET, SOCK_STREAM, 0);
    int a = -1;
    if (bind(l, (struct sockaddr *)&here, sizeof here) == 0 && listen(l, 1) == 0 &&
        getsockname(l, (struct sockaddr *)&here, &length) == 0 && connect(c, (struct sockaddr *)&here, sizeof here) == 0)
        a = accept(l, NULL, NULL);
    check(a >= 0 && shutdown(c, SHUT_WR) == 0, "a connection on 127.0.0.1, shut for writing");
    signal(SIGPIPE, count_pipe);
    pipes_caught = 0;
    errno = 0;
    check(send(c, "x", 1, 0) == -1 && errno == EPIPE && pipes_caught == 1, "send on it, SIGPIPE caught: the handler, then EPIPE");
    errno = 0;
    check(send(c, "x", 1, MSG_NOSIGNAL) == -1 && errno == EPIPE && pipes_caught == 1, "send with MSG_NOSIGNAL: EPIPE, no SIGPIPE");
    errno = 0;
    check(sendto(c, "x", 1, MSG_NOSIGNAL | MSG_DONTWAIT, NULL, 0) == -1 && errno == EPIPE && pipes_caught == 1,
          "sendto with MSG_NOSIGNAL | MSG_DONTWAIT: the same");
    struct msghdr message;
    memset(&message, 0, sizeof message);
    message.msg_iov = parts;
    message.msg_iovlen = 2;
    errno = 0;
    check(sendmsg(c, &message, MSG_NOSIGNAL) == -1 && errno == EPIPE && pipes_caught == 1, "sendmsg with MSG_NOSIGNAL: the same");
    errno = 0;
    check(write(c, "x", 1) == -1 && errno == EPIPE && pipes_caught == 2, "write on it: the handler, then EPIPE");
    signal(SIGPIPE, SIG_IGN);
    errno = 0;
    check(send(c, "x", 1, 0) == -1 && errno == EPIPE && pipes_caught == 2, "SIGPIPE ignored: send says EPIPE");
    signal(SIGPIPE, SIG_DFL);
    if (a >= 0)
        close(a);
    close(c);
    close(l);
}

static void job_control(void)
{
    alarm(60); /* a stop that is never reported must not hang the test */
    int output, status = 0;
    pid_t child = start_job_child("wait", &output, NULL);
    /* The children are this program again: started with no init to ask
     * (`with files`), it can start none. tcc-test.sh, which runs it
     * `with programs`, fails if this is said. */
    if (child <= 0) {
        printf("clib: job control not checked: this program may not start programs\n");
        alarm(0);
        return;
    }
    {
        /* WNOHANG with news (waitpid-events-2: call 91 with NOHANG). */
        check(waitpid(child, &status, WNOHANG | WUNTRACED) == 0, "waitpid WNOHANG|WUNTRACED: 0 while the child runs");
        siginfo_t now;
        now.si_pid = -1;
        check(waitid(P_PID, child, &now, WNOHANG | WSTOPPED | WCONTINUED) == 0 && now.si_pid == 0,
              "waitid WNOHANG|WSTOPPED|WCONTINUED: si_pid 0 while the child runs");
        check(kill(child, SIGSTOP) == 0 && poll_change(child, &status, WUNTRACED) == child && WIFSTOPPED(status) &&
                  WSTOPSIG(status) == SIGSTOP,
              "kill SIGSTOP, then waitpid WNOHANG|WUNTRACED: the stop, without waiting for it");
        check(waitpid(child, &status, WNOHANG | WUNTRACED) == 0, "asked again, 0: a stop is told once");
        check(kill(child, SIGCONT) == 0 && poll_change(child, &status, WCONTINUED) == child && WIFCONTINUED(status),
              "kill SIGCONT, then waitpid WNOHANG|WCONTINUED: the continue");
        check(waitpid(child, &status, WNOHANG | WUNTRACED | WCONTINUED) == 0, "asked again, 0: a continue is told once");
        /* killpg of a child's number (k261-macros-1, then k45-tty-1): a
         * child started without POSIX_SPAWN_SETPGROUP is in this
         * program's group (POSIX), so no group has its number - ESRCH,
         * and the child goes on running. (A group of its own, stopped
         * and continued by killpg and kill(-group): ctty.c's `group`.) */
        check(killpg(child, SIGSTOP) == -1 && errno == ESRCH && waitpid(child, &status, WNOHANG | WUNTRACED) == 0,
              "killpg of a child's number: ESRCH, the child is in this program's group");
        check(kill(-child, SIGCONT) == -1 && errno == ESRCH, "kill -child: ESRCH, no group of that number");

        check(kill(child, SIGSTOP) == 0 && waitpid(child, &status, WUNTRACED) == child && WIFSTOPPED(status) &&
                  WSTOPSIG(status) == SIGSTOP && !WIFEXITED(status) && !WIFSIGNALED(status) && !WIFCONTINUED(status),
              "kill SIGSTOP, then waitpid WUNTRACED: WIFSTOPPED, WSTOPSIG SIGSTOP");
        check(waitpid(child, &status, WNOHANG) == 0, "a stopped child is still a child: waitpid WNOHANG gives 0");
        check(kill(child, SIGCONT) == 0 && waitpid(child, &status, WCONTINUED) == child && WIFCONTINUED(status) &&
                  !WIFSTOPPED(status) && !WIFEXITED(status),
              "kill SIGCONT, then waitpid WCONTINUED: WIFCONTINUED");
        check(kill(child, SIGTSTP) == 0 && waitpid(child, &status, WUNTRACED | WCONTINUED) == child && WIFSTOPPED(status) &&
                  WSTOPSIG(status) == SIGTSTP,
              "a SIGTSTP not caught stops it: WSTOPSIG SIGTSTP");
        /* MaK-WSL's rule (k45-kernel-1), not POSIX's: a signal that ends a
         * program ends a stopped one at once, without a SIGCONT. */
        check(kill(child, SIGTERM) == 0 && waitpid(child, &status, 0) == child && WIFSIGNALED(status) &&
                  WTERMSIG(status) == SIGTERM,
              "SIGTERM ends a stopped child at once: a plain waitpid gets its end");
        check(waitpid(child, &status, 0) == -1 && errno == ECHILD, "and it is no child any more");
        close(output);
    }

    child = start_job_child("wait", &output, NULL);
    if (child > 0) {
        siginfo_t info;
        check(kill(child, SIGSTOP) == 0 && waitid(P_PID, child, &info, WSTOPPED) == 0 && info.si_pid == child &&
                  info.si_code == CLD_STOPPED && info.si_status == SIGSTOP,
              "waitid WSTOPPED: CLD_STOPPED, si_status SIGSTOP");
        check(kill(child, SIGCONT) == 0 && waitid(P_PID, child, &info, WCONTINUED | WEXITED) == 0 && info.si_pid == child &&
                  info.si_code == CLD_CONTINUED && info.si_status == SIGCONT,
              "waitid WCONTINUED: CLD_CONTINUED, si_status SIGCONT");
        check(kill(child, SIGKILL) == 0 && waitid(P_PID, child, &info, WEXITED) == 0 && info.si_pid == child &&
                  info.si_code == CLD_KILLED,
              "waitid WEXITED after: CLD_KILLED");
        close(output);
    } else {
        check(0, "job control: a second child started");
    }

    int input;
    child = start_job_child("blocked", &output, &input);
    check(child > 0, "job control: a child with SIGTSTP blocked started");
    if (child > 0) {
        char said = 0;
        check(kill(child, SIGTSTP) == 0 && write(input, "g", 1) == 1 && read(output, &said, 1) == 1 && said == 'b',
              "a SIGTSTP to a child that blocks it waits, pending, and it runs on");
        check(waitpid(child, &status, WUNTRACED) == child && WIFSTOPPED(status) && WSTOPSIG(status) == SIGTSTP,
              "unblocked, the pending SIGTSTP stops it (libc's delivery of a blocked default stop)");
        said = 0;
        check(kill(child, SIGCONT) == 0 && read(output, &said, 1) == 1 && said == 'u', "and SIGCONT lets it go on");
        kill(child, SIGKILL);
        waitpid(child, &status, 0);
        close(output);
        close(input);
    }

    struct sigaction action = {0}, old;
    action.sa_handler = SIG_IGN;
    errno = 0;
    check(sigaction(SIGSTOP, &action, NULL) == -1 && errno == EINVAL, "sigaction(SIGSTOP) gives EINVAL, as SIGKILL");
    check(sigaction(SIGTSTP, &action, &old) == 0 && sigaction(SIGTSTP, &old, NULL) == 0, "sigaction(SIGTSTP) is allowed");
    sigset_t all, now;
    sigfillset(&all);
    sigprocmask(SIG_BLOCK, &all, &old.sa_mask);
    sigprocmask(SIG_BLOCK, NULL, &now);
    check(!sigismember(&now, SIGSTOP) && !sigismember(&now, SIGKILL) && sigismember(&now, SIGTSTP),
          "sigprocmask blocks all but SIGKILL and SIGSTOP");
    sigprocmask(SIG_SETMASK, &old.sa_mask, NULL);
    alarm(0);
}

/* SIGCHLD at a child's stop and continue, and SA_NOCLDSTOP (K45,
 * k45-libc-1): sigaction passes the flag to the kernel (call 98), which
 * sends the SIGCHLDs. Through sigaction and signal only - chldstop.c, in
 * jobcheck64-test, checks the call itself. */
static volatile sig_atomic_t stop_signals;

static void on_stop_signal(int signal)
{
    (void)signal;
    stop_signals++;
}

/* Waits up to two seconds for the count to pass `seen`; the count. */
static int stop_signals_after(int seen)
{
    for (int i = 0; i < 200 && stop_signals <= seen; i++)
        usleep(10000);
    return stop_signals;
}

static void child_stop_signals(void)
{
    int output, status;
    pid_t child = start_job_child("wait", &output, NULL);
    if (child <= 0) {
        skip(6, "SIGCHLD at stops (SA_NOCLDSTOP)", "this program may not start programs");
        return;
    }
    alarm(60);
    struct sigaction action = {0}, old, now;
    action.sa_handler = on_stop_signal;
    sigaction(SIGCHLD, &action, &old);
    /* A SIGCHLD still on its way from job_control's last child would be
     * counted as the first stop's (MaK-WSL's review): let it land, then
     * count from 0. */
    usleep(300000);
    stop_signals = 0;

    /* Each check counts from its own start, and lets the count settle
     * after its stop and continue, so one that fails does not fail the
     * next (a mutation of the flag showed it). */
    kill(child, SIGSTOP);
    waitpid(child, &status, WUNTRACED);
    int after_stop = stop_signals_after(0);
    kill(child, SIGCONT);
    waitpid(child, &status, WCONTINUED);
    check(after_stop == 1 && stop_signals_after(1) == 2, "SIGCHLD at a child's stop and at its continue");
    usleep(300000);

    action.sa_flags = SA_NOCLDSTOP;
    int set = sigaction(SIGCHLD, &action, NULL) == 0 && sigaction(SIGCHLD, NULL, &now) == 0 &&
              (now.sa_flags & SA_NOCLDSTOP);
    check(set, "sigaction SA_NOCLDSTOP: kept, and given back");
    /* The stop and the continue happen (waitpid sees them), unsignalled. */
    int before = stop_signals;
    int stopped = kill(child, SIGSTOP) == 0 && waitpid(child, &status, WUNTRACED) == child && WIFSTOPPED(status);
    usleep(300000);
    int continued = kill(child, SIGCONT) == 0 && waitpid(child, &status, WCONTINUED) == child && WIFCONTINUED(status);
    usleep(300000);
    check(stopped && continued && stop_signals == before, "with SA_NOCLDSTOP, a stop and a continue send no SIGCHLD");

    before = stop_signals;
    check(signal(SIGCHLD, on_stop_signal) != SIG_ERR && kill(child, SIGSTOP) == 0 &&
              waitpid(child, &status, WUNTRACED) == child && stop_signals_after(before) == before + 1,
          "signal(SIGCHLD) after: a stop sends it again (no SA_NOCLDSTOP)");
    kill(child, SIGCONT);
    waitpid(child, &status, WCONTINUED);
    usleep(300000); /* the continue's SIGCHLD, before the next count */

    int before_end = stop_signals;
    sigaction(SIGCHLD, &action, NULL); /* SA_NOCLDSTOP again: an end is still sent */
    check(kill(child, SIGKILL) == 0 && waitpid(child, &status, 0) == child && stop_signals_after(before_end) == before_end + 1,
          "with SA_NOCLDSTOP, a child's end still sends SIGCHLD");

    sigaction(SIGCHLD, &old, NULL);
    check(sigaction(SIGCHLD, NULL, &now) == 0 && !(now.sa_flags & SA_NOCLDSTOP), "the old action back, without SA_NOCLDSTOP");
    close(output);
    alarm(0);
}

/* sigqueue-1 (M4): a signal's info - who sent it and how - and the
 * real-time signals, each send queued. The kernel fills si_pid; libc
 * hands the info to an SA_SIGINFO handler and to sigtimedwait. */
#define INFOS_KEPT 80
static volatile sig_atomic_t infos_seen;
static volatile int info_signals[INFOS_KEPT], info_codes[INFOS_KEPT], info_pids[INFOS_KEPT], info_values[INFOS_KEPT],
    info_statuses[INFOS_KEPT];
/* The thread each ran on (signal_queues). */
static pthread_t info_threads[INFOS_KEPT];

static void on_info(int signal, siginfo_t *info, void *context)
{
    (void)context;
    int n = infos_seen;
    if (n < INFOS_KEPT) {
        info_signals[n] = signal;
        info_codes[n] = info->si_code;
        info_pids[n] = info->si_pid;
        info_values[n] = info->si_value.sival_int;
        info_statuses[n] = info->si_status;
        info_threads[n] = pthread_self();
    }
    infos_seen = n + 1;
}

/* Waits up to two seconds for `count` infos; how many came. */
static int infos_after(int count)
{
    for (int i = 0; i < 200 && infos_seen < count; i++)
        usleep(10000);
    return infos_seen;
}

static union sigval int_value(int n)
{
    union sigval value;
    value.sival_ptr = NULL;
    value.sival_int = n;
    return value;
}

static void *queue_later(void *unused)
{
    (void)unused;
    usleep(100000);
    sigqueue(getpid(), SIGRTMIN, int_value(77));
    return NULL;
}

static void signal_infos(void)
{
    alarm(60);
    struct sigaction action = {0}, old_usr1, old_rt, old_rt1;
    action.sa_sigaction = on_info;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGUSR1, &action, &old_usr1);
    /* Each real-time handler blocks both while it runs, as POSIX's own
     * tests of the order do: the lowest is delivered first, but one not
     * blocked meanwhile is delivered on top of it - its handler then
     * runs first (Linux too). */
    sigaddset(&action.sa_mask, SIGRTMIN);
    sigaddset(&action.sa_mask, SIGRTMIN + 1);
    sigaction(SIGRTMIN, &action, &old_rt);
    sigaction(SIGRTMIN + 1, &action, &old_rt1);
    check(SIGRTMIN == 34 && SIGRTMAX == 63 && SIGRTMAX < NSIG, "SIGRTMIN 34 and SIGRTMAX 63, inside NSIG");

    infos_seen = 0;
    check(sigqueue(getpid(), SIGUSR1, int_value(4242)) == 0 && infos_after(1) == 1 && info_codes[0] == SI_QUEUE &&
              info_values[0] == 4242 && info_pids[0] == getpid(),
          "sigqueue to itself: SI_QUEUE, its value and its own pid");
    infos_seen = 0;
    check(kill(getpid(), SIGUSR1) == 0 && infos_after(1) == 1 && info_codes[0] == SI_USER && info_pids[0] == getpid(),
          "kill: SI_USER and the sender's pid");
    infos_seen = 0;
    check(pthread_kill(pthread_self(), SIGUSR1) == 0 && infos_seen == 1 && info_codes[0] == SI_TKILL && info_pids[0] == getpid(),
          "pthread_kill: SI_TKILL");
    infos_seen = 0;
    check(raise(SIGUSR1) == 0 && infos_seen == 1 && info_codes[0] == SI_TKILL, "raise: SI_TKILL");

    /* Queued while blocked, every send its own delivery, in order. */
    sigset_t rt, usr1, old;
    sigemptyset(&rt);
    sigaddset(&rt, SIGRTMIN);
    sigaddset(&rt, SIGRTMIN + 1);
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    sigprocmask(SIG_BLOCK, &rt, &old);
    infos_seen = 0;
    int sent = 0;
    for (int i = 0; i < 5; i++)
        sent += sigqueue(getpid(), SIGRTMIN, int_value(i)) == 0;
    usleep(50000);
    check(sent == 5 && infos_seen == 0, "5 SIGRTMIN sent while blocked: none delivered yet");
    sigprocmask(SIG_SETMASK, &old, NULL);
    int delivered = infos_after(5), in_order = 1;
    for (int i = 0; i < 5; i++)
        in_order &= info_signals[i] == SIGRTMIN && info_values[i] == i && info_codes[i] == SI_QUEUE;
    check(delivered == 5 && in_order, "unblocked: 5 SIGRTMIN delivered, each with its value, in order");
    usleep(50000);
    check(infos_seen == 5, "and no more than 5");

    sigprocmask(SIG_BLOCK, &rt, NULL);
    infos_seen = 0;
    sigqueue(getpid(), SIGRTMIN + 1, int_value(1));
    sigqueue(getpid(), SIGRTMIN, int_value(0));
    sigprocmask(SIG_SETMASK, &old, NULL);
    check(infos_after(2) == 2 && info_signals[0] == SIGRTMIN && info_signals[1] == SIGRTMIN + 1,
          "SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN delivered first");

    sigprocmask(SIG_BLOCK, &usr1, NULL);
    infos_seen = 0;
    for (int i = 0; i < 5; i++)
        kill(getpid(), SIGUSR1);
    sigprocmask(SIG_SETMASK, &old, NULL);
    usleep(50000);
    check(infos_seen == 1, "5 SIGUSR1 sent while blocked: one delivery (a standard signal merges)");

    /* The kernel's cap: EAGAIN, and every one before it still there for
     * sigtimedwait, with its info. */
    sigprocmask(SIG_BLOCK, &rt, NULL);
    int queued = 0, error = 0;
    while (queued < 1000) {
        if (sigqueue(getpid(), SIGRTMIN, int_value(queued)) != 0) {
            error = errno;
            break;
        }
        queued++;
    }
    check(queued >= 32 && queued < 1000 && error == EAGAIN, "real-time signals past the queue's limit: EAGAIN");
    struct timespec none = {0, 0};
    siginfo_t info;
    int taken = 0, all_right = 1;
    while (sigtimedwait(&rt, &info, &none) == SIGRTMIN) {
        all_right &= info.si_code == SI_QUEUE && info.si_value.sival_int == taken && info.si_pid == getpid();
        taken++;
    }
    check(taken == queued && all_right && errno == EAGAIN, "sigtimedwait takes each queued one, in order, with its info");

    /* A wait the queued signal ends: sent by another thread, held by the
     * kernel (every thread blocks it), taken by sigtimedwait. */
    pthread_t sender;
    struct timespec five = {5, 0}, start, end;
    clock_gettime(CLOCK_MONOTONIC, &start);
    int got = -1;
    if (pthread_create(&sender, NULL, queue_later, NULL) == 0) {
        got = sigtimedwait(&rt, &info, &five);
        pthread_join(sender, NULL);
    }
    clock_gettime(CLOCK_MONOTONIC, &end);
    double waited = (double)(end.tv_sec - start.tv_sec) + (double)(end.tv_nsec - start.tv_nsec) / 1e9;
    check(got == SIGRTMIN && info.si_value.sival_int == 77 && waited < 4.0,
          "sigtimedwait woken by a real-time signal another thread queues");
    sigprocmask(SIG_SETMASK, &old, NULL);

    sigaction(SIGUSR1, &old_usr1, NULL);
    sigaction(SIGRTMIN, &old_rt, NULL);
    sigaction(SIGRTMIN + 1, &old_rt1, NULL);
    alarm(0);
}

/* TheJat-WSL's review of sigqueue-1 (mail 350): the real-time signals
 * libc keeps itself - deferred, pending for a thread, pending for the
 * process - are queued as the kernel's are, every send its own
 * delivery in order; a pthread_kill's stays its thread's; a hand-off a
 * full queue refuses is not lost; a thread that ends frees what was
 * kept for it. */
void __taaj_signals_wait_test(int on);

static volatile int queue_step;

/* pthread_kill's target: two SIGRTMIN come while it is where no handler
 * may run (deferred); it then blocks SIGRTMIN, so both are kept for it,
 * and runs them as it unblocks it. 1 if none ran before. */
static void *directed_target(void *unused)
{
    (void)unused;
    sigset_t rtmin;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    __taaj_signals_wait_test(1);
    queue_step = 1;
    for (int i = 0; i < 300 && queue_step < 2; i++)
        usleep(10000);
    pthread_sigmask(SIG_BLOCK, &rtmin, NULL);
    __taaj_signals_wait_test(0);
    int none_yet = infos_seen == 0;
    pthread_sigmask(SIG_UNBLOCK, &rtmin, NULL);
    return (void *)(intptr_t)none_yet;
}

static volatile int stranded_done;

/* A thread that would take SIGRTMIN, doing nothing that looks at its
 * signals (no mask change): only a delivery tells it of one. */
static void *would_take(void *unused)
{
    (void)unused;
    for (int i = 0; i < 300 && !stranded_done; i++)
        usleep(10000);
    return NULL;
}

/* 11 threads of 12: more than the whole pool (128) - so a free left out
 * shows with or without raise's part of it (the second review of
 * sigqueue-1, finding 7: 8 of 12 fitted, and the check passed without
 * the free). */
#define LEAVERS 11
#define LEFT_EACH 12
static volatile int leavers_ready;

/* Ends with LEFT_EACH real-time signals kept pending for it. */
static void *leave_entries(void *unused)
{
    (void)unused;
    sigset_t rt;
    sigemptyset(&rt);
    for (int k = 0; k < LEFT_EACH; k++)
        sigaddset(&rt, SIGRTMIN + k);
    pthread_sigmask(SIG_BLOCK, &rt, NULL);
    for (int k = 0; k < LEFT_EACH; k++)
        raise(SIGRTMIN + k);
    __atomic_fetch_add(&leavers_ready, 1, __ATOMIC_SEQ_CST);
    /* All alive at once: their slots are not given again before the
     * checks below. */
    for (int i = 0; i < 300 && __atomic_load_n(&leavers_ready, __ATOMIC_SEQ_CST) < LEAVERS; i++)
        usleep(10000);
    return NULL;
}

static void signal_queues(void)
{
    alarm(60);
    struct sigaction action = {0}, old_usr1, old_rt;
    action.sa_sigaction = on_info;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGUSR1, &action, &old_usr1);
    sigaction(SIGRTMIN, &action, &old_rt);
    sigset_t rtmin, rtmin1, usr1, old;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    sigemptyset(&rtmin1);
    sigaddset(&rtmin1, SIGRTMIN + 1);
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    sigprocmask(SIG_SETMASK, NULL, &old);

    /* Finding 1: five sent while this thread, not blocking SIGRTMIN, is
     * where no handler may run (as inside libc's descriptor lock). */
    infos_seen = 0;
    __taaj_signals_wait_test(1);
    int sent = 0;
    for (int i = 0; i < 5; i++)
        sent += sigqueue(getpid(), SIGRTMIN, int_value(i)) == 0;
    int during = infos_seen;
    __taaj_signals_wait_test(0);
    int delivered = infos_after(5), in_order = 1;
    for (int i = 0; i < 5; i++)
        in_order &= info_signals[i] == SIGRTMIN && info_values[i] == i && info_codes[i] == SI_QUEUE;
    usleep(50000);
    check(sent == 5 && during == 0 && delivered == 5 && in_order && infos_seen == 5,
          "5 SIGRTMIN deferred (inside libc's descriptor lock): 5 handlers after, each with its value, in order");

    /* Finding 2: raise of a blocked real-time signal, twice. */
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    infos_seen = 0;
    int raised = (raise(SIGRTMIN) == 0) + (raise(SIGRTMIN) == 0);
    during = infos_seen;
    sigprocmask(SIG_SETMASK, &old, NULL);
    delivered = infos_after(2);
    usleep(50000);
    check(raised == 2 && during == 0 && delivered == 2 && infos_seen == 2 && info_codes[0] == SI_TKILL &&
              info_codes[1] == SI_TKILL,
          "raise(SIGRTMIN) twice while blocked: two handlers once unblocked");

    /* Finding 3: pthread_kill(T2, SIGRTMIN) twice, both taken while T2
     * defers them; T2 then blocks it, and they are kept for it - none
     * runs on this thread. */
    infos_seen = 0;
    queue_step = 0;
    pthread_t target;
    int both_sent = 0;
    void *none_before = 0;
    if (pthread_create(&target, NULL, directed_target, NULL) == 0) {
        for (int i = 0; i < 300 && queue_step < 1; i++)
            usleep(10000);
        both_sent = pthread_kill(target, SIGRTMIN) == 0 && pthread_kill(target, SIGRTMIN) == 0;
        queue_step = 2;
        pthread_join(target, &none_before);
    }
    delivered = infos_after(2);
    check(both_sent && none_before && delivered == 2 && pthread_equal(info_threads[0], target) &&
              pthread_equal(info_threads[1], target) && info_codes[0] == SI_TKILL && info_codes[1] == SI_TKILL,
          "pthread_kill(T2, SIGRTMIN) twice: both run on T2");

    /* Finding 4: a hand-off the kernel's full queue refuses. SIGRTMIN
     * comes while this thread defers it; a thread that would take it is
     * made, this one blocks it, and the queue is filled with SIGRTMIN+1
     * (every thread blocks it: held). The hand-off then fails: the
     * signal is kept, and goes to that thread once there is room. */
    sigprocmask(SIG_BLOCK, &rtmin1, NULL);
    infos_seen = 0;
    stranded_done = 0;
    __taaj_signals_wait_test(1);
    int first = sigqueue(getpid(), SIGRTMIN, int_value(99)) == 0;
    pthread_t taker;
    int made = pthread_create(&taker, NULL, would_take, NULL) == 0;
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    int filled = 0, full = 0;
    while (filled < 1000) {
        if (sigqueue(getpid(), SIGRTMIN + 1, int_value(filled)) != 0) {
            full = errno == EAGAIN;
            break;
        }
        filled++;
    }
    __taaj_signals_wait_test(0);
    struct timespec none = {0, 0};
    siginfo_t info;
    int drained = 0;
    while (sigtimedwait(&rtmin1, &info, &none) == SIGRTMIN + 1)
        drained++;
    int ran = infos_after(1);
    stranded_done = 1;
    if (made)
        pthread_join(taker, NULL);
    check(first && made && full && drained == filled && ran == 1 && pthread_equal(info_threads[0], taker) &&
              info_values[0] == 99,
          "a hand-off a full queue refuses: kept, and run on the thread that would take it once there is room");
    sigprocmask(SIG_SETMASK, &old, NULL);
    infos_after(1);

    /* Finding 5: threads that end with signals kept for them free their
     * entries: what this thread keeps afterwards still has its info, and
     * real-time signals are still each kept. */
    leavers_ready = 0;
    pthread_t leavers[LEAVERS];
    int started = 0;
    for (int i = 0; i < LEAVERS; i++)
        if (pthread_create(&leavers[started], NULL, leave_entries, NULL) == 0)
            started++;
    for (int i = 0; i < started; i++)
        pthread_join(leavers[i], NULL);
    sigprocmask(SIG_BLOCK, &usr1, NULL);
    infos_seen = 0;
    raise(SIGUSR1);
    sigprocmask(SIG_SETMASK, &old, NULL);
    check(started == LEAVERS && infos_after(1) == 1 && info_codes[0] == SI_TKILL,
          "threads that ended with signals kept for them: a blocked raise after still keeps its info");
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    infos_seen = 0;
    raised = 0;
    for (int i = 0; i < 40; i++)
        raised += raise(SIGRTMIN) == 0;
    sigprocmask(SIG_SETMASK, &old, NULL);
    delivered = infos_after(40);
    check(raised == 40 && delivered == 40, "and 40 raise(SIGRTMIN) while blocked: 40 handlers");

    /* Finding 6: no such process. */
    errno = 0;
    check(sigqueue(getpid() + 1000, SIGUSR1, int_value(1)) == -1 && errno == ESRCH, "sigqueue to a pid that is no process of its own: ESRCH");
    errno = 0;
    check(kill(getpid() + 1000, SIGUSR1) == -1 && errno == ESRCH, "kill to one: ESRCH");

    sigaction(SIGUSR1, &old_usr1, NULL);
    sigaction(SIGRTMIN, &old_rt, NULL);
    alarm(0);
}

/* The second review of sigqueue-1 (independent, 2026-12-21): a
 * process's signal deferred beside a thread's is not lost with that
 * thread; a held signal sent to one thread is not another's
 * sigtimedwait's; raise leaves the pool's last entries for what the
 * kernel has delivered; kill is never refused for a full queue. */
struct taaj_info_test {
    uint32_t signal;
    int32_t code;
    uint32_t pid;
    uint32_t uid;
    int64_t status;
    uint64_t value;
};
int __taaj_signal_queue_self(const struct taaj_info_test *info);
int64_t __taaj_signal_target(int slot);
int __taaj_signal_slot(void);

static volatile int merge_step;

/* Defers SIGUSR1 twice - a pthread_kill's to it, then the process's,
 * which another thread blocking it hands on - then blocks it and ends:
 * what was its own goes with it. It unblocks SIGUSR1 first: it starts
 * with its creator's mask, which blocks it (and then both sends were
 * kept, not deferred - the check's first run passed without the fix). */
static void *merge_target(void *unused)
{
    (void)unused;
    sigset_t usr1;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    pthread_sigmask(SIG_UNBLOCK, &usr1, NULL);
    __taaj_signals_wait_test(1);
    merge_step = 1;
    for (int i = 0; i < 300 && merge_step < 2; i++)
        usleep(10000);
    pthread_sigmask(SIG_BLOCK, &usr1, NULL);
    __taaj_signals_wait_test(0);
    return NULL;
}

static volatile int held_step;
static volatile int64_t held_target;

/* Blocks SIGRTMIN, says how a send names it, and later takes what was
 * sent to it: 1 if that was the held SIGRTMIN, value 77. */
static void *held_owner(void *unused)
{
    (void)unused;
    sigset_t rtmin;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    pthread_sigmask(SIG_BLOCK, &rtmin, NULL);
    held_target = __taaj_signal_target(__taaj_signal_slot());
    held_step = 1;
    for (int i = 0; i < 300 && held_step < 2; i++)
        usleep(10000);
    struct timespec two = {2, 0};
    siginfo_t info;
    int got = sigtimedwait(&rtmin, &info, &two);
    return (void *)(intptr_t)(got == SIGRTMIN && info.si_code == SI_TKILL && info.si_value.sival_int == 77);
}

static volatile int rt2_seen;

static void on_rt2(int signal)
{
    (void)signal;
    rt2_seen++;
}

static void signal_queues_again(void)
{
    alarm(60);
    struct sigaction action = {0}, counting = {0}, old_usr1, old_rt, old_rt2;
    action.sa_sigaction = on_info;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGUSR1, &action, &old_usr1);
    sigaction(SIGRTMIN, &action, &old_rt);
    counting.sa_handler = on_rt2;
    sigaction(SIGRTMIN + 2, &counting, &old_rt2);
    sigset_t rtmin, rtmin2, rt34, usr1, old;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    sigemptyset(&rtmin2);
    sigaddset(&rtmin2, SIGRTMIN + 2);
    sigemptyset(&rt34);
    sigaddset(&rt34, SIGRTMIN + 3);
    sigaddset(&rt34, SIGRTMIN + 4);
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    sigprocmask(SIG_SETMASK, NULL, &old);

    /* Finding 2: T defers a pthread_kill's SIGUSR1 to it, and the
     * process's (this thread blocks it and hands it on); T then blocks
     * it and ends. The process's must still run - here, once unblocked.
     * It merged into T's, and went with T. */
    sigprocmask(SIG_BLOCK, &usr1, NULL);
    infos_seen = 0;
    merge_step = 0;
    pthread_t merger;
    int merge_sent = 0;
    if (pthread_create(&merger, NULL, merge_target, NULL) == 0) {
        for (int i = 0; i < 300 && merge_step < 1; i++)
            usleep(10000);
        merge_sent = pthread_kill(merger, SIGUSR1) == 0;
        usleep(50000);
        merge_sent &= kill(getpid(), SIGUSR1) == 0;
        usleep(50000);
        merge_step = 2;
        pthread_join(merger, NULL);
    }
    int before = infos_seen;
    sigprocmask(SIG_SETMASK, &old, NULL);
    int delivered = infos_after(1);
    check(merge_sent && before == 0 && delivered == 1 && pthread_equal(info_threads[0], pthread_self()) &&
              info_codes[0] == SI_USER,
          "a process's SIGUSR1 deferred beside a pthread_kill's: run after that thread ends blocking it");

    /* Finding 4: a SIGRTMIN sent to T while every thread blocks it -
     * held by the kernel - is T's: this thread's sigtimedwait does not
     * take it, T's does. Sent as pthread_kill marks its own (a program
     * may tell itself any info). */
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    held_step = 0;
    pthread_t owner;
    void *owner_got = 0;
    int queued = 0, main_took = 0;
    if (pthread_create(&owner, NULL, held_owner, NULL) == 0) {
        for (int i = 0; i < 300 && held_step < 1; i++)
            usleep(10000);
        /* The value is C's union sigval as its widest member, as libc
         * sends it: 77 as a plain word is sival_int 0 on a big-endian
         * CPU (s390x), where sival_int is the word's high half. */
        struct taaj_info_test forged = {(uint32_t)SIGRTMIN, SI_TKILL, (uint32_t)getpid(), 0,
                                        (int64_t)(1ULL << 62) | held_target,
                                        (uint64_t)(uintptr_t)int_value(77).sival_ptr};
        queued = __taaj_signal_queue_self(&forged) == 0;
        struct timespec none = {0, 0};
        siginfo_t info;
        main_took = sigtimedwait(&rtmin, &info, &none);
        held_step = 2;
        pthread_join(owner, &owner_got);
    }
    sigprocmask(SIG_SETMASK, &old, NULL);
    check(queued && main_took == -1 && owner_got,
          "a held SIGRTMIN sent to thread T: not another thread's sigtimedwait's, T's");

    /* Finding 5: raise keeps at most the pool less the kernel's queue
     * (64): what the kernel delivered and libc must keep - here five
     * deferred SIGRTMIN - still has an entry each. */
    sigprocmask(SIG_BLOCK, &rtmin2, NULL);
    int raised = 0;
    errno = 0;
    while (raised < 200 && raise(SIGRTMIN + 2) == 0)
        raised++;
    int refused = errno == EAGAIN;
    infos_seen = 0;
    rt2_seen = 0;
    __taaj_signals_wait_test(1);
    int sent = 0;
    for (int i = 0; i < 5; i++)
        sent += sigqueue(getpid(), SIGRTMIN, int_value(i)) == 0;
    __taaj_signals_wait_test(0);
    delivered = infos_after(5);
    int in_order = 1;
    for (int i = 0; i < 5; i++)
        in_order &= info_signals[i] == SIGRTMIN && info_values[i] == i;
    sigprocmask(SIG_SETMASK, &old, NULL);
    for (int i = 0; i < 200 && rt2_seen < raised; i++)
        usleep(10000);
    check(refused && raised > 0 && raised <= 64 && sent == 5 && delivered == 5 && in_order && rt2_seen == raised,
          "raise refused past 64 kept: 5 deferred SIGRTMIN after still each run, in order");

    /* Finding 8: kill of a real-time signal with the kernel's queue
     * full is not refused - SI_USER merges, as on Linux - and is taken
     * once. */
    sigprocmask(SIG_BLOCK, &rt34, NULL);
    int filled = 0;
    while (filled < 1000 && sigqueue(getpid(), SIGRTMIN + 3, int_value(filled)) == 0)
        filled++;
    int full = errno == EAGAIN;
    errno = 0;
    int killed = kill(getpid(), SIGRTMIN + 4);
    int kill_errno = errno;
    struct timespec none = {0, 0};
    siginfo_t info;
    int got3 = 0, got4 = 0, got;
    while ((got = sigtimedwait(&rt34, &info, &none)) > 0) {
        got3 += got == SIGRTMIN + 3;
        got4 += got == SIGRTMIN + 4;
    }
    sigprocmask(SIG_SETMASK, &old, NULL);
    check(full && filled >= 32 && killed == 0 && kill_errno == 0 && got3 == filled && got4 == 1,
          "kill of a real-time signal with the queue full: not refused, and taken once");

    sigaction(SIGUSR1, &old_usr1, NULL);
    sigaction(SIGRTMIN, &old_rt, NULL);
    sigaction(SIGRTMIN + 2, &old_rt2, NULL);
    alarm(0);
}

/* TheJat-WSL's review of sigqueue-1's second round (mail 356): a
 * signal kept for a thread with no entry free is sent on to that
 * thread, not counted past `slots`; a kill of a real-time signal with
 * records of it queued is delivered, after them; what libc kept runs
 * before what the kernel held. */
void __taaj_signal_refuse(int refuse);
int __taaj_signal_handing_off(void);
unsigned __taaj_signal_waits_begun(void);

static volatile int refuser_step;
static volatile int64_t refuser_target;
static volatile int rt3_seen;
/* The step of finding 1's check that did not come in time, if one did
 * not: said as the check fails. */
static const char *volatile step_missed;

static void on_rt3(int signal)
{
    (void)signal;
    rt3_seen++;
}

/* Finding 1's check waits on its steps, never a fixed sleep (TheJat-WSL's
 * review, mail 360): each wait is a poll of what the step changes, for
 * at most five seconds of the clock - not a count of sleeps, which
 * test64's load stretches. `what` is said if it does not come. Polled
 * with usleep: the main thread must come back to user mode to be given
 * a signal (each usleep's end). */
#define STEP_WAIT_NS 5000000000LL
static int step_waited(int done, long long since, const char *what)
{
    if (done)
        return 1;
    if (now_ns(CLOCK_MONOTONIC) - since < STEP_WAIT_NS)
        return 0;
    if (!step_missed)
        step_missed = what;
    return 1;
}

/* Waits for `*step` to reach `at`. */
static void step_reaches(volatile int *step, int at, const char *what)
{
    long long since = now_ns(CLOCK_MONOTONIC);
    while (!step_waited(*step >= at, since, what))
        usleep(1000);
}

/* Waits for a hand-off to have begun since `before` was read: libc's
 * count of hand-offs begun (`__taaj_signal_waits_begun`), which only
 * rises. Not "a thread is in a hand-off now" (`__taaj_signal_handing_off`):
 * a hand-off lasts at most 200 ms, and under boot64-test's load this
 * thread slept past a whole one and waited 5 s for it (TheJat-WSL's
 * boot of full-m4b, mail 367; sigqueue-check-1). */
static void hand_off_begins(unsigned before, const char *what)
{
    long long since = now_ns(CLOCK_MONOTONIC);
    while (!step_waited(__taaj_signal_waits_begun() != before, since, what))
        usleep(1000);
}

/* Waits for SIGRTMIN's handler to have run. */
static void handler_runs(const char *what)
{
    long long since = now_ns(CLOCK_MONOTONIC);
    while (!step_waited(infos_seen >= 1, since, what))
        usleep(10000);
}

/* Takes SIGRTMIN and SIGRTMIN+3 in libc's mask, but refuses the
 * kernel's signals (as a thread in a hand-off does) until the end: so
 * the main thread takes every send, while libc sees this one as a
 * thread that would take them. */
static void *refuser(void *unused)
{
    (void)unused;
    sigset_t both, rtmin;
    sigemptyset(&both);
    sigaddset(&both, SIGRTMIN);
    sigaddset(&both, SIGRTMIN + 3);
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    pthread_sigmask(SIG_UNBLOCK, &both, NULL);
    refuser_target = __taaj_signal_target(__taaj_signal_slot());
    __taaj_signal_refuse(1);
    /* Read before the main thread can start its hand-off (it waits for
     * step 1 first); its 140 sends of SIGRTMIN+3 are kept for itself,
     * blocked, and start none. */
    unsigned before = __taaj_signal_waits_begun();
    refuser_step = 1;
    step_reaches(&refuser_step, 2, "the main thread's 140 sends of SIGRTMIN+3");
    /* The main thread hands SIGRTMIN on to this one now (it was a fixed
     * 100 ms sleep). Blocked, the hand-off gives up (no thread would
     * take it), and the kernel holds the signal it sent again. (A
     * hand-off that ran out of time first ends the same way, taken
     * back - and the next, of the same signal, is waited for.) */
    hand_off_begins(before, "the main thread's hand-off of SIGRTMIN to the refusing thread");
    pthread_sigmask(SIG_BLOCK, &rtmin, NULL);
    refuser_step = 3;
    step_reaches(&refuser_step, 4, "the end of the main thread's hand-off");
    /* Unblocked: the hold ends, the main thread takes it back (this one
     * still refuses) and keeps it for this one - with every entry in
     * use, as its bit alone - which takes it at once: so the main
     * thread takes it out again and sends it on, to this thread - which
     * refuses it, and the main thread hands it on: that hand-off is the
     * step waited for (it was a fixed 300 ms sleep). Only then does
     * this one take signals again. */
    /* Or the other way, as correct (m4-all-1's first test64: three
     * boots waited 5 s here): the main thread's first hand-off ended
     * before this block was held in the kernel - it sees `blocked`
     * stored first, in sigprocmask, and gives up - or it ran out of
     * time; the kernel gave the signal back to the main thread, which
     * kept it for this one as its bit alone, not sent on while blocked.
     * Then this unblock runs it here, from this thread's own pending set
     * (deliver_pending): no second hand-off. Either way it is the
     * finding's path - kept for T as its bit alone, run on T - and the
     * check below sees the same: T's handler, SI_TKILL, value 0. Which
     * way it went is said. */
    sigset_t kept;
    sigpending(&kept);
    int was_kept_here = sigismember(&kept, SIGRTMIN);
    before = __taaj_signal_waits_begun();
    pthread_sigmask(SIG_UNBLOCK, &rtmin, NULL);
    long long since = now_ns(CLOCK_MONOTONIC);
    while (!step_waited(__taaj_signal_waits_begun() != before || infos_seen >= 1, since,
                        "the main thread's hand-off of SIGRTMIN sent on as its bit alone, or its run here"))
        usleep(1000);
    printf("clib: finding 1: %s\n", infos_seen >= 1 ? (was_kept_here ? "kept for this thread while it blocked it, run here as it unblocked"
                                                                       : "run here as it unblocked")
                                                   : "sent on as its bit alone, by a second hand-off");
    __taaj_signal_refuse(0);
    handler_runs("SIGRTMIN's handler on the refusing thread");
    return NULL;
}

static void signal_queues_third(void)
{
    alarm(60);
    struct sigaction action = {0}, counting = {0}, old_rt, old_rt3;
    action.sa_sigaction = on_info;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGRTMIN, &action, &old_rt);
    counting.sa_handler = on_rt3;
    sigaction(SIGRTMIN + 3, &counting, &old_rt3);
    sigset_t rtmin, rt3, old;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    sigemptyset(&rt3);
    sigaddset(&rt3, SIGRTMIN + 3);
    sigprocmask(SIG_SETMASK, NULL, &old);

    /* Finding 1: a signal kept for thread T with no entry of libc's
     * pool free - its bit alone - and taken out again by another thread
     * to send on to T, which would take it. It said "the process"
     * (TO_PROCESS, -1), and its send counted it in slot 0xffff, far
     * past libc's 64 slots; and it ran as the process's (si_code
     * SI_USER, libc's guess). The pool is filled with SIGRTMIN+3 sent
     * marked for this thread, which blocks it (each kept for it: an
     * entry the kernel delivered cannot be refused). */
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    sigprocmask(SIG_BLOCK, &rt3, NULL);
    infos_seen = 0;
    rt3_seen = 0;
    refuser_step = 0;
    step_missed = NULL;
    pthread_t refusing;
    int made = pthread_create(&refusing, NULL, refuser, NULL) == 0, sent = 0, queued = 0;
    if (made) {
        step_reaches(&refuser_step, 1, "the refusing thread's start");
        int64_t mine = __taaj_signal_target(__taaj_signal_slot());
        for (int i = 0; i < 140; i++) {
            struct taaj_info_test own = {(uint32_t)(SIGRTMIN + 3), SI_TKILL, (uint32_t)getpid(), 0,
                                         (int64_t)(1ULL << 62) | mine, i};
            sent += __taaj_signal_queue_self(&own) == 0;
        }
        refuser_step = 2;
        struct taaj_info_test for_it = {(uint32_t)SIGRTMIN, SI_TKILL, (uint32_t)getpid(), 0,
                                        (int64_t)(1ULL << 62) | refuser_target, 55};
        queued = __taaj_signal_queue_self(&for_it) == 0;
        /* Its hand-off has ended as the send returns. */
        step_reaches(&refuser_step, 3, "the refusing thread's block of SIGRTMIN");
        refuser_step = 4;
        /* Not pthread_join's sleep: this thread must come back to user
         * mode (each usleep's end) to be given the signal the hold kept,
         * before the refuser takes signals again. */
        handler_runs("SIGRTMIN's handler, as the main thread waits");
        pthread_join(refusing, NULL);
    }
    struct timespec none = {0, 0};
    siginfo_t info;
    int drained = 0;
    while (sigtimedwait(&rt3, &info, &none) == SIGRTMIN + 3)
        drained++;
    sigprocmask(SIG_SETMASK, &old, NULL);
    usleep(20000);
    /* Its info is libc's guess for a thread's own (SI_TKILL, value 0):
     * the pool was full, so the value 55 had nowhere to be kept. */
    if (step_missed)
        printf("clib: finding 1's check: %s did not come within 5 s\n", step_missed);
    check(!step_missed && made && sent == 140 && queued && drained > 0 && rt3_seen == 0 && infos_seen == 1 &&
              pthread_equal(info_threads[0], refusing) && info_codes[0] == SI_TKILL && info_values[0] == 0,
          "a signal kept for thread T as its bit alone (pool full): sent on to T, run there as its own");

    /* Finding 2: a kill of SIGRTMIN with the kernel's queue full of
     * sigqueue's SIGRTMIN is queued past the limit and delivered after
     * them, SI_USER with this pid. It merged into the bit, which the
     * last record then cleared: the kill was lost. */
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    infos_seen = 0;
    int filled = 0;
    errno = 0;
    while (filled < 1000 && sigqueue(getpid(), SIGRTMIN, int_value(filled)) == 0)
        filled++;
    int full = errno == EAGAIN;
    int killed = kill(getpid(), SIGRTMIN) == 0;
    int during = infos_seen;
    sigprocmask(SIG_SETMASK, &old, NULL);
    int delivered = infos_after(filled + 1);
    usleep(50000);
    int in_order = 1;
    int first_wrong = -1;
    for (int i = 0; i < filled && i < INFOS_KEPT; i++) {
        int right = info_signals[i] == SIGRTMIN && info_values[i] == i && info_codes[i] == SI_QUEUE;
        if (!right && first_wrong < 0)
            first_wrong = i;
        in_order &= right;
    }
    /* What it saw, if it fails: it failed once in m4-all-1's first test64
     * (clib built by tcc, both CPUs) with no word of which part. */
    if (!(full && filled >= 32 && filled < INFOS_KEPT && killed && during == 0 && delivered == filled + 1 &&
          infos_seen == filled + 1 && in_order && info_codes[filled] == SI_USER && info_pids[filled] == getpid())) {
        printf("clib: finding 2: full %d, filled %d, killed %d, during %d, delivered %d, seen %d, last code %d pid %d",
               full, filled, killed, during, delivered, (int)infos_seen, filled < INFOS_KEPT ? info_codes[filled] : -1,
               filled < INFOS_KEPT ? (int)info_pids[filled] : -1);
        if (first_wrong >= 0)
            printf("; the first out of order: %d (signal %d, value %d, code %d)", first_wrong, info_signals[first_wrong],
                   (int)info_values[first_wrong], info_codes[first_wrong]);
        printf("\n");
    }
    check(full && filled >= 32 && filled < INFOS_KEPT && killed && during == 0 && delivered == filled + 1 &&
              infos_seen == filled + 1 && in_order && info_codes[filled] == SI_USER && info_pids[filled] == getpid(),
          "sigqueue(SIGRTMIN) till the queue is full, then kill(SIGRTMIN): every one delivered, the kill last, SI_USER");

    /* Finding 3: raise (kept by libc for this thread), then sigqueue
     * (held by the kernel): unblocked, the raise first. The kernel was
     * told first, and its held send ran before libc's older one. */
    sigprocmask(SIG_BLOCK, &rtmin, NULL);
    infos_seen = 0;
    int raised = raise(SIGRTMIN) == 0;
    queued = sigqueue(getpid(), SIGRTMIN, int_value(2)) == 0;
    during = infos_seen;
    sigprocmask(SIG_SETMASK, &old, NULL);
    delivered = infos_after(2);
    usleep(20000);
    check(raised && queued && during == 0 && delivered == 2 && infos_seen == 2 && info_codes[0] == SI_TKILL &&
              info_codes[1] == SI_QUEUE && info_values[1] == 2,
          "blocked SIGRTMIN: raise, then sigqueue: unblocked, the raise's handler first");

    sigaction(SIGRTMIN, &old_rt, NULL);
    sigaction(SIGRTMIN + 3, &old_rt3, NULL);
    alarm(0);
}

/* sigqueue-2: the value whose handler queues one more SIGRTMIN, with
 * the value 3 (-1: none). */
static volatile int send_once_from = -1;

static void on_info_send_once(int signal, siginfo_t *info, void *context)
{
    on_info(signal, info, context);
    if (info->si_value.sival_int == send_once_from) {
        send_once_from = -1;
        sigqueue(getpid(), SIGRTMIN, int_value(3));
    }
}

/* The first `count` infos: SIGRTMIN, SI_QUEUE, values 0, 1, 2, ... */
static int rt_in_order(int count)
{
    for (int i = 0; i < count; i++)
        if (info_signals[i] != SIGRTMIN || info_values[i] != i || info_codes[i] != SI_QUEUE)
            return 0;
    return 1;
}

/* The order seen, for a failure's line. */
static void say_rt_order(const char *what, int count)
{
    printf("clib: %s: %d seen:", what, (int)infos_seen);
    for (int i = 0; i < count && i < INFOS_KEPT; i++)
        printf(" %d", (int)info_values[i]);
    printf("\n");
}

/* mem-fast-2: malloc and free on threads that are not the C library's
 * (the taaj crate's, as posix_spawn's forwarding thread: no record of
 * their own), two at once and this thread too. Before, such a thread
 * used the main thread's cache, unlocked. */
int __taaj_test_foreign_malloc(int rounds);

static void foreign_mallocs(void)
{
    int wrong = __taaj_test_foreign_malloc(200000);
    if (wrong != 0)
        printf("clib: foreign_mallocs: %d wrong\n", wrong);
    check(wrong == 0, "malloc and free on two threads not the C library's and the main thread at once");
}

/* sigqueue-2 (MaK-WSL's mail 512, finding 2's new line): real-time
 * signals out of order, two ways. */
static void signal_queues_fourth(void)
{
    alarm(60);
    struct sigaction action = {0}, old_rt;
    action.sa_sigaction = on_info_send_once;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGRTMIN, &action, &old_rt);
    sigset_t rtmin, old;
    sigemptyset(&rtmin);
    sigaddset(&rtmin, SIGRTMIN);
    sigprocmask(SIG_UNBLOCK, &rtmin, &old);

    /* Deferred ones first: three SIGRTMIN come while this thread is
     * where no handler may run; the first one's handler queues a
     * fourth. Its handler's end told the kernel, which delivered the
     * fourth at once - run before the second and third, still deferred
     * (0 3 1 2). */
    send_once_from = -1;
    infos_seen = 0;
    __taaj_signals_wait_test(1);
    int queued = 0;
    for (int i = 0; i < 3; i++)
        queued += sigqueue(getpid(), SIGRTMIN, int_value(i)) == 0;
    int during = infos_seen;
    send_once_from = 0;
    __taaj_signals_wait_test(0);
    int delivered = infos_after(4);
    usleep(20000);
    int ok = queued == 3 && during == 0 && delivered == 4 && infos_seen == 4 && rt_in_order(4);
    if (!ok)
        say_rt_order("deferred, then one queued by the first's handler", 4);
    check(ok, "3 SIGRTMIN deferred, a fourth queued by the first's handler: run 0 1 2 3");

    /* The entry's window: a real-time signal the kernel has just
     * delivered is not blocked until the library's entry tells it so,
     * and an interrupt there delivered the next on top - its handler
     * first (the 5 queued SIGRTMIN ran 1 2 3 4 0 on AArch64; finding
     * 2's 49th of 64 after the kill). Rarely hit once; so 300 rounds of
     * 8, each queued while blocked and delivered as it is unblocked. */
    action.sa_sigaction = on_info;
    sigaction(SIGRTMIN, &action, NULL);
    int rounds = 300, wrong = 0;
    for (int round = 0; round < rounds; round++) {
        sigprocmask(SIG_BLOCK, &rtmin, NULL);
        infos_seen = 0;
        int sent = 0;
        for (int i = 0; i < 8; i++)
            sent += sigqueue(getpid(), SIGRTMIN, int_value(i)) == 0;
        sigprocmask(SIG_UNBLOCK, &rtmin, NULL);
        int got = infos_after(8);
        if (sent != 8 || got != 8 || !rt_in_order(8)) {
            if (wrong == 0) {
                char what[64];
                snprintf(what, sizeof what, "round %d of 8 SIGRTMIN", round);
                say_rt_order(what, 8);
            }
            wrong++;
        }
    }
    if (wrong != 0)
        printf("clib: %d of %d rounds of 8 SIGRTMIN out of order\n", wrong, rounds);
    check(wrong == 0, "300 rounds of 8 SIGRTMIN queued while blocked: each run in order as it is unblocked");

    sigaction(SIGRTMIN, &old_rt, NULL);
    sigprocmask(SIG_SETMASK, &old, NULL);
    alarm(0);
}

/* SIGCHLD's info at a child's stop and continue (K45's last piece,
 * TheJat-WSL's mail 345): CLD_STOPPED and CLD_CONTINUED with the
 * child's pid; with SA_NOCLDSTOP none; CLD_KILLED at its end. */
static void child_infos(void)
{
    int output, status;
    pid_t child = start_job_child("wait", &output, NULL);
    if (child <= 0) {
        skip(5, "SIGCHLD's info at stops", "this program may not start programs");
        return;
    }
    alarm(60);
    struct sigaction action = {0}, old;
    action.sa_sigaction = on_info;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGCHLD, &action, &old);
    usleep(300000); /* a SIGCHLD from an earlier child lands first */
    infos_seen = 0;
    kill(child, SIGSTOP);
    waitpid(child, &status, WUNTRACED);
    infos_after(1);
    kill(child, SIGCONT);
    waitpid(child, &status, WCONTINUED);
    check(infos_after(2) == 2 && info_signals[0] == SIGCHLD && info_codes[0] == CLD_STOPPED && info_pids[0] == child &&
              info_statuses[0] == SIGSTOP && info_codes[1] == CLD_CONTINUED && info_pids[1] == child &&
              info_statuses[1] == SIGCONT,
          "SA_SIGINFO SIGCHLD: CLD_STOPPED, then CLD_CONTINUED, with the child's pid");
    usleep(300000);

    action.sa_flags = SA_SIGINFO | SA_NOCLDSTOP;
    sigaction(SIGCHLD, &action, NULL);
    infos_seen = 0;
    kill(child, SIGSTOP);
    waitpid(child, &status, WUNTRACED);
    kill(child, SIGCONT);
    waitpid(child, &status, WCONTINUED);
    usleep(300000);
    check(infos_seen == 0, "SA_SIGINFO with SA_NOCLDSTOP: no SIGCHLD at a stop or a continue");
    check(kill(child, SIGKILL) == 0 && waitpid(child, &status, 0) == child && infos_after(1) == 1 &&
              info_codes[0] == CLD_KILLED && info_pids[0] == child && info_statuses[0] == SIGKILL,
          "its end: CLD_KILLED, SIGKILL, the child's pid");
    /* Waited for, it is no process of this one's any more (TheJat-WSL's
     * review of sigqueue-1, mail 350): ESRCH, as POSIX has it. */
    errno = 0;
    check(kill(child, SIGTERM) == -1 && errno == ESRCH, "kill to a child that ended and was waited for: ESRCH");
    errno = 0;
    check(sigqueue(child, SIGUSR1, int_value(1)) == -1 && errno == ESRCH, "sigqueue to it: ESRCH");
    sigaction(SIGCHLD, &old, NULL);
    close(output);
    alarm(0);
}

/* A file in clibq with a typed rating (fs_attr.h): its descriptor
 * closed again. */
static int rated(const char *path, int32_t rating)
{
    int fd = open(path, O_CREAT | O_RDWR, 0644);
    int ok = fd >= 0 && fs_write_attr(fd, "clibrating", B_INT32_TYPE, 0, &rating, sizeof rating) == (ssize_t)sizeof rating;
    if (fd >= 0)
        close(fd);
    return ok;
}

/* The names a query (or an attribute or index DIR) reads, joined by
 * spaces, into `out`. */
static const char *names_of(DIR *dir, char *out, size_t size)
{
    out[0] = 0;
    for (struct dirent *e; dir != NULL && (e = readdir(dir)) != NULL;) {
        if (out[0])
            strncat(out, " ", size - strlen(out) - 1);
        strncat(out, e->d_name, size - strlen(out) - 1);
    }
    return out;
}

/* Attributes with their types, indexes and queries (fs_attr.h,
 * fs_index.h, fs_query.h: J112, J113, after Haiku's): a value's type
 * kept and read back, an index made and listed, a query answered from
 * it - and one kept open, told what starts and stops matching, and
 * ended when its index goes. */
static void queries(void)
{
    char got[256], path[256];
    struct attr_info attr;
    struct index_info index;
    struct query_update update;
    fs_remove_index(".", "clibrating"); /* a run before that stopped halfway */
    check(mkdir("clibq", 0755) == 0 && mkdir("clibq/sub", 0755) == 0, "a directory for queries");
    check(rated("clibq/a", 5) && rated("clibq/b", 1) && rated("clibq/sub/c", 7), "fs_write_attr: three int32 ratings");

    int fd = open("clibq/a", O_RDWR);
    check(fs_stat_attr(fd, "clibrating", &attr) == 0 && attr.type == B_INT32_TYPE && attr.size == 4, "fs_stat_attr: its type and size");
    int32_t rating = 0;
    check(fs_read_attr(fd, "clibrating", B_INT32_TYPE, 0, &rating, sizeof rating) == 4 && rating == 5, "fs_read_attr");
    check(fs_write_attr(fd, "clibnote", B_STRING_TYPE, 0, "ab", 2) == 2 && fs_write_attr(fd, "clibnote", B_STRING_TYPE, 2, "cd", 2) == 2 &&
              fs_read_attr(fd, "clibnote", 0, 1, got, sizeof got) == 3 && memcmp(got, "bcd", 3) == 0,
          "fs_write_attr at a position: written into the value; fs_read_attr from one");
    check(getxattr("clibq/a", "clibnote", got, sizeof got) == 4, "sys/xattr.h sees the same attributes");
    errno = 0;
    check(fs_write_attr(fd, "clibrating", B_INT32_TYPE, 0, "xy", 2) == -1 && errno == EINVAL, "two bytes are not an int32: EINVAL");
    DIR *attrs = fs_fopen_attr_dir(fd);
    check(strcmp(names_of(attrs, got, sizeof got), "clibnote clibrating") == 0, "fs_fopen_attr_dir: the names");
    if (attrs)
        fs_close_attr_dir(attrs);
    check(fs_remove_attr(fd, "clibnote") == 0, "fs_remove_attr");
    errno = 0;
    check(fs_remove_attr(fd, "clibnote") == -1 && errno == ENOENT, "fs_remove_attr of none: ENOENT");
    close(fd);

    check(fs_create_index(".", "clibrating", B_INT32_TYPE, 0) == 0, "fs_create_index");
    errno = 0;
    check(fs_create_index(".", "clibrating", B_INT32_TYPE, 0) == -1 && errno == EEXIST, "fs_create_index again: EEXIST");
    errno = 0;
    check(fs_create_index(".", "clibblob", B_RAW_TYPE, 0) == -1 && errno == EINVAL, "an index of raw values: EINVAL");
    check(fs_stat_index("clibq", "clibrating", &index) == 0 && index.type == B_INT32_TYPE, "fs_stat_index: its type");
    DIR *indexes = fs_open_index_dir("/");
    int listed = 0;
    for (struct dirent *e; indexes != NULL && (e = fs_read_index_dir(indexes)) != NULL;)
        listed += strcmp(e->d_name, "clibrating") == 0;
    check(indexes != NULL && listed == 1 && fs_close_index_dir(indexes) == 0, "fs_open_index_dir lists it");

    DIR *q = fs_open_query("clibq", "clibrating > 3", 0);
    struct dirent *first = q ? fs_read_query(q) : NULL;
    check(first != NULL && strcmp(first->d_name, "a") == 0 && get_path_for_dirent(first, path, sizeof path) == 0 &&
              strcmp(path, "/clibq/a") == 0,
          "fs_open_query, fs_read_query, get_path_for_dirent");
    errno = 0;
    check(first != NULL && get_path_for_dirent(first, path, 4) == -1 && errno == ERANGE, "get_path_for_dirent into too little: ERANGE");
    struct dirent *second = q ? fs_read_query(q) : NULL;
    check(second != NULL && strcmp(second->d_name, "sub/c") == 0 && fs_read_query(q) == NULL, "and the one below, then the end");
    if (q)
        fs_close_query(q);
    check(strcmp(names_of(q = fs_open_query("clibq/sub", "clibrating >= 1 && name == \"c\"", 0), got, sizeof got), "c") == 0,
          "a query of a directory below: what is under it, by name too");
    if (q)
        fs_close_query(q);
    errno = 0;
    check(fs_open_query("clibq", "clibrating >", 0) == NULL && errno == EINVAL, "not a query: EINVAL");
    errno = 0;
    check(fs_open_query("clibq", "clibnone == 1", 0) == NULL && errno == ENOTSUP, "nothing indexed answers it: ENOTSUP");
    errno = 0;
    check(fs_open_query("clibq/a", "clibrating > 3", 0) == NULL && errno == ENOTDIR, "a query of a file: ENOTDIR");

    DIR *live = fs_open_query("clibq", "clibrating > 3", B_LIVE_QUERY);
    check(strcmp(names_of(live, got, sizeof got), "a sub/c") == 0, "a live query: what matches when it is opened");
    check(live != NULL && fs_read_query_update(live, &update, 0) == 0, "then no change until there is one");
    check(rated("clibq/b", 9) && live != NULL && fs_read_query_update(live, &update, 3000) == 1 &&
              update.opcode == B_ENTRY_CREATED && strcmp(update.path, "b") == 0,
          "a value into range: B_ENTRY_CREATED");
    check(rated("clibq/a", 0) && live != NULL && fs_read_query_update(live, &update, 3000) == 1 &&
              update.opcode == B_ENTRY_REMOVED && strcmp(update.path, "a") == 0,
          "a value out of range: B_ENTRY_REMOVED");
    check(unlink("clibq/sub/c") == 0 && live != NULL && fs_read_query_update(live, &update, 3000) == 1 &&
              update.opcode == B_ENTRY_REMOVED && strcmp(update.path, "sub/c") == 0,
          "a file removed: B_ENTRY_REMOVED");
    q = fs_open_query("clibq", "clibrating > 3", 0);
    errno = 0;
    check(q != NULL && fs_read_query_update(q, &update, 0) == -1 && errno == EINVAL, "fs_read_query_update of a query not live: EINVAL");
    if (q)
        fs_close_query(q);
    check(fs_remove_index("clibq", "clibrating") == 0, "fs_remove_index");
    check(rated("clibq/b", 8) && live != NULL && fs_read_query_update(live, &update, 3000) == 1 && update.opcode == B_QUERY_ENDED,
          "its index gone: B_QUERY_ENDED");
    if (live)
        fs_close_query(live);
    errno = 0;
    check(fs_remove_index("clibq", "clibrating") == -1 && errno == ENOENT, "fs_remove_index of none: ENOENT");

    unlink("clibq/a");
    unlink("clibq/b");
    rmdir("clibq/sub");
    check(rmdir("clibq") == 0, "the query's directory is gone again");
}

/* What CMake's libuv asked of the library (K263, cmake-1): getrusage;
 * the socket message types and their CMSG macros, as Linux lays them
 * out; sendmsg's refusal of control data. (socketpair: socket_pairs.) */
/* What cargo's crates asked of the library (K261, cargo-1): POSIX's
 * threads said in unistd.h (libgit2), and sigwait (libgit2: a pending
 * SIGPIPE taken). */
static int waited_handler_ran;
static void waited_handler(int signal)
{
    (void)signal;
    waited_handler_ran = 1;
}

/* ---- locks (locks-1) ---- */

#define LOCKED_FILE "clib-locks.tmp"

/* A record lock's request; its result, or -1 with errno. */
static int record(int fd, int command, short type, long start, long length, struct flock *out)
{
    struct flock lock = {.l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = length};
    int result = fcntl(fd, command, &lock);
    if (out)
        *out = lock;
    return result;
}

/* The child of the lock checks: told what to do in argv[2] (and, for
 * probe and try, the range in argv[3] and argv[4]), it says how it went
 * on its standard output. */
static long probe_start, probe_length;

static int lock_child(const char *what)
{
    int fd = open(LOCKED_FILE, O_RDWR);
    if (fd < 0)
        return 2;
    if (strcmp(what, "flock") == 0) {
        /* The parent holds the file: not now; then, waiting, when it lets go. */
        if (flock(fd, LOCK_EX | LOCK_NB) == -1 && errno == EWOULDBLOCK)
            write(1, "b", 1);
        if (flock(fd, LOCK_EX) == 0)
            write(1, "g", 1);
        return 0;
    }
    if (strcmp(what, "deadlock") == 0) {
        /* Byte 1 is the child's; then it waits for byte 0, the parent's. */
        if (record(fd, F_SETLK, F_WRLCK, 1, 1, NULL) == 0)
            write(1, "h", 1);
        if (record(fd, F_SETLKW, F_WRLCK, 0, 1, NULL) == 0)
            write(1, "w", 1);
        else if (errno == EDEADLK)
            write(1, "d", 1);
        return 0;
    }
    if (strcmp(what, "probe") == 0 || strcmp(what, "try") == 0) {
        /* F_GETLK (probe) or F_SETLK (try) of a write lock over
         * PROBE_START, PROBE_LENGTH bytes: what it found, as a line. */
        struct flock lock = {.l_type = F_WRLCK, .l_whence = SEEK_SET, .l_start = probe_start, .l_len = probe_length};
        char line[64];
        if (strcmp(what, "try") == 0) {
            int got = fcntl(fd, F_SETLK, &lock);
            snprintf(line, sizeof line, "%s\n", got == 0 ? "locked" : errno == EAGAIN ? "EAGAIN" : "error");
        } else if (fcntl(fd, F_GETLK, &lock) != 0) {
            snprintf(line, sizeof line, "error\n");
        } else {
            snprintf(line, sizeof line, "%c %ld %ld %d\n", lock.l_type == F_UNLCK ? 'U' : lock.l_type == F_WRLCK ? 'W' : 'R',
                     lock.l_start, lock.l_len, lock.l_pid);
        }
        write(1, line, strlen(line));
        return 0;
    }
    if (strcmp(what, "lockf-test") == 0) {
        lseek(fd, 0, SEEK_SET);
        errno = 0;
        write(1, lockf(fd, F_TEST, 0) == -1 && errno == EACCES ? "e" : "o", 1);
        return 0;
    }
    if (strcmp(what, "hold-both") == 0) {
        /* Holds the file both ways, says so, and keeps it 3 s. */
        if (flock(fd, LOCK_EX) == 0 && record(fd, F_SETLK, F_WRLCK, 0, 1, NULL) == 0)
            write(1, "l", 1);
        struct timespec three = {3, 0};
        nanosleep(&three, NULL);
        return 0;
    }
    if (strcmp(what, "hold") == 0) {
        /* Holds bytes 0..9, says so, and ends without letting go. */
        if (record(fd, F_SETLK, F_WRLCK, 0, 10, NULL) == 0)
            write(1, "l", 1);
        return 0;
    }
    return 3;
}

/* Starts clib itself (its own file: /proc/self/exe) with `what`, its
 * output into a pipe; -1 if this program may not start programs. */
static pid_t start_lock_child_range(const char *what, long start, long length, int *output);

static pid_t start_lock_child(const char *what, int *output)
{
    return start_lock_child_range(what, 0, 0, output);
}

static pid_t start_lock_child_range(const char *what, long start, long length, int *output)
{
    char from[24], count[24];
    snprintf(from, sizeof from, "%ld", start);
    snprintf(count, sizeof count, "%ld", length);
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0)
        return -1;
    self[named] = '\0';
    int ends[2];
    if (pipe(ends) != 0)
        return -1;
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, ends[1], 1);
    char *argv[] = {self, "lock-child", (char *)what, from, count, NULL};
    pid_t child = -1;
    int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(ends[1]);
    if (error != 0) {
        close(ends[0]);
        return -1;
    }
    *output = ends[0];
    return child;
}

/* Runs a child with `what` over start, length; its line, or "" if it
 * could not be started. */
static const char *ask_child(const char *what, long start, long length)
{
    static char line[64];
    line[0] = '\0';
    int output;
    pid_t child = start_lock_child_range(what, start, length, &output);
    if (child <= 0)
        return line;
    size_t have = 0;
    ssize_t n;
    while (have < sizeof line - 1 && (n = read(output, line + have, sizeof line - 1 - have)) > 0)
        have += (size_t)n;
    line[have] = '\0';
    int status;
    waitpid(child, &status, 0);
    close(output);
    return line;
}

static volatile int lock_alarms;
static void lock_alarm(int signal)
{
    (void)signal;
    lock_alarms++;
}

static long milliseconds_now(void)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec * 1000L + now.tv_nsec / 1000000;
}

static void locks(void)
{
    int fd = open(LOCKED_FILE, O_RDWR | O_CREAT | O_TRUNC, 0644);
    int other = open(LOCKED_FILE, O_RDWR);
    check(fd >= 0 && other >= 0 && write(fd, "0123456789abcdef", 16) == 16, "a file to lock, open twice");

    /* flock: two opens are two owners; a dup is the same one. */
    check(flock(fd, LOCK_SH) == 0 && flock(other, LOCK_SH | LOCK_NB) == 0, "flock: two shared locks");
    errno = 0;
    check(flock(other, LOCK_EX | LOCK_NB) == -1 && errno == EWOULDBLOCK, "flock: exclusive refused while another shares it");
    check(flock(other, LOCK_UN) == 0 && flock(fd, LOCK_EX | LOCK_NB) == 0, "flock: exclusive once the other let go");
    int copy = dup(fd);
    check(flock(copy, LOCK_EX | LOCK_NB) == 0, "flock: a dup holds the same lock");
    errno = 0;
    check(flock(other, LOCK_SH | LOCK_NB) == -1 && errno == EWOULDBLOCK, "flock: and keeps others out");
    close(fd);
    errno = 0;
    check(flock(other, LOCK_SH | LOCK_NB) == -1 && errno == EWOULDBLOCK, "flock: held while any descriptor of it is open");
    close(copy);
    check(flock(other, LOCK_EX | LOCK_NB) == 0 && flock(other, LOCK_UN) == 0, "flock: let go with its last descriptor");
    errno = 0;
    check(flock(-1, LOCK_SH) == -1 && errno == EBADF, "flock of no descriptor: EBADF");

    /* fcntl's record locks are the process's (POSIX): two descriptors of
     * one program are one owner, never in each other's way. What another
     * program sees, a child says (lock_child's "probe" and "try"). */
    fd = open(LOCKED_FILE, O_RDWR);
    struct flock got;
    check(record(fd, F_SETLK, F_WRLCK, 0, 10, NULL) == 0, "F_SETLK: bytes 0..9 to write");
    check(record(other, F_SETLK, F_RDLCK, 5, 2, NULL) == 0, "F_SETLK through another descriptor: the same owner");
    check(record(other, F_GETLK, F_WRLCK, 0, 0, &got) == 0 && got.l_type == F_UNLCK, "F_GETLK: a program's own locks are never in its way");
    check(lockf(other, F_TLOCK, 0) == 0 && lockf(other, F_ULOCK, 0) == 0, "lockf F_TLOCK and F_ULOCK: the whole file, the program's own");
    errno = 0;
    check(record(other, F_SETLK, 7, 0, 1, NULL) == -1 && errno == EINVAL, "F_SETLK of no type: EINVAL");
    check(record(other, F_GETLK, F_UNLCK, 0, 1, NULL) == -1 && errno == EINVAL, "F_GETLK of F_UNLCK: EINVAL");
    record(other, F_SETLK, F_UNLCK, 0, 0, NULL);
    close(fd);

    /* Between two programs. */
    int output;
    check(flock(other, LOCK_EX) == 0, "flock: the parent holds the file");
    pid_t child = start_lock_child("flock", &output);
    if (child > 0) {
        char said = 0;
        check(read(output, &said, 1) == 1 && said == 'b', "two programs: the other is refused while the parent holds it");
        long before_unlock = milliseconds_now();
        struct timespec wait = {0, 200000000};
        nanosleep(&wait, NULL);
        check(flock(other, LOCK_UN) == 0, "the parent lets go");
        said = 0;
        check(read(output, &said, 1) == 1 && said == 'g' && milliseconds_now() - before_unlock >= 150,
              "two programs: the other, waiting, has it once the parent let go");
        int status = 0;
        waitpid(child, &status, 0);
        close(output);
        check(flock(other, LOCK_EX | LOCK_NB) == 0 && flock(other, LOCK_UN) == 0, "and let go when it ended");

        /* Record locks, as another program sees them. */
        int fd2 = open(LOCKED_FILE, O_RDWR);
        check(record(fd2, F_SETLK, F_WRLCK, 0, 10, NULL) == 0, "the parent writes 0..9");
        check(strcmp(ask_child("probe", 5, 1), "W 0 10 -1\n") == 0, "F_GETLK from another program: the whole lock, l_pid -1");
        check(strncmp(ask_child("probe", 10, 5), "U ", 2) == 0, "F_GETLK: nothing in the way after it");
        check(strcmp(ask_child("try", 9, 2), "EAGAIN\n") == 0, "F_SETLK from another program: EAGAIN where one overlaps");
        check(record(fd2, F_SETLK, F_UNLCK, 3, 4, NULL) == 0 && strcmp(ask_child("try", 3, 4), "locked\n") == 0,
              "an unlocked hole is free to another program");
        check(strcmp(ask_child("probe", 0, 0), "W 0 3 -1\n") == 0, "F_GETLK: what is left of the first lock, split");
        /* SEEK_CUR and a negative length: 5..6, from 7 back. */
        lseek(fd2, 7, SEEK_SET);
        struct flock before = {.l_type = F_RDLCK, .l_whence = SEEK_CUR, .l_start = 0, .l_len = -2};
        check(fcntl(fd2, F_SETLK, &before) == 0 && strcmp(ask_child("probe", 5, 2), "R 5 2 -1\n") == 0,
              "F_SETLK from SEEK_CUR with a negative length: the bytes before");
        check(strcmp(ask_child("lockf-test", 0, 0), "e") == 0, "lockf F_TEST from another program: EACCES");
        /* POSIX: a close of any descriptor the program locked through lets
         * go of all its locks on the file. */
        check(record(other, F_GETLK, F_WRLCK, 0, 1, &got) == 0, "the other descriptor asks too");
        close(other);
        check(strncmp(ask_child("probe", 0, 0), "U ", 2) == 0, "closing another descriptor of the file let go of every lock");
        other = fd2;

        /* Byte 0 the parent's before the child starts: else the child
         * could take both and end before the parent asks at all. */
        check(record(other, F_SETLK, F_WRLCK, 0, 1, NULL) == 0, "deadlock: the parent holds byte 0");
        child = start_lock_child("deadlock", &output);
        said = 0;
        check(read(output, &said, 1) == 1 && said == 'h', "deadlock: the child holds byte 1");
        nanosleep(&wait, NULL); /* the child asks for byte 0 meanwhile */
        /* Each now waits for the other: whichever asked second is
         * refused (EDEADLK) - the parent, if the child already waits;
         * else the child, which then ends, and the parent has byte 1. */
        errno = 0;
        int mine = record(other, F_SETLKW, F_WRLCK, 1, 1, NULL);
        int why = errno;
        int refused_here = mine == -1 && why == EDEADLK;
        if (refused_here)
            record(other, F_SETLK, F_UNLCK, 0, 1, NULL);
        said = 0;
        ssize_t heard = read(output, &said, 1);
        static char what[160];
        snprintf(what, sizeof what,
                 "deadlock: of two programs each waiting for the other, one is refused (EDEADLK) and the other has its lock"
                 " (here %d errno %d, the child said %c, %d)", mine, why, said ? said : '-', (int)heard);
        check(heard == 1 && ((refused_here && said == 'w') || (mine == 0 && said == 'd')), what);
        waitpid(child, &status, 0);
        close(output);
        check(record(other, F_SETLK, F_UNLCK, 0, 0, NULL) == 0, "the parent lets go of everything");

        /* A signal's handler cuts a wait short (EINTR, locks-2), and the
         * wait is dropped, never granted: the lock is free to the next.
         * Installed without SA_RESTART (eintr-1): signal() sets it, and
         * then the wait goes on, as on Linux. */
        child = start_lock_child("hold-both", &output);
        said = 0;
        check(read(output, &said, 1) == 1 && said == 'l', "a child holds the file, both ways");
        struct sigaction lock_action = {0};
        lock_action.sa_handler = lock_alarm;
        sigaction(SIGALRM, &lock_action, NULL);
        lock_alarms = 0;
        alarm(1);
        errno = 0;
        long asked = milliseconds_now();
        check(record(other, F_SETLKW, F_WRLCK, 0, 1, NULL) == -1 && errno == EINTR && lock_alarms == 1
                  && milliseconds_now() - asked >= 800,
              "F_SETLKW: a signal's handler cuts the wait short, EINTR");
        alarm(1);
        errno = 0;
        check(flock(other, LOCK_EX) == -1 && errno == EINTR && lock_alarms == 2, "flock: the same");
        signal(SIGALRM, SIG_DFL);
        waitpid(child, &status, 0);
        close(output);
        check(strncmp(ask_child("probe", 0, 1), "U ", 2) == 0, "the child ended: the parent's waits were never granted");
        check(strcmp(ask_child("try", 0, 1), "locked\n") == 0, "the lock is free to the next to take it");
        check(flock(other, LOCK_EX | LOCK_NB) == 0 && flock(other, LOCK_UN) == 0, "and the flock too");

        child = start_lock_child("hold", &output);
        said = 0;
        check(read(output, &said, 1) == 1 && said == 'l', "a child holds 0..9");
        waitpid(child, &status, 0);
        close(output);
        check(record(other, F_SETLK, F_WRLCK, 0, 10, NULL) == 0, "its locks let go when it ended, never unlocked");
    } else {
        flock(other, LOCK_UN);
    }
    close(other);
    unlink(LOCKED_FILE);
}

static void for_cargo(void)
{
#if !defined(_POSIX_THREADS) || _POSIX_THREADS <= 0
    check(0, "_POSIX_THREADS: threads are here");
#else
    check(_POSIX_THREADS == 200809L, "_POSIX_THREADS: threads are here");
#endif
    sigset_t usr1, old;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    signal(SIGUSR1, waited_handler);
    sigprocmask(SIG_BLOCK, &usr1, &old);
    waited_handler_ran = 0;
    raise(SIGUSR1);
    int got = 0;
    check(sigwait(&usr1, &got) == 0 && got == SIGUSR1, "sigwait takes a pending signal");
    sigset_t now;
    sigpending(&now);
    check(!sigismember(&now, SIGUSR1) && !waited_handler_ran, "and it is no longer pending, its handler not run");
    sigset_t alrm;
    sigemptyset(&alrm);
    sigaddset(&alrm, SIGALRM);
    sigprocmask(SIG_BLOCK, &alrm, NULL);
    struct timespec before, after;
    clock_gettime(CLOCK_MONOTONIC, &before);
    alarm(1);
    got = 0;
    check(sigwait(&alrm, &got) == 0 && got == SIGALRM, "sigwait waits for a signal to come");
    clock_gettime(CLOCK_MONOTONIC, &after);
    long waited = (after.tv_sec - before.tv_sec) * 1000 + (after.tv_nsec - before.tv_nsec) / 1000000;
    check(waited >= 900 && waited < 3000, "the alarm's second");
    sigset_t none;
    sigemptyset(&none);
    check(sigwait(&none, &got) == EINVAL, "sigwait of no signal: EINVAL");
    sigprocmask(SIG_SETMASK, &old, NULL);
    signal(SIGUSR1, SIG_DFL);
}

static void for_cmake(void)
{
    struct rusage before, after;
    check(getrusage(RUSAGE_SELF, &before) == 0, "getrusage RUSAGE_SELF");
    volatile unsigned long spin = 0;
    clock_t start = clock();
    while (clock() - start < CLOCKS_PER_SEC / 20)
        spin++;
    check(getrusage(RUSAGE_SELF, &after) == 0, "getrusage again");
    long used = (after.ru_utime.tv_sec - before.ru_utime.tv_sec) * 1000000L + (after.ru_utime.tv_usec - before.ru_utime.tv_usec);
    check(used >= 40000 && after.ru_utime.tv_usec < 1000000, "getrusage: ru_utime grew by the 50 ms the processor spent");
    check(after.ru_stime.tv_sec == 0 && after.ru_stime.tv_usec == 0 && after.ru_maxrss == 0, "getrusage: ru_stime and the counts 0");
    struct rusage children;
    memset(&children, 0xff, sizeof children);
    /* ru_utime is the children's time (J122): whatever they used, a
     * proper timeval; the rest is 0. */
    check(getrusage(RUSAGE_CHILDREN, &children) == 0 && children.ru_utime.tv_sec >= 0 && children.ru_utime.tv_usec >= 0
              && children.ru_utime.tv_usec < 1000000 && children.ru_stime.tv_sec == 0 && children.ru_stime.tv_usec == 0
              && children.ru_nivcsw == 0, "getrusage RUSAGE_CHILDREN: the children's time, the rest 0");
    errno = 0;
    check(getrusage(7, &children) == -1 && errno == EINVAL, "getrusage of something else: EINVAL");

    check(CMSG_LEN(sizeof(int)) == 20 && CMSG_SPACE(sizeof(int)) == 24 && CMSG_SPACE(3 * sizeof(int)) == 32,
          "CMSG_LEN and CMSG_SPACE as on Linux");
    union {
        struct cmsghdr header;
        char room[CMSG_SPACE(sizeof(int)) * 2];
    } control;
    memset(&control, 0, sizeof control);
    struct msghdr message = {0};
    check(CMSG_FIRSTHDR(&message) == NULL, "CMSG_FIRSTHDR of no control data: NULL");
    message.msg_control = control.room;
    message.msg_controllen = sizeof control.room;
    struct cmsghdr *first = CMSG_FIRSTHDR(&message);
    first->cmsg_len = CMSG_LEN(sizeof(int));
    first->cmsg_level = SOL_SOCKET;
    first->cmsg_type = SCM_RIGHTS;
    struct cmsghdr *second = CMSG_NXTHDR(&message, first);
    check(first == (struct cmsghdr *)control.room && (char *)second == control.room + CMSG_SPACE(sizeof(int)),
          "CMSG_NXTHDR: the next header, aligned");
    check((char *)CMSG_DATA(first) == control.room + sizeof(struct cmsghdr), "CMSG_DATA: just after the header");
    second->cmsg_len = CMSG_LEN(sizeof(int));
    check(CMSG_NXTHDR(&message, second) == NULL, "CMSG_NXTHDR after the last: NULL");
    errno = 0;
    check(sendmsg(-1, &message, 0) == -1 && errno == EBADF, "sendmsg with control data on no descriptor: EBADF (webkit-1: it carries descriptors now)");
}

/* ---- socketpair (k264-4) ---- */

/* CPython's asyncio wakes its loop through socket.socketpair() (its
 * "self-pipe"), multiprocessing's duplex Pipe is one: an AF_UNIX
 * SOCK_STREAM pair, made of one channel (sockets.rs). Both ways, send
 * and recv, fstat and the socket options, non-blocking and poll,
 * shutdown and close, the flags, the refusals - and a read waiting on
 * an end while another thread writes on that same end (the socket's
 * lock let go), and more than a channel's queue holds at once. */
static int pair_reader_fd;
static char pair_reader_got[8];
static ssize_t pair_reader_count;
static void *pair_reader(void *unused)
{
    (void)unused;
    pair_reader_count = read(pair_reader_fd, pair_reader_got, sizeof pair_reader_got);
    return NULL;
}
static int pair_bulk_fd;
static size_t pair_bulk_sum;
static void *pair_bulk(void *unused)
{
    (void)unused;
    static unsigned char room[65536];
    for (size_t i = 0; i < sizeof room; i++)
        room[i] = (unsigned char)(i * 7);
    for (int round = 0; round < 4; round++) {
        if (write(pair_bulk_fd, room, sizeof room) != (ssize_t)sizeof room)
            return NULL;
    }
    pair_bulk_sum = 4 * sizeof room;
    return NULL;
}
static void socket_pairs(void)
{
    int pair[2] = {-1, -1};
    char got[16];
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0 && pair[0] >= 0 && pair[1] > pair[0], "socketpair AF_UNIX: two descriptors");
    check(write(pair[0], "ping", 4) == 4 && read(pair[1], got, sizeof got) == 4 && memcmp(got, "ping", 4) == 0,
          "socketpair: one end reads what the other wrote");
    check(send(pair[1], "pong!", 5, 0) == 5 && recv(pair[0], got, sizeof got, 0) == 5 && memcmp(got, "pong!", 5) == 0,
          "socketpair: and back, by send and recv");
    struct stat status;
    check(fstat(pair[0], &status) == 0 && S_ISSOCK(status.st_mode), "socketpair: fstat says a socket");
    int type = 0;
    socklen_t type_length = sizeof type;
    check(getsockopt(pair[0], SOL_SOCKET, SO_TYPE, &type, &type_length) == 0 && type == SOCK_STREAM, "socketpair: SO_TYPE SOCK_STREAM");
    struct sockaddr_storage name;
    socklen_t name_length = sizeof name;
    memset(&name, 0xff, sizeof name);
    check(getsockname(pair[0], (struct sockaddr *)&name, &name_length) == 0 && name_length == sizeof(sa_family_t) && name.ss_family == AF_UNIX,
          "socketpair: getsockname: an unnamed AF_UNIX socket");
    name_length = sizeof name;
    check(getpeername(pair[1], (struct sockaddr *)&name, &name_length) == 0 && name_length == sizeof(sa_family_t) && name.ss_family == AF_UNIX,
          "socketpair: getpeername: its peer unnamed too");
    check(fcntl(pair[1], F_SETFL, O_NONBLOCK) == 0 && (fcntl(pair[1], F_GETFL) & O_NONBLOCK), "socketpair: O_NONBLOCK set");
    errno = 0;
    check(read(pair[1], got, 1) == -1 && errno == EAGAIN, "socketpair: a non-blocking read of nothing: EAGAIN");
    struct pollfd wanted = {pair[1], POLLIN | POLLOUT, 0};
    check(poll(&wanted, 1, 0) == 1 && wanted.revents == POLLOUT, "socketpair: poll: writable, nothing to read");
    check(write(pair[0], "x", 1) == 1, "socketpair: one byte more");
    wanted.revents = 0;
    check(poll(&wanted, 1, 1000) == 1 && (wanted.revents & POLLIN), "socketpair: poll: readable once written");
    check(recv(pair[1], got, sizeof got, MSG_DONTWAIT) == 1 && got[0] == 'x', "socketpair: and read");
    check(shutdown(pair[0], SHUT_WR) == 0 && read(pair[1], got, sizeof got) == 0, "socketpair: SHUT_WR: the other end reads to the end");
    errno = 0;
    check(send(pair[0], "x", 1, MSG_NOSIGNAL) == -1 && errno == EPIPE, "socketpair: SHUT_WR: no more written (EPIPE)");
    check(write(pair[1], "still", 5) == 5 && read(pair[0], got, sizeof got) == 5 && memcmp(got, "still", 5) == 0,
          "socketpair: SHUT_WR: the other way still goes");
    close(pair[1]);
    check(read(pair[0], got, sizeof got) == 0, "socketpair: the other end closed: the end");
    close(pair[0]);

    check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0, "socketpair: another");
    close(pair[1]);
    errno = 0;
    check(send(pair[0], "x", 1, MSG_NOSIGNAL) == -1 && errno == EPIPE, "socketpair: written to a closed end: EPIPE");
    close(pair[0]);

    check(socketpair(AF_LOCAL, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0, pair) == 0
              && (fcntl(pair[0], F_GETFD) & FD_CLOEXEC) && (fcntl(pair[1], F_GETFD) & FD_CLOEXEC)
              && (fcntl(pair[0], F_GETFL) & O_NONBLOCK) && (fcntl(pair[1], F_GETFL) & O_NONBLOCK),
          "socketpair: SOCK_NONBLOCK and SOCK_CLOEXEC, on both");
    close(pair[0]);
    close(pair[1]);

    /* A thread waits to read on pair[0]; this one writes on pair[0]
     * meanwhile - it must not wait for that read - then answers on
     * pair[1], which the waiting read gets. */
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0, "socketpair: for two threads");
    pthread_t reader;
    pair_reader_fd = pair[0];
    pair_reader_count = -2;
    check(pthread_create(&reader, NULL, pair_reader, NULL) == 0, "socketpair: a reading thread");
    usleep(50000);
    check(write(pair[0], "a", 1) == 1 && read(pair[1], got, sizeof got) == 1 && got[0] == 'a',
          "socketpair: written on an end another thread waits to read");
    check(write(pair[1], "b", 1) == 1, "socketpair: the answer");
    pthread_join(reader, NULL);
    check(pair_reader_count == 1 && pair_reader_got[0] == 'b', "socketpair: the waiting read got it");

    /* 256 KiB one way, more than the channel's queue: the writer waits
     * for room, every byte arrives in order. */
    pthread_t bulk;
    pair_bulk_fd = pair[1];
    pair_bulk_sum = 0;
    check(pthread_create(&bulk, NULL, pair_bulk, NULL) == 0, "socketpair: a writing thread");
    static unsigned char room[8192];
    size_t total = 0;
    int in_order = 1;
    while (total < 4 * 65536) {
        ssize_t n = read(pair[0], room, sizeof room);
        if (n <= 0)
            break;
        for (ssize_t i = 0; i < n; i++)
            in_order &= room[i] == (unsigned char)(((total + (size_t)i) % 65536) * 7);
        total += (size_t)n;
    }
    pthread_join(bulk, NULL);
    check(total == 4 * 65536 && pair_bulk_sum == total && in_order, "socketpair: 256 KiB through, in order");
    close(pair[0]);
    close(pair[1]);

    /* socket(AF_UNIX): made, unnamed until bound or connected (named
     * ones: named_sockets). */
    int unnamed = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    check(unnamed >= 0 && (fcntl(unnamed, F_GETFD) & FD_CLOEXEC), "socket AF_UNIX: made");
    name_length = sizeof name;
    check(getsockname(unnamed, (struct sockaddr *)&name, &name_length) == 0 && name.ss_family == AF_UNIX, "socket AF_UNIX: unnamed");
    errno = 0;
    check(send(unnamed, "x", 1, MSG_NOSIGNAL) == -1 && errno == ENOTCONN, "socket AF_UNIX: send: ENOTCONN");
    close(unnamed);
    /* SOCK_SEQPACKET pairs (unix-named-1): records, each read whole or
     * cut short, never joined. */
    check(socketpair(AF_UNIX, SOCK_SEQPACKET, 0, pair) == 0, "socketpair AF_UNIX SOCK_SEQPACKET");
    type = 0;
    type_length = sizeof type;
    check(getsockopt(pair[0], SOL_SOCKET, SO_TYPE, &type, &type_length) == 0 && type == SOCK_SEQPACKET, "socketpair SOCK_SEQPACKET: SO_TYPE says so");
    check(write(pair[0], "one", 3) == 3 && write(pair[0], "second", 6) == 6, "socketpair SOCK_SEQPACKET: two records written");
    check(read(pair[1], got, sizeof got) == 3 && memcmp(got, "one", 3) == 0, "socketpair SOCK_SEQPACKET: the first read alone");
    check(read(pair[1], got, 3) == 3 && memcmp(got, "sec", 3) == 0, "socketpair SOCK_SEQPACKET: the second cut to the room");
    check(write(pair[0], "x", 1) == 1 && read(pair[1], got, sizeof got) == 1 && got[0] == 'x', "socketpair SOCK_SEQPACKET: the cut record's rest dropped");
    static char too_big[16384];
    errno = 0;
    check(write(pair[0], too_big, sizeof too_big) == -1 && errno == EMSGSIZE, "socketpair SOCK_SEQPACKET: a record past 16383 bytes: EMSGSIZE");
    close(pair[0]);
    check(read(pair[1], got, sizeof got) == 0, "socketpair SOCK_SEQPACKET: the other end closed: the end");
    close(pair[1]);
    errno = 0;
    check(socketpair(AF_UNIX, SOCK_DGRAM, 0, pair) == -1 && errno == EPROTONOSUPPORT, "socketpair AF_UNIX SOCK_DGRAM: EPROTONOSUPPORT here");
    errno = 0;
    check(socketpair(AF_INET, SOCK_DGRAM, 0, pair) == -1 && errno == EOPNOTSUPP, "socketpair AF_INET: EOPNOTSUPP");
}

/* ---- each thread its own signal mask (sigmask-thread-1) ---- */

/* What the handler saw: how many times it ran, on which thread the last
 * time, and the last siginfo. Changed only by handlers; one signal is
 * outstanding at a time in these checks, but handlers may run on any
 * thread, so the count is atomic. */
static int masks_count;
static pthread_t masks_on;
static int masks_signo, masks_code, masks_pid;

static void masks_handler(int signal, siginfo_t *info, void *context)
{
    (void)context;
    masks_on = pthread_self();
    masks_signo = info ? info->si_signo : -1;
    masks_code = info ? info->si_code : -1;
    masks_pid = info ? info->si_pid : -1;
    __atomic_fetch_add(&masks_count, 1, __ATOMIC_SEQ_CST);
    (void)signal;
}

static int masks_seen(void)
{
    return __atomic_load_n(&masks_count, __ATOMIC_SEQ_CST);
}

/* Waits until the handler has run `count` times in all, for at most
 * `ms` milliseconds; whether it did. */
static int masks_wait(int count, int ms)
{
    long long until = now_ns(CLOCK_MONOTONIC) + ms * 1000000LL;
    while (masks_seen() < count && now_ns(CLOCK_MONOTONIC) < until)
        usleep(200);
    return masks_seen() >= count;
}

static void masks_set(int how, int signal)
{
    sigset_t one;
    sigemptyset(&one);
    sigaddset(&one, signal);
    pthread_sigmask(how, &one, NULL);
}

static int masks_blocks(int signal)
{
    sigset_t now;
    pthread_sigmask(SIG_BLOCK, NULL, &now);
    return sigismember(&now, signal);
}

/* A thread with every signal unblocked that waits until told to stop
 * (`masks_stop`), for whatever signal is handed to it. */
static int masks_stop, masks_ready;

static void *masks_taker(void *unused)
{
    (void)unused;
    sigset_t none;
    sigemptyset(&none);
    pthread_sigmask(SIG_SETMASK, &none, NULL);
    __atomic_store_n(&masks_ready, 1, __ATOMIC_SEQ_CST);
    while (!__atomic_load_n(&masks_stop, __ATOMIC_SEQ_CST))
        usleep(1000);
    return NULL;
}

/* Starts a taker, and waits until it has its mask. */
static void masks_start_taker(pthread_t *taker)
{
    masks_stop = 0;
    masks_ready = 0;
    pthread_create(taker, NULL, masks_taker, NULL);
    while (!__atomic_load_n(&masks_ready, __ATOMIC_SEQ_CST))
        usleep(200);
}

static void masks_stop_taker(pthread_t taker)
{
    __atomic_store_n(&masks_stop, 1, __ATOMIC_SEQ_CST);
    pthread_join(taker, NULL);
}

/* The pthread_kill check's thread: blocks SIGUSR2, says so, waits to be
 * told to look, says whether SIGUSR2 is pending for it (and the handler
 * has not run), then unblocks it - the handler must run here, then. */
static int kill_step;
static int kill_pending_here;

static void *masks_kill_target(void *unused)
{
    (void)unused;
    masks_set(SIG_BLOCK, SIGUSR2);
    __atomic_store_n(&kill_step, 1, __ATOMIC_SEQ_CST);
    while (__atomic_load_n(&kill_step, __ATOMIC_SEQ_CST) != 2)
        usleep(500);
    sigset_t waiting;
    sigpending(&waiting);
    kill_pending_here = sigismember(&waiting, SIGUSR2) && masks_seen() == 0;
    masks_set(SIG_UNBLOCK, SIGUSR2);
    __atomic_store_n(&kill_step, 3, __ATOMIC_SEQ_CST);
    return NULL;
}

/* libuv's way around its signal lock and its spawns: every signal
 * blocked, a little work, the mask put back - at least 1000 times, and
 * on until told to stop. Starts with nothing blocked; says whether its
 * mask was the one it started with each time. */
static int libuv_stop, libuv_ready;

static void *masks_libuv(void *unused)
{
    (void)unused;
    sigset_t all, saved, start, now;
    sigfillset(&all);
    sigemptyset(&start);
    pthread_sigmask(SIG_SETMASK, &start, NULL);
    __atomic_fetch_add(&libuv_ready, 1, __ATOMIC_SEQ_CST);
    long same = 1;
    for (int i = 0; i < 1000 || !__atomic_load_n(&libuv_stop, __ATOMIC_SEQ_CST); i++) {
        pthread_sigmask(SIG_SETMASK, &all, &saved);
        for (volatile int spin = 0; spin < 200; spin++) {
        }
        pthread_sigmask(SIG_SETMASK, &saved, NULL);
        pthread_sigmask(SIG_BLOCK, NULL, &now);
        same &= memcmp(&now, &start, sizeof now) == 0;
    }
    return (void *)same;
}

/* The race's thread: takes SIGUSR1 for a moment, then blocks it (`how`
 * 0) or ends (1) - while a signal may be on its way to it. */
static void *masks_brief(void *how)
{
    masks_set(SIG_UNBLOCK, SIGUSR1);
    for (volatile int spin = 0; spin < 20000; spin++) {
    }
    if (how == 0)
        masks_set(SIG_BLOCK, SIGUSR1);
    return NULL;
}

/* exec's side: a thread blocks SIGUSR2 (the main thread does not) and
 * replaces the program from there - the program after has that
 * thread's mask. */
static char masks_self[PATH_MAX];

/* An environment too big for an exec (it travels in one message,
 * abi::MESSAGE_MAX - never on the new program's stack), and one that
 * fits. */
#define MASKS_TOO_BIG 65536
#define MASKS_BIG 12288

static void *masks_exec_thread(void *unused)
{
    (void)unused;
    masks_set(SIG_BLOCK, SIGUSR2);
    /* With a big environment: what the program after is given must not
     * move where it finds its stack's end. 64 KiB is refused, E2BIG
     * ('b'), and nothing else changes; then 12 KiB. */
    static char big[sizeof "SIGMASK_BIG=" + MASKS_TOO_BIG];
    memcpy(big, "SIGMASK_BIG=", sizeof "SIGMASK_BIG=" - 1);
    memset(big + sizeof "SIGMASK_BIG=" - 1, 'e', MASKS_TOO_BIG);
    big[sizeof big - 1] = '\0';
    size_t count = 0;
    while (environ[count])
        count++;
    char **environment = malloc((count + 2) * sizeof *environment);
    if (environment) {
        memcpy(environment, environ, count * sizeof *environment);
        environment[count] = big;
        environment[count + 1] = NULL;
        char *argv[] = {masks_self, "job-child", "mask-report", NULL};
        errno = 0;
        int refused = execve(masks_self, argv, environment) == -1 && errno == E2BIG;
        write(1, refused ? "b" : "z", 1);
        big[sizeof "SIGMASK_BIG=" - 1 + MASKS_BIG] = '\0';
        execve(masks_self, argv, environment);
    }
    write(1, "x", 1);
    return NULL;
}

static int masks_exec_child(void)
{
    ssize_t named = readlink("/proc/self/exe", masks_self, sizeof masks_self - 1);
    if (named <= 0)
        return 1;
    masks_self[named] = '\0';
    write(1, "r", 1);
    pthread_t thread;
    pthread_create(&thread, NULL, masks_exec_thread, NULL);
    pthread_join(thread, NULL);
    return 1; /* never: the exec ends this program */
}

/* The program after the exec: 'Y' if it has SIGUSR2 blocked and SIGUSR1
 * not, as the thread that started it had; its 64 KiB of environment;
 * and its main stack's end (K25) where the kernel put it - a local of
 * this function's within the stack, and the exec's mask, the kernel's
 * word (abi::startup::EXEC), just under the end, as it is in the mask
 * the library took: 'M', 'E' or 'S' for the first that is not so.
 * (libc found that end from a local of _start's, pages low: its frame
 * is more than a page, and the mask it took was its own bytes.) */
static int masks_report(void)
{
    sigset_t now;
    sigprocmask(SIG_BLOCK, NULL, &now);
    int mask_right = sigismember(&now, SIGUSR2) && !sigismember(&now, SIGUSR1);
    const char *big = getenv("SIGMASK_BIG");
    int environment_right = big && strlen(big) == MASKS_BIG;
    int stack_right = 0;
    pthread_attr_t attributes;
    if (pthread_getattr_np(pthread_self(), &attributes) == 0) {
        void *low;
        unsigned long size;
        if (pthread_attr_getstack(&attributes, &low, &size) == 0) {
            volatile char here = 0;
            char *top = (char *)low + size;
            uint64_t word;
            memcpy(&word, top - 32, sizeof word);
            uint64_t both = (1ULL << SIGUSR1) | (1ULL << SIGUSR2);
            stack_right = (char *)&here > (char *)low && (char *)&here < top && (word & both) == (1ULL << SIGUSR2);
        }
        pthread_attr_destroy(&attributes);
    }
    write(1, !mask_right ? "M" : !environment_right ? "E" : !stack_right ? "S" : "Y", 1);
    return 0;
}

static int chld_count;

/* wake-lost-1's pattern: a handler that writes to a pipe (libuv's
 * does), its signal coming while this thread and another are both in
 * descriptor calls - the descriptor table's lock held by one or the
 * other. Never run inside it: its write() would wait for its own
 * thread's lock. */
static int write_pipe[2];
static int write_runs, write_stop;

static void masks_write_handler(int signal)
{
    (void)signal;
    char one = 's';
    if (write(write_pipe[1], &one, 1) == 1)
        __atomic_fetch_add(&write_runs, 1, __ATOMIC_SEQ_CST);
}

static void *masks_descriptor_calls(void *unused)
{
    (void)unused;
    while (!__atomic_load_n(&write_stop, __ATOMIC_SEQ_CST))
        fcntl(write_pipe[0], F_GETFL);
    return NULL;
}

static void masks_on_chld(int signal)
{
    (void)signal;
    __atomic_fetch_add(&chld_count, 1, __ATOMIC_SEQ_CST);
}

static void thread_masks(void)
{
    alarm(120); /* a hand-off that hung must not hang the test */
    struct sigaction action = {0}, old1, old2;
    action.sa_sigaction = masks_handler;
    action.sa_flags = SA_SIGINFO;
    sigaction(SIGUSR1, &action, &old1);
    sigaction(SIGUSR2, &action, &old2);

    /* 1. Two threads, two masks; a signal to the process goes to the
     * thread that does not block it. Its siginfo is what a signal run
     * here directly has. */
    masks_count = 0;
    check(raise(SIGUSR1) == 0 && masks_seen() == 1 && pthread_equal(masks_on, pthread_self()), "raise, unblocked: run here");
    int code = masks_code, pid = masks_pid;
    masks_set(SIG_BLOCK, SIGUSR1);
    pthread_t taker;
    masks_start_taker(&taker);
    masks_count = 0;
    check(kill(getpid(), SIGUSR1) == 0 && masks_wait(1, 2000) && pthread_equal(masks_on, taker),
          "a signal to the process: run on the thread that does not block it");
    /* raise's is SI_TKILL, kill's SI_USER (sigqueue-1): the kernel's,
     * carried through the hand-off. */
    check(masks_signo == SIGUSR1 && masks_code == SI_USER && masks_pid == getpid() && code == SI_TKILL && pid == getpid(),
          "its siginfo handed on with it: si_signo, kill's SI_USER and si_pid (raise's: SI_TKILL)");
    check(masks_blocks(SIGUSR1) && masks_seen() == 1, "this thread's mask is its own: SIGUSR1 still blocked here, run once");
    masks_stop_taker(taker);

    /* raise is this thread's: blocked here, it waits here, though no
     * other thread blocks it. */
    masks_start_taker(&taker);
    masks_count = 0;
    raise(SIGUSR1);
    usleep(30000);
    sigset_t waiting;
    sigpending(&waiting);
    int stayed = masks_seen() == 0 && sigismember(&waiting, SIGUSR1);
    masks_set(SIG_UNBLOCK, SIGUSR1);
    check(stayed && masks_seen() == 1 && pthread_equal(masks_on, pthread_self()),
          "raise, blocked here: pending for this thread, not run on the other; run here when unblocked");
    masks_stop_taker(taker);

    /* 2. pthread_kill to a thread that blocks it: pending for that
     * thread until it unblocks it - then run there. */
    masks_count = 0;
    kill_step = 0;
    pthread_t target;
    pthread_create(&target, NULL, masks_kill_target, NULL);
    while (__atomic_load_n(&kill_step, __ATOMIC_SEQ_CST) != 1)
        usleep(500);
    check(pthread_kill(target, SIGUSR2) == 0, "pthread_kill to a thread that blocks it");
    usleep(30000);
    sigpending(&waiting);
    int not_here = !sigismember(&waiting, SIGUSR2) && masks_seen() == 0;
    __atomic_store_n(&kill_step, 2, __ATOMIC_SEQ_CST);
    while (__atomic_load_n(&kill_step, __ATOMIC_SEQ_CST) != 3)
        usleep(500);
    check(not_here && kill_pending_here && masks_seen() == 1 && pthread_equal(masks_on, target),
          "pending for that thread alone until it unblocks it, then run there");
    pthread_join(target, NULL);

    /* 3. libuv's pattern in two threads at once, 1000 times each, while
     * this thread - SIGUSR1 blocked, so every signal it takes is handed
     * on - sends signals to the process, one at a time: each must run
     * once, none lost, none twice. One at a time, so none merge. */
    masks_set(SIG_BLOCK, SIGUSR1);
    masks_count = 0;
    pthread_t a, b;
    libuv_stop = 0;
    libuv_ready = 0;
    pthread_create(&a, NULL, masks_libuv, NULL);
    pthread_create(&b, NULL, masks_libuv, NULL);
    while (__atomic_load_n(&libuv_ready, __ATOMIC_SEQ_CST) < 2)
        usleep(200);
    int sent = 0, slow = 0;
    void *same_a = NULL, *same_b = NULL;
    for (; sent < 200; sent++) {
        kill(getpid(), SIGUSR1);
        if (!masks_wait(sent + 1, 3000)) {
            slow++;
            break;
        }
    }
    __atomic_store_n(&libuv_stop, 1, __ATOMIC_SEQ_CST);
    pthread_join(a, &same_a);
    pthread_join(b, &same_b);
    check(same_a && same_b, "libuv's block-all and restore in two threads at once: each thread's mask put back, 1000 times");
    usleep(20000);
    check(!slow && masks_seen() == sent, "signals to the process meanwhile: each run once, none lost, none twice");
    printf("clib: %d signals sent while two threads blocked and unblocked every signal, %d run\n", sent, masks_seen());
    masks_start_taker(&taker);
    int before = masks_seen();
    check(kill(getpid(), SIGUSR1) == 0 && masks_wait(before + 1, 2000), "and signals still delivered after");
    masks_stop_taker(taker);

    /* The hand-off's race: the only thread that takes the signal ends,
     * or blocks it, while the signal is on its way to it. Never a hang,
     * never lost, never twice: when this thread unblocks it, it has run
     * exactly once - there, or here. */
    int wrong = 0;
    for (int round = 0; round < 200; round++) {
        masks_count = 0;
        pthread_t brief;
        pthread_create(&brief, NULL, masks_brief, (void *)(long)(round & 1));
        kill(getpid(), SIGUSR1);
        pthread_join(brief, NULL);
        masks_set(SIG_UNBLOCK, SIGUSR1);
        wrong += masks_seen() != 1;
        masks_set(SIG_BLOCK, SIGUSR1);
    }
    check(wrong == 0, "a hand-off to a thread that ends or blocks it meanwhile: run once, no hang (200 rounds)");
    masks_set(SIG_UNBLOCK, SIGUSR1);

    sigaction(SIGUSR1, &old1, NULL);
    sigaction(SIGUSR2, &old2, NULL);

    /* A handler that writes, while two threads make descriptor calls:
     * 300 signals to the process, sent by this thread one at a time,
     * every one run - its byte in the pipe - and nothing hangs. */
    if (pipe(write_pipe) == 0) {
        struct sigaction writes = {0}, old_writes;
        writes.sa_handler = masks_write_handler;
        sigaction(SIGUSR1, &writes, &old_writes);
        write_runs = 0;
        write_stop = 0;
        pthread_t other;
        pthread_create(&other, NULL, masks_descriptor_calls, NULL);
        int done = 0, read_back = 0;
        for (int i = 0; i < 300; i++) {
            kill(getpid(), SIGUSR1);
            long long until = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
            while (__atomic_load_n(&write_runs, __ATOMIC_SEQ_CST) <= i && now_ns(CLOCK_MONOTONIC) < until)
                fcntl(write_pipe[0], F_GETFL);
            done += __atomic_load_n(&write_runs, __ATOMIC_SEQ_CST) > i;
            /* Only the bytes known to be there: a pipe here does not
             * keep O_NONBLOCK (descriptors.rs), so a read of an empty
             * one would wait - for ever, once the signals are done. */
            char bytes[64];
            int there = __atomic_load_n(&write_runs, __ATOMIC_SEQ_CST) - read_back;
            while (there > 0) {
                ssize_t got = read(write_pipe[0], bytes, there < (int)sizeof bytes ? (size_t)there : sizeof bytes);
                if (got <= 0)
                    break;
                read_back += (int)got;
                there -= (int)got;
            }
        }
        __atomic_store_n(&write_stop, 1, __ATOMIC_SEQ_CST);
        pthread_join(other, NULL);
        check(done == 300 && write_runs == 300 && read_back == 300,
              "a handler that writes to a pipe, sent while two threads make descriptor calls: each run once, none hung");
        sigaction(SIGUSR1, &old_writes, NULL);
        close(write_pipe[0]);
        close(write_pipe[1]);
    } else {
        check(0, "a pipe for the writing handler");
    }

    /* SIGCHLD through hand-offs: this thread blocks it, another takes it;
     * one for each child, no more. */
    int output = -1;
    pid_t child = start_job_child("exit", &output, NULL);
    if (child <= 0) {
        printf("clib: SIGCHLD and exec with a thread's mask not checked: this program may not start programs\n");
        alarm(0);
        return;
    }
    int status = 0;
    waitpid(child, &status, 0);
    close(output);
    usleep(50000); /* its SIGCHLD, ignored, before the handler is there */
    struct sigaction chld = {0}, old_chld;
    chld.sa_handler = masks_on_chld;
    sigaction(SIGCHLD, &chld, &old_chld);
    masks_set(SIG_BLOCK, SIGCHLD);
    masks_start_taker(&taker);
    chld_count = 0;
    int children = 0, each_once = 1;
    for (; children < 5; children++) {
        child = start_job_child("exit", &output, NULL);
        if (child <= 0)
            break;
        waitpid(child, &status, 0);
        close(output);
        long long until = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
        while (__atomic_load_n(&chld_count, __ATOMIC_SEQ_CST) < children + 1 && now_ns(CLOCK_MONOTONIC) < until)
            usleep(500);
        each_once &= __atomic_load_n(&chld_count, __ATOMIC_SEQ_CST) == children + 1;
    }
    usleep(20000);
    check(children == 5 && each_once && chld_count == 5, "SIGCHLD handed to the thread that takes it: once for each of 5 children");
    masks_stop_taker(taker);
    masks_set(SIG_UNBLOCK, SIGCHLD);
    sigaction(SIGCHLD, &old_chld, NULL);

    /* exec keeps the mask of the thread that called it (fork's rule on
     * Unix; TheTaaJ starts programs by spawn and exec, and a spawned
     * program starts with none). */
    child = start_job_child("exec-mask", &output, NULL);
    char refused = 0, said = 0;
    check(child > 0 && read(output, &refused, 1) == 1 && refused == 'b',
          "exec with 64 KiB of environment: E2BIG (one message carries it)");
    check(child > 0 && read(output, &said, 1) == 1 && said == 'Y',
          "exec from a thread with SIGUSR2 blocked, with 12 KiB of environment: the program after has that thread's mask, "
          "not the main thread's, and its stack's end where the kernel put it");
    if (said != 'Y')
        printf("clib: the program after the exec said '%c' (M: its mask, E: its environment, S: its stack's end; x: no exec)\n",
               said ? said : '-');
    if (child > 0) {
        waitpid(child, &status, 0);
        close(output);
    }
    alarm(0);
}

/* pipe-nonblock-1: O_NONBLOCK on a pipe's ends - kept on the end (dup
 * shares it), set by pipe2, fcntl and FIONBIO; a read with nothing there
 * and a write into a full pipe fail with EAGAIN; a write bigger than the
 * room left is partial; poll says POLLOUT only while there is room, and
 * a poll waiting for it wakes when a reader makes some. A pipe holds
 * CHANNEL_QUEUE_MAX messages of up to PIPE_BUF (fpathconf) bytes each. */
static int nonblock_ends[2];

static void *nonblock_drain_later(void *unused)
{
    (void)unused;
    struct timespec moment = {0, 50 * 1000000L};
    nanosleep(&moment, NULL);
    static char one[65536];
    long piece = fpathconf(nonblock_ends[0], _PC_PIPE_BUF);
    return (void *)(intptr_t)read(nonblock_ends[0], one, (size_t)piece);
}

static void pipes_nonblocking(void)
{
    static char bytes[3 * 65536], back[65536];
    memset(bytes, 'p', sizeof bytes);
    alarm(60); /* a read or write that waits after all ends clib, saying so */
    int ends[2];
    char one;

    check(pipe2(ends, O_NONBLOCK) == 0 && (fcntl(ends[0], F_GETFL) & O_NONBLOCK) && (fcntl(ends[1], F_GETFL) & O_NONBLOCK),
          "pipe2(O_NONBLOCK): both ends say O_NONBLOCK");
    errno = 0;
    check(read(ends[0], &one, 1) == -1 && errno == EAGAIN, "a read of an empty O_NONBLOCK pipe: EAGAIN, not a wait");
    struct pollfd in = {ends[0], POLLIN, 0};
    check(poll(&in, 1, 0) == 0, "poll: an empty pipe is not readable");
    check(write(ends[1], "ab", 2) == 2 && read(ends[0], back, sizeof back) == 2 && memcmp(back, "ab", 2) == 0,
          "an O_NONBLOCK pipe: what is there is read");
    errno = 0;
    check(read(ends[0], &one, 1) == -1 && errno == EAGAIN, "and once read, EAGAIN again");
    close(ends[0]);
    close(ends[1]);

    /* fcntl and ioctl set it; a dup shares it; clearing it clears it. */
    check(pipe(ends) == 0 && !(fcntl(ends[0], F_GETFL) & O_NONBLOCK), "pipe: blocking to begin with");
    int copy = dup(ends[0]);
    check(fcntl(ends[0], F_SETFL, fcntl(ends[0], F_GETFL) | O_NONBLOCK) == 0 && (fcntl(copy, F_GETFL) & O_NONBLOCK),
          "fcntl(F_SETFL, O_NONBLOCK) on a pipe: kept, and its dup has it too");
    errno = 0;
    check(read(copy, &one, 1) == -1 && errno == EAGAIN, "a read on the dup: EAGAIN");
    int off = 0, on = 1;
    check(ioctl(ends[0], FIONBIO, &off) == 0 && !(fcntl(copy, F_GETFL) & O_NONBLOCK),
          "ioctl(FIONBIO, 0) clears it, for the dup too");
    check(ioctl(ends[1], FIONBIO, &on) == 0 && (fcntl(ends[1], F_GETFL) & O_NONBLOCK) && (fcntl(ends[1], F_GETFL) & O_ACCMODE) == O_WRONLY,
          "ioctl(FIONBIO, 1) on the write end: O_NONBLOCK, still write-only");
    close(copy);

    /* A full pipe: each write of PIPE_BUF bytes is one message, until the
     * queue is full; then EAGAIN, nothing written. */
    long piece = fpathconf(ends[1], _PC_PIPE_BUF);
    int fills = 0;
    ssize_t put;
    while (fills < 1000 && (put = write(ends[1], bytes, (size_t)piece)) == piece)
        fills++;
    int full_errno = errno;
    check(put == -1 && full_errno == EAGAIN && fills >= 1 && fills < 1000,
          "writes into an O_NONBLOCK pipe until it is full: then EAGAIN, not a wait");
    /* What is left of its 64 KiB, less than PIPE_BUF, takes smaller
     * writes (pipe-capacity-1: a pipe's room is in bytes); then even one
     * byte is EAGAIN. */
    int tail = 0;
    while (tail < piece && write(ends[1], bytes, 1) == 1)
        tail++;
    check(fills * piece + tail == 65536, "the full pipe holds 64 KiB, as Linux's");
    errno = 0;
    check(write(ends[1], bytes, 1) == -1 && errno == EAGAIN, "a full pipe: even one byte is EAGAIN");
    struct pollfd out = {ends[1], POLLOUT, 0};
    check(poll(&out, 1, 0) == 0, "poll: a full pipe is not writable");

    /* Room for one message: a write of three messages' bytes is partial,
     * one message of them. */
    check(read(ends[0], back, (size_t)piece) == piece, "one message read from the full pipe");
    check(poll(&out, 1, 0) == 1 && (out.revents & POLLOUT), "poll: writable again, with room for one");
    put = write(ends[1], bytes, 3 * (size_t)piece);
    check(put == piece, "a write bigger than the room left: partial, what fitted");
    if (put != piece)
        printf("clib: the partial write wrote %ld of %ld\n", (long)put, 3 * piece);

    /* A poll waiting for room wakes when another thread reads. */
    nonblock_ends[0] = ends[0];
    nonblock_ends[1] = ends[1];
    pthread_t drainer;
    long long start = now_ns(CLOCK_MONOTONIC);
    out.revents = 0;
    int woke = pthread_create(&drainer, NULL, nonblock_drain_later, NULL) == 0 && poll(&out, 1, 5000) == 1 && (out.revents & POLLOUT);
    long long waited_ms = (now_ns(CLOCK_MONOTONIC) - start) / 1000000;
    void *drained = NULL;
    pthread_join(drainer, &drained);
    check(woke && waited_ms < 4000 && (intptr_t)drained == piece,
          "poll for POLLOUT on a full pipe: woken when another thread reads, not at its timeout");

    /* What is left read back - the fills and the tail, less the one
     * read, plus the partial write's, less the drainer's - then EAGAIN;
     * the writer gone, the end. (FIONBIO above made the read end wait
     * again.) */
    fcntl(ends[0], F_SETFL, O_NONBLOCK);
    long left = 0;
    ssize_t got;
    while ((got = read(ends[0], back, (size_t)piece)) > 0)
        left += got;
    check(left == fills * piece + tail - piece && got == -1 && errno == EAGAIN, "everything written read back, then EAGAIN");
    if (left != fills * piece + tail - piece)
        printf("clib: %ld bytes left in the pipe, not %ld\n", left, fills * piece + tail - piece);
    close(ends[1]);
    check(read(ends[0], &one, 1) == 0, "the write end closed: an O_NONBLOCK read says the end (0), not EAGAIN");
    close(ends[0]);

    /* Nobody reading: SIGPIPE and EPIPE, as a blocking write says
     * (k264-2; it was EPIPE alone) - caught here, or it would end
     * this program. */
    check(pipe2(ends, O_NONBLOCK) == 0, "another pipe");
    close(ends[0]);
    signal(SIGPIPE, count_pipe);
    pipes_caught = 0;
    errno = 0;
    check(write(ends[1], "x", 1) == -1 && errno == EPIPE && pipes_caught == 1,
          "an O_NONBLOCK write with the read end closed: SIGPIPE, then EPIPE");
    signal(SIGPIPE, SIG_DFL);
    close(ends[1]);
    errno = 0;
    check(pipe2(ends, 0x40000000) == -1 && errno == EINVAL, "pipe2 with a flag it does not know: EINVAL");
    alarm(0);
}

/* pipe-capacity-1: a pipe holds 64 KiB, as Linux's does, however small
 * the writes (it held 32 messages: 32 writes of a byte filled it, and
 * CPython's test_io.test_reentrant_write_* waited); and two writers'
 * writes of up to PIPE_BUF bytes never mix. */
static int capacity_alarms;
static int capacity_ends[2];
static size_t capacity_piece;

static void capacity_alarm(int signal)
{
    (void)signal;
    capacity_alarms++;
}

/* Writes 'A'+n runs of capacity_piece bytes, `rounds` times. */
static void *capacity_writer(void *letter)
{
    static char runs[2][65536];
    int n = (int)(intptr_t)letter;
    memset(runs[n], 'A' + n, capacity_piece);
    for (int i = 0; i < 40; i++)
        if (write(capacity_ends[1], runs[n], capacity_piece) != (ssize_t)capacity_piece)
            return (void *)1;
    return NULL;
}

/* Two threads write runs of `piece` bytes into one pipe while this one
 * reads: every run read back whole, one writer's. */
static int capacity_two_writers(size_t piece)
{
    static char got[2 * 40 * 16384];
    capacity_piece = piece;
    if (pipe(capacity_ends) != 0)
        return 0;
    pthread_t writers[2];
    pthread_create(&writers[0], NULL, capacity_writer, (void *)(intptr_t)0);
    pthread_create(&writers[1], NULL, capacity_writer, (void *)(intptr_t)1);
    size_t total = 2 * 40 * piece, have = 0;
    while (have < total) {
        /* Odd sizes: a run may come in pieces, but never mixed. */
        ssize_t n = read(capacity_ends[0], got + have, have % 3 ? 777 : total - have);
        if (n <= 0)
            break;
        have += (size_t)n;
    }
    void *a = NULL, *b = NULL;
    pthread_join(writers[0], &a);
    pthread_join(writers[1], &b);
    close(capacity_ends[0]);
    close(capacity_ends[1]);
    int whole = have == total && a == NULL && b == NULL;
    int runs[2] = {0, 0};
    for (size_t at = 0; whole && at < total; at += piece) {
        char first = got[at];
        if (first != 'A' && first != 'B')
            whole = 0;
        for (size_t i = 1; whole && i < piece; i++)
            if (got[at + i] != first)
                whole = 0;
        if (whole)
            runs[first - 'A']++;
    }
    if (!whole || runs[0] != 40 || runs[1] != 40)
        printf("clib: two writers of %zu bytes: %zu of %zu read, runs %d and %d\n", piece, have, total, runs[0], runs[1]);
    return whole && runs[0] == 40 && runs[1] == 40;
}

static void pipe_capacity(void)
{
    static char back[65536];
    alarm(60); /* a write that waits after all ends clib, saying so */
    int ends[2];

    /* 65536 writes of a byte, none waiting; the next one would. */
    check(pipe2(ends, O_NONBLOCK) == 0, "a pipe for the capacity checks");
    int written = 0;
    for (int i = 0; i < 65536; i++) {
        char byte = (char)i;
        if (write(ends[1], &byte, 1) != 1)
            break;
        written++;
    }
    check(written == 65536, "a pipe holds 65536 bytes written one at a time (Linux's 64 KiB)");
    if (written != 65536)
        printf("clib: %d one-byte writes went into a pipe\n", written);
    errno = 0;
    char one = 'x';
    check(write(ends[1], &one, 1) == -1 && errno == EAGAIN, "the 65537th byte: EAGAIN with O_NONBLOCK");
    struct pollfd out = {ends[1], POLLOUT, 0};
    check(poll(&out, 1, 0) == 0, "poll: the full pipe is not writable");
    int in_order = 1, read_back = 0;
    ssize_t got;
    while ((got = read(ends[0], back, sizeof back)) > 0) {
        for (ssize_t i = 0; i < got; i++)
            if (back[i] != (char)(read_back + i))
                in_order = 0;
        read_back += (int)got;
    }
    check(read_back == 65536 && in_order && got == -1 && errno == EAGAIN, "all 65536 read back, in order, then EAGAIN");
    check(poll(&out, 1, 0) == 1 && (out.revents & POLLOUT), "poll: the emptied pipe is writable");
    close(ends[0]);
    close(ends[1]);

    /* The same on a blocking pipe: 65536 writes of a byte, none waits;
     * the 65537th waits - until a handler without SA_RESTART ends it. */
    check(pipe(ends) == 0, "a blocking pipe");
    written = 0;
    for (int i = 0; i < 65536; i++)
        if (write(ends[1], "b", 1) == 1)
            written++;
    check(written == 65536, "65536 blocking writes of a byte: none waits");
    struct sigaction action, old;
    memset(&action, 0, sizeof action);
    action.sa_handler = capacity_alarm;
    sigemptyset(&action.sa_mask);
    sigaction(SIGALRM, &action, &old);
    capacity_alarms = 0;
    alarm(1);
    errno = 0;
    ssize_t late = write(ends[1], "c", 1);
    int late_errno = errno;
    alarm(0);
    sigaction(SIGALRM, &old, NULL);
    check(late == -1 && late_errno == EINTR && capacity_alarms == 1, "the 65537th waits (a handler without SA_RESTART ends it: EINTR)");
    check(read(ends[0], back, sizeof back) > 0 && write(ends[1], "c", 1) == 1, "a read makes room again");
    long pipe_buf = fpathconf(ends[1], _PC_PIPE_BUF);
    close(ends[0]);
    close(ends[1]);

    /* PIPE_BUF's rule: writes of up to PIPE_BUF bytes from two writers
     * are never mixed - small ones (joined in the kernel) and PIPE_BUF's. */
    check(capacity_two_writers(100), "two writers of 100 bytes at a time: every run whole");
    check(capacity_two_writers(4096), "two writers of 4096 bytes at a time: every run whole");
    check(pipe_buf > 0 && pipe_buf <= 16384 && capacity_two_writers((size_t)pipe_buf), "two writers of PIPE_BUF bytes at a time: every run whole");
    alarm(0);
}

/* sigwait-1: sigwait, sigwaitinfo and sigtimedwait. The classic pattern
 * (every thread blocks the signals, one thread takes them with sigwait),
 * a pending one taken without its handler, timeouts, EINTR, two threads
 * racing for the same signal (each taken once), and SIGCHLD taken by
 * sigwait as a child ends. */
static int waited_handler_runs, waited_usr2_runs;
static int waited_count;
static int racers_taken[2], racers_stop;

static void waited_on_usr1(int signal)
{
    (void)signal;
    __atomic_fetch_add(&waited_handler_runs, 1, __ATOMIC_SEQ_CST);
}

static void waited_on_usr2(int signal)
{
    (void)signal;
    __atomic_fetch_add(&waited_usr2_runs, 1, __ATOMIC_SEQ_CST);
}

static void *waited_signal_thread(void *unused)
{
    (void)unused;
    sigset_t both;
    sigemptyset(&both);
    sigaddset(&both, SIGUSR1);
    sigaddset(&both, SIGUSR2);
    for (;;) {
        int signal = 0;
        if (sigwait(&both, &signal) != 0)
            return (void *)1;
        if (signal == SIGUSR2)
            return NULL;
        __atomic_fetch_add(&waited_count, 1, __ATOMIC_SEQ_CST);
    }
}

static void *waited_racer(void *which)
{
    sigset_t one;
    sigemptyset(&one);
    sigaddset(&one, SIGUSR1);
    struct timespec step = {0, 100 * 1000000L};
    while (!__atomic_load_n(&racers_stop, __ATOMIC_SEQ_CST)) {
        if (sigtimedwait(&one, NULL, &step) == SIGUSR1)
            __atomic_fetch_add(&racers_taken[(intptr_t)which], 1, __ATOMIC_SEQ_CST);
    }
    return NULL;
}

static void *waited_interrupter(void *main_thread)
{
    masks_set(SIG_BLOCK, SIGUSR2);
    struct timespec moment = {0, 50 * 1000000L};
    nanosleep(&moment, NULL);
    pthread_kill(*(pthread_t *)main_thread, SIGUSR2);
    return NULL;
}

/* named-sem-1 (J59): the child of named_semaphores_between, started as
 * "clib sem-child NAME": opens the parent's semaphore by its name (no
 * O_CREAT), waits on it - at most 10 s, so a semaphore that is not
 * shared ends it rather than hangs it, and it must have been woken
 * well before that - then posts it twice, the parent's answer. 0 if
 * all of that worked. */
static int sem_child(const char *name)
{
    sem_t *go = sem_open(name, 0);
    if (go == SEM_FAILED)
        return 2;
    struct timespec deadline, began, ended;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_sec += 10;
    clock_gettime(CLOCK_MONOTONIC, &began);
    if (sem_timedwait(go, &deadline) != 0)
        return 3;
    /* Woken by the parent's post, 100 ms after the start, not found at
     * the deadline: sem_timedwait takes what is there when its time is
     * up, so a wake lost between the programs would still say 0. */
    clock_gettime(CLOCK_MONOTONIC, &ended);
    if (ended.tv_sec - began.tv_sec >= 5)
        return 6;
    if (sem_post(go) != 0 || sem_post(go) != 0)
        return 4;
    return sem_close(go) == 0 ? 0 : 5;
}

/* Named semaphores (J59): semopen-1's checks of what sem_open refuses,
 * and since named-sem-1 - /shm there (shm-idl-1) - the semaphores
 * themselves: made once (O_EXCL), the same address for a second open
 * in one program, the count kept across closes and opens and set only
 * by its maker, a name removed while it is open, and two programs on
 * one semaphore - the child waits, the parent posts, each sees the
 * other's. */
static void named_semaphores(void)
{
    char long_name[300];
    memset(long_name, 'x', sizeof long_name - 1);
    long_name[0] = '/';
    long_name[sizeof long_name - 1] = '\0';
    sem_t local;
    errno = 0;
    check(sem_open("nosl", 0) == SEM_FAILED && errno == EINVAL, "sem_open of a name without '/': EINVAL");
    errno = 0;
    check(sem_open("/a/b", O_CREAT, 0600, 1u) == SEM_FAILED && errno == EINVAL, "sem_open of a name with a second '/': EINVAL");
    errno = 0;
    check(sem_open("/", O_CREAT, 0600, 1u) == SEM_FAILED && errno == EINVAL, "sem_open of '/' alone: EINVAL");
    errno = 0;
    check(sem_open(long_name, O_CREAT, 0600, 1u) == SEM_FAILED && errno == ENAMETOOLONG, "sem_open of a long name: ENAMETOOLONG");
    errno = 0;
    check(sem_open("/clib-sem", O_CREAT, 0600, (unsigned)SEM_VALUE_MAX + 1u) == SEM_FAILED && errno == EINVAL,
          "sem_open with a value past SEM_VALUE_MAX: EINVAL");
    errno = 0;
    check(sem_close(&local) == -1 && errno == EINVAL, "sem_close of a semaphore sem_open never gave: EINVAL");
    errno = 0;
    check(sem_unlink("clib-sem") == -1 && errno == EINVAL, "sem_unlink of a name without '/': EINVAL");

    char name[48];
    snprintf(name, sizeof name, "/clib-sem-%d", (int)getpid());
    sem_unlink(name); /* a run before that ended early */
    errno = 0;
    check(sem_open(name, 0) == SEM_FAILED && errno == ENOENT, "sem_open without O_CREAT of a name not there: ENOENT");
    sem_t *made = sem_open(name, O_CREAT | O_EXCL, 0600, 3u);
    check(made != SEM_FAILED, "sem_open O_CREAT|O_EXCL makes a named semaphore");
    if (made == SEM_FAILED)
        return;
    errno = 0;
    check(sem_open(name, O_CREAT | O_EXCL, 0600, 1u) == SEM_FAILED && errno == EEXIST, "sem_open O_CREAT|O_EXCL of one there: EEXIST");
    errno = 0;
    check(shm_open(name, O_RDWR, 0) < 0 && errno == ENOENT, "a semaphore's name is not a shared memory object's (Linux's sem. prefix)");
    sem_t *again = sem_open(name, 0);
    int value = -1;
    check(again == made && sem_getvalue(again, &value) == 0 && value == 3,
          "a second sem_open of a name in one program: the same address, the maker's count");
    check(sem_wait(made) == 0 && sem_getvalue(made, &value) == 0 && value == 2, "sem_wait on a named semaphore takes one");
    check(sem_close(again) == 0 && sem_getvalue(made, &value) == 0 && value == 2, "sem_close of one of two opens: the other still works");
    check(sem_close(made) == 0, "sem_close of the last open");
    sem_t *reopened = sem_open(name, O_CREAT, 0600, 9u);
    check(reopened != SEM_FAILED && sem_getvalue(reopened, &value) == 0 && value == 2,
          "closed and opened again (O_CREAT with another value): the count kept, the value only its maker's");
    if (reopened == SEM_FAILED) {
        sem_unlink(name);
        return;
    }

    check(sem_trywait(reopened) == 0 && sem_trywait(reopened) == 0 && sem_trywait(reopened) == -1 && errno == EAGAIN,
          "the count taken down to 0: sem_trywait EAGAIN");

    /* Removed while open. */
    check(sem_unlink(name) == 0, "sem_unlink of a named semaphore that is open");
    errno = 0;
    check(sem_open(name, 0) == SEM_FAILED && errno == ENOENT, "sem_open of its name after: ENOENT");
    check(sem_post(reopened) == 0 && sem_getvalue(reopened, &value) == 0 && value == 1, "the semaphore unlinked still works for who has it");
    sem_t *fresh = sem_open(name, O_CREAT | O_EXCL, 0600, 0u);
    check(fresh != SEM_FAILED && fresh != reopened && sem_getvalue(fresh, &value) == 0 && value == 0 &&
              sem_getvalue(reopened, &value) == 0 && value == 1,
          "a new semaphore of the same name is another, with its own count");
    errno = 0;
    check(sem_unlink(name) == 0 && sem_unlink(name) == -1 && errno == ENOENT, "sem_unlink of a name not there: ENOENT");
    check((fresh == SEM_FAILED || sem_close(fresh) == 0) && sem_close(reopened) == 0, "both closed");
}

/* Two programs on one named semaphore (named-sem-1): one of its own,
 * so that it is checked whatever named_semaphores found. The child
 * (sem_child) sem_waits on the name, the parent posts it, and the
 * child's two posts are seen here - through the memory the two map
 * shared, and the shared futex (K211) that wakes the one from the
 * other. */
static void named_semaphores_between(void)
{
    char name[48];
    snprintf(name, sizeof name, "/clib-sem2-%d", (int)getpid());
    sem_unlink(name); /* a run before that ended early */
    sem_t *go = sem_open(name, O_CREAT | O_EXCL, 0600, 0u);
    int value = -1;
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int status = -1;
    if (go != SEM_FAILED && named > 0) {
        self[named] = '\0';
        char *argv[] = {self, "sem-child", name, NULL};
        pid_t child = -1;
        if (posix_spawn(&child, self, NULL, NULL, argv, environ) == 0) {
            struct timespec moment = {0, 100 * 1000000L}; /* the child asleep in sem_wait by then, most likely */
            nanosleep(&moment, NULL);
            sem_post(go);
            waitpid(child, &status, 0);
        }
    }
    check(go != SEM_FAILED && WIFEXITED(status) && WEXITSTATUS(status) == 0 && sem_getvalue(go, &value) == 0 && value == 2,
          "another program waits on a named semaphore, the parent's sem_post wakes it, and its two posts are seen here");
    if (go != SEM_FAILED)
        sem_close(go);
    sem_unlink(name);
}

static void sigwait_checks(void)
{
    alarm(120);
    sigset_t old_mask, both, usr1, chld;
    sigemptyset(&both);
    sigaddset(&both, SIGUSR1);
    sigaddset(&both, SIGUSR2);
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    sigemptyset(&chld);
    sigaddset(&chld, SIGCHLD);
    struct sigaction handler = {0}, old_usr1, old_usr2;
    handler.sa_handler = waited_on_usr1;
    sigaction(SIGUSR1, &handler, &old_usr1);
    handler.sa_handler = waited_on_usr2;
    sigaction(SIGUSR2, &handler, &old_usr2);
    /* Blocked here first, so every thread made from now on has them
     * blocked too. */
    pthread_sigmask(SIG_BLOCK, &both, &old_mask);
    struct timespec none = {0, 0};
    siginfo_t info;
    sigtimedwait(&both, NULL, &none); /* nothing left over from before */
    waited_handler_runs = 0;

    /* A pending one: taken, its handler not run, its siginfo filled. */
    raise(SIGUSR1);
    memset(&info, 0x5a, sizeof info);
    check(sigtimedwait(&usr1, &info, &none) == SIGUSR1 && info.si_signo == SIGUSR1 && info.si_code == SI_TKILL &&
              info.si_pid == getpid() && waited_handler_runs == 0,
          "sigtimedwait: a pending SIGUSR1 taken, its handler not run, siginfo its number, raise's SI_TKILL, this process");
    sigset_t now_pending;
    sigpending(&now_pending);
    check(!sigismember(&now_pending, SIGUSR1), "and it is no longer pending");
    kill(getpid(), SIGUSR1);
    check(sigwaitinfo(&usr1, &info) == SIGUSR1 && info.si_signo == SIGUSR1 && waited_handler_runs == 0,
          "sigwaitinfo: one sent to the process, taken");

    /* Timeouts. */
    errno = 0;
    long long start = now_ns(CLOCK_MONOTONIC);
    check(sigtimedwait(&usr1, NULL, &none) == -1 && errno == EAGAIN, "sigtimedwait with a zero timeout and nothing pending: EAGAIN");
    struct timespec fifty = {0, 50 * 1000000L};
    errno = 0;
    start = now_ns(CLOCK_MONOTONIC);
    int timed = sigtimedwait(&usr1, NULL, &fifty);
    long long took_ms = (now_ns(CLOCK_MONOTONIC) - start) / 1000000;
    check(timed == -1 && errno == EAGAIN && took_ms >= 50 && took_ms < 2000, "sigtimedwait(50 ms) with nothing sent: EAGAIN after 50 ms");
    struct timespec bad = {0, 1000000000L};
    errno = 0;
    check(sigtimedwait(&usr1, NULL, &bad) == -1 && errno == EINVAL, "sigtimedwait with a timeout that is not a time: EINVAL");

    /* EINTR: a handled signal this thread does not block, sent to it
     * while it waits for SIGUSR1, ends the wait; sigwait itself goes on. */
    sigset_t usr2;
    sigemptyset(&usr2);
    sigaddset(&usr2, SIGUSR2);
    pthread_sigmask(SIG_UNBLOCK, &usr2, NULL);
    waited_usr2_runs = 0;
    pthread_t self = pthread_self(), interrupter;
    struct timespec long_wait = {5, 0};
    errno = 0;
    start = now_ns(CLOCK_MONOTONIC);
    int interrupted = pthread_create(&interrupter, NULL, waited_interrupter, &self) == 0 ? sigtimedwait(&usr1, NULL, &long_wait) : 0;
    int interrupted_errno = errno;
    took_ms = (now_ns(CLOCK_MONOTONIC) - start) / 1000000;
    pthread_join(interrupter, NULL);
    check(interrupted == -1 && interrupted_errno == EINTR && waited_usr2_runs == 1 && took_ms < 4000,
          "sigtimedwait: a handler run on this thread meanwhile ends it with EINTR, not at its timeout");
    pthread_sigmask(SIG_BLOCK, &both, NULL);

    /* The classic pattern: every thread blocks them; one thread takes
     * them with sigwait. 100 sent to the process, one at a time. */
    waited_count = 0;
    pthread_t signal_thread;
    int sent = 0, all_taken = 1;
    if (pthread_create(&signal_thread, NULL, waited_signal_thread, NULL) == 0) {
        for (; sent < 100; sent++) {
            kill(getpid(), SIGUSR1);
            long long until = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
            while (__atomic_load_n(&waited_count, __ATOMIC_SEQ_CST) <= sent && now_ns(CLOCK_MONOTONIC) < until)
                usleep(200);
            all_taken &= __atomic_load_n(&waited_count, __ATOMIC_SEQ_CST) == sent + 1;
        }
        kill(getpid(), SIGUSR2);
        void *ended = (void *)1;
        pthread_join(signal_thread, &ended);
        all_taken &= ended == NULL;
    } else {
        all_taken = 0;
    }
    check(all_taken && waited_count == 100 && waited_handler_runs == 0 && waited_usr2_runs == 1,
          "a signal thread: 100 SIGUSR1 to the process, each taken by its sigwait, no handler run; SIGUSR2 ended it");

    /* Two threads racing for the same signal: each sent one taken once. */
    racers_taken[0] = racers_taken[1] = 0;
    racers_stop = 0;
    pthread_t racers[2];
    int racing = pthread_create(&racers[0], NULL, waited_racer, (void *)0) == 0 &&
                 pthread_create(&racers[1], NULL, waited_racer, (void *)1) == 0;
    int race_sent = 0;
    for (; racing && race_sent < 200; race_sent++) {
        kill(getpid(), SIGUSR1);
        long long until = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
        while (__atomic_load_n(&racers_taken[0], __ATOMIC_SEQ_CST) + __atomic_load_n(&racers_taken[1], __ATOMIC_SEQ_CST) <= race_sent &&
               now_ns(CLOCK_MONOTONIC) < until)
            usleep(200);
    }
    usleep(150000); /* none taken twice: nothing more comes after */
    __atomic_store_n(&racers_stop, 1, __ATOMIC_SEQ_CST);
    if (racing) {
        pthread_join(racers[0], NULL);
        pthread_join(racers[1], NULL);
    }
    check(racing && racers_taken[0] + racers_taken[1] == 200 && waited_handler_runs == 0,
          "two threads in sigtimedwait for SIGUSR1: 200 sent, 200 taken, none twice, none lost");
    if (racers_taken[0] + racers_taken[1] != 200)
        printf("clib: the racers took %d and %d of %d\n", racers_taken[0], racers_taken[1], race_sent);

    /* SIGCHLD, blocked, taken by sigwait as a child ends. */
    pthread_sigmask(SIG_BLOCK, &chld, NULL);
    sigtimedwait(&chld, NULL, &none); /* one left over from before */
    int output = -1;
    pid_t child = start_job_child("exit", &output, NULL);
    if (child > 0) {
        struct timespec five = {5, 0};
        memset(&info, 0, sizeof info);
        int got = sigtimedwait(&chld, &info, &five);
        int status = 0;
        check(got == SIGCHLD && info.si_signo == SIGCHLD && waitpid(child, &status, 0) == child && WIFEXITED(status),
              "SIGCHLD blocked: taken by sigtimedwait as a child ends, then waitpid");
        close(output);
    } else {
        printf("clib: SIGCHLD by sigwait not checked: this program may not start programs\n");
    }

    pthread_sigmask(SIG_SETMASK, &old_mask, NULL);
    sigaction(SIGUSR1, &old_usr1, NULL);
    sigaction(SIGUSR2, &old_usr2, NULL);
    alarm(0);
}

/* ---- a child's SIGCHLD, and then waitpid WNOHANG (cmake-3) ---- */

static volatile sig_atomic_t child_told, child_late;

static void on_child(int signal)
{
    (void)signal;
    child_told = 1;
}

/* The time limit on one child's SIGCHLD (clib-chld-wait-1): a SIGCHLD
 * the kernel never sends is a failed check, not a test that hangs. */
static void on_child_late(int signal)
{
    (void)signal;
    child_late = 1;
}

/* A child whose SIGCHLD never came: reaped if it ends within two
 * seconds, by WNOHANG every 10 ms - a blocking waitpid could miss the
 * same wake-up. 1 if it was reaped. */
static int reap_within(pid_t child)
{
    for (int tries = 0; tries < 200; tries++) {
        int status;
        if (waitpid(child, &status, WNOHANG) == child)
            return 1;
        struct timespec ten = {0, 10000000};
        nanosleep(&ten, NULL);
    }
    return 0;
}

/* POSIX: when SIGCHLD comes, the child is there to be waited for. A
 * program that waits for the signal and then asks with WNOHANG - as
 * libuv (ctest) and shells do - must find it, every time. The kernel
 * sends SIGCHLD just before it publishes the end (entry 105): this is
 * the tightest test of that order - the handler, then at once WNOHANG.
 * Fifty children, each this program again, ending at once. Each
 * SIGCHLD is waited for two seconds at most (SIGALRM): one that never
 * comes is counted and said, and the check fails rather than hangs. */
/* ppoll and pselect with a mask that lets SIGUSR1 in, while another
 * thread sends it at staggered moments - before the call, as it sets
 * the mask, as its wait begins, during the wait (ppoll-1). A handler
 * run inside the call must end it with EINTR. Before ppoll-1, one run
 * after the call had looked at its count of handlers and before its
 * wait began was waited through: the call came back 0 at its timeout,
 * the signal handled and lost to it. Most rounds miss that gap; the
 * check is that none of 400 falls in it unseen. And none ends EINTR with
 * no handler run: the sender thread, which blocks SIGUSR1, often takes
 * it from the kernel itself and hands it on, and the kernel wakes every
 * thread's wait for it - which poll took for EINTR (2 or 3 rounds in
 * 400 before ppoll-1). */
static volatile int race_handled;
static int race_round, race_sent;
static pthread_t race_waiter;

static void race_on_usr1(int signal)
{
    (void)signal;
    race_handled++;
}

static void *race_sender(void *unused)
{
    (void)unused;
    for (int round = 1; round <= 400; round++) {
        while (__atomic_load_n(&race_round, __ATOMIC_SEQ_CST) != round)
            sched_yield();
        /* 0 to 16 us after the round's start, in quarter microseconds. */
        long long until = now_ns(CLOCK_MONOTONIC) + (round % 64) * 250LL;
        while (now_ns(CLOCK_MONOTONIC) < until)
            ;
        pthread_kill(race_waiter, SIGUSR1);
        __atomic_store_n(&race_sent, round, __ATOMIC_SEQ_CST);
    }
    return NULL;
}

static void masked_wait_race(void)
{
    alarm(120);
    sigset_t usr1, open, old_mask;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    struct sigaction handler = {0}, old_usr1;
    handler.sa_handler = race_on_usr1;
    sigaction(SIGUSR1, &handler, &old_usr1);
    /* Blocked but in the calls: the sender thread inherits it blocked. */
    pthread_sigmask(SIG_BLOCK, &usr1, &old_mask);
    open = old_mask;
    sigdelset(&open, SIGUSR1);
    struct timespec none = {0, 0}, tenth = {0, 100 * 1000000L};
    sigtimedwait(&usr1, NULL, &none); /* nothing left over from before */
    race_waiter = pthread_self();
    race_round = race_sent = 0;
    pthread_t sender;
    if (pthread_create(&sender, NULL, race_sender, NULL) != 0) {
        check(0, "ppoll/pselect race: a thread to send SIGUSR1");
        pthread_sigmask(SIG_SETMASK, &old_mask, NULL);
        sigaction(SIGUSR1, &old_usr1, NULL);
        return;
    }
    int interrupted = 0, lost = 0, late = 0, wrong = 0;
    for (int round = 1; round <= 400; round++) {
        int before = race_handled;
        __atomic_store_n(&race_round, round, __ATOMIC_SEQ_CST);
        errno = 0;
        int result;
        if (round % 2) {
            result = ppoll(NULL, 0, &tenth, &open);
        } else {
            result = pselect(0, NULL, NULL, NULL, &tenth, &open);
        }
        int error = errno;
        int ran = race_handled != before;
        /* This round's signal sent before the next is begun. */
        long long give_up = now_ns(CLOCK_MONOTONIC) + 2000000000LL;
        while (__atomic_load_n(&race_sent, __ATOMIC_SEQ_CST) != round && now_ns(CLOCK_MONOTONIC) < give_up)
            sched_yield();
        if (ran && result == -1 && error == EINTR) {
            interrupted++;
        } else if (ran && result == 0) {
            lost++; /* handled inside the call, and waited through */
        } else if (!ran && result == 0) {
            late++; /* sent after the call: still pending, taken here */
            sigtimedwait(&usr1, NULL, &none);
        } else {
            if (wrong++ == 0)
                printf("clib: ppoll/pselect race, round %d: %d, errno %d, the handler %s\n", round, result, error,
                       ran ? "run" : "not run");
        }
    }
    pthread_join(sender, NULL);
    sigtimedwait(&usr1, NULL, &none);
    pthread_sigmask(SIG_SETMASK, &old_mask, NULL);
    sigaction(SIGUSR1, &old_usr1, NULL);
    alarm(0);
    if (lost != 0 || wrong != 0)
        printf("clib: ppoll/pselect race: %d interrupted, %d lost, %d late, %d otherwise\n", interrupted, lost, late, wrong);
    check(lost == 0 && wrong == 0 && interrupted + late == 400,
          "ppoll and pselect: a SIGUSR1 handled in the call ends it with EINTR, whenever it comes (400 rounds)");
}

/* Descriptors handed to a program it starts (open-max-1, webkit-1):
 * each that is not close-on-exec goes to the child on a channel filled
 * before it starts, which holds 32 messages - one descriptor each while
 * they fit, the rest in batches of up to 8 (abi::descriptors::BATCH), so
 * 200 reach the child whole: by posix_spawn, by a start stopped (the
 * scheduling attributes), by exec, and to a program that never reads
 * them. With 40 it said EMFILE before batches. Close-on-exec, they stay
 * here. */
static void many_handed(void)
{
    enum { MANY = 200 };
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0) {
        check(0, "many handed: /proc/self/exe");
        return;
    }
    self[named] = '\0';
    int held[MANY], opened = 0;
    while (opened < MANY && (held[opened] = open(self, O_RDONLY)) >= 0)
        opened++;
    check(opened == MANY, "200 descriptors open, not close-on-exec");
    int mine = 0;
    for (int fd = 3; fd < 256; fd++)
        mine += fcntl(fd, F_GETFD) == 0;
    /* The child says how many it has (`share-fds`, its exit status). */
    char *argv[] = {self, "share-fds", NULL};
    pid_t child;
    int status = -1;
    int error = posix_spawn(&child, self, NULL, NULL, argv, environ);
    check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) >= MANY && WEXITSTATUS(status) <= mine,
          "200 to hand on: the child has every one, past 32 in batches");
    if (!WIFEXITED(status) || WEXITSTATUS(status) < MANY)
        printf("clib: many handed: error %d, the child had %d of %d\n", error, WIFEXITED(status) ? WEXITSTATUS(status) : -1, mine);
    /* A umask not the default goes first, alone: one message fewer for
     * the descriptors. */
    mode_t old_mask = umask(077);
    char *mask_argv[] = {self, "share-fds-077", NULL};
    status = -1;
    error = posix_spawn(&child, self, NULL, NULL, mask_argv, environ);
    umask(old_mask);
    check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) >= MANY && WEXITSTATUS(status) <= mine,
          "200 to hand on with a umask before them: the umask and every one");
    /* Started stopped (POSIX_SPAWN_SETSCHEDPARAM 0: given its priority
     * before its first instruction): every message was sent before. */
    posix_spawnattr_t stopped;
    struct sched_param param = {0};
    posix_spawnattr_init(&stopped);
    posix_spawnattr_setflags(&stopped, POSIX_SPAWN_SETSCHEDPARAM);
    posix_spawnattr_setschedparam(&stopped, &param);
    status = -1;
    error = posix_spawn(&child, self, NULL, &stopped, argv, environ);
    posix_spawnattr_destroy(&stopped);
    check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) >= MANY && WEXITSTATUS(status) <= mine,
          "200 to a child started stopped: every one");
    /* An exec hands them down the same way (`exec-share-fds`). */
    char *exec_argv[] = {self, "exec-share-fds", NULL};
    status = -1;
    error = posix_spawn(&child, self, NULL, NULL, exec_argv, environ);
    check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) >= MANY && WEXITSTATUS(status) <= mine,
          "200 through an exec: every one");
    /* A program with no C library never reads its descriptor channel:
     * the spawn still returns, and the program runs. */
    int note = open("/tmp/clib-many", O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
    if (note >= 0) {
        write(note, "many handed: cat ran\n", 21);
        close(note);
    }
    char *cat_argv[] = {"cat", "/tmp/clib-many", NULL};
    status = -1;
    error = posix_spawnp(&child, "cat", NULL, NULL, cat_argv, environ);
    if (error == ENOENT) {
        skip(1, "200 descriptors to a program that never reads them", "no cat on this disk");
    } else {
        check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "200 to a program that never reads them (cat, in Rust): it starts and ends");
        if (error != 0 || !WIFEXITED(status) || WEXITSTATUS(status) != 0)
            printf("clib: many handed: cat: error %d, status %#x\n", error, status);
    }
    unlink("/tmp/clib-many");
    int still = 0;
    for (int n = 0; n < opened; n++)
        still += fcntl(held[n], F_GETFD) == 0;
    check(still == opened, "all 200 are still here");
    for (int n = 0; n < opened; n++)
        fcntl(held[n], F_SETFD, FD_CLOEXEC);
    char *exit_argv[] = {self, "exit", NULL};
    status = -1;
    error = posix_spawn(&child, self, NULL, NULL, exit_argv, environ);
    check(error == 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
          "the same 200 close-on-exec: the start works");
    while (opened > 0)
        close(held[--opened]);
}

static void child_signals(void)
{
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0) {
        check(0, "child signals: /proc/self/exe");
        return;
    }
    self[named] = '\0';
    struct sigaction action = {0}, old, late = {0}, old_late;
    action.sa_handler = on_child;
    sigaction(SIGCHLD, &action, &old);
    late.sa_handler = on_child_late;
    sigaction(SIGALRM, &late, &old_late);
    sigset_t child_set, before;
    sigemptyset(&child_set);
    sigaddset(&child_set, SIGCHLD);
    sigprocmask(SIG_BLOCK, &child_set, &before);
    int started = 0, missed = 0, lost = 0;
    for (int n = 0; n < 50; n++) {
        child_told = 0;
        child_late = 0;
        pid_t child;
        char *argv[] = {self, "exit", NULL};
        if (posix_spawn(&child, self, NULL, NULL, argv, environ) != 0)
            break;
        started++;
        struct itimerval limit = {{0, 0}, {2, 0}}, off = {{0, 0}, {0, 0}};
        setitimer(ITIMER_REAL, &limit, NULL);
        while (!child_told && !child_late)
            sigsuspend(&before); /* SIGCHLD let in only here */
        setitimer(ITIMER_REAL, &off, NULL);
        if (!child_told) {
            lost++;
            if (!reap_within(child)) {
                printf("clib: child %d never ended, nor its SIGCHLD came: child signals stopped at %d of 50\n", (int)child, started);
                break;
            }
            continue;
        }
        int status;
        if (waitpid(child, &status, WNOHANG) != child) {
            missed++;
            waitpid(child, &status, 0);
        }
    }
    sigprocmask(SIG_SETMASK, &before, NULL);
    sigaction(SIGCHLD, &old, NULL);
    sigaction(SIGALRM, &old_late, NULL);
    if (started == 0) {
        printf("clib: child signals not checked: this program may not start programs\n");
        return;
    }
    if (missed)
        printf("clib: waitpid WNOHANG did not find %d of %d children after their SIGCHLD\n", missed, started);
    if (lost)
        printf("clib: %d of %d children's SIGCHLD not seen in 2 s\n", lost, started);
    check(started == 50 && missed == 0 && lost == 0, "a child's SIGCHLD, then waitpid WNOHANG finds it: 50 times");
}

/* Shared memory by name (J59): shm_open, ftruncate, mmap MAP_SHARED,
 * shm_unlink - what sem_open is made on. The child, started as "clib
 * shm-child NAME", opens the parent's object, finds the parent's bytes
 * and writes its own; the parent sees them without anything copied. */
static int shm_child(const char *name)
{
    int fd = shm_open(name, O_RDWR, 0);
    if (fd < 0)
        return 2;
    char *shared = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (shared == MAP_FAILED)
        return 3;
    if (strcmp(shared, "from the parent") != 0)
        return 4;
    strcpy(shared + 2048, "from the child");
    return munmap(shared, 4096) == 0 ? 0 : 5;
}

/* A descriptor stays with the object it opened, and each mapping is as
 * long as mmap was asked (the review of shm-idl-1). `name` is free;
 * `page` the machine's page size. */
static void shm_identity(const char *name, long page)
{
    int old = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
    check(old >= 0, "shm_open makes a second shared memory object");
    if (old < 0)
        return;
    int flags = fcntl(old, F_GETFL);
    check(flags >= 0 && (flags & O_ACCMODE) == O_RDWR, "F_GETFL of a shared memory object opened O_RDWR: O_RDWR");
    struct stat was, is;
    check(fstat(old, &was) == 0 && was.st_size == 0, "fstat of one not sized: 0 bytes");
    check(shm_unlink(name) == 0, "shm_unlink of one not sized");
    int now = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
    check(now >= 0 && ftruncate(now, 2 * page) == 0, "a new object of the same name, sized");
    if (now < 0) {
        close(old);
        return;
    }
    check(fstat(old, &was) == 0 && was.st_size == 0 && fstat(now, &is) == 0 && is.st_size == 2 * page && was.st_ino != is.st_ino,
          "an object removed before it was sized stays itself: not the new one of its name");
    errno = 0;
    check(ftruncate(old, page) != 0 && errno == EINVAL, "ftruncate of an object removed before it was sized: EINVAL, the new one untouched");
    errno = 0;
    check(mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, old, 0) == MAP_FAILED && errno == ENXIO,
          "mmap of an object removed before it was sized: ENXIO, not the new one");
    check(fstat(now, &is) == 0 && is.st_size == 2 * page, "the new object keeps its size");
    close(old);
    int again = shm_open(name, O_RDONLY, 0);
    struct stat seen;
    check(again >= 0 && fstat(again, &seen) == 0 && seen.st_ino == is.st_ino && (fcntl(again, F_GETFL) & O_ACCMODE) == O_RDONLY,
          "two descriptors of one object: one st_ino; F_GETFL of an O_RDONLY one: O_RDONLY");
    if (again >= 0) {
        errno = 0;
        check(ftruncate(again, 2 * page) != 0 && errno == EINVAL, "ftruncate through an O_RDONLY descriptor: EINVAL");
        close(again);
    }
    /* A page of a two-page object, unmapped with the length it was
     * mapped with: gone (msync of it: ENOMEM, not mapped) - before the
     * review it stayed mapped for good. */
    char *part = mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, now, 0);
    check(part != MAP_FAILED, "mmap of the first page of a two-page object");
    if (part != MAP_FAILED) {
        part[0] = 'p';
        check(msync(part, (size_t)page, MS_SYNC) == 0, "msync of a shared memory mapping");
        check(munmap(part, (size_t)page) == 0, "munmap with the length it was mapped with");
        errno = 0;
        check(msync(part, (size_t)page, MS_SYNC) != 0 && errno == ENOMEM, "after that munmap it is not mapped any more");
        char *both = mmap(NULL, (size_t)(2 * page), PROT_READ, MAP_SHARED, now, 0);
        check(both != MAP_FAILED && both[0] == 'p', "the object keeps what was written through the mapping gone");
        if (both != MAP_FAILED)
            munmap(both, (size_t)(2 * page));
    }
    close(now);
    shm_unlink(name);
}

static void shared_memory(void)
{
    long page = getpagesize();
    char name[48];
    snprintf(name, sizeof name, "/clib-shm-%d", (int)getpid());
    shm_unlink(name); /* a run before that ended early */
    errno = 0;
    check(shm_open(name, O_RDWR, 0) < 0 && errno == ENOENT, "shm_open of a name not there: ENOENT");
    errno = 0;
    check(shm_open("/a/b", O_RDWR | O_CREAT, 0600) < 0 && errno == EINVAL, "shm_open of a name with '/' inside: EINVAL");
    int fd = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
    check(fd >= 0 && (fcntl(fd, F_GETFD) & FD_CLOEXEC), "shm_open makes a shared memory object, close-on-exec as POSIX says");
    if (fd < 0)
        return;
    errno = 0;
    check(shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600) < 0 && errno == EEXIST, "shm_open O_EXCL of one there: EEXIST");
    errno = 0;
    check(mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENXIO,
          "mmap of a shared memory object not sized yet: ENXIO");
    check(ftruncate(fd, 12) == 0, "ftruncate sizes a shared memory object");
    check(ftruncate(fd, 12) == 0, "ftruncate to the same size again");
    errno = 0;
    check(ftruncate(fd, 2 * page) != 0 && errno == ENOTSUP, "ftruncate to another size: ENOTSUP");
    struct stat st;
    check(fstat(fd, &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 12 && (st.st_mode & 0777) == 0600,
          "fstat of a shared memory object: a file of its size and mode");
    errno = 0;
    check(mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fd, (off_t)page) == MAP_FAILED && errno == EINVAL,
          "mmap of a shared memory object from past its start: EINVAL");
    errno = 0;
    check(mmap(NULL, (size_t)(2 * page), PROT_READ, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENXIO,
          "mmap of more than a shared memory object (its size, to a page): ENXIO");
    char *shared = mmap(NULL, 12, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    check(shared != MAP_FAILED && (uintptr_t)shared % (uintptr_t)getpagesize() == 0, "mmap MAP_SHARED of a shared memory object");
    close(fd);
    if (shared == MAP_FAILED) {
        shm_unlink(name);
        return;
    }
    strcpy(shared, "from the parent"); /* past the 12 bytes: still its page, as on Unix */
    int readonly = shm_open(name, O_RDONLY, 0);
    check(readonly >= 0, "shm_open O_RDONLY of one there");
    if (readonly >= 0) {
        errno = 0;
        check(mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, readonly, 0) == MAP_FAILED && errno == EACCES,
              "mmap MAP_SHARED PROT_WRITE of an O_RDONLY one: EACCES");
        char *seen = mmap(NULL, 4096, PROT_READ, MAP_SHARED, readonly, 0);
        check(seen != MAP_FAILED && seen != shared && strcmp(seen, "from the parent") == 0,
              "a second mapping of a shared memory object: the same bytes");
        char *copy = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE, readonly, 0);
        check(copy != MAP_FAILED && strcmp(copy, "from the parent") == 0, "mmap MAP_PRIVATE of one: a copy of its bytes");
        if (copy != MAP_FAILED) {
            copy[0] = 'F';
            check(shared[0] == 'f', "a write to a MAP_PRIVATE copy is not shared");
            munmap(copy, 4096);
        }
        if (seen != MAP_FAILED) {
            shared[1] = 'R';
            check(seen[1] == 'R', "a write through one shared mapping is seen in another at once");
            shared[1] = 'r';
            munmap(seen, 4096);
        }
        close(readonly);
    }
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int status = -1;
    if (named > 0) {
        self[named] = '\0';
        char *argv[] = {self, "shm-child", name, NULL};
        pid_t child = -1;
        if (posix_spawn(&child, self, NULL, NULL, argv, environ) == 0)
            waitpid(child, &status, 0);
    }
    check(WIFEXITED(status) && WEXITSTATUS(status) == 0, "another program opens and maps the same shared memory object");
    check(strcmp(shared + 2048, "from the child") == 0, "what the other program wrote is seen here");
    check(shm_unlink(name) == 0, "shm_unlink");
    errno = 0;
    check(shm_open(name, O_RDWR, 0) < 0 && errno == ENOENT, "shm_open after shm_unlink: ENOENT");
    errno = 0;
    check(shm_unlink(name) != 0 && errno == ENOENT, "shm_unlink of a name not there: ENOENT");
    check(strcmp(shared, "from the parent") == 0, "a mapping outlives its name and its descriptor");
    check(munmap(shared, 12) == 0, "munmap of a shared memory object's mapping");
    errno = 0;
    check(msync(shared, 12, MS_SYNC) != 0 && errno == ENOMEM, "and it is not mapped any more");
    shm_identity(name, page);
}

/* Shared memory with no name (webkit-1): shm_open(SHM_ANON) and
 * memfd_create - the program's own object, made when ftruncate sizes
 * it, no file service asked. */
static void unnamed_shared_memory(void)
{
    long page = getpagesize();
    errno = 0;
    check(shm_open(SHM_ANON, O_RDONLY, 0600) < 0 && errno == EINVAL, "shm_open(SHM_ANON, O_RDONLY): EINVAL");
    int fd = shm_open(SHM_ANON, O_RDWR | O_CREAT, 0640);
    check(fd >= 0 && (fcntl(fd, F_GETFD) & FD_CLOEXEC), "shm_open(SHM_ANON, O_RDWR) gives a descriptor, close-on-exec");
    if (fd < 0)
        return;
    check((fcntl(fd, F_GETFL) & O_ACCMODE) == O_RDWR, "an unnamed object is read and written");
    errno = 0;
    check(mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENXIO,
          "mmap of an unnamed object not sized yet: ENXIO");
    struct stat st;
    check(fstat(fd, &st) == 0 && st.st_size == 0 && (st.st_mode & 0777) == 0640, "fstat of an unnamed object not sized: 0 bytes, its mode");
    check(ftruncate(fd, 3 * page) == 0, "ftruncate sizes an unnamed object");
    check(ftruncate(fd, 3 * page) == 0, "ftruncate to the same size again");
    errno = 0;
    check(ftruncate(fd, page) != 0 && errno == ENOTSUP, "ftruncate of an unnamed object to another size: ENOTSUP");
    struct stat again;
    check(fstat(fd, &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 3 * page, "fstat of an unnamed object: its size");
    errno = 0;
    check(mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fd, (off_t)page) == MAP_FAILED && errno == EINVAL,
          "mmap of an unnamed object from past its start: EINVAL");
    errno = 0;
    check(mmap(NULL, (size_t)(4 * page), PROT_READ, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENXIO,
          "mmap of more than an unnamed object: ENXIO");
    char *first = mmap(NULL, (size_t)(3 * page), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    check(first != MAP_FAILED, "mmap MAP_SHARED of an unnamed object");
    int copy = dup(fd);
    check(copy >= 0 && fstat(copy, &again) == 0 && again.st_ino == st.st_ino, "a dup of an unnamed object is the same object");
    close(fd);
    char *second = copy >= 0 ? mmap(NULL, (size_t)(3 * page), PROT_READ, MAP_SHARED, copy, 0) : MAP_FAILED;
    check(second != MAP_FAILED, "a second mapping through the dup");
    if (first != MAP_FAILED && second != MAP_FAILED) {
        check(second[0] == 0 && second[3 * page - 1] == 0, "an unnamed object starts zeroed");
        strcpy(first + page, "unnamed");
        check(strcmp(second + page, "unnamed") == 0, "a write through one mapping of an unnamed object is seen in the other");
    }
    if (second != MAP_FAILED)
        munmap(second, (size_t)(3 * page));
    if (copy >= 0)
        close(copy);
    if (first != MAP_FAILED) {
        check(strcmp(first + page, "unnamed") == 0, "a mapping outlives the unnamed object's descriptors");
        munmap(first, (size_t)(3 * page));
    }
    int other = shm_open(SHM_ANON, O_RDWR, 0600);
    check(other >= 0 && fstat(other, &again) == 0 && again.st_ino != st.st_ino, "each SHM_ANON is a new object");
    if (other >= 0) {
        char *theirs = ftruncate(other, 3 * page) == 0 ? mmap(NULL, (size_t)(3 * page), PROT_READ, MAP_SHARED, other, 0) : MAP_FAILED;
        check(theirs != MAP_FAILED && theirs[page] == 0, "a new SHM_ANON has its own memory, not the last one's bytes");
        if (theirs != MAP_FAILED)
            munmap(theirs, (size_t)(3 * page));
        close(other);
    }

    errno = 0;
    check(memfd_create(NULL, 0) < 0 && errno == EFAULT, "memfd_create with no name: EFAULT");
    errno = 0;
    check(shm_unlink(SHM_ANON) != 0 && errno == EINVAL, "shm_unlink(SHM_ANON): EINVAL");
    errno = 0;
    check(memfd_create("clib", 2 /* MFD_ALLOW_SEALING */) < 0 && errno == EINVAL, "memfd_create asked for sealing: EINVAL");
    char longname[251];
    memset(longname, 'n', 250);
    longname[250] = '\0';
    errno = 0;
    check(memfd_create(longname, 0) < 0 && errno == EINVAL, "memfd_create with a name over 249 bytes: EINVAL");
    longname[249] = '\0';
    int plain = memfd_create(longname, 0);
    check(plain >= 0 && !(fcntl(plain, F_GETFD) & FD_CLOEXEC), "memfd_create with a 249-byte name, not close-on-exec");
    if (plain >= 0)
        close(plain);
    int mfd = memfd_create("clib", MFD_CLOEXEC);
    check(mfd >= 0 && (fcntl(mfd, F_GETFD) & FD_CLOEXEC), "memfd_create(MFD_CLOEXEC): close-on-exec");
    if (mfd < 0)
        return;
    check(ftruncate(mfd, 100) == 0, "ftruncate sizes a memfd");
    char *bytes = mmap(NULL, 100, PROT_READ | PROT_WRITE, MAP_SHARED, mfd, 0);
    check(bytes != MAP_FAILED, "mmap of a memfd");
    if (bytes != MAP_FAILED) {
        bytes[99] = 'z';
        char *privately = mmap(NULL, 100, PROT_READ | PROT_WRITE, MAP_PRIVATE, mfd, 0);
        check(privately != MAP_FAILED && privately[99] == 'z', "mmap MAP_PRIVATE of a memfd: a copy of its bytes");
        if (privately != MAP_FAILED) {
            privately[99] = 'y';
            check(bytes[99] == 'z', "a write to the private copy of a memfd is not shared");
            munmap(privately, 100);
        }
        munmap(bytes, 100);
    }
    close(mfd);
}

/* webkit-1 (design webkit.md §10): descriptors that travel. `clib
 * pass-child PAIR STREAM UNSIZED PLAIN TCP UNIX WRITER`, started by
 * passing_spawn:
 *   PAIR     a SOCK_SEQPACKET pair's end handed as adddup2(fd, fd) - GLib's
 *            launcher's way - non-blocking where it came from;
 *   59       another SOCK_SEQPACKET end, moved to this number;
 *   PLAIN    a third, not close-on-exec, handed with no action;
 *   STREAM   a SOCK_STREAM pair's end shut for writing where it came from;
 *   58       a SOCK_STREAM end, not shut: "p" waits on it;
 *   60       a memory object with no name, read and written;
 *   57       a named object opened O_RDONLY;
 *   UNSIZED, TCP, UNIX  an object not sized, a TCP socket and an unnamed
 *            AF_UNIX socket, none of which can travel;
 *   WRITER   a named object's descriptor, close-on-exec as shm_open's are.
 * It writes into the object, answers on each end and says "done" on
 * PAIR last. The number of the first thing not as it should be, or 0. */
static int pass_child(char **argv)
{
    int pair = atoi(argv[0]), stream = atoi(argv[1]), unsized = atoi(argv[2]), plain = atoi(argv[3]);
    int tcp = atoi(argv[4]), unnamed = atoi(argv[5]), writer = atoi(argv[6]);
    int type = 0;
    socklen_t length = sizeof type;
    if (getsockopt(pair, SOL_SOCKET, SO_TYPE, &type, &length) != 0 || type != SOCK_SEQPACKET)
        return 2;
    if (!(fcntl(pair, F_GETFL) & O_NONBLOCK))
        return 3;
    /* (4: that it came at all says adddup2(fd, fd) cleared its
     * close-on-exec; a child's descriptors start without the mark.) */
    struct stat st;
    long page = getpagesize();
    if (fstat(60, &st) != 0 || st.st_size != page || (st.st_mode & 0777) != 0600)
        return 5;
    if ((fcntl(60, F_GETFL) & O_ACCMODE) != O_RDWR)
        return 6;
    char *shared = mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, 60, 0);
    if (shared == MAP_FAILED)
        return 7;
    if (strcmp(shared, "from the parent") != 0)
        return 8;
    strcpy(shared + 100, "from the child");
    munmap(shared, (size_t)page);
    errno = 0;
    if (send(stream, "x", 1, MSG_NOSIGNAL) != -1 || errno != EPIPE)
        return 9;
    length = sizeof type;
    if (getsockopt(stream, SOL_SOCKET, SO_TYPE, &type, &length) != 0 || type != SOCK_STREAM)
        return 10;
    errno = 0;
    if (fcntl(unsized, F_GETFD) != -1 || errno != EBADF)
        return 11;
    if (send(plain, "plain", 5, 0) != 5)
        return 12;
    if (send(59, "moved", 5, 0) != 5 || (fcntl(59, F_GETFL) & O_NONBLOCK))
        return 13;
    char got[4] = {0};
    if (recv(58, got, sizeof got, 0) != 1 || got[0] != 'p' || send(58, "s", 1, 0) != 1)
        return 14;
    if ((fcntl(57, F_GETFL) & O_ACCMODE) != O_RDONLY)
        return 15;
    errno = 0;
    if (mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, 57, 0) != MAP_FAILED)
        return 16;
    char *named = mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, 57, 0);
    if (named == MAP_FAILED || strcmp(named, "named") != 0)
        return 17;
    munmap(named, (size_t)page);
    errno = 0;
    if (fcntl(tcp, F_GETFD) != -1 || errno != EBADF)
        return 18;
    errno = 0;
    if (fcntl(unnamed, F_GETFD) != -1 || errno != EBADF)
        return 19;
    errno = 0;
    if (fcntl(writer, F_GETFD) != -1 || errno != EBADF)
        return 21;
    return send(pair, "done", 4, 0) == 4 ? 0 : 20;
}

/* Socket pairs' ends and memory objects handed to a child by posix_spawn
 * at 3 and up (webkit-1): by adddup2(fd, fd), moved, and with no action;
 * what cannot travel is left behind and the spawn still works. */
static socklen_t unix_address(struct sockaddr_un *address, const char *path);
static int unix_connect(const char *path, int type);

/* One round of passing_spawn: `via_exec` 0 spawns pass-child, 1 spawns
 * pass-exec, which execs pass-child with what it was handed (exec hands
 * descriptors down as a spawn does). */
static void passing_round(const char *self, int via_exec)
{
    long page = getpagesize();
    int seq[2] = {-1, -1}, other[2] = {-1, -1}, plain[2] = {-1, -1}, str[2] = {-1, -1}, live[2] = {-1, -1};
    check(socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, seq) == 0, "pass: a SOCK_SEQPACKET pair");
    check(socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, other) == 0, "pass: another, to be moved");
    check(socketpair(AF_UNIX, SOCK_SEQPACKET, 0, plain) == 0, "pass: a third, not close-on-exec");
    check(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, str) == 0, "pass: a SOCK_STREAM pair");
    check(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, live) == 0, "pass: another SOCK_STREAM pair");
    check(fcntl(seq[1], F_SETFL, O_NONBLOCK) == 0, "pass: the end to hand on made non-blocking");
    check(shutdown(str[1], SHUT_WR) == 0, "pass: the stream end to hand on shut for writing");
    check(send(live[0], "p", 1, 0) == 1, "pass: a byte waiting for the child on a stream end");
    int memory = memfd_create("pass", MFD_CLOEXEC);
    char *shared = memory >= 0 && ftruncate(memory, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0) : MAP_FAILED;
    check(shared != MAP_FAILED, "pass: a memory object sized and mapped");
    int unsized = memfd_create("unsized", 0);
    check(unsized >= 0 && !(fcntl(unsized, F_GETFD) & FD_CLOEXEC), "pass: an object not sized, not close-on-exec");
    shm_unlink("/clib-pass");
    int writer = shm_open("/clib-pass", O_RDWR | O_CREAT | O_EXCL, 0644);
    char *named = writer >= 0 && ftruncate(writer, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, writer, 0) : MAP_FAILED;
    if (named != MAP_FAILED)
        strcpy(named, "named");
    int reader = shm_open("/clib-pass", O_RDONLY, 0);
    check(named != MAP_FAILED && reader >= 0, "pass: a named object, and a descriptor of it only to read");
    /* A TCP socket where there is a network service (a boot with none
     * refuses one); an unnamed AF_UNIX socket always. */
    int tcp = socket(AF_INET, SOCK_STREAM, 0);
    int unnamed = socket(AF_UNIX, SOCK_STREAM, 0);
    check(unnamed >= 0, "pass: an unnamed AF_UNIX socket, not close-on-exec");
    /* A named SOCK_SEQPACKET connection: the listener and both ends of a
     * connection, none of which can travel (a connection's peer pid and
     * name would be lost). */
    const char *path = "/tmp/clib-pass.sock";
    unlink(path);
    struct sockaddr_un address;
    socklen_t address_length = unix_address(&address, path);
    int listener = socket(AF_UNIX, SOCK_SEQPACKET, 0);
    int ok = listener >= 0 && bind(listener, (struct sockaddr *)&address, address_length) == 0 && listen(listener, 1) == 0;
    int connected = ok ? unix_connect(path, SOCK_SEQPACKET) : -1;
    int accepted = connected >= 0 ? accept(listener, NULL, NULL) : -1;
    check(accepted >= 0, "pass: a named SOCK_SEQPACKET connection, its listener and its ends");
    /* The numbers the actions give must be free in the child: below 57. */
    int highest = 0;
    int mine[] = {seq[1], str[1], unsized, plain[1], tcp, unnamed, listener, connected, accepted, writer, reader};
    for (size_t n = 0; n < sizeof mine / sizeof mine[0]; n++)
        highest = mine[n] > highest ? mine[n] : highest;
    check(highest < 57, "pass: this program's descriptors are all below 57");
    pid_t child = -1;
    int error = -1;
    if (seq[1] >= 0 && other[1] >= 0 && plain[1] >= 0 && str[1] >= 0 && live[1] >= 0 && shared != MAP_FAILED && unsized >= 0 && reader >= 0 && unnamed >= 0 && accepted >= 0 && highest < 57) {
        strcpy(shared, "from the parent");
        posix_spawn_file_actions_t actions;
        /* A pair's end asked for as standard output: EBADF, as before
         * sockets could travel - never a child with no output. */
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, seq[1], 1);
        char *exit_argv[] = {(char *)self, "exit", NULL};
        check(posix_spawn(&child, self, &actions, NULL, exit_argv, environ) == EBADF, "pass: a pair's end as standard output: EBADF");
        posix_spawn_file_actions_destroy(&actions);
        /* Asked for by an action and unable to travel: the spawn fails
         * with why, never a child missing what it was promised. */
        int refusals[][2] = {{unsized, EINVAL}, {unnamed, EOPNOTSUPP}, {listener, EOPNOTSUPP}, {connected, EOPNOTSUPP}, {accepted, EOPNOTSUPP}};
        int refused = 0;
        for (size_t n = 0; n < sizeof refusals / sizeof refusals[0]; n++) {
            posix_spawn_file_actions_init(&actions);
            posix_spawn_file_actions_adddup2(&actions, refusals[n][0], 56);
            int said = posix_spawn(&child, self, &actions, NULL, exit_argv, environ);
            posix_spawn_file_actions_destroy(&actions);
            refused += said == refusals[n][1];
            if (said != refusals[n][1])
                printf("clib: pass refusal %d said %d\n", (int)n, said);
            if (said == 0)
                waitpid(child, NULL, 0);
        }
        check(refused == 5, "pass: an object not sized (EINVAL), an unnamed socket, a listener and a connection's ends (EOPNOTSUPP) asked for by dup2");
        /* A spawn that fails after the ends were described leaves no copy
         * here: the moved pair's other end still sees the end once ours
         * goes (below). */
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, other[1], 59);
        char *none_argv[] = {"/no/such/program", NULL};
        check(posix_spawn(&child, "/no/such/program", &actions, NULL, none_argv, environ) != 0, "pass: a spawn of no program, a pair's end handed, fails");
        posix_spawn_file_actions_destroy(&actions);
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, seq[1], seq[1]);
        posix_spawn_file_actions_adddup2(&actions, other[1], 59);
        posix_spawn_file_actions_adddup2(&actions, str[1], str[1]);
        posix_spawn_file_actions_adddup2(&actions, live[1], 58);
        posix_spawn_file_actions_adddup2(&actions, memory, 60);
        posix_spawn_file_actions_adddup2(&actions, reader, 57);
        char numbers[7][12];
        int given[7] = {seq[1], str[1], unsized, plain[1], tcp >= 0 ? tcp : unnamed, unnamed, writer};
        for (int n = 0; n < 7; n++)
            snprintf(numbers[n], sizeof numbers[n], "%d", given[n]);
        char *argv[] = {(char *)self, via_exec ? "pass-exec" : "pass-child", numbers[0], numbers[1], numbers[2], numbers[3], numbers[4], numbers[5], numbers[6], NULL};
        error = posix_spawn(&child, self, &actions, NULL, argv, environ);
        posix_spawn_file_actions_destroy(&actions);
    }
    check(error == 0, "pass: a child given pairs' ends and memory objects, with sockets left behind");
    if (error == 0) {
        check(fcntl(seq[1], F_GETFL) & O_NONBLOCK, "pass: the end is still non-blocking here");
        /* Ours closed: a child that fails ends the pair, and the recv
         * below sees the end rather than waiting for ever. */
        close(seq[1]);
        seq[1] = -1;
        char got[8] = {0};
        check(recv(seq[0], got, sizeof got, 0) == 4 && memcmp(got, "done", 4) == 0, "pass: the child said done on the pair end it was handed");
        int status = -1;
        check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0, "pass: the child found everything as it was handed");
        if (!WIFEXITED(status) || WEXITSTATUS(status) != 0)
            printf("clib: pass-child said %d\n", WIFEXITED(status) ? WEXITSTATUS(status) : -1);
        check(strcmp(shared + 100, "from the child") == 0, "pass: what the child wrote into the object is seen here");
        memset(got, 0, sizeof got);
        check(recv(plain[0], got, sizeof got, MSG_DONTWAIT) == 5 && memcmp(got, "plain", 5) == 0, "pass: an end handed with no action answered");
        memset(got, 0, sizeof got);
        check(recv(other[0], got, sizeof got, MSG_DONTWAIT) == 5 && memcmp(got, "moved", 5) == 0, "pass: an end moved to 59 answered");
        check(recv(live[0], got, 1, MSG_DONTWAIT) == 1 && got[0] == 's', "pass: a stream end read and written in the child");
        /* The child is gone: with our own ends closed, nothing else holds
         * a copy - none was left behind here by the spawn. */
        check(recv(seq[0], got, sizeof got, MSG_DONTWAIT) == 0, "pass: the pair ended once the child and we closed our ends");
        close(other[1]);
        other[1] = -1;
        check(recv(other[0], got, sizeof got, MSG_DONTWAIT) == 0, "pass: the moved pair ended too");
        close(live[1]);
        live[1] = -1;
        check(recv(live[0], got, sizeof got, MSG_DONTWAIT) == 0, "pass: and the stream pair");
        close(plain[1]);
        plain[1] = -1;
        check(recv(plain[0], got, sizeof got, MSG_DONTWAIT) == 0, "pass: and the pair handed with no action");
    }
    unlink(path);
    if (shared != MAP_FAILED)
        munmap(shared, (size_t)page);
    if (named != MAP_FAILED)
        munmap(named, (size_t)page);
    shm_unlink("/clib-pass");
    int opened[] = {seq[0], seq[1], other[0], other[1], plain[0], plain[1], str[0], str[1], live[0], live[1], memory, unsized, writer, reader, tcp, unnamed, listener, connected, accepted};
    for (size_t n = 0; n < sizeof opened / sizeof opened[0]; n++)
        if (opened[n] >= 0)
            close(opened[n]);
}

/* Socket pairs' ends and memory objects handed to a child at 3 and up
 * (webkit-1), by posix_spawn and by exec. */
static void passing_spawn(void)
{
    char self[PATH_MAX];
    ssize_t named_length = readlink("/proc/self/exe", self, sizeof self - 1);
    check(named_length > 0, "pass: /proc/self/exe");
    if (named_length <= 0)
        return;
    self[named_length] = '\0';
    passing_round(self, 0);
    passing_round(self, 1);
}

/* webkit-1 (design webkit.md §10): descriptors sent over a
 * SOCK_SEQPACKET pair with sendmsg's SCM_RIGHTS. */

/* libc's hooks for these checks (libc/src/sockets.rs): a message sent
 * as it is, with handles made from descriptors (-1 a plain memory
 * object, -2 a pager's), each with exactly its rights; and the handle
 * table filled to leave - 1 free handles (0: given back). */
int __taaj_test_send_raw(int fd, const void *bytes, size_t length, const int *sources, const unsigned *rights, size_t count);
int __taaj_test_fill_handles(int leave);

/* taaj's rights bits, as a raw send gives them. */
enum { R_SEND = 1, R_RECEIVE = 2, R_DUPLICATE = 4, R_TRANSFER = 8, R_READ = 16, R_WRITE = 32 };
#define R_PAIR (R_SEND | R_RECEIVE | R_DUPLICATE | R_TRANSFER)
#define R_SHM (R_READ | R_WRITE | R_DUPLICATE | R_TRANSFER)

/* sendmsg of `length` bytes with `count` descriptors (up to 16) as one
 * SCM_RIGHTS message. */
static ssize_t send_fds(int socket, const char *data, size_t length, const int *fds, int count, int flags)
{
    struct iovec part = {(void *)data, length};
    union {
        struct cmsghdr header;
        char bytes[CMSG_SPACE(16 * sizeof(int))];
    } control;
    memset(&control, 0, sizeof control);
    struct msghdr message;
    memset(&message, 0, sizeof message);
    message.msg_iov = &part;
    message.msg_iovlen = 1;
    if (count > 0) {
        message.msg_control = control.bytes;
        message.msg_controllen = CMSG_SPACE(count * sizeof(int));
        struct cmsghdr *header = CMSG_FIRSTHDR(&message);
        header->cmsg_level = SOL_SOCKET;
        header->cmsg_type = SCM_RIGHTS;
        header->cmsg_len = CMSG_LEN(count * sizeof(int));
        memcpy(CMSG_DATA(header), fds, count * sizeof(int));
    }
    return sendmsg(socket, &message, flags);
}

/* recvmsg into data[size] with a control buffer of CMSG_LEN(room ints)
 * (none for 0): the descriptors in fds and *count, msg_flags in *flags. */
static ssize_t recv_fds(int socket, char *data, size_t size, int *fds, int room, int *count, int *flags, int recv_flags)
{
    struct iovec part = {data, size};
    union {
        struct cmsghdr header;
        char bytes[CMSG_SPACE(8 * sizeof(int))];
    } control;
    memset(&control, 0, sizeof control);
    struct msghdr message;
    memset(&message, 0, sizeof message);
    message.msg_iov = &part;
    message.msg_iovlen = 1;
    if (room > 0) {
        message.msg_control = control.bytes;
        message.msg_controllen = CMSG_LEN(room * sizeof(int));
    }
    message.msg_flags = -1;
    ssize_t got = recvmsg(socket, &message, recv_flags);
    *count = 0;
    *flags = message.msg_flags;
    if (got >= 0)
        for (struct cmsghdr *header = CMSG_FIRSTHDR(&message); header; header = CMSG_NXTHDR(&message, header))
            if (header->cmsg_level == SOL_SOCKET && header->cmsg_type == SCM_RIGHTS) {
                int here = (int)((header->cmsg_len - CMSG_LEN(0)) / sizeof(int));
                memcpy(fds + *count, CMSG_DATA(header), here * sizeof(int));
                *count += here;
            }
    return got;
}

/* Whether the other end of `end`'s pair is closed everywhere - in this
 * program, in any message, in any program: a recv that does not wait
 * sees the end. The probe for a handle left behind (the kernel counts
 * no handles a program could ask about). */
static int ended(int end)
{
    char byte;
    return recv(end, &byte, 1, MSG_DONTWAIT) == 0;
}

/* A fresh SOCK_SEQPACKET pair for a probe: ends[1] is sent, ends[0]
 * kept to see it gone. */
static int probe_pair(int ends[2])
{
    return socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, ends) == 0;
}

/* A crafted record (a raw send) carrying a probe pair's end with
 * `rights`: whether the receiver took the data `want` (length bytes,
 * or none for -1: the record is no data, or refused whole with
 * `error`), gave no descriptor and said `flags`, and left no copy of
 * the end. */
static int crafted(int ends[2], const unsigned char *record, size_t length, unsigned rights, const char *want, int error, int want_flags)
{
    int probe[2];
    if (!probe_pair(probe))
        return 0;
    int sources[1] = {probe[1]};
    unsigned right[1] = {rights};
    int sent = __taaj_test_send_raw(ends[0], record, length, sources, right, 1) == 0;
    close(probe[1]);
    char data[64] = {0};
    int fds[8], count = -1, flags = 0;
    errno = 0;
    ssize_t got = recv_fds(ends[1], data, sizeof data, fds, 8, &count, &flags, MSG_DONTWAIT);
    int ok = sent && count == 0;
    if (want == NULL)
        ok = ok && got == -1 && errno == error;
    else
        ok = ok && got == (ssize_t)strlen(want) && memcmp(data, want, strlen(want)) == 0 && flags == want_flags;
    ok = ok && ended(probe[0]);
    close(probe[0]);
    for (int n = 0; n < count; n++)
        close(fds[n]);
    return ok;
}

/* Two threads receiving on one end (passing_rights): each record's
 * descriptor is a memory object holding the number its data says. */
struct rights_reader {
    int end;
    int records;
    int wrong;
};

static void *rights_reader(void *argument)
{
    struct rights_reader *reader = argument;
    long page = getpagesize();
    for (int n = 0; n < reader->records; n++) {
        char data[16] = {0};
        int fds[8], count = 0, flags = 0;
        ssize_t got = recv_fds(reader->end, data, sizeof data - 1, fds, 8, &count, &flags, 0);
        int *seen = got > 0 && count == 1 ? mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fds[0], 0) : MAP_FAILED;
        if (seen == MAP_FAILED || *seen != atoi(data) || flags != 0)
            reader->wrong++;
        if (seen != MAP_FAILED)
            munmap(seen, (size_t)page);
        for (int k = 0; k < count; k++)
            close(fds[k]);
    }
    return NULL;
}

/* A sized memory object holding `number` at its start: its descriptor. */
static int numbered_object(int number)
{
    long page = getpagesize();
    int fd = memfd_create("numbered", MFD_CLOEXEC);
    int *at = fd >= 0 && ftruncate(fd, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) : MAP_FAILED;
    if (at == MAP_FAILED) {
        if (fd >= 0)
            close(fd);
        return -1;
    }
    *at = number;
    munmap(at, (size_t)page);
    return fd;
}

static void passing_rights(void)
{
    long page = getpagesize();
    int p[2] = {-1, -1}, q[2] = {-1, -1}, pp[2] = {-1, -1};
    check(socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, p) == 0, "rights: a SOCK_SEQPACKET pair");
    check(socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, q) == 0 && pipe(pp) == 0, "rights: another pair, and a pipe");
    int memory = memfd_create("rights", MFD_CLOEXEC);
    char *shared = memory >= 0 && ftruncate(memory, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0) : MAP_FAILED;
    check(shared != MAP_FAILED, "rights: a memory object sized and mapped");
    if (p[0] < 0 || q[0] < 0 || pp[0] < 0 || shared == MAP_FAILED)
        return;
    strcpy(shared, "sent");
    fcntl(q[1], F_SETFL, O_NONBLOCK);

    /* Every kind that travels, received with MSG_CMSG_CLOEXEC, used. */
    int sent[3] = {pp[0], q[1], memory};
    check(send_fds(p[0], "hello", 5, sent, 3, 0) == 5, "rights: a pipe's end, a pair's end and an object sent with 5 bytes");
    char data[64] = {0};
    struct iovec part = {data, sizeof data};
    union {
        struct cmsghdr header;
        char bytes[CMSG_SPACE(8 * sizeof(int))];
    } control;
    struct msghdr message;
    memset(&message, 0, sizeof message);
    message.msg_iov = &part;
    message.msg_iovlen = 1;
    message.msg_control = control.bytes;
    message.msg_controllen = sizeof control.bytes;
    ssize_t got = recvmsg(p[1], &message, MSG_CMSG_CLOEXEC);
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    int fds[8] = {-1, -1, -1, -1, -1, -1, -1, -1};
    int whole = got == 5 && memcmp(data, "hello", 5) == 0 && message.msg_flags == 0 && message.msg_controllen == CMSG_SPACE(3 * sizeof(int)) &&
                header != NULL && header->cmsg_level == SOL_SOCKET && header->cmsg_type == SCM_RIGHTS && header->cmsg_len == CMSG_LEN(3 * sizeof(int)) &&
                CMSG_NXTHDR(&message, header) == NULL;
    if (whole)
        memcpy(fds, CMSG_DATA(header), 3 * sizeof(int));
    check(whole, "rights: the 5 bytes and one SCM_RIGHTS message of 3 descriptors received");
    int cloexec = 1;
    for (int n = 0; n < 3; n++)
        cloexec &= fds[n] >= 0 && (fcntl(fds[n], F_GETFD) & FD_CLOEXEC) != 0;
    check(cloexec, "rights: MSG_CMSG_CLOEXEC made all three close-on-exec");
    char got_bytes[8] = {0};
    check(write(pp[1], "pipe", 4) == 4 && read(fds[0], got_bytes, sizeof got_bytes) == 4 && memcmp(got_bytes, "pipe", 4) == 0, "rights: the pipe's end received reads the pipe");
    memset(got_bytes, 0, sizeof got_bytes);
    check((fcntl(fds[1], F_GETFL) & O_NONBLOCK) && send(fds[1], "pair", 4, 0) == 4 && recv(q[0], got_bytes, sizeof got_bytes, 0) == 4 &&
              memcmp(got_bytes, "pair", 4) == 0,
          "rights: the pair's end received writes to its peer, non-blocking as it was sent");
    struct stat st;
    char *seen = fstat(fds[2], &st) == 0 && st.st_size == page ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fds[2], 0) : MAP_FAILED;
    check(seen != MAP_FAILED && strcmp(seen, "sent") == 0, "rights: the object received, its size the object's, mapped: the same bytes");
    if (seen != MAP_FAILED) {
        strcpy(seen + 100, "back");
        munmap(seen, (size_t)page);
    }
    check(strcmp(shared + 100, "back") == 0, "rights: what was written through it is seen here");
    /* The copy holds the pair: ours closed, it still writes; closed
     * too, the peer sees the end - nothing else holds one. */
    close(q[1]);
    q[1] = -1;
    check(send(fds[1], "still", 5, 0) == 5 && recv(q[0], got_bytes, sizeof got_bytes, 0) == 5, "rights: the end received outlives the one sent");
    close(fds[1]);
    check(ended(q[0]), "rights: and once closed, the pair ended - no copy left anywhere");
    close(fds[0]);
    close(fds[2]);
    /* Without MSG_CMSG_CLOEXEC: not close-on-exec. */
    int count = 0, flags = 0;
    check(send_fds(p[0], "x", 1, &memory, 1, 0) == 1 && recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, 0) == 1 && count == 1 &&
              !(fcntl(fds[0], F_GETFD) & FD_CLOEXEC),
          "rights: without MSG_CMSG_CLOEXEC a descriptor received is not close-on-exec");
    if (count == 1)
        close(fds[0]);

    /* A file from a peer is refused: its data comes, MSG_CTRUNC. */
    int file = open("/tmp/clib-rights.txt", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    check(file >= 0 && write(file, "file", 4) == 4, "rights: a file");
    check(file >= 0 && send_fds(p[0], "f", 1, &file, 1, 0) == 1 && recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, 0) == 1 && count == 0 &&
              flags == MSG_CTRUNC,
          "rights: a file from a peer refused - its data given, MSG_CTRUNC");

    /* The sender's refusals; a probe pair's end goes first in each, so a
     * copy made and not closed would be seen. */
    int probe[2], nine[9];
    for (int n = 0; n < 9; n++)
        nine[n] = memory;
    errno = 0;
    check(send_fds(p[0], "9", 1, nine, 9, 0) == -1 && errno == ETOOMANYREFS, "rights: 9 descriptors: ETOOMANYREFS");
    int stream[2] = {-1, -1};
    errno = 0;
    check(socketpair(AF_UNIX, SOCK_STREAM, 0, stream) == 0 && send_fds(stream[0], "s", 1, &memory, 1, 0) == -1 && errno == EOPNOTSUPP,
          "rights: on a SOCK_STREAM pair: EOPNOTSUPP");
    int tcp = socket(AF_INET, SOCK_STREAM, 0);
    errno = 0;
    check(tcp < 0 || (send_fds(tcp, "t", 1, &memory, 1, 0) == -1 && errno == EOPNOTSUPP), "rights: on a TCP socket: EOPNOTSUPP");
    errno = 0;
    check(tcp < 0 || (send_fds(p[0], "t", 1, &tcp, 1, 0) == -1 && errno == EOPNOTSUPP), "rights: a TCP socket sent: EOPNOTSUPP");
    int unsized = memfd_create("unsized", MFD_CLOEXEC);
    int unnamed = socket(AF_UNIX, SOCK_STREAM, 0);
    int refusals[][2] = {{unnamed, EOPNOTSUPP}, {unsized, EINVAL}, {p[0], EINVAL}, {p[1], EINVAL}};
    int refused = 0;
    for (size_t n = 0; n < sizeof refusals / sizeof refusals[0]; n++) {
        if (!probe_pair(probe))
            continue;
        int two[2] = {probe[1], refusals[n][0]};
        errno = 0;
        int said = send_fds(p[0], "r", 1, two, 2, 0) == -1 ? errno : 0;
        close(probe[1]);
        if (said == refusals[n][1] && ended(probe[0]))
            refused++;
        else
            printf("clib: rights refusal %d said %d\n", (int)n, said);
        close(probe[0]);
    }
    check(refused == 4, "rights: an unnamed AF_UNIX socket (EOPNOTSUPP), an object not sized, a pair's end over its own pair (EINVAL) - the copies made closed");
    int closed = dup(memory);
    close(closed);
    errno = 0;
    check(send_fds(p[0], "b", 1, &closed, 1, 0) == -1 && errno == EBADF, "rights: a descriptor not open: EBADF");
    /* Control data not well formed: EINVAL. */
    union {
        struct cmsghdr header;
        char bytes[CMSG_SPACE(sizeof(int))];
    } bad;
    int bad_said = 0;
    for (int kind = 0; kind < 3; kind++) {
        memset(&bad, 0, sizeof bad);
        bad.header.cmsg_level = kind == 0 ? SOL_SOCKET + 1 : SOL_SOCKET;
        bad.header.cmsg_type = kind == 1 ? SCM_RIGHTS + 1 : SCM_RIGHTS;
        bad.header.cmsg_len = kind == 2 ? sizeof bad.bytes + 1 : CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(&bad.header), &memory, sizeof(int));
        struct iovec one = {"c", 1};
        struct msghdr bad_message;
        memset(&bad_message, 0, sizeof bad_message);
        bad_message.msg_iov = &one;
        bad_message.msg_iovlen = 1;
        bad_message.msg_control = bad.bytes;
        bad_message.msg_controllen = sizeof bad.bytes;
        errno = 0;
        bad_said += sendmsg(p[0], &bad_message, 0) == -1 && errno == EINVAL;
    }
    check(bad_said == 3, "rights: control data of another level, another type, or longer than the buffer: EINVAL");
    /* On any other socket, control data well formed or not: EOPNOTSUPP. */
    memset(&bad, 0, sizeof bad);
    bad.header.cmsg_level = SOL_SOCKET + 1;
    bad.header.cmsg_len = CMSG_LEN(sizeof(int));
    struct iovec bad_one = {"c", 1};
    struct msghdr bad_stream;
    memset(&bad_stream, 0, sizeof bad_stream);
    bad_stream.msg_iov = &bad_one;
    bad_stream.msg_iovlen = 1;
    bad_stream.msg_control = bad.bytes;
    bad_stream.msg_controllen = sizeof bad.bytes;
    errno = 0;
    check(stream[0] >= 0 && sendmsg(stream[0], &bad_stream, 0) == -1 && errno == EOPNOTSUPP, "rights: control data not well formed on a SOCK_STREAM pair: EOPNOTSUPP");
    /* taaj_shm_readonly's refusals. */
    errno = 0;
    int ro_bad = taaj_shm_readonly(closed) == -1 && errno == EBADF;
    errno = 0;
    ro_bad += taaj_shm_readonly(p[0]) == -1 && errno == EINVAL;
    errno = 0;
    ro_bad += taaj_shm_readonly(unsized) == -1 && errno == EINVAL;
    check(ro_bad == 3, "rights: taaj_shm_readonly of no descriptor (EBADF), of a socket, of an object not sized (EINVAL)");
    int ro = taaj_shm_readonly(memory);
    errno = 0;
    check(ro >= 0 && ftruncate(ro, page) == -1 && errno == EINVAL && fstat(ro, &st) == 0 && st.st_size == page, "rights: a read-only copy cannot be sized, and says the object's size");
    count = 0;
    check(ro >= 0 && send_fds(p[0], "r", 1, &ro, 1, 0) == 1 && recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, 0) == 1 && count == 1 &&
              (fcntl(fds[0], F_GETFL) & O_ACCMODE) == O_RDONLY && mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fds[0], 0) == MAP_FAILED,
          "rights: a read-only copy received is read-only: rights only shrink");
    for (int n = 0; n < count; n++)
        close(fds[n]);
    /* Its object itself has no WRITE: a copy with WRITE is refused. */
    int ro_source[1] = {ro};
    unsigned ro_rights[1] = {R_SHM};
    errno = 0;
    check(ro >= 0 && __taaj_test_send_raw(p[0], "x", 1, ro_source, ro_rights, 1) == -1 && errno == EINVAL, "rights: a read-only copy's object cannot be copied with WRITE");
    if (ro >= 0)
        close(ro);
    /* Past one message: EMSGSIZE. */
    static char big[16380];
    errno = 0;
    check(send_fds(p[0], big, sizeof big, &memory, 1, 0) == -1 && errno == EMSGSIZE, "rights: past one message: EMSGSIZE");
    /* A channel's end that would close a cycle: EINVAL. Y's end in X's
     * queue; then X's end sent over Y. */
    int x[2] = {-1, -1}, y[2] = {-1, -1};
    int cycle = socketpair(AF_UNIX, SOCK_SEQPACKET, 0, x) == 0 && socketpair(AF_UNIX, SOCK_SEQPACKET, 0, y) == 0 && send_fds(x[0], "y", 1, &y[1], 1, 0) == 1;
    errno = 0;
    check(cycle && send_fds(y[0], "x", 1, &x[1], 1, 0) == -1 && errno == EINVAL, "rights: an end that would close a cycle: EINVAL");
    if (cycle && recv_fds(x[1], data, sizeof data, fds, 8, &count, &flags, MSG_DONTWAIT) == 1)
        for (int n = 0; n < count; n++)
            close(fds[n]);
    /* The peer gone: EPIPE (MSG_NOSIGNAL: no SIGPIPE), the copy closed. */
    int gone[2] = {-1, -1};
    int piped = socketpair(AF_UNIX, SOCK_SEQPACKET, 0, gone) == 0 && probe_pair(probe);
    if (piped)
        close(gone[1]);
    errno = 0;
    check(piped && send_fds(gone[0], "e", 1, &probe[1], 1, MSG_NOSIGNAL) == -1 && errno == EPIPE && close(probe[1]) == 0 && ended(probe[0]),
          "rights: the peer gone: EPIPE, the copy closed");
    if (piped) {
        close(probe[0]);
        close(gone[0]);
    }
    /* The queue full: EAGAIN with MSG_DONTWAIT, the copy closed. */
    int full[2] = {-1, -1};
    int filled = socketpair(AF_UNIX, SOCK_SEQPACKET, 0, full) == 0 && probe_pair(probe);
    while (filled && send(full[0], "q", 1, MSG_DONTWAIT) == 1)
        ;
    errno = 0;
    check(filled && send_fds(full[0], "a", 1, &probe[1], 1, MSG_DONTWAIT) == -1 && errno == EAGAIN && close(probe[1]) == 0 && ended(probe[0]),
          "rights: the queue full, MSG_DONTWAIT: EAGAIN, the copy closed");
    if (filled) {
        close(probe[0]);
        close(full[0]);
        close(full[1]);
    }
    /* A named SOCK_SEQPACKET connection carries them; its ends travel
     * not. */
    const char *path = "/tmp/clib-rights.sock";
    unlink(path);
    struct sockaddr_un address;
    socklen_t address_length = unix_address(&address, path);
    int listener = socket(AF_UNIX, SOCK_SEQPACKET, 0);
    int named = listener >= 0 && bind(listener, (struct sockaddr *)&address, address_length) == 0 && listen(listener, 1) == 0;
    int connected = named ? unix_connect(path, SOCK_SEQPACKET) : -1;
    int accepted = connected >= 0 ? accept(listener, NULL, NULL) : -1;
    check(accepted >= 0 && send_fds(connected, "n", 1, &memory, 1, 0) == 1 && recv_fds(accepted, data, sizeof data, fds, 8, &count, &flags, 0) == 1 &&
              count == 1 && flags == 0,
          "rights: a named SOCK_SEQPACKET connection carries a descriptor");
    if (accepted >= 0 && count == 1)
        close(fds[0]);
    errno = 0;
    check(accepted >= 0 && send_fds(p[0], "c", 1, &accepted, 1, 0) == -1 && errno == EOPNOTSUPP, "rights: a named connection's end: EOPNOTSUPP");

    /* Crafted records (a raw send), each with a probe pair's end. */
    static const unsigned char bad_count[] = {0x52, 2, 3, 0, 3, 0, 0, 6, 1, 0, 6, 1};
    static const unsigned char overrun[] = {0x52, 1, 50, 0, 0, 6, 1};
    static const unsigned char mount[] = {0x52, 1, 4, 0, 0, 4, '/', 'x', 'm'};
    static const unsigned char mask[] = {0x52, 1, 4, 0, 0, 5, 0x12, 0, 'k'};
    static const unsigned char as_shm[] = {0x52, 1, 7, 0, 0, 7, 0, 0x80, 1, 0, 0, 's'};
    static const unsigned char unknown_flag[] = {0x52, 1, 3, 0, 0, 6, 8, 'u'};
    static const unsigned char pair_entry[] = {0x52, 1, 3, 0, 0, 6, 1, 'p'};
    static const unsigned char data_record[] = {2, 'd'};
    static const unsigned char read_entry[] = {0x52, 1, 2, 0, 0, 2, 'w'};
    static const unsigned char other_kind[] = {0x99, 'z'};
    check(crafted(p, bad_count, sizeof bad_count, R_PAIR, NULL, EBADMSG, 0), "rights: a record counting 2 with 1 handle: EBADMSG, the handle closed");
    check(crafted(p, overrun, sizeof overrun, R_PAIR, NULL, EBADMSG, 0), "rights: lengths past the record: EBADMSG, the handle closed");
    check(send(p[0], "next", 4, 0) == 4 && recv(p[1], data, sizeof data, MSG_DONTWAIT) == 4 && memcmp(data, "next", 4) == 0, "rights: the record after a bad one is read");
    check(crafted(p, mount, sizeof mount, R_PAIR, "m", 0, MSG_CTRUNC), "rights: a MOUNT entry refused, MSG_CTRUNC, the data given");
    check(crafted(p, mask, sizeof mask, R_PAIR, "k", 0, MSG_CTRUNC), "rights: a MASK entry refused");
    check(crafted(p, as_shm, sizeof as_shm, R_PAIR, "s", 0, MSG_CTRUNC), "rights: a channel claimed as SHM refused");
    check(crafted(p, unknown_flag, sizeof unknown_flag, R_PAIR, "u", 0, MSG_CTRUNC), "rights: a PAIR with an unknown flag bit refused");
    check(crafted(p, pair_entry, sizeof pair_entry, R_SEND | R_RECEIVE | R_TRANSFER, "p", 0, MSG_CTRUNC), "rights: a PAIR without DUPLICATE refused");
    check(crafted(p, read_entry, sizeof read_entry, R_RECEIVE | R_TRANSFER, "w", 0, MSG_CTRUNC), "rights: a READ end without DUPLICATE refused");
    check(crafted(p, data_record, sizeof data_record, R_PAIR, "d", 0, 0), "rights: a DATA record carrying a handle: its data, the handle closed");
    /* A record of a kind not known, carrying a handle: passed over, the
     * handle closed, the next record read. */
    int other_ok = probe_pair(probe);
    int other_source[1] = {other_ok ? probe[1] : -1};
    unsigned other_rights[1] = {R_PAIR};
    other_ok = other_ok && __taaj_test_send_raw(p[0], other_kind, sizeof other_kind, other_source, other_rights, 1) == 0 && send(p[0], "after", 5, 0) == 5;
    if (other_ok)
        close(probe[1]);
    memset(data, 0, sizeof data);
    check(other_ok && recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, MSG_DONTWAIT) == 5 && memcmp(data, "after", 5) == 0 && count == 0 && ended(probe[0]),
          "rights: a record of an unknown kind carrying a handle passed over, the handle closed");
    if (other_ok)
        close(probe[0]);
    /* A shut record carrying a handle: the end, the handle closed. */
    int shut[2] = {-1, -1};
    int shut_ok = socketpair(AF_UNIX, SOCK_SEQPACKET, 0, shut) == 0 && probe_pair(probe);
    static const unsigned char shut_record[] = {0x53};
    int shut_source[1] = {shut_ok ? probe[1] : -1};
    unsigned shut_rights[1] = {R_PAIR};
    shut_ok = shut_ok && __taaj_test_send_raw(shut[0], shut_record, 1, shut_source, shut_rights, 1) == 0;
    if (shut_ok)
        close(probe[1]);
    check(shut_ok && recv(shut[1], data, sizeof data, MSG_DONTWAIT) == 0 && ended(probe[0]), "rights: a shut record carrying a handle: the end, the handle closed");
    if (shut_ok) {
        close(probe[0]);
        close(shut[0]);
        close(shut[1]);
    }
    /* Memory: a pager's refused; plain memory taken, read-only with READ
     * alone; none without DUPLICATE. */
    static const unsigned char shm_entry[] = {0x52, 1, 7, 0, 0, 7, 0, 0x80, 1, 0, 0, 'o'};
    int kinds[][2] = {{-2, R_SHM}, {-1, R_SHM}, {-1, R_READ | R_DUPLICATE | R_TRANSFER}, {-1, R_READ | R_WRITE | R_TRANSFER}};
    int want_count[] = {0, 1, 1, 0};
    int want_access[] = {-1, O_RDWR, O_RDONLY, -1};
    int memory_ok = 0;
    for (int n = 0; n < 4; n++) {
        int source[1] = {kinds[n][0]};
        unsigned right[1] = {(unsigned)kinds[n][1]};
        int raw = __taaj_test_send_raw(p[0], shm_entry, sizeof shm_entry, source, right, 1);
        count = -1;
        got = recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, MSG_DONTWAIT);
        int ok = raw == 0 && got == 1 && data[0] == 'o' && count == want_count[n] && flags == (count == 0 ? MSG_CTRUNC : 0);
        if (ok && count == 1) {
            char *map = mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fds[0], 0);
            ok = (fcntl(fds[0], F_GETFL) & O_ACCMODE) == want_access[n] && fstat(fds[0], &st) == 0 && st.st_size == page &&
                 (map != MAP_FAILED) == (want_access[n] == O_RDWR);
            if (map != MAP_FAILED)
                munmap(map, (size_t)page);
        }
        for (int k = 0; k < count; k++)
            close(fds[k]);
        memory_ok += ok;
        if (!ok)
            printf("clib: rights memory %d: raw %d got %d count %d flags %x\n", n, raw, (int)got, count, flags);
    }
    check(memory_ok == 4, "rights: a pager's object refused; plain memory taken, read-only with READ alone; none without DUPLICATE");
    /* A RIGHTS record read by read(): its data, the descriptor closed,
     * and the next record follows. */
    int read_ok = probe_pair(probe) && send_fds(p[0], "plain", 5, &probe[1], 1, 0) == 5 && send(p[0], "then", 4, 0) == 4;
    if (read_ok)
        close(probe[1]);
    memset(data, 0, sizeof data);
    read_ok = read_ok && read(p[1], data, sizeof data) == 5 && memcmp(data, "plain", 5) == 0 && ended(probe[0]);
    memset(data, 0, sizeof data);
    check(read_ok && read(p[1], data, sizeof data) == 4 && memcmp(data, "then", 4) == 0, "rights: read() of a record with a descriptor: its data, the descriptor closed, then the next");
    if (read_ok)
        close(probe[0]);

    /* Truncation: room for one of three - one given, two closed,
     * MSG_CTRUNC; data cut short, MSG_TRUNC. */
    int r[3][2];
    int made = probe_pair(r[0]) && probe_pair(r[1]) && probe_pair(r[2]);
    int three[3] = {r[0][1], r[1][1], r[2][1]};
    count = -1;
    got = made && send_fds(p[0], "abc", 3, three, 3, 0) == 3 ? recv_fds(p[1], data, 2, fds, 1, &count, &flags, 0) : -1;
    if (made)
        for (int n = 0; n < 3; n++)
            close(r[n][1]);
    check(got == 2 && memcmp(data, "ab", 2) == 0 && count == 1 && flags == (MSG_TRUNC | MSG_CTRUNC), "rights: room for one of three: one given, MSG_CTRUNC; data cut, MSG_TRUNC");
    check(made && count == 1 && send(fds[0], "1", 1, 0) == 1 && recv(r[0][0], data, sizeof data, 0) == 1 && ended(r[1][0]) && ended(r[2][0]),
          "rights: the one given is the first; the two others closed");
    if (count == 1) {
        close(fds[0]);
        check(ended(r[0][0]), "rights: and the first ended once closed");
    }
    if (made)
        for (int n = 0; n < 3; n++)
            close(r[n][0]);
    /* No control buffer: the descriptor closed, MSG_CTRUNC. */
    int none_ok = probe_pair(probe) && send_fds(p[0], "n", 1, &probe[1], 1, 0) == 1;
    if (none_ok)
        close(probe[1]);
    check(none_ok && recv_fds(p[1], data, sizeof data, fds, 0, &count, &flags, 0) == 1 && count == 0 && flags == MSG_CTRUNC && ended(probe[0]),
          "rights: recvmsg with no control buffer: MSG_CTRUNC, the descriptor closed");
    if (none_ok)
        close(probe[0]);

    /* A full handle table: EMFILE, the record kept (and poll says it
     * is there); read again once handles are free. */
    int table_ok = send_fds(p[0], "full", 4, &memory, 1, 0) == 4;
    int filling = table_ok ? __taaj_test_fill_handles(1) : 0;
    errno = 0;
    int first = recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, 0) == -1 && errno == EMFILE;
    struct pollfd readable = {p[1], POLLIN, 0};
    int polled = poll(&readable, 1, 0) == 1 && (readable.revents & POLLIN);
    errno = 0;
    int again = read(p[1], data, sizeof data) == -1 && errno == EMFILE;
    int freed = __taaj_test_fill_handles(0);
    check(table_ok && filling > 0 && freed == filling && first && polled && again, "rights: a full handle table: EMFILE from recvmsg and read, poll says readable");
    memset(data, 0, sizeof data);
    check(recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, 0) == 4 && memcmp(data, "full", 4) == 0 && count == 1, "rights: the record read whole once handles are free");
    for (int n = 0; n < count; n++)
        close(fds[n]);

    /* A stream (a SOCK_STREAM pair's end, read as a pipe's) carries no
     * descriptors: one a raw send put there is closed. With the table
     * full, EMFILE and the message kept - not the end. */
    int streamed[2] = {-1, -1};
    int stream_ok = socketpair(AF_UNIX, SOCK_STREAM, 0, streamed) == 0 && probe_pair(probe);
    static const unsigned char stream_data[] = {2, 's'};
    int stream_source[1] = {stream_ok ? probe[1] : -1};
    unsigned stream_rights[1] = {R_PAIR};
    stream_ok = stream_ok && __taaj_test_send_raw(streamed[0], stream_data, sizeof stream_data, stream_source, stream_rights, 1) == 0;
    if (stream_ok)
        close(probe[1]);
    filling = stream_ok ? __taaj_test_fill_handles(1) : 0;
    errno = 0;
    first = read(streamed[1], data, sizeof data) == -1 && errno == EMFILE;
    freed = __taaj_test_fill_handles(0);
    check(stream_ok && filling > 0 && freed == filling && first, "rights: a stream's message with a handle, the table full: EMFILE");
    check(stream_ok && read(streamed[1], data, sizeof data) == 1 && data[0] == 's' && ended(probe[0]), "rights: then its data, the handle closed");
    if (stream_ok)
        close(probe[0]);
    for (int n = 0; n < 2; n++)
        if (streamed[n] >= 0)
            close(streamed[n]);

    /* recvmsg's flags: MSG_DONTWAIT (EAGAIN), MSG_NOSIGNAL, and no other. */
    errno = 0;
    check(recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, MSG_DONTWAIT) == -1 && errno == EAGAIN, "rights: recvmsg MSG_DONTWAIT with nothing there: EAGAIN");
    check(send_fds(p[0], "w", 1, &memory, 1, 0) == 1 && recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, MSG_NOSIGNAL | MSG_CMSG_CLOEXEC) == 1 && count == 1,
          "rights: recvmsg takes MSG_NOSIGNAL and MSG_CMSG_CLOEXEC together");
    for (int n = 0; n < count; n++)
        close(fds[n]);
    errno = 0;
    check(recv_fds(p[1], data, sizeof data, fds, 8, &count, &flags, MSG_PEEK) == -1 && errno == EOPNOTSUPP, "rights: recvmsg MSG_PEEK: EOPNOTSUPP");

    /* Two threads receiving on one end: each record's descriptor comes
     * with its own data. */
    struct rights_reader readers[2] = {{p[1], 20, 0}, {p[1], 20, 0}};
    pthread_t threads[2];
    int started = pthread_create(&threads[0], NULL, rights_reader, &readers[0]) == 0;
    started += pthread_create(&threads[1], NULL, rights_reader, &readers[1]) == 0;
    int sent_ok = started == 2;
    for (int n = 0; sent_ok && n < 40; n++) {
        int object = numbered_object(n);
        char number[16];
        int length = snprintf(number, sizeof number, "%d", n);
        sent_ok = object >= 0 && send_fds(p[0], number, (size_t)length, &object, 1, 0) == length;
        if (object >= 0)
            close(object);
    }
    /* Fewer sent than the readers wait for: the pair ended for them, so
     * the joins below never wait for ever. */
    if (!sent_ok)
        shutdown(p[0], SHUT_WR);
    if (started == 2) {
        pthread_join(threads[0], NULL);
        pthread_join(threads[1], NULL);
    }
    check(sent_ok && readers[0].wrong == 0 && readers[1].wrong == 0, "rights: two threads receiving on one end: each record's descriptor with its data");

    unlink(path);
    unlink("/tmp/clib-rights.txt");
    munmap(shared, (size_t)page);
    int opened[] = {p[0], p[1], q[0], q[1], pp[0], pp[1], memory, file, stream[0], stream[1], tcp, unsized, unnamed, x[0], x[1], y[0], y[1], listener, connected, accepted};
    for (size_t n = 0; n < sizeof opened / sizeof opened[0]; n++)
        if (opened[n] >= 0)
            close(opened[n]);
}

/* `clib rights-child END SHARED` (passing_rights_spawn, webkit-1): END
 * a SOCK_SEQPACKET pair's end handed as adddup2(fd, fd), GLib's
 * launcher's way; SHARED a copy of the end the parent also receives
 * on, handed at 4. Over END it receives a memory object (writes into
 * it), a pipe's write end (writes to it), a file (refused: MSG_CTRUNC),
 * and a read-only copy of an object (cannot be made writable); then it
 * reads numbered records on SHARED, as the parent does, until "stop".
 * It answers "done COUNT" on END. The number of the first thing not as
 * it should be, or 0. */
static int rights_child(char **argv)
{
    int end = atoi(argv[0]), shared_end = atoi(argv[1]);
    long page = getpagesize();
    char data[64] = {0};
    int fds[8], count = 0, flags = 0;
    ssize_t first = recv_fds(end, data, sizeof data, fds, 8, &count, &flags, MSG_CMSG_CLOEXEC);
    if (first != 3 || memcmp(data, "obj", 3) != 0 || count != 1 || flags != 0) {
        fprintf(stderr, "clib: rights-child: the first record: got %d, %d descriptors, flags %x, errno %d\n", (int)first, count, flags, errno);
        return 2;
    }
    char *object = mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fds[0], 0);
    if (object == MAP_FAILED || strcmp(object, "from the parent") != 0)
        return 3;
    strcpy(object + 100, "from the child");
    munmap(object, (size_t)page);
    close(fds[0]);
    if (recv_fds(end, data, sizeof data, fds, 8, &count, &flags, 0) != 4 || memcmp(data, "pipe", 4) != 0 || count != 1 || flags != 0)
        return 4;
    if (write(fds[0], "piped", 5) != 5)
        return 5;
    close(fds[0]);
    if (recv_fds(end, data, sizeof data, fds, 8, &count, &flags, 0) != 4 || memcmp(data, "file", 4) != 0 || count != 0 || flags != MSG_CTRUNC)
        return 6;
    if (recv_fds(end, data, sizeof data, fds, 8, &count, &flags, 0) != 2 || memcmp(data, "ro", 2) != 0 || count != 1 || flags != 0)
        return 7;
    errno = 0;
    if ((fcntl(fds[0], F_GETFL) & O_ACCMODE) != O_RDONLY || mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, fds[0], 0) != MAP_FAILED)
        return 8;
    errno = 0;
    if (ftruncate(fds[0], page) != -1 || errno != EINVAL)
        return 9;
    char *readable = mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fds[0], 0);
    if (readable == MAP_FAILED || strcmp(readable, "read only") != 0)
        return 10;
    munmap(readable, (size_t)page);
    close(fds[0]);
    int read_count = 0;
    for (;;) {
        memset(data, 0, sizeof data);
        ssize_t got = recv_fds(shared_end, data, sizeof data - 1, fds, 8, &count, &flags, 0);
        if (got == 4 && memcmp(data, "stop", 4) == 0 && count == 0)
            break;
        int *seen = got > 0 && count == 1 && flags == 0 ? mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fds[0], 0) : MAP_FAILED;
        int right = seen != MAP_FAILED && *seen == atoi(data);
        if (seen != MAP_FAILED)
            munmap(seen, (size_t)page);
        for (int n = 0; n < count; n++)
            close(fds[n]);
        if (!right)
            return 11;
        read_count++;
    }
    int length = snprintf(data, sizeof data, "done %d", read_count);
    return send(end, data, (size_t)length, 0) == length ? 0 : 12;
}

/* Descriptors sent to a child posix_spawn started (webkit-1): the pair's
 * end handed as adddup2(fd, fd), another at 4; what it receives works
 * there, what it writes is seen here; a read-only copy stays read-only
 * there; and two programs receiving on one end each get every record's
 * descriptor with its own data. */
static void passing_rights_spawn(void)
{
    char self[PATH_MAX];
    ssize_t named_length = readlink("/proc/self/exe", self, sizeof self - 1);
    check(named_length > 0, "rights spawn: /proc/self/exe");
    if (named_length <= 0)
        return;
    self[named_length] = '\0';
    long page = getpagesize();
    int talk[2] = {-1, -1}, both[2] = {-1, -1}, pp[2] = {-1, -1};
    check(socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, talk) == 0 && socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, both) == 0 &&
              pipe2(pp, O_CLOEXEC) == 0,
          "rights spawn: two pairs and a pipe, close-on-exec");
    int memory = memfd_create("child", MFD_CLOEXEC);
    char *shared = memory >= 0 && ftruncate(memory, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0) : MAP_FAILED;
    int other = memfd_create("readonly", MFD_CLOEXEC);
    char *writable = other >= 0 && ftruncate(other, page) == 0 ? mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, other, 0) : MAP_FAILED;
    check(shared != MAP_FAILED && writable != MAP_FAILED, "rights spawn: two memory objects");
    if (talk[0] < 0 || both[0] < 0 || pp[0] < 0 || shared == MAP_FAILED || writable == MAP_FAILED)
        return;
    strcpy(shared, "from the parent");
    strcpy(writable, "read only");
    int readonly = taaj_shm_readonly(other);
    check(readonly >= 0 && (fcntl(readonly, F_GETFD) & FD_CLOEXEC) && (fcntl(readonly, F_GETFL) & O_ACCMODE) == O_RDONLY,
          "rights spawn: a read-only copy, close-on-exec");
    errno = 0;
    check(readonly >= 0 && mmap(NULL, (size_t)page, PROT_READ | PROT_WRITE, MAP_SHARED, readonly, 0) == MAP_FAILED,
          "rights spawn: the read-only copy cannot be mapped writable here");
    char *through = readonly >= 0 ? mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, readonly, 0) : MAP_FAILED;
    check(through != MAP_FAILED && strcmp(through, "read only") == 0, "rights spawn: it maps to read, the same object");
    if (through != MAP_FAILED)
        munmap(through, (size_t)page);
    int file = open("/tmp/clib-rights-child.txt", O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    /* The end handed as itself must not be 4, where the other goes. */
    int moved = fcntl(talk[1], F_DUPFD_CLOEXEC, 5);
    close(talk[1]);
    talk[1] = moved;
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, talk[1], talk[1]);
    posix_spawn_file_actions_adddup2(&actions, both[1], 4);
    char end_number[12];
    snprintf(end_number, sizeof end_number, "%d", talk[1]);
    char *argv[] = {self, "rights-child", end_number, "4", NULL};
    pid_t child = -1;
    int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    check(error == 0, "rights spawn: a child given a pair's end by adddup2(fd, fd) and a receiving end at 4");
    if (error != 0)
        return;
    close(talk[1]);
    talk[1] = -1;
    /* MSG_NOSIGNAL: a child that failed and ended must not end us. */
    int first_two = send_fds(talk[0], "obj", 3, &memory, 1, MSG_NOSIGNAL) == 3 && send_fds(talk[0], "pipe", 4, &pp[1], 1, MSG_NOSIGNAL) == 4;
    check(first_two, "rights spawn: an object and a pipe's end sent to it");
    int setup = first_two && file >= 0 && send_fds(talk[0], "file", 4, &file, 1, MSG_NOSIGNAL) == 4;
    check(setup, "rights spawn: a file sent to it");
    int sent_readonly = readonly >= 0 && send_fds(talk[0], "ro", 2, &readonly, 1, MSG_NOSIGNAL) == 2;
    check(sent_readonly, "rights spawn: the read-only copy sent to it");
    setup = setup && sent_readonly;
    close(pp[1]);
    pp[1] = -1;
    /* Two programs receiving on one end: 40 numbered records, then a
     * "stop" for each reader. */
    struct rights_reader reader = {both[1], 0, 0};
    int sent_ok = 1;
    for (int n = 0; sent_ok && n < 40; n++) {
        int object = numbered_object(n);
        char number[16];
        int length = snprintf(number, sizeof number, "%d", n);
        sent_ok = object >= 0 && send_fds(both[0], number, (size_t)length, &object, 1, MSG_NOSIGNAL) == length;
        if (object >= 0)
            close(object);
        /* Read here too, a record at a time, while the child reads. */
        if (sent_ok && n % 2 == 1) {
            char data[16] = {0};
            int fds[8], count = 0, flags = 0;
            ssize_t got = recv_fds(both[1], data, sizeof data - 1, fds, 8, &count, &flags, MSG_DONTWAIT);
            if (got > 0) {
                int *seen = count == 1 && flags == 0 ? mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fds[0], 0) : MAP_FAILED;
                reader.records++;
                if (seen == MAP_FAILED || *seen != atoi(data))
                    reader.wrong++;
                if (seen != MAP_FAILED)
                    munmap(seen, (size_t)page);
            }
            for (int k = 0; k < count; k++)
                close(fds[k]);
        }
    }
    sent_ok = sent_ok && send(both[0], "stop", 4, MSG_NOSIGNAL) == 4;
    check(sent_ok, "rights spawn: 40 numbered records and a stop sent on the shared end");
    /* A child waiting for a record never sent is ended: the recv below
     * then sees the end rather than waiting for ever. */
    if (!setup || !sent_ok)
        kill(child, SIGKILL);
    char said[32] = {0};
    check(recv(talk[0], said, sizeof said - 1, 0) > 5 && strncmp(said, "done ", 5) == 0, "rights spawn: the child said done");
    /* What is left after the child stopped is ours. */
    for (;;) {
        char data[16] = {0};
        int fds[8], count = 0, flags = 0;
        ssize_t got = recv_fds(both[1], data, sizeof data - 1, fds, 8, &count, &flags, MSG_DONTWAIT);
        if (got <= 0)
            break;
        int *seen = count == 1 && flags == 0 ? mmap(NULL, (size_t)page, PROT_READ, MAP_SHARED, fds[0], 0) : MAP_FAILED;
        reader.records++;
        if (seen == MAP_FAILED || *seen != atoi(data))
            reader.wrong++;
        if (seen != MAP_FAILED)
            munmap(seen, (size_t)page);
        for (int k = 0; k < count; k++)
            close(fds[k]);
    }
    int status = -1;
    check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0, "rights spawn: the child found everything as sent");
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0)
        printf("clib: rights-child said %d\n", WIFEXITED(status) ? WEXITSTATUS(status) : -1);
    check(reader.wrong == 0 && reader.records + atoi(said + 5) == 40, "rights spawn: two programs on one end: every record once, each descriptor with its data");
    check(strcmp(shared + 100, "from the child") == 0, "rights spawn: what the child wrote into the object is seen here");
    char piped[8] = {0};
    check(read(pp[0], piped, sizeof piped) == 5 && memcmp(piped, "piped", 5) == 0, "rights spawn: what the child wrote to the pipe's end is read here");
    check(read(pp[0], piped, sizeof piped) == 0, "rights spawn: and the pipe ends - the child's copy went with it");
    unlink("/tmp/clib-rights-child.txt");
    munmap(shared, (size_t)page);
    munmap(writable, (size_t)page);
    int opened[] = {talk[0], both[0], both[1], pp[0], memory, other, readonly, file};
    for (size_t n = 0; n < sizeof opened / sizeof opened[0]; n++)
        if (opened[n] >= 0)
            close(opened[n]);
}

/* `clib share-child PATH`: maps the file shared, writable, writes "from
 * the child" at byte 100 and ends - without msync or munmap: what it
 * wrote must reach the file all the same (j79-shared-1). */
static int share_child(const char *path)
{
    int fd = open(path, O_RDWR);
    if (fd < 0)
        return 2;
    char *shared = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (shared == MAP_FAILED)
        return 3;
    memcpy(shared + 100, "from the child", 14);
    return 0;
}

/* `clib share-close PATH` (j79-shared-1, the review's bug 8): maps the
 * file shared and writable, then closes every descriptor it has - its
 * own, and a closefrom's worth, dup2 over the number first - writes
 * "after close" at byte 200 and unmaps. The mapping's hold is no
 * descriptor: what it wrote must reach the file all the same. */
static int share_close(const char *path)
{
    int fd = open(path, O_RDWR);
    if (fd < 0)
        return 2;
    char *shared = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (shared == MAP_FAILED)
        return 3;
    int other = open(path, O_RDONLY);
    if (other < 0 || dup2(other, fd) != fd)
        return 4;
    for (int other = 3; other < 256; other++)
        close(other);
    memcpy(shared + 200, "after close", 11);
    return munmap(shared, 4096) == 0 ? 0 : 5;
}

/* `clib share-fds`: how many descriptors from 3 to 255 it was given, as
 * its exit status. */
static int share_fds(void)
{
    int count = 0;
    for (int fd = 3; fd < 256; fd++)
        count += fcntl(fd, F_GETFD) >= 0;
    return count;
}

/* Starts `clib WHAT [ARG]` - its standard output appended to `out` if
 * that is not NULL - and waits: its exit status, or -1. */
static int share_run(const char *what, const char *arg, const char *out)
{
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int status = -1;
    if (named <= 0)
        return -1;
    self[named] = '\0';
    char *argv[] = {self, (char *)what, (char *)arg, NULL};
    posix_spawn_file_actions_t actions;
    if (posix_spawn_file_actions_init(&actions) != 0)
        return -1;
    if (out != NULL && posix_spawn_file_actions_addopen(&actions, 1, out, O_WRONLY | O_APPEND, 0) != 0) {
        posix_spawn_file_actions_destroy(&actions);
        return -1;
    }
    pid_t child = -1;
    int started = posix_spawn(&child, self, &actions, NULL, argv, environ) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started || waitpid(child, &status, 0) != child)
        return -1;
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

/* Starts `clib share-child path` and waits: its exit status, or -1. */
static int share_child_run(const char *path)
{
    return share_run("share-child", path, NULL);
}

/* A file of `size` bytes of `byte` at `path`, made anew: its descriptor,
 * open to read and write, or -1. */
static int share_file(const char *path, size_t size, int byte)
{
    int fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0644);
    char *fill = malloc(size);
    int made = fd >= 0 && fill != NULL;
    if (made) {
        memset(fill, byte, size);
        made = write(fd, fill, size) == (ssize_t)size;
    }
    free(fill);
    if (!made && fd >= 0) {
        close(fd);
        fd = -1;
    }
    return fd;
}

/* What the review of j79-shared-1 found, each by the way a program
 * meets it: a file saved by a rename over it while mapped (the old
 * file's pages never reach the new one); `cmd >> file` while mapped (the
 * stream's bytes kept); two mappings of different lengths (one object,
 * grown: neither undoes what the other wrote); a write() past the end (no
 * mapping bytes in the hole); the mapping's hold no descriptor (a child
 * is given none, and closing every descriptor loses no write). */
static void shared_mappings_reviewed(void)
{
    size_t page = (size_t)sysconf(_SC_PAGESIZE);
    char back[32] = "";
    struct stat st;

    /* An atomic save: the new contents written to another name and
     * renamed over the mapped file. */
    const char *path = "clibsaved";
    int fd = share_file(path, 100, 'o');
    char *old = fd >= 0 ? mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) : MAP_FAILED;
    check(old != MAP_FAILED, "a file mapped shared, to be saved over");
    if (old != MAP_FAILED) {
        old[0] = 'M';
        int saved = share_file("clibsaved.new", 11, 'n');
        check(saved >= 0 && pwrite(saved, "replacement", 11, 0) == 11 && close(saved) == 0 && rename("clibsaved.new", path) == 0,
              "a new file renamed over the mapped one");
        old[1] = 'L';
        int now = open(path, O_RDONLY);
        check(now >= 0 && pread(now, back, 11, 0) == 11 && memcmp(back, "replacement", 11) == 0
                  && fstat(now, &st) == 0 && st.st_size == 11,
              "the saved file has its own bytes, none of the old mapping's");
        char *fresh = now >= 0 ? mmap(NULL, page, PROT_READ, MAP_SHARED, now, 0) : MAP_FAILED;
        check(fresh != MAP_FAILED && memcmp(fresh, "replacement", 11) == 0 && old[0] == 'M' && old[1] == 'L',
              "a mapping of the saved file shows it; the old mapping keeps the old file");
        if (fresh != MAP_FAILED)
            munmap(fresh, page);
        munmap(old, page);
        check(now >= 0 && pread(now, back, 11, 0) == 11 && memcmp(back, "replacement", 11) == 0,
              "the old mapping gone, the saved file is still as saved");
        if (now >= 0)
            close(now);
    }
    if (fd >= 0)
        close(fd);
    unlink(path);

    /* `>>` into a mapped file: an output stream. */
    path = "clibappended";
    fd = share_file(path, 100, 'b');
    char *m = fd >= 0 ? mmap(NULL, 2 * page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) : MAP_FAILED;
    if (m != MAP_FAILED) {
        m[5] = 'M';
        check(share_run("share-append", "appended!", path) == 0, "another program's output appended to the mapped file");
        check(fstat(fd, &st) == 0 && st.st_size == 109 && memcmp(m + 100, "appended!", 9) == 0,
              "the stream's bytes are in the file and in the mapping");
        m[6] = 'N';
        check(msync(m, 2 * page, MS_SYNC) == 0 && pread(fd, back, 9, 100) == 9 && memcmp(back, "appended!", 9) == 0
                  && pread(fd, back, 2, 5) == 2 && memcmp(back, "MN", 2) == 0,
              "written through the mapping after: the appended bytes kept");
        munmap(m, 2 * page);
    } else {
        check(0, "a file mapped shared, to be appended to");
    }
    if (fd >= 0)
        close(fd);
    unlink(path);

    /* Two mappings of different lengths: the longer one, made second,
     * grows the file's one object (the third review) - one copy of each
     * page, so a write through one is in the other at once. */
    path = "clibtwo";
    fd = share_file(path, 100, 't');
    char *shorter = fd >= 0 ? mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) : MAP_FAILED;
    char *longer = fd >= 0 ? mmap(NULL, 4 * page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) : MAP_FAILED;
    check(shorter != MAP_FAILED && longer != MAP_FAILED, "two shared mappings of a file, the second longer");
    if (shorter != MAP_FAILED && longer != MAP_FAILED) {
        char c = 0;
        longer[10] = 'B';
        check(shorter[10] == 'B', "two mappings of different lengths are one page: the write is in the other at once");
        check(pread(fd, &c, 1, 10) == 1 && c == 'B' && shorter[10] == 'B', "what the longer wrote is in the file and the shorter");
        longer[10] = 'C';
        check(fstat(fd, &st) == 0 && pread(fd, &c, 1, 10) == 1 && c == 'C', "the shorter's old page never undoes it");
        shorter[20] = 'A';
        longer[30] = 'b';
        check(msync(shorter, page, MS_SYNC) == 0 && pread(fd, back, 21, 10) == 21 && back[0] == 'C' && back[10] == 'A' && back[20] == 'b'
                  && shorter[30] == 'b' && longer[20] == 'A',
              "both write one page: both kept, each sees the other's");
        /* A write() past the end: the hole is zeros in the file and in
         * both mappings, whatever a mapping had written there. */
        longer[200] = 'J';
        shorter[300] = 'K';
        check(pwrite(fd, "far", 3, (off_t)(2 * page)) == 3, "a write() past the end of the mapped file");
        check(pread(fd, back, 1, 200) == 1 && back[0] == 0 && pread(fd, back, 1, 300) == 1 && back[0] == 0
                  && longer[200] == 0 && shorter[300] == 0 && memcmp(longer + 2 * page, "far", 3) == 0,
              "no mapping's bytes in the hole a write() past the end made");
    }
    if (shorter != MAP_FAILED)
        munmap(shorter, page);
    if (longer != MAP_FAILED)
        munmap(longer, 4 * page);
    if (fd >= 0)
        close(fd);
    unlink(path);

    /* The hold: no descriptor. */
    path = "clibheld";
    fd = share_file(path, 300, 'h');
    int before = share_run("share-fds", NULL, NULL);
    int here = share_fds();
    char *held = fd >= 0 ? mmap(NULL, page, PROT_READ, MAP_SHARED, fd, 0) : MAP_FAILED;
    check(held != MAP_FAILED && share_fds() == here, "a shared mapping takes no descriptor");
    int during = share_run("share-fds", NULL, NULL);
    check(held != MAP_FAILED && before >= 0 && during == before, "a child is given no descriptor for a shared mapping's hold");
    if (held != MAP_FAILED)
        munmap(held, page);
    check(share_run("share-close", path, NULL) == 0, "a program maps the file, closes every descriptor, writes and unmaps");
    check(pread(fd, back, 11, 200) == 11 && memcmp(back, "after close", 11) == 0, "what it wrote after closing them reached the file");
    if (fd >= 0)
        close(fd);
    unlink(path);
}

/* A file's shared mappings (J79, j79-shared-1): one set of pages for
 * every mapping, what one writes seen at once by the others, by read()
 * and by another program, a write() seen by the mappings, msync, a file
 * cut under a mapping (zeros past its new end, no SIGBUS), a mapping
 * never making the file longer, and 64 MiB mapped and touched here and
 * there - each page read in only when touched. */
static void shared_mappings(void)
{
    const char *path = "clibshared";
    size_t page = (size_t)sysconf(_SC_PAGESIZE);
    size_t file = 2 * page + 100;
    int fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0644);
    char *fill = malloc(file);
    int made = fd >= 0 && fill != NULL;
    if (made) {
        memset(fill, 'a', file);
        made = write(fd, fill, file) == (ssize_t)file;
    }
    free(fill);
    check(made, "a file to map shared");
    if (!made) {
        if (fd >= 0)
            close(fd);
        unlink(path);
        return;
    }
    /* 64 MiB mapped first: the file's one object is that long, and every
     * shorter mapping after it is inside it. */
    size_t big = (size_t)64 << 20;
    char *wide = mmap(NULL, big, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    char *one = mmap(NULL, 3 * page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    char *two = mmap(NULL, 3 * page, PROT_READ, MAP_SHARED, fd, 0);
    check(one != MAP_FAILED && two != MAP_FAILED && one != two, "two shared mappings of a file, one writable");
    if (one == MAP_FAILED || two == MAP_FAILED) {
        if (wide != MAP_FAILED)
            munmap(wide, big);
        close(fd);
        unlink(path);
        return;
    }
    char c = 0;
    one[10] = 'X';
    check(two[10] == 'X', "a write through one shared mapping of a file is seen in another at once");
    check(pread(fd, &c, 1, 10) == 1 && c == 'X', "and by read(), at once");
    check(pwrite(fd, "W", 1, (off_t)page + 5) == 1 && one[page + 5] == 'W' && two[page + 5] == 'W',
          "a write() to the file is seen in its shared mappings");
    check(one[2 * page + 99] == 'a' && one[2 * page + 100] == 0 && two[3 * page - 1] == 0,
          "a shared mapping reads zeros past the file's end");
    one[2 * page + 200] = 'Z';
    struct stat st;
    check(msync(one, 3 * page, MS_SYNC) == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)file,
          "msync of a shared mapping; written past the end, the file no longer");

    /* Another descriptor of the file, read only: the same pages; not
     * writable through it. */
    int reader = open(path, O_RDONLY);
    char *three = reader >= 0 ? mmap(NULL, page, PROT_READ, MAP_SHARED, reader, 0) : MAP_FAILED;
    check(three != MAP_FAILED && three[10] == 'X', "a shared mapping through another descriptor: the same bytes");
    errno = 0;
    check(reader >= 0 && mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, reader, 0) == MAP_FAILED && errno == EACCES,
          "mmap MAP_SHARED PROT_WRITE of a file open only to read: EACCES");
    /* At an offset: inside the same object. */
    char *at = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)page);
    if (at != MAP_FAILED)
        at[6] = 'Q';
    check(at != MAP_FAILED && at[5] == 'W' && one[page + 6] == 'Q', "a shared mapping at an offset: the same pages");

    /* Another program maps the file and writes - and ends without
     * munmap: seen here at once. */
    check(share_child_run(path) == 0, "another program maps the same file shared and writes");
    check(memcmp(one + 100, "from the child", 14) == 0, "what the other program wrote is seen in this mapping");

    /* The 64 MiB mapping, touched every MiB: zeros past the file, and the
     * same pages as the others. Each page is read in only when touched
     * (the file service says how many it read when the object goes). */
    int zeros = wide != MAP_FAILED;
    for (size_t at_mib = 1; zeros && at_mib < 64; at_mib++)
        zeros = wide[at_mib << 20] == 0;
    check(wide != MAP_FAILED && wide[10] == 'X' && zeros && wide[big - 1] == 0,
          "a 64 MiB shared mapping touched every MiB: the file's bytes, then zeros");
    if (wide != MAP_FAILED) {
        wide[11] = 'Y';
        check(one[11] == 'Y', "and it is the same pages as the others");
        check(munmap(wide, big) == 0, "munmap of the 64 MiB shared mapping");
    }

    /* Cut under the mappings: zeros past the new end, no SIGBUS; what is
     * written there never reaches the file. */
    check(ftruncate(fd, (off_t)page + 8) == 0, "ftruncate under a shared mapping");
    check(one[page + 7] == 'a' && one[page + 8] == 0 && two[page + 9] == 0 && two[2 * page] == 0,
          "a file cut under a shared mapping reads zeros past its new end");
    one[page + 20] = 'P';
    check(msync(one, 3 * page, MS_SYNC) == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)page + 8,
          "written past the new end: the file still as cut");

    if (at != MAP_FAILED)
        munmap(at, page);
    if (three != MAP_FAILED)
        munmap(three, page);
    if (reader >= 0)
        close(reader);
    check(munmap(one, 3 * page) == 0 && munmap(two, 3 * page) == 0, "munmap of shared mappings of a file");
    close(fd);

    /* Nothing maps it here now: another program maps it, writes and ends;
     * the file then has what it wrote. */
    fd = open(path, O_WRONLY);
    check(fd >= 0 && pwrite(fd, "--------------", 14, 100) == 14 && close(fd) == 0, "the other program's bytes written over");
    check(share_child_run(path) == 0, "another program maps it alone, writes, ends");
    fd = open(path, O_RDONLY);
    char back[16] = "";
    check(fd >= 0 && pread(fd, back, 14, 100) == 14 && memcmp(back, "from the child", 14) == 0
              && pread(fd, &c, 1, 11) == 1 && c == 'Y',
          "the file has what each mapping wrote, after they are gone");
    if (fd >= 0)
        close(fd);
    unlink(path);
    shared_mappings_reviewed();
}

/* Where this program's code is (aslr-c-1, K25). Built position-
 * independent, as every C program is since aslr-c-1, the kernel puts it
 * at random in the terabyte from 4 GiB (its ASLR self-test checks that
 * range and that the place changes); linked at 4 MiB (user.ld), it is
 * there - with "aslr=off", or built for a fixed address. */
/* What LLDB needs of the library (libc-gaps-1, from K262's trial
 * compile): getpeername, the users one by one, timegm, and mkfifo and the
 * pseudo-terminal calls - which fail here, with POSIX's reasons. */
/* The vector registers (K172, k172-6): on s390x where the kernel keeps
 * v0-v31 (AT_HWCAP's VXRS), each thread's own and kept across a signal
 * handler. Each holder fills all 32 from a pattern of its own, then
 * spins in assembly - touching no vector - until a ticker thread's count
 * moves, and stores them: whatever changed them did so while the holder
 * was off its CPU or in a handler. Pinned to CPU 0 first, ticker and two
 * holders, so that the count moves only while a holder is switched out
 * and back; then on every CPU, three holders and the ticker at once.
 * Last, a handler that loads other values into every vector, sent to a
 * thread holding its own: libc's signal entry must put them back. The
 * vector instructions are asked for in the assembly only (.machine), so
 * this builds for z10 and for z13 (cprogs-s390x S390X_MARCH=z13). */
#if defined(__s390x__)
#include <sys/auxv.h>

struct vx_state {
    uint64_t w[64]; /* v0-v31, 16 bytes each */
};

static atomic_long vx_ticks;
static atomic_int vx_stop;
static atomic_long vx_handled;
static atomic_int vx_loaded;

#ifdef __VX__
#define VX_CLOBBERS , "v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11", "v12", "v13", "v14", "v15", \
                      "v16", "v17", "v18", "v19", "v20", "v21", "v22", "v23", "v24", "v25", "v26", "v27", "v28", "v29", "v30", "v31"
#else
#define VX_CLOBBERS , "f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14", "f15"
#endif

static void vx_fill(struct vx_state *s, uint64_t seed)
{
    for (int i = 0; i < 32; i++) {
        uint64_t x = (seed << 40) ^ (0x5EED0000u + (uint64_t)i) ^ ((uint64_t)i << 56);
        s->w[2 * i] = x;
        s->w[2 * i + 1] = ~x ^ seed;
    }
}

/* Loads v0-v31 from in, says so (loaded), spins until *watch moves (or
 * a long while: then 0), and stores them in out. */
static int vx_hold(const struct vx_state *in, struct vx_state *out, atomic_long *watch, atomic_int *loaded)
{
    long limit = 400000000;
    __asm__ volatile(".machine push\n\t"
                     ".machine z13\n\t"
                     "vlm %%v0, %%v15, 0(%[in])\n\t"
                     "vlm %%v16, %%v31, 256(%[in])\n\t"
                     "lg %%r0, 0(%[watch])\n\t"
                     "mvhi 0(%[loaded]), 1\n\t"
                     "0: lg %%r1, 0(%[watch])\n\t"
                     "cgr %%r0, %%r1\n\t"
                     "jne 1f\n\t"
                     "brctg %[limit], 0b\n\t"
                     "1: vstm %%v0, %%v15, 0(%[out])\n\t"
                     "vstm %%v16, %%v31, 256(%[out])\n\t"
                     ".machine pop"
                     : [limit] "+d"(limit)
                     : [in] "a"(in), [out] "a"(out), [watch] "a"(watch), [loaded] "a"(loaded)
                     : "r0", "r1", "cc", "memory" VX_CLOBBERS);
    return limit != 0;
}

static void vx_pin(int cpu)
{
    cpu_set_t set;
    CPU_ZERO(&set);
    CPU_SET(cpu, &set);
    sched_setaffinity(0, sizeof set, &set);
}

struct vx_holder {
    int pinned, seed, rounds, moved, bad;
};

static void *vx_ticker(void *pinned)
{
    if (pinned)
        vx_pin(0);
    while (!atomic_load(&vx_stop))
        atomic_fetch_add(&vx_ticks, 1);
    return NULL;
}

static void *vx_holder(void *argument)
{
    struct vx_holder *h = argument;
    static atomic_int unused;
    if (h->pinned)
        vx_pin(0);
    for (int r = 0; r < h->rounds; r++) {
        struct vx_state in, out;
        vx_fill(&in, (uint64_t)(h->seed * 64 + r + 1));
        memset(&out, 0, sizeof out);
        h->moved += vx_hold(&in, &out, &vx_ticks, &unused);
        h->bad += memcmp(&in, &out, sizeof in) != 0;
    }
    return NULL;
}

/* Runs `holders` holders and the ticker, pinned to CPU 0 or not; the
 * rounds each saw the count move in, and those whose registers changed. */
static void vx_round(int pinned, int holders, int rounds, int *moved, int *bad)
{
    pthread_t ticker, thread[4];
    struct vx_holder h[4];
    atomic_store(&vx_stop, 0);
    pthread_create(&ticker, NULL, vx_ticker, pinned ? (void *)1 : NULL);
    for (int i = 0; i < holders; i++) {
        h[i] = (struct vx_holder){ pinned, i + 1 + 4 * pinned, rounds, 0, 0 };
        pthread_create(&thread[i], NULL, vx_holder, &h[i]);
    }
    *moved = *bad = 0;
    for (int i = 0; i < holders; i++) {
        pthread_join(thread[i], NULL);
        *moved += h[i].moved;
        *bad += h[i].bad;
    }
    atomic_store(&vx_stop, 1);
    pthread_join(ticker, NULL);
}

static void vx_clobber(int signal)
{
    static struct vx_state junk;
    (void)signal;
    vx_fill(&junk, 0xBADBAD);
    __asm__ volatile(".machine push\n\t"
                     ".machine z13\n\t"
                     "vlm %%v0, %%v15, 0(%0)\n\t"
                     "vlm %%v16, %%v31, 256(%0)\n\t"
                     ".machine pop"
                     :
                     : "a"(&junk)
                     : "memory" VX_CLOBBERS);
    atomic_fetch_add(&vx_handled, 1);
}

static void *vx_sender(void *target)
{
    while (!atomic_load(&vx_loaded))
        sched_yield();
    pthread_kill(*(pthread_t *)target, SIGUSR1);
    return NULL;
}

static void vector_registers(void)
{
    if (!(getauxval(AT_HWCAP) & HWCAP_S390_VXRS)) {
        skip(5, "the vector registers' checks", "the machine has no vector facility, or the kernel does not keep v0-v31");
        return;
    }
    cpu_set_t all;
    sched_getaffinity(0, sizeof all, &all);
    int moved, bad;
    const int rounds = 6;
    vx_round(1, 2, rounds, &moved, &bad);
    check(bad == 0, "vectors: two threads on CPU 0 keep their v0-v31 across switches");
    check(moved == 2 * rounds, "vectors: on CPU 0, each round's holder was switched out and back (the ticker ran)");
    int switched = moved;
    vx_round(0, 3, rounds, &moved, &bad);
    check(bad == 0, "vectors: three threads and a ticker on every CPU at once keep their v0-v31");

    struct sigaction action, old;
    memset(&action, 0, sizeof action);
    action.sa_handler = vx_clobber;
    sigaction(SIGUSR1, &action, &old);
    pthread_t me = pthread_self(), sender;
    struct vx_state in, out;
    vx_fill(&in, 77);
    memset(&out, 0, sizeof out);
    atomic_store(&vx_loaded, 0);
    long before = atomic_load(&vx_handled);
    pthread_create(&sender, NULL, vx_sender, &me);
    int ran = vx_hold(&in, &out, &vx_handled, &vx_loaded);
    pthread_join(sender, NULL);
    sigaction(SIGUSR1, &old, NULL);
    check(ran && atomic_load(&vx_handled) == before + 1, "vectors: a handler that changes every vector ran while v0-v31 were held");
    check(memcmp(&in, &out, sizeof in) == 0, "vectors: v0-v31 are back after the handler (libc's signal entry keeps them)");
    sched_setaffinity(0, sizeof all, &all);
    if (bad == 0 && memcmp(&in, &out, sizeof in) == 0)
        printf("library: vectors: v0-v31 kept across %d switches on CPU 0, %d rounds of three threads on every CPU, and a handler that changed them all\n",
               switched, 3 * rounds);
}
#else
static void vector_registers(void)
{
    skip(5, "the vector registers' checks", "s390x's only (K172)");
}
#endif

static void for_lldb(void)
{
    struct tm t;
    memset(&t, 0, sizeof t);
    t.tm_year = 126;
    t.tm_mon = 11;
    t.tm_mday = 19;
    t.tm_hour = 12;
    t.tm_isdst = 1;
    check(timegm(&t) == 1797681600 && t.tm_isdst == 0 && t.tm_wday == 6 && t.tm_yday == 352,
          "timegm: 2026-12-19 12:00 UTC, its weekday and day of the year");
    t.tm_mon = 13; /* February of the next year */
    t.tm_mday = 29; /* is 1 March */
    t.tm_hour = -1;
    check(timegm(&t) == 1803855600 && t.tm_mon == 1 && t.tm_mday == 28 && t.tm_hour == 23 && t.tm_year == 127,
          "timegm puts fields out of range right");
    memset(&t, 0, sizeof t);
    t.tm_year = 2147483647;
    t.tm_mday = 1;
    errno = 0;
    check(timegm(&t) == (time_t)-1 && errno == EOVERFLOW && t.tm_year == 2147483647,
          "timegm of a year tm_year cannot hold: -1, EOVERFLOW, the fields left");

    setpwent();
    errno = 0;
    check(getpwent() == NULL && errno == 0, "getpwent: no users, as getpwnam finds none");
    endpwent();

    errno = 0;
    check(mkfifo("welcome", 0600) == -1 && errno == EEXIST, "mkfifo of a name taken: EEXIST");
    errno = 0;
    check(mkfifo("clib-fifo", 0600) == -1 && errno == ENOSYS && access("clib-fifo", F_OK) == -1,
          "mkfifo: ENOSYS, no FIFOs here, and nothing made");
    errno = 0;
    check(mkfifo("clib-no-such-dir/fifo", 0600) == -1 && errno == ENOENT,
          "mkfifo in a directory that is not there: ENOENT");
    errno = 0;
    check(posix_openpt(O_RDWR | O_NOCTTY) == -1 && errno == ENOSYS, "posix_openpt: ENOSYS, no pseudo-terminals");
    int file = open("welcome", O_RDONLY);
    errno = 0;
    check(file >= 0 && grantpt(file) == -1 && errno == EINVAL && unlockpt(file) == -1 && errno == EINVAL,
          "grantpt, unlockpt: a file is no master (EINVAL)");
    errno = 0;
    check(grantpt(999) == -1 && errno == EBADF, "grantpt of no descriptor: EBADF");

    struct sockaddr_in peer;
    socklen_t length = sizeof peer;
    errno = 0;
    check(getpeername(file, (struct sockaddr *)&peer, &length) == -1 && errno == ENOTSOCK, "getpeername of a file: ENOTSOCK");
    close(file);
    int l = socket(AF_INET, SOCK_STREAM, 0);
    if (l < 0)
        return; /* no network for this program */
    struct sockaddr_in here;
    memset(&here, 0, sizeof here);
    here.sin_family = AF_INET;
    here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    length = sizeof here;
    errno = 0;
    check(getpeername(l, (struct sockaddr *)&peer, &length) == -1 && errno == ENOTCONN, "getpeername of a fresh socket: ENOTCONN");
    check(bind(l, (struct sockaddr *)&here, sizeof here) == 0 && listen(l, 1) == 0 &&
              getsockname(l, (struct sockaddr *)&here, &length) == 0,
          "a listening socket on 127.0.0.1");
    here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    errno = 0;
    check(getpeername(l, (struct sockaddr *)&peer, &length) == -1 && errno == ENOTCONN, "getpeername of a listener: ENOTCONN");
    int c = socket(AF_INET, SOCK_STREAM, 0);
    check(connect(c, (struct sockaddr *)&here, sizeof here) == 0, "connected to it");
    int a = accept(l, NULL, NULL);
    memset(&peer, 0, sizeof peer);
    length = sizeof peer;
    check(getpeername(c, (struct sockaddr *)&peer, &length) == 0 && length == sizeof peer && peer.sin_family == AF_INET &&
              peer.sin_port == here.sin_port && peer.sin_addr.s_addr == htonl(INADDR_LOOPBACK),
          "getpeername: the listener's address and port");
    struct sockaddr_in mine;
    socklen_t mine_length = sizeof mine;
    length = sizeof peer;
    check(a >= 0 && getsockname(c, (struct sockaddr *)&mine, &mine_length) == 0 &&
              getpeername(a, (struct sockaddr *)&peer, &length) == 0 && peer.sin_port == mine.sin_port &&
              peer.sin_addr.s_addr == htonl(INADDR_LOOPBACK),
          "and the accepted end's: the connecting port");
    close(a);
    close(c);
    close(l);
    int u = socket(AF_INET, SOCK_DGRAM, 0);
    memset(&peer, 0, sizeof peer);
    length = sizeof peer;
    check(u >= 0 && connect(u, (struct sockaddr *)&here, sizeof here) == 0 &&
              getpeername(u, (struct sockaddr *)&peer, &length) == 0 && peer.sin_port == here.sin_port,
          "getpeername of a connected datagram socket: where it was connected");
    close(u);
}

/* ---- EINTR (eintr-1): a call that waits, and a signal's handler ----
 *
 * POSIX's rule, per handler: a read, write, waitpid, sem_wait... that a
 * handler without SA_RESTART interrupts fails with EINTR (a write that
 * moved bytes says how many); with SA_RESTART it goes on. poll,
 * nanosleep and sem_timedwait fail with EINTR either way. An ignored
 * signal, or one whose default does nothing, never interrupts.
 *
 * Another thread sends the signal to this one (pthread_kill) every
 * 50 ms until the call has returned - one sent before the call began
 * waiting would only run its handler, and the call wait on, as on
 * Linux - or, for the calls that must go on, three times and then
 * gives them what they wait for. */

static volatile sig_atomic_t eintr_caught;

static void on_eintr(int signal)
{
    (void)signal;
    eintr_caught++;
}

struct eintr_poker {
    pthread_t target;
    int signal;
    int times;    /* signals sent at most, 50 ms apart */
    int write_fd; /* then one byte written here, if not -1 */
    sem_t *post;  /* or posted, if not null */
    int process;  /* sent to the process (kill), blocked in the sender */
    int stop;
    pthread_t thread;
};

static void eintr_nap(long ms)
{
    struct timespec nap = {ms / 1000, (ms % 1000) * 1000000L};
    while (nanosleep(&nap, &nap) != 0 && errno == EINTR) {
    }
}

static void *eintr_poke(void *arg)
{
    struct eintr_poker *poker = arg;
    if (poker->process) {
        sigset_t mine;
        sigemptyset(&mine);
        sigaddset(&mine, poker->signal);
        pthread_sigmask(SIG_BLOCK, &mine, NULL);
    }
    for (int n = 0; n < poker->times && !__atomic_load_n(&poker->stop, __ATOMIC_SEQ_CST); n++) {
        eintr_nap(50);
        if (__atomic_load_n(&poker->stop, __ATOMIC_SEQ_CST))
            break;
        if (poker->process)
            kill(getpid(), poker->signal);
        else
            pthread_kill(poker->target, poker->signal);
    }
    if (poker->write_fd >= 0 || poker->post) {
        eintr_nap(50);
        if (poker->write_fd >= 0)
            (void)!write(poker->write_fd, "w", 1);
        if (poker->post)
            sem_post(poker->post);
    }
    return NULL;
}

/* Starts the sender: `times` signals to this thread, then the byte to
 * `write_fd` (-1: none). */
static void eintr_start(struct eintr_poker *poker, int signal, int times, int write_fd)
{
    poker->target = pthread_self();
    poker->signal = signal;
    poker->times = times;
    poker->write_fd = write_fd;
    poker->stop = 0;
    pthread_create(&poker->thread, NULL, eintr_poke, poker);
}

static void eintr_finish(struct eintr_poker *poker)
{
    __atomic_store_n(&poker->stop, 1, __ATOMIC_SEQ_CST);
    pthread_join(poker->thread, NULL);
}

static void eintr_handler(int signal, int flags)
{
    struct sigaction action = {0};
    action.sa_handler = on_eintr;
    action.sa_flags = flags;
    sigaction(signal, &action, NULL);
}

/* The child's side of the standard input check ("clib job-child
 * eintr-stdin"): SIGUSR1 caught without SA_RESTART, 'r' said, then a
 * read of standard input - a pipe nobody writes. 0 if it failed with
 * EINTR after the handler ran; 1 if it read; 2 for another failure. */
static int eintr_stdin_child(void)
{
    eintr_handler(SIGUSR1, 0);
    (void)!write(1, "r", 1);
    char byte;
    ssize_t got = read(0, &byte, 1);
    if (got == -1 && errno == EINTR && eintr_caught > 0)
        return 0;
    return got >= 0 ? 1 : 2;
}

/* One pipe read by several programs in turn, each taking a lock first -
 * CPython's multiprocessing.Pool's pattern: its workers share the task
 * pipe's read end and a named semaphore, read a length and then what it
 * says, and the parent reads the answers in a thread while another
 * polls (k264-6). Pool.map hung with eintr-1's pipe read (a wait for
 * the next message, then the receive); this C version of the pattern
 * passed with it too - python-test.sh's Pool line is what catches that
 * (k264-6's journal) - and is kept as the pattern's own check. The
 * parent keeps a copy of the read end, as Pool's does. */
#define SHARED_READERS 3
#define SHARED_TASKS 40

static int shared_reader_child(void)
{
    sem_t *lock = sem_open("/clib-readers", 0);
    if (lock == SEM_FAILED)
        return 2;
    for (;;) {
        /* As multiprocessing's Connection reads: a 4-byte length, then
         * what it says, in two reads of one message. */
        int length = 0, task = -1;
        sem_wait(lock);
        ssize_t got = read(10, &length, sizeof length);
        if (got == (ssize_t)sizeof length && length == (int)sizeof task)
            got = read(10, &task, sizeof task);
        sem_post(lock);
        if (got != (ssize_t)sizeof task || task < 0)
            return 0;
        task *= 2;
        if (write(11, &task, sizeof task) != (ssize_t)sizeof task)
            return 3;
    }
}

static volatile sig_atomic_t readers_late;

static void on_readers_late(int signal)
{
    (void)signal;
    readers_late = 1;
}

/* Pool's parent: its answers read by a thread of their own, while
 * another polls the children's ends (Pool's worker handler). */
struct readers_answers { int fd; int answered; long sum; };

static void *read_answers(void *argument)
{
    struct readers_answers *answers = argument;
    while (answers->answered < SHARED_TASKS && !readers_late) {
        int answer;
        if (read(answers->fd, &answer, sizeof answer) != (ssize_t)sizeof answer)
            break;
        answers->sum += answer;
        answers->answered++;
    }
    return NULL;
}

static volatile int readers_polling;

static void *poll_others(void *argument)
{
    int fd = *(int *)argument;
    while (readers_polling) {
        struct pollfd other = {fd, POLLIN, 0};
        poll(&other, 1, 100);
    }
    return NULL;
}

static void shared_readers(void)
{
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int tasks[2], answers[2];
    sem_unlink("/clib-readers");
    sem_t *lock = sem_open("/clib-readers", O_CREAT | O_EXCL, 0600, 1);
    if (named <= 0 || lock == SEM_FAILED || pipe(tasks) != 0 || pipe(answers) != 0) {
        check(0, "a pipe for several readers: made");
        return;
    }
    self[named] = '\0';
    pid_t children[SHARED_READERS];
    int started = 0;
    for (int n = 0; n < SHARED_READERS; n++) {
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, tasks[0], 10);
        posix_spawn_file_actions_adddup2(&actions, answers[1], 11);
        char *argv[] = {self, "shared-reader", NULL};
        if (posix_spawn(&children[n], self, &actions, NULL, argv, environ) == 0)
            started++;
        posix_spawn_file_actions_destroy(&actions);
    }
    close(answers[1]);
    check(started == SHARED_READERS, "a pipe for several readers: the readers started");
    /* A first task alone, answered; then the rest at once. */
    struct sigaction action, old;
    memset(&action, 0, sizeof action);
    action.sa_handler = on_readers_late;
    sigaction(SIGALRM, &action, &old);
    readers_late = 0;
    alarm(10);
    long want = 0;
    struct readers_answers got = {answers[0], 0, 0};
    int quiet[2];
    pipe(quiet);
    readers_polling = 1;
    pthread_t reader, poller;
    int reading = pthread_create(&reader, NULL, read_answers, &got) == 0;
    int polling = pthread_create(&poller, NULL, poll_others, &quiet[0]) == 0;
    for (int task = 1; task <= SHARED_TASKS; task++) {
        want += 2 * task;
        int message[2] = {(int)sizeof task, task};
        if (write(tasks[1], message, sizeof message) != (ssize_t)sizeof message)
            break;
        if (task == 1)
            usleep(100 * 1000);
    }
    if (reading)
        pthread_join(reader, NULL);
    readers_polling = 0;
    if (polling)
        pthread_join(poller, NULL);
    close(quiet[0]);
    close(quiet[1]);
    long sum = got.sum;
    int answered = got.answered;
    alarm(0);
    sigaction(SIGALRM, &old, NULL);
    check(answered == SHARED_TASKS && sum == want, "a pipe read by three programs in turn: every task taken once, each answered");
    if (answered != SHARED_TASKS)
        printf("clib: %d of %d tasks answered\n", answered, SHARED_TASKS);
    for (int n = 0; n < SHARED_READERS; n++) {
        int stop[2] = {(int)sizeof(int), -1};
        (void)!write(tasks[1], stop, sizeof stop);
    }
    for (int n = 0; n < started; n++)
        waitpid(children[n], NULL, 0);
    close(tasks[0]);
    close(tasks[1]);
    close(answers[0]);
    sem_close(lock);
    sem_unlink("/clib-readers");
}

/* pipe-pickle-1: records of about 1 MB through one pipe, as Pool's
 * workers send their results: each writer takes a named semaphore (the
 * queue's write lock), writes a 4-byte length, then the record in one
 * write (multiprocessing's Connection, for a record over 16 KiB), while
 * the parent reads the length, then the record in reads of varied sizes,
 * and a thread polls the same end. Every byte of a record says which
 * writer, record and place it is, so a byte lost, doubled or moved is
 * found. CPython's test_manager met a corrupt 1 MB pickle here. */
#define RECORD_WRITERS 2
#define RECORDS_EACH 3
#define RECORD_BYTES (1024 * 1024 + 77)
/* A step of a few bytes reads only this much of a record so, and the
 * rest at once: about four of the stream's 16 KiB messages, so the small
 * reads still cross from one message into the next several times. The
 * whole record a byte at a time was a million reads, 86 to 115 s of the
 * alarm's 120 on AArch64 under TCG with two CPUs, and the alarm ended
 * clib (stack-night-3's S). */
#define RECORD_STEPPED (4 * 16384 + 77)

static unsigned char record_byte(int writer, int record, size_t at)
{
    uint64_t x = ((uint64_t)writer << 56) ^ ((uint64_t)record << 40) ^ at;
    x ^= x >> 29;
    x *= 0xbf58476d1ce4e5b9ull;
    x ^= x >> 32;
    return (unsigned char)x;
}

/* All of `length` bytes written, as Connection's _send loops on a short
 * count. */
static int write_all(int fd, const unsigned char *bytes, size_t length)
{
    while (length > 0) {
        ssize_t went = write(fd, bytes, length);
        if (went < 0 && errno == EINTR)
            continue;
        if (went <= 0)
            return 0;
        bytes += went;
        length -= (size_t)went;
    }
    return 1;
}

static int record_writer_child(const char *which)
{
    int writer = atoi(which);
    sem_t *lock = sem_open("/clib-records", 0);
    unsigned char *record = malloc(RECORD_BYTES);
    if (lock == SEM_FAILED || record == NULL)
        return 2;
    for (int n = 0; n < RECORDS_EACH; n++) {
        record[0] = (unsigned char)writer;
        record[1] = (unsigned char)n;
        for (size_t at = 2; at < RECORD_BYTES; at++)
            record[at] = record_byte(writer, n, at);
        uint32_t length = RECORD_BYTES;
        while (sem_wait(lock) != 0 && errno == EINTR) {
        }
        int ok = write_all(11, (unsigned char *)&length, sizeof length) && write_all(11, record, RECORD_BYTES);
        sem_post(lock);
        if (!ok)
            return 3;
    }
    free(record);
    return 0;
}

/* All of `length` bytes read in reads of at most `step` (0: what is
 * left, as Connection's _recv asks); 0 at an early end. */
static int read_all(int fd, unsigned char *into, size_t length, size_t step)
{
    while (length > 0) {
        size_t asked = step == 0 || step > length ? length : step;
        ssize_t got = read(fd, into, asked);
        if (got < 0 && errno == EINTR)
            continue;
        if (got <= 0)
            return 0;
        into += got;
        length -= (size_t)got;
    }
    return 1;
}

static volatile int records_polling;

static void *poll_records(void *argument)
{
    int fd = *(int *)argument;
    while (records_polling) {
        struct pollfd end = {fd, POLLIN, 0};
        poll(&end, 1, 1);
    }
    return NULL;
}

static void big_records(void)
{
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int ends[2];
    sem_unlink("/clib-records");
    sem_t *lock = sem_open("/clib-records", O_CREAT | O_EXCL, 0600, 1);
    unsigned char *record = malloc(RECORD_BYTES);
    if (named <= 0 || lock == SEM_FAILED || record == NULL || pipe(ends) != 0) {
        check(0, "a pipe for 1 MB records: made");
        free(record);
        return;
    }
    self[named] = '\0';
    alarm(120); /* a record that never comes ends clib, saying so */
    pid_t children[RECORD_WRITERS];
    int started = 0;
    for (int n = 0; n < RECORD_WRITERS; n++) {
        char which[8];
        snprintf(which, sizeof which, "%d", n);
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, ends[1], 11);
        char *argv[] = {self, "record-writer", which, NULL};
        if (posix_spawn(&children[n], self, &actions, NULL, argv, environ) == 0)
            started++;
        posix_spawn_file_actions_destroy(&actions);
    }
    close(ends[1]);
    check(started == RECORD_WRITERS, "1 MB records: the writers started");
    records_polling = 1;
    pthread_t poller;
    int polling = pthread_create(&poller, NULL, poll_records, &ends[0]) == 0;
    static const size_t steps[] = {0, 1, 4095, 16383, 16384, 65536, 100003, 7};
    int next[RECORD_WRITERS] = {0};
    int whole = 0, bad = 0;
    for (int n = 0; n < started * RECORDS_EACH; n++) {
        uint32_t length = 0;
        if (!read_all(ends[0], (unsigned char *)&length, sizeof length, 0)) {
            printf("clib: 1 MB records: the pipe ended after %d records\n", n);
            bad++;
            break;
        }
        if (length != RECORD_BYTES) {
            printf("clib: 1 MB records: record %d's length %u, not %u\n", n, length, (unsigned)RECORD_BYTES);
            bad++;
            break;
        }
        size_t step = steps[n % (sizeof steps / sizeof steps[0])];
        size_t stepped = step != 0 && step < 64 ? RECORD_STEPPED : RECORD_BYTES;
        if (!read_all(ends[0], record, stepped, step) || !read_all(ends[0], record + stepped, RECORD_BYTES - stepped, 0)) {
            printf("clib: 1 MB records: record %d cut short\n", n);
            bad++;
            break;
        }
        int writer = record[0], number = record[1];
        size_t wrong = RECORD_BYTES;
        if (writer < RECORD_WRITERS && number == next[writer]) {
            for (size_t at = 2; at < RECORD_BYTES && wrong == RECORD_BYTES; at++)
                if (record[at] != record_byte(writer, number, at))
                    wrong = at;
        } else {
            wrong = 0;
        }
        if (wrong != RECORD_BYTES) {
            printf("clib: 1 MB records: record %d (writer %d, its %d, read %zu at a time) wrong from byte %zu\n", n, writer, number, step, wrong);
            bad++;
            break;
        }
        next[writer]++;
        whole++;
    }
    records_polling = 0;
    if (polling)
        pthread_join(poller, NULL);
    check(bad == 0 && whole == RECORD_WRITERS * RECORDS_EACH, "1 MB records from two writers taking turns, read in varied sizes while polled: every byte in place");
    close(ends[0]);
    for (int n = 0; n < started; n++)
        waitpid(children[n], NULL, 0);
    alarm(0);
    free(record);
    sem_close(lock);
    sem_unlink("/clib-records");
}

static void interrupted_calls(void)
{
    struct sigaction old_usr1, old_chld, old_winch, old_urg;
    sigaction(SIGUSR1, NULL, &old_usr1);
    sigaction(SIGCHLD, NULL, &old_chld);
    sigaction(SIGWINCH, NULL, &old_winch);
    sigaction(SIGURG, NULL, &old_urg);
    sigset_t unblocked, before;
    sigemptyset(&unblocked);
    sigaddset(&unblocked, SIGUSR1);
    sigaddset(&unblocked, SIGCHLD);
    pthread_sigmask(SIG_UNBLOCK, &unblocked, &before);
    alarm(60); /* a call that waits after all ends clib, saying so */
    struct eintr_poker poker = {0};
    int ends[2];
    char byte;
    ssize_t got;

    /* A pipe's read: EINTR without SA_RESTART, restarted with it. */
    pipe(ends);
    eintr_handler(SIGUSR1, 0);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    got = read(ends[0], &byte, 1);
    int got_errno = errno;
    eintr_finish(&poker);
    check(got == -1 && got_errno == EINTR && eintr_caught > 0, "a pipe's read, a handler without SA_RESTART: -1, EINTR");
    eintr_handler(SIGUSR1, SA_RESTART);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 3, ends[1]);
    got = read(ends[0], &byte, 1);
    eintr_finish(&poker);
    check(got == 1 && byte == 'w' && eintr_caught == 3, "a pipe's read, the handler with SA_RESTART: goes on, and reads");

    /* Never interrupted: an ignored signal, and those whose default is
     * to do nothing. The read goes on to the byte. */
    int quiet[3] = {SIGUSR1, SIGCHLD, SIGWINCH};
    const char *quiet_what[3] = {"an ignored SIGUSR1", "SIGCHLD at its default", "SIGWINCH at its default"};
    signal(SIGUSR1, SIG_IGN);
    signal(SIGCHLD, SIG_DFL);
    signal(SIGWINCH, SIG_DFL);
    for (int n = 0; n < 3; n++) {
        errno = 0;
        eintr_start(&poker, quiet[n], 3, ends[1]);
        got = read(ends[0], &byte, 1);
        eintr_finish(&poker);
        char what[96];
        snprintf(what, sizeof what, "a pipe's read: %s does not interrupt it", quiet_what[n]);
        check(got == 1 && byte == 'w', what);
    }
    signal(SIGURG, SIG_DFL);
    eintr_start(&poker, SIGURG, 3, ends[1]);
    got = read(ends[0], &byte, 1);
    eintr_finish(&poker);
    check(got == 1 && byte == 'w', "a pipe's read: SIGURG at its default does not interrupt it");

    /* A pipe's write: full, nothing goes - EINTR; room for some - the
     * count of what went. */
    static char lots[1 << 20];
    memset(lots, 'x', sizeof lots);
    eintr_handler(SIGUSR1, 0);
    fcntl(ends[1], F_SETFL, O_NONBLOCK);
    while (write(ends[1], lots, 4096) > 0) {
    }
    fcntl(ends[1], F_SETFL, 0);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    got = write(ends[1], lots, 4096);
    got_errno = errno;
    eintr_finish(&poker);
    check(got == -1 && got_errno == EINTR && eintr_caught > 0, "a full pipe's write, a handler without SA_RESTART: -1, EINTR");
    close(ends[0]);
    close(ends[1]);
    pipe(ends);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    got = write(ends[1], lots, sizeof lots);
    eintr_finish(&poker);
    check(got > 0 && got < (ssize_t)sizeof lots && eintr_caught > 0, "a pipe's write that fills it, interrupted: the count of what went");
    if (!(got > 0 && got < (ssize_t)sizeof lots))
        printf("clib: the interrupted write said %ld (errno %d)\n", (long)got, errno);
    close(ends[0]);
    close(ends[1]);

    /* A socketpair's end (k264-6: k264-4's pairs and eintr-1 merged):
     * its read and its write wait as a pipe's do, and end as theirs. */
    int pair[2];
    socketpair(AF_UNIX, SOCK_STREAM, 0, pair);
    eintr_handler(SIGUSR1, 0);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    got = read(pair[0], &byte, 1);
    got_errno = errno;
    eintr_finish(&poker);
    check(got == -1 && got_errno == EINTR && eintr_caught > 0, "a socketpair's read, a handler without SA_RESTART: -1, EINTR");
    eintr_handler(SIGUSR1, SA_RESTART);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 3, pair[1]);
    got = recv(pair[0], &byte, 1, 0);
    eintr_finish(&poker);
    check(got == 1 && byte == 'w' && eintr_caught == 3, "a socketpair's recv, the handler with SA_RESTART: goes on, and reads");
    eintr_handler(SIGUSR1, 0);
    fcntl(pair[1], F_SETFL, O_NONBLOCK);
    while (write(pair[1], lots, 4096) > 0) {
    }
    fcntl(pair[1], F_SETFL, 0);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    got = send(pair[1], lots, 4096, 0);
    got_errno = errno;
    eintr_finish(&poker);
    check(got == -1 && got_errno == EINTR && eintr_caught > 0, "a full socketpair's send, a handler without SA_RESTART: -1, EINTR");
    close(pair[0]);
    close(pair[1]);

    /* nanosleep: EINTR and the time left, with SA_RESTART too. */
    eintr_handler(SIGUSR1, SA_RESTART);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    struct timespec two = {2, 0}, left = {0, 0};
    errno = 0;
    int slept = nanosleep(&two, &left);
    got_errno = errno;
    eintr_finish(&poker);
    check(slept == -1 && got_errno == EINTR && left.tv_sec >= 1 && left.tv_sec <= 2,
          "nanosleep, a handler with SA_RESTART: -1, EINTR, and the time left");

    /* pause: EINTR once the handler has run on this thread - a signal
     * sent to the process that the sender (blocking it) took first is
     * handed here, and pause waits for that, not for the first wake. */
    eintr_caught = 0;
    poker.process = 1;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    int paused = pause();
    got_errno = errno;
    int caught_then = eintr_caught;
    eintr_finish(&poker);
    poker.process = 0;
    check(paused == -1 && got_errno == EINTR && caught_then > 0, "pause, a signal sent to the process: -1, EINTR, after its handler ran here");

    /* poll: EINTR whatever SA_RESTART says. */
    pipe(ends);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    struct pollfd in = {ends[0], POLLIN, 0};
    errno = 0;
    int ready = poll(&in, 1, 5000);
    got_errno = errno;
    eintr_finish(&poker);
    check(ready == -1 && got_errno == EINTR && eintr_caught > 0, "poll, a handler with SA_RESTART: -1, EINTR");

    /* sem_wait as read; sem_timedwait EINTR either way. */
    sem_t sem;
    sem_init(&sem, 0, 0);
    eintr_handler(SIGUSR1, 0);
    eintr_caught = 0;
    eintr_start(&poker, SIGUSR1, 40, -1);
    errno = 0;
    int took = sem_wait(&sem);
    got_errno = errno;
    eintr_finish(&poker);
    check(took == -1 && got_errno == EINTR, "sem_wait, a handler without SA_RESTART: -1, EINTR");
    eintr_handler(SIGUSR1, SA_RESTART);
    poker.post = &sem;
    eintr_start(&poker, SIGUSR1, 3, -1);
    took = sem_wait(&sem);
    eintr_finish(&poker);
    poker.post = NULL;
    check(took == 0, "sem_wait, the handler with SA_RESTART: goes on, and takes");
    eintr_start(&poker, SIGUSR1, 40, -1);
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += 5;
    errno = 0;
    took = sem_timedwait(&sem, &until);
    got_errno = errno;
    eintr_finish(&poker);
    check(took == -1 && got_errno == EINTR, "sem_timedwait, a handler with SA_RESTART: -1, EINTR");
    sem_destroy(&sem);
    close(ends[0]);
    close(ends[1]);

    /* waitpid: EINTR without SA_RESTART; with it, on to the child's end. */
    int output = -1, input = -1;
    pid_t child = start_job_child("nap", &output, NULL);
    check(child > 0, "a child that naps 600 ms");
    if (child > 0) {
        int status = 0;
        eintr_handler(SIGUSR1, 0);
        eintr_start(&poker, SIGUSR1, 40, -1);
        errno = 0;
        pid_t found = waitpid(child, &status, 0);
        got_errno = errno;
        eintr_finish(&poker);
        check(found == -1 && got_errno == EINTR, "waitpid, a handler without SA_RESTART: -1, EINTR");
        eintr_handler(SIGUSR1, SA_RESTART);
        eintr_caught = 0;
        eintr_start(&poker, SIGUSR1, 3, -1);
        found = waitpid(child, &status, 0);
        eintr_finish(&poker);
        check(found == child && WIFEXITED(status) && WEXITSTATUS(status) == 0 && eintr_caught > 0,
              "waitpid, the handler with SA_RESTART: goes on to the child's end");
        close(output);
    }

    /* Standard input (a pipe the child was given): its read is EINTR. */
    child = start_job_child("eintr-stdin", &output, &input);
    check(child > 0, "a child reading its standard input");
    if (child > 0) {
        int status = 0, ended = 0;
        for (int n = 0; n < 40 && !ended; n++) {
            kill(child, SIGUSR1);
            eintr_nap(50);
            ended = waitpid(child, &status, WNOHANG) == child;
        }
        if (!ended) {
            close(input);
            input = -1;
            waitpid(child, &status, 0);
        }
        check(ended && WIFEXITED(status) && WEXITSTATUS(status) == 0, "standard input's read, a handler without SA_RESTART: -1, EINTR");
        if (input >= 0)
            close(input);
        close(output);
    }

    /* siginterrupt turns SA_RESTART off and on; signal() sets it. */
    struct sigaction now;
    signal(SIGUSR1, on_eintr);
    sigaction(SIGUSR1, NULL, &now);
    int by_signal = (now.sa_flags & SA_RESTART) != 0;
    siginterrupt(SIGUSR1, 1);
    sigaction(SIGUSR1, NULL, &now);
    int off = !(now.sa_flags & SA_RESTART);
    siginterrupt(SIGUSR1, 0);
    sigaction(SIGUSR1, NULL, &now);
    check(by_signal && off && (now.sa_flags & SA_RESTART), "signal() installs with SA_RESTART; siginterrupt takes it off and puts it back");

    alarm(0);
    sigaction(SIGUSR1, &old_usr1, NULL);
    sigaction(SIGCHLD, &old_chld, NULL);
    sigaction(SIGWINCH, &old_winch, NULL);
    sigaction(SIGURG, &old_urg, NULL);
    pthread_sigmask(SIG_SETMASK, &before, NULL);
}

int main(int argc, char **argv);

static void placement(void)
{
    uintptr_t at = (uintptr_t)&main;
#if UINTPTR_MAX == 0xffffffffu
    /* i686 (K175): every place is below 4 GiB, so there is no line to
     * tell a random one by. */
    printf("library: main at %#lx (32 bits: no 4 GiB line to tell a random place by)\n", (unsigned long)at);
    return;
#endif
    if ((uint64_t)at >= ((uint64_t)1 << 32))
        printf("library: this program's code was put at random (main at %#lx)\n", (unsigned long)at);
    else
        printf("library: this program's code is where it was linked (main at %#lx)\n", (unsigned long)at);
}

/* ---- named AF_UNIX sockets (unix-named-1) ---- */

/* A struct sockaddr_un for `path`; its length as the calls want it. */
static socklen_t unix_address(struct sockaddr_un *address, const char *path)
{
    memset(address, 0, sizeof *address);
    address->sun_family = AF_UNIX;
    strncpy(address->sun_path, path, sizeof address->sun_path - 1);
    return (socklen_t)(offsetof(struct sockaddr_un, sun_path) + strlen(path) + 1);
}

/* A listener at `path` in another program (unix-listener): it says "r"
 * on standard output once it listens, takes one connection, sends back
 * what it reads, and ends - its port going with it. */
static int unix_listener_child(const char *path)
{
    struct sockaddr_un address;
    socklen_t length = unix_address(&address, path);
    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    if (listener < 0 || bind(listener, (struct sockaddr *)&address, length) != 0 || listen(listener, 4) != 0)
        return 2;
    if (write(1, "r", 1) != 1)
        return 3;
    int connection = accept(listener, NULL, NULL);
    if (connection < 0)
        return 4;
    char got[32];
    ssize_t n = read(connection, got, sizeof got);
    if (n <= 0 || write(connection, got, (size_t)n) != n)
        return 5;
    return 0;
}

/* A client of `type` connected to `path`, or -1 with errno. */
static int unix_connect(const char *path, int type)
{
    struct sockaddr_un address;
    socklen_t length = unix_address(&address, path);
    int client = socket(AF_UNIX, type, 0);
    if (client < 0)
        return -1;
    if (connect(client, (struct sockaddr *)&address, length) != 0) {
        int saved = errno;
        close(client);
        errno = saved;
        return -1;
    }
    return client;
}

/* What one client may take of a file service's sockets, and what a
 * socket's node may not have (unix-named-2). A client is the channel a
 * bind comes on and those opened from it: a session's /tmp and its view
 * of the disk are its session's, every program of it sharing them; a
 * program given a service's root binds on its own private root (the
 * second review). Its share of the ports - 32, then ENOBUFS with no
 * node left behind, room again once a listener of its own has closed;
 * one name only (link: EPERM, on the disk, where files may have two); a
 * node whose mode changes is still its listener's. */
static void named_sockets_shared(void)
{
    enum { SHARE = 32 };
    int held[SHARE + 1];
    char name[64];
    struct sockaddr_un at;
    struct stat status;
    int bound = 0;
    int refused = 0;
    for (int i = 0; i <= SHARE; i++) {
        snprintf(name, sizeof name, "/tmp/clib-share.%d", i);
        unlink(name);
        socklen_t at_length = unix_address(&at, name);
        held[i] = socket(AF_UNIX, SOCK_STREAM, 0);
        errno = 0;
        if (held[i] >= 0 && bind(held[i], (struct sockaddr *)&at, at_length) == 0)
            bound++;
        else
            refused = errno;
    }
    check(bound == SHARE, "named socket: one client binds its share, 32");
    check(refused == ENOBUFS && lstat(name, &status) == -1 && errno == ENOENT, "named socket: past its share ENOBUFS, and no node made");
    /* A listener of its own closed (its node left): its port let go to
     * make room. */
    close(held[0]);
    socklen_t at_length = unix_address(&at, name);
    check(bind(held[SHARE], (struct sockaddr *)&at, at_length) == 0, "named socket: room again once one of its listeners closed");
    for (int i = 0; i <= SHARE; i++) {
        if (i > 0)
            close(held[i]);
        snprintf(name, sizeof name, "/tmp/clib-share.%d", i);
        unlink(name);
    }

    /* On the disk (this program's directory): one name, and its mode. */
    const char *disk = "clib-named-disk.sock";
    const char *second = "clib-named-disk.link";
    unlink(disk);
    unlink(second);
    struct sockaddr_un on_disk;
    socklen_t on_disk_length = unix_address(&on_disk, disk);
    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    check(listener >= 0 && bind(listener, (struct sockaddr *)&on_disk, on_disk_length) == 0 && listen(listener, 2) == 0,
          "named socket: bound on the disk");
    errno = 0;
    check(link(disk, second) == -1 && errno == EPERM && lstat(second, &status) == -1, "named socket: link of its node: EPERM, no second name");
    check(chmod(disk, 0700) == 0 && lstat(disk, &status) == 0 && S_ISSOCK(status.st_mode) && (status.st_mode & 0777) == 0700,
          "named socket: its node's mode changed");
    int client = unix_connect(disk, SOCK_STREAM);
    int accepted = client >= 0 ? accept(listener, NULL, NULL) : -1;
    char got[8];
    check(client >= 0 && accepted >= 0 && write(client, "disk", 4) == 4 && read(accepted, got, sizeof got) == 4 && memcmp(got, "disk", 4) == 0,
          "named socket: still its listener's after the change, on the disk");
    if (client >= 0)
        close(client);
    if (accepted >= 0)
        close(accepted);
    close(listener);
    unlink(disk);

    /* This program fills its share on the disk; another program given
     * the same channel still binds there (the second review: both were
     * the root's one client, the second refused ENOBUFS) - unless that
     * channel is a session's, which its programs share. */
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    if (named <= 0) {
        check(0, "named socket: this program's own path");
        return;
    }
    self[named] = '\0';
    int own[SHARE];
    int own_bound = 0;
    for (int i = 0; i < SHARE; i++) {
        snprintf(name, sizeof name, "clib-own.%d", i);
        unlink(name);
        socklen_t length = unix_address(&at, name);
        own[i] = socket(AF_UNIX, SOCK_STREAM, 0);
        if (own[i] >= 0 && bind(own[i], (struct sockaddr *)&at, length) == 0)
            own_bound++;
    }
    const char *theirs = "clib-own.child";
    unlink(theirs);
    int ends[2];
    pid_t child = -1;
    int error = -1;
    if (own_bound == SHARE && pipe(ends) == 0) {
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, ends[1], 1);
        char *argv[] = {self, "unix-listener", (char *)theirs, NULL};
        error = posix_spawn(&child, self, &actions, NULL, argv, environ);
        posix_spawn_file_actions_destroy(&actions);
        close(ends[1]);
        char said = 0;
        check(error == 0 && read(ends[0], &said, 1) == 1 && said == 'r', "named socket: this program's share full, another program binds on the same root");
        close(ends[0]);
    } else {
        check(0, "named socket: this program's share on the disk");
    }
    if (error == 0) {
        /* Its listener takes one connection and ends. */
        int to_child = unix_connect(theirs, SOCK_STREAM);
        if (to_child >= 0) {
            (void)write(to_child, "x", 1);
            (void)read(to_child, got, sizeof got);
            close(to_child);
        }
        int child_status = -1;
        check(waitpid(child, &child_status, 0) == child && WIFEXITED(child_status) && WEXITSTATUS(child_status) == 0, "named socket: the other program's listener ends");
    }
    for (int i = 0; i < SHARE; i++) {
        if (own[i] >= 0)
            close(own[i]);
        snprintf(name, sizeof name, "clib-own.%d", i);
        unlink(name);
    }
    unlink(theirs);
}

/* bind, listen, connect and accept on a path: two clients, echo both
 * ways, the names each end says, the node's kind, poll, the refusals
 * Linux makes (EADDRINUSE, ECONNREFUSED - also once its listener's
 * program has ended - ENOENT, EPROTOTYPE, EACCES), unlink and rename of
 * the node, SOCK_SEQPACKET, SO_PEERCRED. */
static void named_sockets(void)
{
    const char *path = "/tmp/clib-named.sock";
    struct sockaddr_un address, other;
    socklen_t length = unix_address(&address, path);
    char got[64];
    unlink(path);

    int listener = socket(AF_UNIX, SOCK_STREAM, 0);
    check(listener >= 0 && bind(listener, (struct sockaddr *)&address, length) == 0, "named socket: bind to a path in /tmp");
    struct stat status;
    check(lstat(path, &status) == 0 && S_ISSOCK(status.st_mode), "named socket: its node says S_IFSOCK");
    socklen_t name_length = sizeof other;
    check(getsockname(listener, (struct sockaddr *)&other, &name_length) == 0 && other.sun_family == AF_UNIX && strcmp(other.sun_path, path) == 0
              && name_length == length,
          "named socket: getsockname says the path");
    int second = socket(AF_UNIX, SOCK_STREAM, 0);
    errno = 0;
    check(bind(second, (struct sockaddr *)&address, length) == -1 && errno == EADDRINUSE, "named socket: the path bound again: EADDRINUSE");
    errno = 0;
    check(bind(listener, (struct sockaddr *)&address, length) == -1 && errno == EINVAL, "named socket: a socket bound twice: EINVAL");
    int accepting = -1;
    socklen_t accepting_length = sizeof accepting;
    check(getsockopt(listener, SOL_SOCKET, SO_ACCEPTCONN, &accepting, &accepting_length) == 0 && accepting == 0
              && accepting_length == sizeof accepting,
          "named socket: SO_ACCEPTCONN 0 before listen");
    check(listen(listener, 8) == 0, "named socket: listen");
    accepting = -1;
    check(getsockopt(listener, SOL_SOCKET, SO_ACCEPTCONN, &accepting, &accepting_length) == 0 && accepting == 1,
          "named socket: SO_ACCEPTCONN 1 once listening");
    struct pollfd wanted = {listener, POLLIN, 0};
    check(poll(&wanted, 1, 0) == 0, "named socket: poll: nobody waiting yet");
    check(fcntl(listener, F_SETFL, O_NONBLOCK) == 0, "named socket: the listener non-blocking");
    errno = 0;
    check(accept(listener, NULL, NULL) == -1 && errno == EAGAIN, "named socket: accept with nobody waiting: EAGAIN");

    int one = unix_connect(path, SOCK_STREAM);
    check(one >= 0, "named socket: a client connects");
    wanted.revents = 0;
    check(poll(&wanted, 1, 1000) == 1 && (wanted.revents & POLLIN), "named socket: poll: a connection waits");
    int two = unix_connect(path, SOCK_STREAM);
    check(two >= 0, "named socket: a second client connects");
    struct sockaddr_un from;
    socklen_t from_length = sizeof from;
    memset(&from, 0xff, sizeof from);
    int first = accept(listener, (struct sockaddr *)&from, &from_length);
    check(first >= 0 && from_length == sizeof(sa_family_t) && from.sun_family == AF_UNIX, "named socket: accepted, from an unnamed client");
    int next = accept(listener, NULL, NULL);
    check(next >= 0, "named socket: the second accepted");
    check(write(one, "hello", 5) == 5 && read(first, got, sizeof got) == 5 && memcmp(got, "hello", 5) == 0,
          "named socket: the first client's bytes reach the first connection");
    check(write(two, "other", 5) == 5 && read(next, got, sizeof got) == 5 && memcmp(got, "other", 5) == 0,
          "named socket: the second's the second, kept apart");
    check(write(first, "back", 4) == 4 && read(one, got, sizeof got) == 4 && memcmp(got, "back", 4) == 0, "named socket: and back to the first");
    name_length = sizeof other;
    check(getpeername(one, (struct sockaddr *)&other, &name_length) == 0 && strcmp(other.sun_path, path) == 0, "named socket: getpeername of a client: the path");
    name_length = sizeof other;
    check(getsockname(one, (struct sockaddr *)&other, &name_length) == 0 && name_length == sizeof(sa_family_t), "named socket: getsockname of a client: unnamed");
    name_length = sizeof other;
    check(getsockname(first, (struct sockaddr *)&other, &name_length) == 0 && strcmp(other.sun_path, path) == 0,
          "named socket: getsockname of an accepted one: its listener's path");
    struct ucred credentials = {0, 1, 1};
    socklen_t credentials_length = sizeof credentials;
    check(getsockopt(first, SOL_SOCKET, SO_PEERCRED, &credentials, &credentials_length) == 0 && credentials.pid == getpid()
              && credentials.uid == 65534 && credentials.gid == 65534,
          "named socket: SO_PEERCRED: the peer's pid, and nobody's uid and gid (never root's: no authority)");
    int type = 0;
    socklen_t type_length = sizeof type;
    check(getsockopt(first, SOL_SOCKET, SO_TYPE, &type, &type_length) == 0 && type == SOCK_STREAM, "named socket: SO_TYPE SOCK_STREAM");
    accepting = -1;
    check(getsockopt(first, SOL_SOCKET, SO_ACCEPTCONN, &accepting, &accepting_length) == 0 && accepting == 0,
          "named socket: SO_ACCEPTCONN 0 on an accepted one");
    accepting = -1;
    check(getsockopt(one, SOL_SOCKET, SO_ACCEPTCONN, &accepting, &accepting_length) == 0 && accepting == 0,
          "named socket: SO_ACCEPTCONN 0 on a client");
    /* More than a message's worth one way: a stream. */
    static char bulk[40000];
    for (size_t i = 0; i < sizeof bulk; i++)
        bulk[i] = (char)(i * 13);
    check(write(two, bulk, sizeof bulk) == (ssize_t)sizeof bulk, "named socket: 40000 bytes written");
    static char bulk_got[40000];
    size_t have = 0;
    ssize_t n;
    while (have < sizeof bulk_got && (n = read(next, bulk_got + have, sizeof bulk_got - have)) > 0)
        have += (size_t)n;
    check(have == sizeof bulk && memcmp(bulk, bulk_got, sizeof bulk) == 0, "named socket: and read, in order");
    close(two);
    check(read(next, got, sizeof got) == 0, "named socket: a client closed: the end");
    close(next);

    /* The refusals. */
    int file = open("/tmp/clib-named.file", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    close(file);
    errno = 0;
    check(unix_connect("/tmp/clib-named.file", SOCK_STREAM) == -1 && errno == ECONNREFUSED, "named socket: connect to a file: ECONNREFUSED");
    unlink("/tmp/clib-named.file");
    errno = 0;
    check(unix_connect("/tmp/clib-named.none", SOCK_STREAM) == -1 && errno == ENOENT, "named socket: connect to nothing: ENOENT");
    errno = 0;
    check(unix_connect(path, SOCK_SEQPACKET) == -1 && errno == EPROTOTYPE, "named socket: SOCK_SEQPACKET to a stream listener: EPROTOTYPE");
    check(open(path, O_RDONLY) == -1, "named socket: its node is not opened as a file");
    struct sockaddr_un system;
    socklen_t system_length = unix_address(&system, "/system/clib-named.sock");
    errno = 0;
    check(bind(second, (struct sockaddr *)&system, system_length) == -1 && errno == EACCES, "named socket: bind where the program may not write: EACCES");
    struct sockaddr_un abstract;
    memset(&abstract, 0, sizeof abstract);
    abstract.sun_family = AF_UNIX;
    memcpy(abstract.sun_path, "\0abstract", 9);
    errno = 0;
    check(bind(second, (struct sockaddr *)&abstract, offsetof(struct sockaddr_un, sun_path) + 9) == -1 && errno == EOPNOTSUPP,
          "named socket: an abstract name: EOPNOTSUPP here");
    errno = 0;
    check(listen(second, 1) == -1 && errno == EINVAL, "named socket: listen unbound: EINVAL here (no autobind)");
    close(second);
    int datagram = socket(AF_UNIX, SOCK_DGRAM, 0);
    errno = 0;
    check(bind(datagram, (struct sockaddr *)&address, length) == -1 && errno == EOPNOTSUPP, "named socket: SOCK_DGRAM names: EOPNOTSUPP here");
    close(datagram);

    /* A rename: the listener's port follows its node. */
    const char *moved = "/tmp/clib-named.moved";
    unlink(moved);
    check(rename(path, moved) == 0, "named socket: its node renamed");
    errno = 0;
    check(unix_connect(path, SOCK_STREAM) == -1 && errno == ENOENT, "named socket: the old name: ENOENT");
    int three = unix_connect(moved, SOCK_STREAM);
    int third = accept(listener, NULL, NULL);
    check(three >= 0 && third >= 0, "named socket: the new name reaches the listener");
    close(three);
    close(third);
    /* unlink: the name gone; the listener keeps what it has. */
    check(unlink(moved) == 0 && lstat(moved, &status) == -1 && errno == ENOENT, "named socket: unlink takes the node away");
    errno = 0;
    check(unix_connect(moved, SOCK_STREAM) == -1 && errno == ENOENT, "named socket: connect after unlink: ENOENT");
    errno = 0;
    check(accept(listener, NULL, NULL) == -1 && errno == EAGAIN, "named socket: its listener takes no more");
    check(write(one, "still", 5) == 5 && read(first, got, sizeof got) == 5 && memcmp(got, "still", 5) == 0,
          "named socket: a connection outlives its listener's name");
    close(one);
    close(first);
    close(listener);

    /* A listener closed while its node stays: ECONNREFUSED; the node
     * stays until unlinked, and binding it is EADDRINUSE, as Linux. */
    listener = socket(AF_UNIX, SOCK_STREAM, 0);
    check(listener >= 0 && bind(listener, (struct sockaddr *)&address, length) == 0 && listen(listener, 1) == 0, "named socket: a listener again");
    close(listener);
    errno = 0;
    check(unix_connect(path, SOCK_STREAM) == -1 && errno == ECONNREFUSED, "named socket: its listener closed: ECONNREFUSED");
    listener = socket(AF_UNIX, SOCK_STREAM, 0);
    errno = 0;
    check(bind(listener, (struct sockaddr *)&address, length) == -1 && errno == EADDRINUSE, "named socket: the stale node bound: EADDRINUSE");
    check(unlink(path) == 0 && bind(listener, (struct sockaddr *)&address, length) == 0, "named socket: unlinked, then bound");
    close(listener);
    unlink(path);

    /* SOCK_SEQPACKET by name: records. */
    int records = socket(AF_UNIX, SOCK_SEQPACKET, 0);
    check(records >= 0 && bind(records, (struct sockaddr *)&address, length) == 0 && listen(records, 1) == 0, "named socket: a SOCK_SEQPACKET listener");
    errno = 0;
    check(unix_connect(path, SOCK_STREAM) == -1 && errno == EPROTOTYPE, "named socket: SOCK_STREAM to it: EPROTOTYPE");
    int record_client = unix_connect(path, SOCK_SEQPACKET);
    int record_server = accept(records, NULL, NULL);
    check(record_client >= 0 && record_server >= 0, "named socket: SOCK_SEQPACKET connected and accepted");
    check(write(record_client, "ab", 2) == 2 && write(record_client, "cde", 3) == 3 && read(record_server, got, sizeof got) == 2
              && read(record_server, got, sizeof got) == 3 && memcmp(got, "cde", 3) == 0,
          "named socket: SOCK_SEQPACKET keeps its records");
    close(record_client);
    close(record_server);
    close(records);
    unlink(path);

    /* A listener in another program, which ends: ECONNREFUSED after. */
    char self[PATH_MAX];
    ssize_t named = readlink("/proc/self/exe", self, sizeof self - 1);
    int ends[2];
    check(named > 0 && pipe(ends) == 0, "named socket: a pipe for the listener's program");
    if (named <= 0)
        return;
    self[named] = '\0';
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_adddup2(&actions, ends[1], 1);
    char *argv[] = {self, "unix-listener", (char *)path, NULL};
    pid_t child = -1;
    int error = posix_spawn(&child, self, &actions, NULL, argv, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(ends[1]);
    check(error == 0 && read(ends[0], got, 1) == 1 && got[0] == 'r', "named socket: a listener in another program");
    close(ends[0]);
    int client = unix_connect(path, SOCK_STREAM);
    check(client >= 0 && write(client, "echo", 4) == 4 && read(client, got, sizeof got) == 4 && memcmp(got, "echo", 4) == 0,
          "named socket: its echo, across programs");
    if (client >= 0)
        close(client);
    int child_status = -1;
    check(child > 0 && waitpid(child, &child_status, 0) == child && WIFEXITED(child_status) && WEXITSTATUS(child_status) == 0,
          "named socket: the listener's program ends");
    errno = 0;
    check(unix_connect(path, SOCK_STREAM) == -1 && errno == ECONNREFUSED, "named socket: its program ended: ECONNREFUSED");
    unlink(path);
    named_sockets_shared();
}

int main(int argc, char **argv)
{
    if (argc > 2 && strcmp(argv[1], "job-child") == 0)
        return job_child(argv[2]);
    if (argc > 2 && strcmp(argv[1], "shm-child") == 0)
        return shm_child(argv[2]);
    if (argc > 2 && strcmp(argv[1], "share-child") == 0)
        return share_child(argv[2]);
    if (argc > 2 && strcmp(argv[1], "share-close") == 0)
        return share_close(argv[2]);
    if (argc > 1 && strcmp(argv[1], "share-fds") == 0)
        return share_fds();
    if (argc > 2 && strcmp(argv[1], "park-writer") == 0)
        return park_writer_child(argv[2]);
    if (argc > 1 && strcmp(argv[1], "share-fds-077") == 0)
        return umask(0) == 077 ? share_fds() : 254;
    if (argc > 1 && strcmp(argv[1], "exec-share-fds") == 0) {
        argv[1] = "share-fds";
        execv(argv[0], argv);
        return 255;
    }
    if (argc > 2 && strcmp(argv[1], "share-append") == 0)
        return write(1, argv[2], strlen(argv[2])) == (ssize_t)strlen(argv[2]) ? 0 : 2;
    if (argc > 2 && strcmp(argv[1], "sem-child") == 0)
        return sem_child(argv[2]);
    if (argc > 2 && strcmp(argv[1], "unix-listener") == 0)
        return unix_listener_child(argv[2]);
    if (argc > 3 && strcmp(argv[1], "rights-child") == 0)
        return rights_child(argv + 2);
    if (argc > 8 && strcmp(argv[1], "pass-child") == 0)
        return pass_child(argv + 2);
    if (argc > 8 && strcmp(argv[1], "pass-exec") == 0) {
        argv[1] = "pass-child";
        execv(argv[0], argv);
        return 30;
    }
    if (argc > 2 && strcmp(argv[1], "random-unfilled") == 0)
        return random_unfilled(argv[2]);
    if (argc > 1 && strcmp(argv[1], "held-boxed") == 0)
        return held_boxed();
    /* tools/clib-part-test.sh with CLIB_FAT=1: clib started under a name
     * whose manifest asks "mnt" (and "init"), so that `held` runs with a
     * starter holding mnt - a box must still hold none. */
    if (argc > 1 && strcmp(argv[1], "held-probe") == 0) {
        held();
        if (failures == 0)
            printf("held-probe: %d checks, all passed\n", checks);
        else
            printf("held-probe: %d of %d checks failed\n", failures, checks);
        return failures != 0;
    }
    if (argc > 1 && strcmp(argv[1], "stdio-child") == 0)
        return stdio_child();
    if (argc > 1 && strcmp(argv[1], "exit") == 0)
        return 0; /* child_signals' children */
    if (argc > 1 && strcmp(argv[1], "smash") == 0) {
        smash(48);
        printf("clib: wrote past an array on the stack, and nobody saw\n");
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "shared-reader") == 0)
        return shared_reader_child();
    if (argc > 2 && strcmp(argv[1], "record-writer") == 0)
        return record_writer_child(argv[2]);
    if (argc > 1 && strcmp(argv[1], "records") == 0) {
        big_records();
        printf("clib records: %d checks, %d failed\n", checks, failures);
        return failures != 0;
    }
    if (argc > 1 && strcmp(argv[1], "readers") == 0) {
        shared_readers();
        printf("clib readers: %d checks, %d failed\n", checks, failures);
        return failures != 0;
    }
    if (argc > 2 && strcmp(argv[1], "lock-child") == 0) {
        if (argc > 4) {
            probe_start = atol(argv[3]);
            probe_length = atol(argv[4]);
        }
        return lock_child(argv[2]);
    }
    /* socketpair's checks alone (k264-4): what a quick boot of a changed
     * library asks (its journal's mutants). */
    if (argc > 1 && strcmp(argv[1], "pairs") == 0) {
        socket_pairs();
        named_sockets();
        printf("clib pairs: %d checks, %d failed\n", checks, failures);
        return failures != 0;
    }
    /* webkit-1: the shared memory checks alone (tools/clib-part-test.sh). */
    if (argc > 1 && strcmp(argv[1], "shm") == 0) {
        shared_memory();
        unnamed_shared_memory();
        if (failures == 0)
            printf("shm: %d checks, all passed\n", checks);
        else
            printf("shm: %d of %d checks failed\n", failures, checks);
        return failures != 0;
    }
    /* webkit-1: descriptors that travel, alone (tools/clib-part-test.sh). */
    if (argc > 1 && strcmp(argv[1], "pass") == 0) {
        passing_spawn();
        many_handed();
        passing_rights();
        passing_rights_spawn();
        if (failures == 0)
            printf("pass: %d checks, all passed\n", checks);
        else
            printf("pass: %d of %d checks failed\n", failures, checks);
        return failures != 0;
    }
    /* webkit-1: what the library ports need of the C library, alone
     * (tools/clib-part-test.sh); and random-failsafe-1's random bytes
     * that could not be had, box-allowlist-1's boxes. */
    if (argc > 1 && strcmp(argv[1], "ports") == 0) {
        message_catalogs();
        glib_gaps();
        intmax_arithmetic();
        futexes_and_thread_peak();
        named_sockets();
        random_failures();
        held();
        file_times();
        if (failures == 0)
            printf("ports: %d checks, all passed\n", checks);
        else
            printf("ports: %d of %d checks failed\n", failures, checks);
        return failures != 0;
    }
    /* eintr-1: the EINTR checks alone (tools/eintr-test.sh). */
    if (argc > 1 && strcmp(argv[1], "eintr") == 0) {
        interrupted_calls();
        if (failures == 0)
            printf("eintr: %d checks, all passed\n", checks);
        else
            printf("eintr: %d of %d checks failed\n", failures, checks);
        return failures != 0;
    }
    if (argc > 1 && strcmp(argv[1], "assert") == 0) {
        int number = 1;
        assert(number == 2);
        return 0; /* never: the assert ends the program */
    }
    jumps();
    numbers();
    clocks_and_dates();
    message_catalogs();
    glib_gaps();
    intmax_arithmetic();
    futexes_and_thread_peak();
    random_failures();
    held();
    file_times();
    cpu_time();
    scheduling();
    timers();
    files();
    shared_reads();
    meta_answers();
    parked_files();
    attributes();
    unlinking_links();
    queries();
    for_cxx();
    for_llvm();
    text();
    more_headers();
    complex_numbers();
    words();
    zones();
    for_rust_std();
    job_control();
    broken_pipes();
    broken_pipe_ends();
    child_stop_signals();
    signal_infos();
    signal_queues();
    signal_queues_again();
    signal_queues_third();
    signal_queues_fourth();
    foreign_mallocs();
    child_infos();
    big_reads();
    for_python();
    spawn_standard_files();
    for_cmake();
    socket_pairs();
    named_sockets();
    for_cargo();
    locks();
    thread_masks();
    pipes_nonblocking();
    pipe_capacity();
    sigwait_checks();
    named_semaphores();
    named_semaphores_between();
    child_signals();
    many_handed();
    masked_wait_race();
    interrupted_calls();
    shared_readers();
    big_records();
    shared_memory();
    unnamed_shared_memory();
    passing_spawn();
    passing_rights();
    passing_rights_spawn();
    shared_mappings();
    for_lldb();
    vector_registers();
    if (failures == 0)
        printf("library: %d checks, all passed\n", checks);
    else
        printf("library: %d of %d checks failed\n", failures, checks);
    if (skipped > 0)
        printf("library: and %d skipped, said above: %d in all\n", skipped, checks + skipped);
    placement();
    return failures != 0;
}
