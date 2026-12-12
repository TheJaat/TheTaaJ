/* atexit.c - what runs before main, and what runs after it.
 *
 * Before: the constructors. A C++ object defined outside any function
 * (`std::string greeting = "hello";`) must be made before main starts,
 * and a C function marked __attribute__((constructor)) runs then too.
 * The compiler puts a pointer to each such piece of code in a section
 * called .init_array; the linker gathers them all into one array, and
 * marks where it begins and ends with two symbols (user/cxx.ld, or
 * TCC's own linker). Here they are called, in order.
 *
 * After: the handlers. exit - or returning from main - calls, last
 * registered first:
 *
 *   atexit(f)                 what C programs ask for
 *   __cxa_atexit(f, p, dso)   what C++ asks for, for every object
 *                             outside a function that has a destructor:
 *                             the compiler makes the call right after
 *                             making the object, so objects are
 *                             destroyed in the opposite order to the one
 *                             they were made in
 *
 * and then the .fini_array functions (destructor-marked C functions),
 * from last to first. _start (libc/src/lib.rs) calls the first half,
 * exit the second.
 *
 * As many handlers as memory allows: 32 at a time in a block, and
 * another block from malloc when one is full. */

#include <stddef.h>
#include <stdlib.h>

/* Where the linker put the arrays. Weak: a program linked without the
 * symbols (by some other linker script) gets null for both ends of an
 * array, which is then empty. */
#ifdef TAAJ_SHARED
/* In libc.so (K216, shlib-2) the arrays are the program's, not the
 * library's: the linker would define these four names in libc.so itself,
 * as its own empty arrays. The program's start object
 * (dynamic_start.c, in libc_nonshared.a) says where its own are, and
 * imaged links this call to it ahead of time.
 *
 * If a library linked with the program has constructors or destructors,
 * imaged makes one array of each for the whole image - every library's
 * and the program's, in the order they run - and names them in two
 * headers of TheTaaJ's own (shlib-4; user/src/bin/imaged/link.rs,
 * PT_TAAJ_INIT_ARRAY and PT_TAAJ_FINI_ARRAY). Those are run instead of
 * the program's own, which they include. */
#include <elf.h>
#include <sys/auxv.h>

#define PT_TAAJ_INIT_ARRAY 0x60007a01u
#define PT_TAAJ_FINI_ARRAY 0x60007a02u

void (**__taaj_program_array(int which))(void);

/* One end of one of the image's arrays (which as for
 * __taaj_program_array), from the program's headers - the kernel gives
 * them moved with the image (getauxval, AT_PHDR) - or the program's own
 * if the image has none. */
static void (**image_array(int which))(void)
{
    const Elf64_Phdr *headers = (const Elf64_Phdr *)getauxval(AT_PHDR);
    unsigned long count = getauxval(AT_PHNUM);
    unsigned wanted = which < 2 ? PT_TAAJ_INIT_ARRAY : PT_TAAJ_FINI_ARRAY;
    for (unsigned long n = 0; headers != NULL && n < count; n++) {
        if (headers[n].p_type == wanted) {
            char *start = (char *)headers[n].p_vaddr;
            return (void (**)(void))(which % 2 == 0 ? start : start + headers[n].p_memsz);
        }
    }
    return __taaj_program_array(which);
}
#define INIT_START (image_array(0))
#define INIT_END (image_array(1))
#define FINI_START (image_array(2))
#define FINI_END (image_array(3))
#else
extern void (*__init_array_start[])(void) __attribute__((weak));
extern void (*__init_array_end[])(void) __attribute__((weak));
extern void (*__fini_array_start[])(void) __attribute__((weak));
extern void (*__fini_array_end[])(void) __attribute__((weak));
#define INIT_START __init_array_start
#define INIT_END __init_array_end
#define FINI_START __fini_array_start
#define FINI_END __fini_array_end
#endif

/* Which shared object a C++ handler belongs to, so that unloading one
 * could run just its handlers. A TheTaaJ program is one object, all
 * static, so this only has to exist: the compiler passes its address. */
void *__dso_handle = &__dso_handle;

#define BLOCK 32

struct handler {
    void (*function)(void *);
    void *argument;
    int c_style; /* atexit's: called with no argument */
};

struct block {
    struct block *older;
    int used;
    struct handler handlers[BLOCK];
};

/* The newest block. The first is not from malloc, so the first 32 can
 * never fail - C promises at least 32 atexit calls will work. */
static struct block first;
static struct block *newest = &first;

static int add(void (*function)(void *), void *argument, int c_style)
{
    if (newest->used == BLOCK) {
        struct block *more = malloc(sizeof *more);
        if (more == NULL)
            return -1;
        more->older = newest;
        more->used = 0;
        newest = more;
    }
    struct handler *h = &newest->handlers[newest->used++];
    h->function = function;
    h->argument = argument;
    h->c_style = c_style;
    return 0;
}

int __cxa_atexit(void (*function)(void *), void *argument, void *dso)
{
    (void)dso;
    return add(function, argument, 0);
}

int atexit(void (*function)(void))
{
    return add((void (*)(void *))function, NULL, 1);
}

void __taaj_run_constructors(void)
{
    void (**start)(void) = INIT_START, (**end)(void) = INIT_END;
    if (start == NULL)
        return;
    for (void (**f)(void) = start; f < end; f++)
        (*f)();
}

void __taaj_run_destructors(void)
{
    /* Newest first. Each handler is taken off before it is called: a
     * handler may itself call atexit (C says the new one then runs
     * too, next), or call exit, which must not run it again. */
    for (;;) {
        while (newest->used == 0 && newest != &first) {
            struct block *done = newest;
            newest = newest->older;
            free(done);
        }
        if (newest->used == 0)
            break;
        struct handler h = newest->handlers[--newest->used];
        if (h.c_style)
            ((void (*)(void))h.function)();
        else
            h.function(h.argument);
    }
    void (**start)(void) = FINI_START, (**end)(void) = FINI_END;
    if (start == NULL)
        return;
    for (void (**f)(void) = end; f > start;)
        (*--f)();
}
