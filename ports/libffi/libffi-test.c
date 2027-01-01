/* libffi-test.c - libffi's boot test on TheTaaJ (webkit-1; ports/libffi).
 *
 * 1. ffi_call with known answers, as GObject's generic marshaller uses
 *    it (g_cclosure_marshal_generic: a cif made from GValue types, then
 *    ffi_call): every scalar type as argument and result, up to 24
 *    arguments mixing integers and floating point (past the registers,
 *    onto the stack), structures by value in and out (in registers and
 *    in memory), variadic calls, ffi_get_struct_offsets.
 * 2. What libffi refuses: a bad ABI, a structure with no members, the
 *    offsets of a type that is not a structure.
 * 3. Threads: four threads calling through one cif and their own at once.
 * 4. Closures in a program not given jit (as no test program is): the
 *    trampolines' code cannot be made, so ffi_closure_alloc gives NULL,
 *    every time, and leaves the caller's code pointer alone; mmap with
 *    PROT_EXEC is refused as well (EACCES). ffi_call goes on working.
 * 5. Upstream's own ffi_call tests (testsuite/libffi.call, the 100
 *    without closures), each run as `ffi-calls N` and required to exit
 *    with 0. 99 abort on a wrong answer (CHECK); longjmp.c checks only
 *    that control comes back. What some of them only print (for
 *    DejaGnu's dg-output to compare) is not compared here. */
#define PORT_TEST "libffi-test"
#include "port-test.h"

#include <errno.h>
#include <ffi.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* ---- callees ---- */

static int8_t f_s8(int8_t a, int8_t b) { return (int8_t)(a - b); }
static uint8_t f_u8(uint8_t a, uint8_t b) { return (uint8_t)(a + b); }
static int16_t f_s16(int16_t a, int16_t b) { return (int16_t)(a * b); }
static uint16_t f_u16(uint16_t a) { return (uint16_t)~a; }
static int32_t f_s32(int32_t a, int32_t b) { return a / b; }
static uint32_t f_u32(uint32_t a) { return a >> 3; }
static int64_t f_s64(int64_t a, int64_t b) { return a * b; }
static uint64_t f_u64(uint64_t a, uint64_t b) { return a ^ b; }
static float f_float(float a, float b) { return a * b + 0.5f; }
static double f_double(double a, int b, double c) { return a * b - c; }
static long double f_ldouble(long double a, long double b) { return a / b; }
static void *f_pointer(void *p, intptr_t off) { return (char *)p + off; }
static int void_calls;
static void f_void(void) { void_calls++; }

/* Twelve integers and twelve doubles, interleaved: past the six (x86-64)
 * or eight (AArch64) integer registers and the eight floating-point
 * registers, onto the stack. */
static double f_many(int a1, double d1, int a2, double d2, int a3, double d3, int a4, double d4, int a5, double d5,
                     int a6, double d6, int a7, double d7, int a8, double d8, int a9, double d9, int a10, double d10,
                     int a11, double d11, int a12, double d12) {
    return a1 + 2 * d1 + 3 * a2 + 4 * d2 + 5 * a3 + 6 * d3 + 7 * a4 + 8 * d4 + 9 * a5 + 10 * d5 + 11 * a6 + 12 * d6 +
           13 * a7 + 14 * d7 + 15 * a8 + 16 * d8 + 17 * a9 + 18 * d9 + 19 * a10 + 20 * d10 + 21 * a11 + 22 * d11 +
           23 * a12 + 24 * d12;
}

struct small {
    char c;
    short s;
};
struct pair {
    double x, y;
};
struct three {
    float a, b, c;
};
struct mixed {
    int i;
    float f;
};
struct big {
    int64_t a, b, c, d;
    double e;
};

