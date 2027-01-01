/* users.c - users and groups, of which TheTaaJ has none (pwd.h says
 * why): no user or group is found, and every program's user and group are 0.
 */

#include <grp.h>
#include <pwd.h>
#include <stddef.h>
#include <unistd.h>

struct passwd *getpwnam(const char *name)
{
    (void)name;
    return NULL;
}

struct passwd *getpwuid(uid_t uid)
{
    (void)uid;
    return NULL;
}

int getpwnam_r(const char *name, struct passwd *entry, char *buffer, size_t size, struct passwd **result)
{
    (void)name;
    (void)entry;
    (void)buffer;
    (void)size;
    *result = NULL;
    return 0;
}

int getpwuid_r(uid_t uid, struct passwd *entry, char *buffer, size_t size, struct passwd **result)
{
    (void)uid;
    (void)entry;
    (void)buffer;
    (void)size;
    *result = NULL;
    return 0;
}

void setpwent(void)
{
}

struct passwd *getpwent(void)
{
    return NULL;
}

void endpwent(void)
{
}

struct group *getgrnam(const char *name)
{
    (void)name;
    return NULL;
}

struct group *getgrgid(gid_t gid)
{
    (void)gid;
    return NULL;
}

int getgrnam_r(const char *name, struct group *entry, char *buffer, size_t size, struct group **result)
{
    (void)name;
    (void)entry;
    (void)buffer;
    (void)size;
    *result = NULL;
    return 0;
}

int getgrgid_r(gid_t gid, struct group *entry, char *buffer, size_t size, struct group **result)
{
    (void)gid;
    (void)entry;
    (void)buffer;
    (void)size;
    *result = NULL;
    return 0;
}

/* The group list (libc-conf-1): weak, so a program that brings its own
 * (a shim for systems without it) keeps it. */
__attribute__((__weak__)) void setgrent(void)
{
}

__attribute__((__weak__)) struct group *getgrent(void)
{
    return NULL;
}

__attribute__((__weak__)) void endgrent(void)
{
}

uid_t getuid(void)
{
    return 0;
}

uid_t geteuid(void)
{
    return 0;
}

gid_t getgid(void)
{
    return 0;
}

gid_t getegid(void)
{
    return 0;
}
