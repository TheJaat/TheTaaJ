/* libtls - a library with thread-locals of its own, for dyntls
 * (shlib-3, K216 step 4). Built position-independent by
 * tools/build-libc-so.sh, in the model each CPU's compiler chooses for a
 * shared library - the general dynamic one (__tls_get_addr) on x86_64,
 * TLS descriptors on AArch64 - so imaged links both. */

__thread int lib_value = 7;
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