static struct small f_small(struct small v) {
    v.c = (char)(v.c + 1);
    v.s = (short)(v.s * 2);
    return v;
}
static struct pair f_pair(struct pair a, struct pair b) {
    struct pair r = {a.x + b.x, a.y * b.y};
    return r;
}
static struct three f_three(struct three v) {
    struct three r = {v.c, v.b, v.a};
    return r;
}
static struct mixed f_mixed(struct mixed v, int k) {
    struct mixed r = {v.i * k, v.f * (float)k};
    return r;
}
static struct big f_big(struct big v, int64_t k) {
    struct big r = {v.a + k, v.b + k, v.c + k, v.d + k, v.e * (double)k};
    return r;
}

static int f_variadic(char *out, size_t size, const char *format, ...) {
    va_list list;
    va_start(list, format);
    int n = vsnprintf(out, size, format, list);
    va_end(list);
    return n;
}

/* ---- 1. known answers ---- */

static int call(void (*fn)(void), ffi_type *result, unsigned n, ffi_type **types, void *answer, void **values) {
    ffi_cif cif;
    if (ffi_prep_cif(&cif, FFI_DEFAULT_ABI, n, result, types) != FFI_OK)
        return 0;
    ffi_call(&cif, fn, answer, values);
    return 1;
}

static void scalars(void) {
    ffi_arg r;
    int8_t s8a = -100, s8b = 27;
    ffi_type *t2[] = {&ffi_type_sint8, &ffi_type_sint8};
    void *v2[] = {&s8a, &s8b};
    /* Results narrower than a register come back widened in an ffi_arg. */
    check(call((void (*)(void))f_s8, &ffi_type_sint8, 2, t2, &r, v2) && (int8_t)r == (int8_t)(-127));
    uint8_t u8a = 200, u8b = 100;
    t2[0] = t2[1] = &ffi_type_uint8;
    v2[0] = &u8a;
    v2[1] = &u8b;
    check(call((void (*)(void))f_u8, &ffi_type_uint8, 2, t2, &r, v2) && (uint8_t)r == 44);
    int16_t s16a = -300, s16b = 100;
    t2[0] = t2[1] = &ffi_type_sint16;
    v2[0] = &s16a;
    v2[1] = &s16b;
    check(call((void (*)(void))f_s16, &ffi_type_sint16, 2, t2, &r, v2) && (int16_t)r == (int16_t)-30000);
    uint16_t u16 = 0x1234;
    ffi_type *t1[] = {&ffi_type_uint16};
    void *v1[] = {&u16};
    check(call((void (*)(void))f_u16, &ffi_type_uint16, 1, t1, &r, v1) && (uint16_t)r == 0xedcb);
    int32_t s32a = -7000001, s32b = 7;
    t2[0] = t2[1] = &ffi_type_sint32;
    v2[0] = &s32a;
    v2[1] = &s32b;
    check(call((void (*)(void))f_s32, &ffi_type_sint32, 2, t2, &r, v2) && (int32_t)r == -1000000);
    uint32_t u32 = 0xfffffff8u;
    t1[0] = &ffi_type_uint32;
    v1[0] = &u32;
    check(call((void (*)(void))f_u32, &ffi_type_uint32, 1, t1, &r, v1) && (uint32_t)r == 0x1fffffffu);
    int64_t s64a = -123456789LL, s64b = 1000003LL, s64r = 0;
    t2[0] = t2[1] = &ffi_type_sint64;
    v2[0] = &s64a;
    v2[1] = &s64b;
    check(call((void (*)(void))f_s64, &ffi_type_sint64, 2, t2, &s64r, v2) && s64r == -123456789LL * 1000003LL);
    uint64_t u64a = 0xf0f0f0f0f0f0f0f0ull, u64b = 0x0123456789abcdefull, u64r = 0;
    t2[0] = t2[1] = &ffi_type_uint64;
    v2[0] = &u64a;
    v2[1] = &u64b;
    check(call((void (*)(void))f_u64, &ffi_type_uint64, 2, t2, &u64r, v2) && u64r == (u64a ^ u64b));
    float fa = 1.5f, fb = -4.0f, fr = 0;
    t2[0] = t2[1] = &ffi_type_float;
    v2[0] = &fa;
    v2[1] = &fb;
    check(call((void (*)(void))f_float, &ffi_type_float, 2, t2, &fr, v2) && fr == -5.5f);
    double da = 2.25, dc = 0.125, dr = 0;
    int di = 3;
    ffi_type *t3[] = {&ffi_type_double, &ffi_type_sint, &ffi_type_double};
    void *v3[] = {&da, &di, &dc};
    check(call((void (*)(void))f_double, &ffi_type_double, 3, t3, &dr, v3) && dr == 6.625);
    long double la = 1.0L, lb = 3.0L, lr = 0;
    t2[0] = t2[1] = &ffi_type_longdouble;
    v2[0] = &la;
    v2[1] = &lb;
    check(call((void (*)(void))f_ldouble, &ffi_type_longdouble, 2, t2, &lr, v2) && lr == 1.0L / 3.0L);
    char buffer[16];
    void *p = buffer, *pr = NULL;
    intptr_t off = 5;
    t2[0] = &ffi_type_pointer;
    t2[1] = &ffi_type_sint64;
    v2[0] = &p;
    v2[1] = &off;
    check(call((void (*)(void))f_pointer, &ffi_type_pointer, 2, t2, &pr, v2) && pr == buffer + 5);
    check(call((void (*)(void))f_void, &ffi_type_void, 0, NULL, NULL, NULL) && void_calls == 1);

    ffi_type *tm[24];
    void *vm[24];
    int ints[12];
    double doubles[12];
    double expected = 0;
    for (int i = 0; i < 12; i++) {
        ints[i] = i * 7 - 30;
        doubles[i] = i * 0.5 - 2.25;
        tm[2 * i] = &ffi_type_sint;
        tm[2 * i + 1] = &ffi_type_double;
        vm[2 * i] = &ints[i];
        vm[2 * i + 1] = &doubles[i];
        expected += (2 * i + 1) * ints[i] + (2 * i + 2) * doubles[i];
    }
    dr = 0;
    check(call((void (*)(void))f_many, &ffi_type_double, 24, tm, &dr, vm) && dr == expected);
}

