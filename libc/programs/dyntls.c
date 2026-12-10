/* dyntls - thread-locals in a program and in its library, linked by
 * imaged ahead of time into one block (shlib-3, K216 step 4).
 *
 * The program's own `own` (where lld put it), and libtls.so's
 * `lib_value` both read directly (the program's initial-exec reference
 * into the library) and through the library's own code (__tls_get_addr
 * on x86_64, a TLS descriptor on AArch64). A new thread starts with
 * every initial value again, and what it changes stays its own. And
 * libtls.so's constructor runs before the program's (shlib-4); its
 * destructor says so on the kernel's log after main returns. And
 * dl_iterate_phdr reports each object - the program, libtls.so, libc.so -
 * with headers that hold its own code where it is, as an unwinder finds
 * a function's object (shlib-6). And dlopen gives a handle for
 * libtls.so, which the image holds, and none for a library it does not;
 * dlsym and dladdr find names and addresses in the objects' own symbol
 * tables (shlib-7).
 *
 *   dyntls      says "dyntls: thread-locals right", exits 0; or says
 *               which check failed, exits 1 */
#include <dlfcn.h>
#include <link.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>

extern __thread int lib_value;
extern int *lib_value_at(void);
extern int lib_bump(void);
extern long lib_zero_now(void);
extern int lib_constructed;

/* shlib-4: the library's constructor ran before this one. */
static int own_constructed;

__attribute__((constructor)) static void construct(void)
{
    own_constructed = lib_constructed + 1;
}

__thread int own = 5;

static const char *wrong;

static void check(int ok, const char *what)
{
    if (!ok && !wrong)
        wrong = what;
}

static void *thread(void *unused)
{
    (void)unused;
    check(own == 5, "a new thread's own thread-local does not start at 5");
    check(lib_value == 7, "a new thread's library thread-local does not start at 7");
    check(lib_zero_now() == 0, "a new thread's library .tbss does not start at 0");
    check(lib_bump() == 8, "the library's code in a new thread");
    check(*lib_value_at() == 8 && lib_value == 8, "the library's thread-local, two ways, in a new thread");
    own = 6;
    return NULL;
}

int main(void);
static void *main_address(void) { return (void *)&main; }

/* shlib-6: what dl_iterate_phdr says of each object. */
struct objects {
    int count;
    const char *names[4];
    /* Which object's loaded segments hold main, lib_bump, printf. */
    int holder[3];
};

static int seen(struct dl_phdr_info *info, size_t size, void *data)
{
    (void)size;
    struct objects *o = data;
    const unsigned long code[3] = { (unsigned long)main_address(), (unsigned long)&lib_bump, (unsigned long)&printf };
    if (o->count < 4)
        o->names[o->count] = info->dlpi_name;
    for (int h = 0; h < info->dlpi_phnum; h++) {
        const ElfW(Phdr) *p = &info->dlpi_phdr[h];
        if (p->p_type != PT_LOAD)
            continue;
        unsigned long start = info->dlpi_addr + p->p_vaddr;
        for (int c = 0; c < 3; c++)
            if (code[c] >= start && code[c] < start + p->p_memsz)
                o->holder[c] = o->count;
    }
    o->count++;
    return 0;
}

int main(void)
{
    check(lib_constructed == 1, "libtls.so's constructor did not run");
    check(own_constructed == 2, "the program's constructor ran before its library's");
    check(own == 5, "the program's own thread-local does not start at 5");
    check(lib_value == 7, "the library's thread-local does not start at 7");
    check(lib_value_at() == &lib_value, "the library's and the program's address of its thread-local differ");
    check(lib_bump() == 8 && lib_bump() == 9, "the library's code on its thread-local");
    check(lib_zero_now() == 2, "the library's .tbss");
    pthread_t t;
    if (pthread_create(&t, NULL, thread, NULL) != 0 || pthread_join(t, NULL) != 0)
        check(0, "no thread");
    check(own == 5 && lib_value == 9 && lib_zero_now() == 2, "a thread's changes reached the main thread");
    struct objects o = { 0, { 0 }, { -1, -1, -1 } };
    dl_iterate_phdr(seen, &o);
    check(o.count == 3, "dl_iterate_phdr did not report three objects");
    check(o.count == 3 && strcmp(o.names[0], "") == 0 && strcmp(o.names[1], "libtls.so") == 0 && strcmp(o.names[2], "libc.so") == 0,
          "dl_iterate_phdr's names are not \"\", libtls.so, libc.so");
    check(o.holder[0] == 0 && o.holder[1] == 1 && o.holder[2] == 2, "dl_iterate_phdr's headers do not hold each object's own code");
    /* shlib-7: dlopen of an object the image holds, dlsym and dladdr
     * reading the objects' own symbol tables. */
    void *tls = dlopen("libtls.so", RTLD_NOW);
    check(tls != NULL, "dlopen(\"libtls.so\") gave no handle");
    check(tls && dlsym(tls, "lib_bump") == (void *)&lib_bump, "dlsym(libtls.so, lib_bump) is not lib_bump");
    check(dlsym(RTLD_DEFAULT, "printf") == (void *)&printf, "dlsym(RTLD_DEFAULT, printf) is not printf");
    check(dlsym(RTLD_DEFAULT, "no_such_symbol") == NULL && dlerror() != NULL, "dlsym found a name nobody defines");
    check(dlsym(RTLD_DEFAULT, "lib_value") == NULL && dlerror() != NULL, "dlsym gave a thread-local an address");
    check(dlopen("libnothere.so", RTLD_NOW) == NULL && dlerror() != NULL, "dlopen of a library not in the image did not fail");
    Dl_info info;
    check(dladdr((void *)&lib_bump, &info) && strcmp(info.dli_fname, "libtls.so") == 0 && info.dli_sname && strcmp(info.dli_sname, "lib_bump") == 0
              && info.dli_saddr == (void *)&lib_bump,
          "dladdr(lib_bump) is not libtls.so's lib_bump");
    check(tls && dlclose(tls) == 0, "dlclose of dlopen's handle failed");
    /* shlib-8: dlopen's flags as POSIX has them; RTLD_NOLOAD. */
    check(dlopen("libtls.so", 0) == NULL && dlerror() != NULL, "dlopen took flags with neither RTLD_LAZY nor RTLD_NOW");
    check(dlopen("libtls.so", RTLD_LAZY | RTLD_GLOBAL | RTLD_NOLOAD) == tls, "dlopen(RTLD_NOLOAD) of a library there gave another handle");
    check(dlopen("libnothere.so", RTLD_NOW | RTLD_NOLOAD) == NULL && dlerror() != NULL, "dlopen(RTLD_NOLOAD) of a library not there");
    if (wrong) {
        printf("dyntls: WRONG - %s\n", wrong);
        return 1;
    }
    printf("dyntls: thread-locals right\n");
    return 0;
}
