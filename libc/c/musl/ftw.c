#include <ftw.h>

/* TheTaaJ: musl calls the program's three-argument function through a
 * four-argument pointer, which C leaves undefined. Here nftw calls a
 * four-argument function that calls it, found in a thread-local: ftw
 * may run on several threads at once, and a callback may call ftw. */
static _Thread_local int (*ftw_fn)(const char *, const struct stat *, int);

static int call_ftw_fn(const char *path, const struct stat *st, int type, struct FTW *ftw)
{
	(void)ftw;
	return ftw_fn(path, st, type);
}

int ftw(const char *path, int (*fn)(const char *, const struct stat *, int), int fd_limit)
{
	int (*outer)(const char *, const struct stat *, int) = ftw_fn;
	ftw_fn = fn;
	int r = nftw(path, call_ftw_fn, fd_limit, FTW_PHYS);
	ftw_fn = outer;
	return r;
}