static void structures(void) {
    ffi_type small_type = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *small_members[] = {&ffi_type_schar, &ffi_type_sshort, NULL};
    small_type.elements = small_members;
    ffi_type pair_type = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *pair_members[] = {&ffi_type_double, &ffi_type_double, NULL};
    pair_type.elements = pair_members;
    ffi_type three_type = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *three_members[] = {&ffi_type_float, &ffi_type_float, &ffi_type_float, NULL};
    three_type.elements = three_members;
    ffi_type mixed_type = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *mixed_members[] = {&ffi_type_sint, &ffi_type_float, NULL};
    mixed_type.elements = mixed_members;
    ffi_type big_type = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *big_members[] = {&ffi_type_sint64, &ffi_type_sint64, &ffi_type_sint64, &ffi_type_sint64,
                               &ffi_type_double, NULL};
    big_type.elements = big_members;

    struct small s = {'a', 300}, sr = {0, 0};
    ffi_type *t1[] = {&small_type};
    void *v1[] = {&s};
    check(call((void (*)(void))f_small, &small_type, 1, t1, &sr, v1) && sr.c == 'b' && sr.s == 600);
    check(small_type.size == sizeof(struct small) && small_type.alignment == _Alignof(struct small));
    struct pair a = {1.5, 2.0}, b = {-0.5, 4.0}, pr = {0, 0};
    ffi_type *t2[] = {&pair_type, &pair_type};
    void *v2[] = {&a, &b};
    check(call((void (*)(void))f_pair, &pair_type, 2, t2, &pr, v2) && pr.x == 1.0 && pr.y == 8.0);
    struct three th = {1, 2, 3}, thr = {0, 0, 0};
    t1[0] = &three_type;
    v1[0] = &th;
    check(call((void (*)(void))f_three, &three_type, 1, t1, &thr, v1) && thr.a == 3 && thr.b == 2 && thr.c == 1);
    struct mixed m = {-6, 2.5f}, mr = {0, 0};
    int k = 3;
    ffi_type *tk[] = {&mixed_type, &ffi_type_sint};
    void *vk[] = {&m, &k};
    check(call((void (*)(void))f_mixed, &mixed_type, 2, tk, &mr, vk) && mr.i == -18 && mr.f == 7.5f);
    struct big g = {1, 2, 3, 4, 0.25}, gr = {0, 0, 0, 0, 0};
    int64_t gk = 1000;
    ffi_type *tg[] = {&big_type, &ffi_type_sint64};
    void *vg[] = {&g, &gk};
    check(call((void (*)(void))f_big, &big_type, 2, tg, &gr, vg) && gr.a == 1001 && gr.d == 1004 && gr.e == 250.0);
    check(big_type.size == sizeof(struct big));
    size_t offsets[5];
    check(ffi_get_struct_offsets(FFI_DEFAULT_ABI, &big_type, offsets) == FFI_OK && offsets[0] == 0 && offsets[1] == 8 &&
          offsets[4] == 32);
    check(ffi_get_struct_offsets(FFI_DEFAULT_ABI, &mixed_type, offsets) == FFI_OK && offsets[1] == 4);
}

