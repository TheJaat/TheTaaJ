/* libunsigned - a library in no signed package (k261-macros-2): the
 * shape of a Rust proc-macro cargo has just built in target/. codeload
 * loads it by its path, through build-code; imaged links it against the
 * running program and brings in what it needs from /system/lib only.
 *
 * needs: latedep
 *
 * Its references: into libc.so (strlen), into liblatedep.so (signed, in
 * /system/lib, loaded with it), its own; a thread-local of its own (the
 * reserve, as any late library's); a constructor. */

extern int dep_add(int);
extern unsigned long strlen(const char *);

int unsigned_constructed;
__thread int unsigned_tls = 30;
int (*unsigned_dep)(int) = dep_add;

__attribute__((constructor)) static void construct(void)
{
    unsigned_constructed++;
}

/* 42 if every reference was linked right: 30 + strlen("abcdefghijk")
 * (11) + dep_add's 1. */
int unsigned_answer(void)
{
    return unsigned_tls + (int)strlen("abcdefghijk") + unsigned_dep(0);
}

int unsigned_constructions(void)
{
    return unsigned_constructed;
}
