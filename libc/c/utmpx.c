/* utmpx.c - the user accounting database, which TheTaaJ does not keep
 * (utmpx.h says why): not read (ENOSYS), and not written. */

#include <errno.h>
#include <stddef.h>
#include <utmpx.h>

void setutxent(void)
{
}

void endutxent(void)
{
}

struct utmpx *getutxent(void)
{
    errno = ENOSYS;
    return NULL;
}

struct utmpx *getutxid(const struct utmpx *entry)
{
    (void)entry;
    errno = ENOSYS;
    return NULL;
}

struct utmpx *getutxline(const struct utmpx *entry)
{
    (void)entry;
    errno = ENOSYS;
    return NULL;
}

struct utmpx *pututxline(const struct utmpx *entry)
{
    (void)entry;
    errno = ENOSYS;
    return NULL;
}