static void variadic(void) {
    ffi_cif cif;
    ffi_type *types[] = {&ffi_type_pointer, &ffi_type_uint64, &ffi_type_pointer, &ffi_type_sint, &ffi_type_double,
                         &ffi_type_pointer};
    char out[64];
    char *outp = out;
    uint64_t size = sizeof out;
    const char *format = "%d|%.3f|%s";
    int i = -42;
    double d = 3.25;
    const char *s = "ok";
    void *values[] = {&outp, &size, &format, &i, &d, &s};
    ffi_arg r = 0;
    check(ffi_prep_cif_var(&cif, FFI_DEFAULT_ABI, 3, 6, &ffi_type_sint, types) == FFI_OK);
    ffi_call(&cif, (void (*)(void))f_variadic, &r, values);
    check((int)r == 12 && strcmp(out, "-42|3.250|ok") == 0);
    /* Floats and small integers are promoted for the variadic part:
     * libffi refuses them there. */
    ffi_type *bad[] = {&ffi_type_pointer, &ffi_type_uint64, &ffi_type_pointer, &ffi_type_float};
    check(ffi_prep_cif_var(&cif, FFI_DEFAULT_ABI, 3, 4, &ffi_type_sint, bad) == FFI_BAD_ARGTYPE);
}

/* ---- 2. refusals ---- */

static void refusals(void) {
    ffi_cif cif;
    ffi_type *one[] = {&ffi_type_sint};
    check(ffi_prep_cif(&cif, FFI_FIRST_ABI, 1, &ffi_type_sint, one) == FFI_BAD_ABI);
    check(ffi_prep_cif(&cif, FFI_LAST_ABI, 1, &ffi_type_sint, one) == FFI_BAD_ABI);
    ffi_type empty = {0, 0, FFI_TYPE_STRUCT, NULL};
    ffi_type *none[] = {NULL};
    empty.elements = none;
    ffi_type *with_empty[] = {&empty};
    check(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 1, &ffi_type_sint, with_empty) == FFI_BAD_TYPEDEF);
    check(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 0, &empty, NULL) == FFI_BAD_TYPEDEF);
    size_t offsets[2];
    check(ffi_get_struct_offsets(FFI_DEFAULT_ABI, &ffi_type_sint, offsets) == FFI_BAD_TYPEDEF);
}

/* ---- 3. threads ---- */

static ffi_cif shared_cif;
static ffi_type *shared_types[] = {&ffi_type_sint64, &ffi_type_sint64};

