/* liblatedep - what liblate needs (shlib-8): loaded with it by dlopen,
 * in the same late image, when the program does not have it already.
 * No libc of its own: nothing here needs one. */

int dep_constructed;

/* Its constructor runs before liblate's (imaged's array: a library
 * before those that need it). */
__attribute__((constructor)) static void construct(void)
{
    static volatile int seen;
    dep_constructed = seen + 1;
}

int dep_add(int x)
{
    return x + 1;
}
