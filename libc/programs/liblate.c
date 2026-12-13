/* liblate - a library dlopentest loads later (shlib-8, K216 step 5):
 * the program was not linked with it. imaged links it against the
 * running program's images - the program's own symbols and libc.so's,
 * in image 0 - and the kernel maps it.
 *
 * needs: latedep
 *
 * Its references, each kind of relocation a late image has:
 *   - into the program (dlopentest_value): "the base of image 0, plus"
 *   - into libc.so (strcmp; and memcpy and strlen, which libc.so
 *     exports since shlib-11 - shlib-8's journal, Bugs): the same,
 *     image 0 holds libc.so
 *   - into liblatedep.so, loaded with it: RELATIVE
 *   - its own (late_self): RELATIVE */

extern int dlopentest_value;
extern int dep_constructed;
extern int dep_add(int);
extern int strcmp(const char *, const char *);
extern void *memcpy(void *, const void *, unsigned long);
extern unsigned long strlen(const char *);
extern void *dlsym(void *, const char *);

int late_constructed;
int late_saw_dep;
int (*late_strcmp)(const char *, const char *) = strcmp;
int (*late_dep)(int) = dep_add;
int *late_value = &dlopentest_value;
int *late_self = &late_constructed;

/* Once, however often it is dlopened; after liblatedep's. */
__attribute__((constructor)) static void construct(void)
{
    late_constructed++;
    late_saw_dep = dep_constructed;
}

/* Copies `from` into `to` with libc.so's strlen and memcpy (shlib-11):
 * a library loaded later has only libc.so's, no libc_nonshared.a. */
unsigned long late_copy(char *to, const char *from)
{
    unsigned long length = strlen(from);
    memcpy(to, from, length + 1);
    return length;
}

int late_add(int x)
{
    return dep_add(x) + *late_value;
}

/* dlsym(RTLD_NEXT, "dep_add") from here (shlib-10): loaded local, the
 * next definition after liblate.so in its own scope is liblatedep.so's.
 * Never a tail call: dlsym knows its caller by its return address, and
 * -O2 made this a jump to dlsym - the return address the program's, and
 * RTLD_NEXT searched after the program, where liblate.so's scope is not
 * (night-b19-fix-12's reruns, both CPUs). A real wrapper calls it too. */
__attribute__((disable_tail_calls))
void *late_next(const char *name)
{
    return dlsym((void *)-1l, name);
}

static long call(long number, long a, long b)
{
    long result;
#if defined(__x86_64__)
    __asm__ volatile("syscall" : "=a"(result) : "a"(number), "D"(a), "S"(b), "d"(0L) : "rcx", "r11", "memory");
#else
    register long x8 __asm__("x8") = number;
    register long x0 __asm__("x0") = a;
    register long x1 __asm__("x1") = b;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1) : "memory");
    result = x0;
#endif
    return result;
}

/* At exit, before the program's own (libc's exit list). */
__attribute__((destructor)) static void destruct(void)
{
    static const char line[] = "liblate: its destructor ran\n";
    call(1, (long)line, sizeof line - 1);
}