static void *caller(void *arg) {
    long id = (long)arg, good = 0;
    ffi_cif own;
    ffi_type *own_types[] = {&ffi_type_double, &ffi_type_sint, &ffi_type_double};
    if (ffi_prep_cif(&own, FFI_DEFAULT_ABI, 3, &ffi_type_double, own_types) != FFI_OK)
        return (void *)0;
    for (int i = 0; i < 5000; i++) {
        int64_t a = id * 100000 + i, b = 3, r = 0;
        void *v[] = {&a, &b};
        ffi_call(&shared_cif, (void (*)(void))f_s64, &r, v);
        double x = i, c = id, dr = 0;
        int n = 2;
        void *w[] = {&x, &n, &c};
        ffi_call(&own, (void (*)(void))f_double, &dr, w);
        if (r == a * 3 && dr == 2.0 * i - (double)id)
            good++;
    }
    return (void *)good;
}

static void threads(void) {
    check(ffi_prep_cif(&shared_cif, FFI_DEFAULT_ABI, 2, &ffi_type_sint64, shared_types) == FFI_OK);
    pthread_t t[4];
    int started = 0;
    for (long i = 0; i < 4; i++)
        started += pthread_create(&t[started], NULL, caller, (void *)i) == 0;
    check(started == 4);
    for (int i = 0; i < started; i++) {
        void *good = NULL;
        check(pthread_join(t[i], &good) == 0 && (long)good == 5000);
    }
}

/* ---- 4. closures without jit ---- */

static void closures(void) {
    for (int i = 0; i < 3; i++) {
        void *code = (void *)&code;
        ffi_closure *closure = ffi_closure_alloc(sizeof(ffi_closure), &code);
        check(closure == NULL);
        check(code == (void *)&code);
    }
    check(ffi_closure_alloc(sizeof(ffi_closure), NULL) == NULL);
    /* The rule the refusal comes from: no code made at run time here. */
    errno = 0;
    void *page = mmap(NULL, 4096, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(page == MAP_FAILED && errno == EACCES);
    page = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(page != MAP_FAILED);
    if (page != MAP_FAILED) {
        errno = 0;
        check(mprotect(page, 4096, PROT_READ | PROT_EXEC) == -1 && errno == EACCES);
        munmap(page, 4096);
    }
    /* Freeing nothing is nothing. */
    ffi_closure_free(NULL);
    /* ffi_call is unaffected. */
    ffi_arg r = 0;
    int32_t a = 50, b = 5;
    ffi_type *t[] = {&ffi_type_sint32, &ffi_type_sint32};
    void *v[] = {&a, &b};
    check(call((void (*)(void))f_s32, &ffi_type_sint32, 2, t, &r, v) && (int32_t)r == 10);
}

/* ---- 5. upstream's tests ---- */

static int run(const char *argument) {
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "ffi-calls.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    char *args[] = {"ffi-calls", (char *)argument, NULL};
    pid_t child;
    int started = posix_spawn(&child, "./ffi-calls", &actions, NULL, args, environ) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

static void upstream(void) {
    check(run("n") == 0);
    FILE *f = fopen("ffi-calls.out", "r");
    int count = 0;
    check(f && fscanf(f, "%d", &count) == 1 && count == 100);
    if (f)
        fclose(f);
    for (int i = 1; i <= 100; i++) {
        char number[8];
        snprintf(number, sizeof number, "%d", i);
        int code = run(number);
        if (!check(code == 0)) {
            char line[128] = "";
            f = fopen("ffi-calls.out", "r");
            if (f) {
                if (!fgets(line, sizeof line, f))
                    line[0] = 0;
                fclose(f);
            }
            printf("libffi-test: upstream test %d gave %d: %s\n", i, code, line);
        }
    }
    /* A number out of range is refused, so the loop above ran tests. */
    check(run("101") == 2 && run("0") == 2);
    unlink("ffi-calls.out");
}

int main(void) {
    port_start();
    scalars();
    structures();
    variadic();
    refusals();
    threads();
    closures();
    upstream();
    return port_done();
}
