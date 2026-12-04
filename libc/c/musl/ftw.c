#include <ftw.h>

/* TheTaaJ: musl calls the program's three-argument function through a
 * four-argument pointer, which C leaves undefined. Here nftw.c's walk
 * calls it with its own type. */
int __taaj_ftw(const char *path, int (*fn)(const char *, const struct stat *, int), int fd_limit);

int ftw(const char *path, int (*fn)(const char *, const struct stat *, int), int fd_limit)
{
	return __taaj_ftw(path, fn, fd_limit);
}
