/* liblatetls - a library with thread-locals, loaded later by dlopentest
 * (shlib-9): its part goes in the static reserve every thread's area
 * keeps, copied into the threads alive when it is loaded and into every
 * thread made after. Built position-independent: the general dynamic
 * model on x86_64 (__tls_get_addr, module 2: from the thread pointer),
 * a TLS descriptor on AArch64 - and one initial-exec variable, read
 * straight from the thread pointer, on both. */

__thread int late_tls = 5;
__thread long late_big[4] __attribute__((aligned(32))) = {7, 0, 0, 9};
__attribute__((tls_model("initial-exec"))) __thread int late_ie = 11;

int late_tls_get(void)
{
    return late_tls;
}

void late_tls_set(int value)
{
    late_tls = value;
}

long late_big_sum(void)
{
    return late_big[0] + late_big[3];
}

int late_ie_get(void)
{
    return late_ie;
}

int *late_tls_at(void)
{
    return &late_tls;
}

/* Its initial-exec variable's address in the calling thread, for
 * liblatetlsuse.so's check (k261-macros-1). */
int *late_ie_at(void)
{
    return &late_ie;
}

/* What the library's constructor saw of its thread-locals (TheJat-WSL's
 * point, mailbox 26): they must be in the thread's reserve before any of
 * its code runs - its constructors first. -1 until it runs. */
static int constructor_saw = -1;

__attribute__((constructor)) static void late_tls_constructor(void)
{
    constructor_saw = late_tls + late_ie;
}

int late_tls_constructor_saw(void)
{
    return constructor_saw;
}
