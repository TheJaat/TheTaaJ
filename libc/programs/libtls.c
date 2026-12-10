/* libtls - a library with thread-locals of its own, for dyntls
 * (shlib-3, K216 step 4). Built position-independent by
 * tools/build-libc-so.sh, in the model each CPU's compiler chooses for a
 * shared library - the general dynamic one (__tls_get_addr) on x86_64,
 * TLS descriptors on AArch64 - so imaged links both. */

__thread int lib_value = 7;

/* Its constructor and destructor (shlib-4): imaged runs them, the
 * constructor before the program's, the destructor after the program's.
 * No libc here (it is not one of this library's needs): the destructor
 * writes with the kernel's debug_write, as dynhello does. */
int lib_constructed;

__attribute__((constructor)) static void construct(void)
{
    lib_constructed = 1;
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

__attribute__((destructor)) static void destruct(void)
{
    static const char line[] = "libtls: its destructor ran\n";
    call(1, (long)line, sizeof line - 1);
}
__thread long lib_zero;

int *lib_value_at(void)
{
    return &lib_value;
}

/* lib_value plus one, kept; and lib_zero, which starts at 0 in every
 * thread, counted. */
int lib_bump(void)
{
    lib_zero++;
    return ++lib_value;
}

long lib_zero_now(void)
{
    return lib_zero;
}
