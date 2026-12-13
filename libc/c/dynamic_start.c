/* dynamic_start.c - what a program linked with libc.so has of its own
 * (K216, shlib-2): the few things that must be in the program, not in
 * the shared library. It is libc_nonshared.a, linked into every such
 * program before libc.so (as glibc's file of the same name):
 *
 *   the float-ABI note   which ABI the program was built for. A static
 *                        program has libc.a's (libc/src/imaged.rs,
 *                        ABI_NOTE); this one has none of libc's code, and
 *                        imaged refuses to link a program without it.
 *                        TAAJ_HARD_FLOAT is what libc.so's own note says,
 *                        read from it when this file is built - the two
 *                        can never disagree.
 *   __dso_handle         what C++ passes to __cxa_atexit: hidden, so
 *                        every object needs its own.
 *   __taaj_program_array where the program's constructors and
 *                        destructors are, for libc.so's
 *                        __taaj_run_constructors (atexit.c): the linker
 *                        symbols that say it are the program's own,
 *                        and only code in the program can read them. */

#ifndef TAAJ_HARD_FLOAT
#error "TAAJ_HARD_FLOAT: the value of libc.so's float-ABI note (the Makefile reads it)"
#endif

__attribute__((used, section(".note.taaj.abi"), aligned(4)))
static const struct {
    unsigned name_size, description_size, kind;
    char name[8];
    unsigned abi;
} taaj_abi_note = {8, 4, 1, "TheTaaJ", TAAJ_HARD_FLOAT};

__attribute__((visibility("hidden"))) void *__dso_handle = &__dso_handle;

/* A shared library built with it (build-libc-so.sh's test libraries,
 * TAAJ_LIBRARY) takes the note and __dso_handle only: where the
 * constructors are is the program's to say, and imaged refuses a
 * library with no note as it does a program (night-b19-fix-12). */
#ifndef TAAJ_LIBRARY
extern void (*__init_array_start[])(void) __attribute__((weak, visibility("hidden")));
extern void (*__init_array_end[])(void) __attribute__((weak, visibility("hidden")));
extern void (*__fini_array_start[])(void) __attribute__((weak, visibility("hidden")));
extern void (*__fini_array_end[])(void) __attribute__((weak, visibility("hidden")));

/* 0 and 1: the start and end of the constructors; 2 and 3: of the
 * destructors. */
void (**__taaj_program_array(int which))(void)
{
    switch (which) {
    case 0:
        return __init_array_start;
    case 1:
        return __init_array_end;
    case 2:
        return __fini_array_start;
    default:
        return __fini_array_end;
    }
}
#endif
