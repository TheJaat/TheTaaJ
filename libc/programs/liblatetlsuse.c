/* liblatetlsuse - a library loaded later by dlopentest (k261-macros-1)
 * that uses thread-locals of libraries loaded before it, as a Rust
 * proc-macro uses std's from the start image:
 * needs: latetls
 *
 *   - late_tls and late_ie, liblatetls.so's: an earlier late image,
 *     loaded RTLD_LOCAL (the library's own scope); late_ie by the
 *     initial-exec model, read straight from the thread pointer;
 *   - dlopentest_tls, the program's own: the start image, global scope;
 *   - use_own, its own, in the static reserve as liblatetls.so's are.
 *
 * imaged writes each one's place from the thread pointer as a constant
 * (the objects' tables say where every earlier part is), so the same
 * address in every thread as the owner's own code finds. */

extern __thread int late_tls;
extern __attribute__((tls_model("initial-exec"))) __thread int late_ie;
extern __thread int dlopentest_tls;
__thread int use_own = 13;

int *use_late_tls_at(void)
{
    return &late_tls;
}

int *use_late_ie_at(void)
{
    return &late_ie;
}

int *use_program_tls_at(void)
{
    return &dlopentest_tls;
}

int use_own_get(void)
{
    return use_own;
}

void use_own_set(int value)
{
    use_own = value;
}

/* What its constructor saw: the earlier libraries' thread-locals and its
 * own, already in place. -1 until it runs. */
static int constructor_saw = -1;

__attribute__((constructor)) static void use_constructor(void)
{
    constructor_saw = late_ie + dlopentest_tls + use_own;
}

int use_constructor_saw(void)
{
    return constructor_saw;
}
