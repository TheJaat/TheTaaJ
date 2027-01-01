/* intl.c - libintl.h's functions (webkit-1): no catalogs, so every
 * message is its own translation; the domain and the directories a
 * program names are kept and given back. libintl.h says how. */

#include <errno.h>
#include <libintl.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

/* The current domain: a copy, or NULL for "messages". */
static char *current;
static char default_domain[] = "messages";

#define BINDINGS 64
static struct {
    char *domain, *dir;
} bindings[BINDINGS];

static char utf8[] = "UTF-8";

char *gettext(const char *msgid)
{
    return (char *)msgid;
}

char *dgettext(const char *domainname, const char *msgid)
{
    (void)domainname;
    return (char *)msgid;
}

char *dcgettext(const char *domainname, const char *msgid, int category)
{
    (void)domainname;
    (void)category;
    return (char *)msgid;
}

char *ngettext(const char *msgid, const char *msgid_plural, unsigned long n)
{
    return (char *)(n == 1 ? msgid : msgid_plural);
}

char *dngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n)
{
    (void)domainname;
    return ngettext(msgid, msgid_plural, n);
}

char *dcngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n, int category)
{
    (void)domainname;
    (void)category;
    return ngettext(msgid, msgid_plural, n);
}

char *textdomain(const char *domainname)
{
    char *answer;
    pthread_mutex_lock(&lock);
    if (domainname == NULL) {
        answer = current ? current : default_domain;
    } else if (domainname[0] == 0 || strcmp(domainname, default_domain) == 0) {
        free(current);
        current = NULL;
        answer = default_domain;
    } else {
        char *copy = strdup(domainname);
        if (copy == NULL) {
            answer = NULL;
            errno = ENOMEM;
        } else {
            free(current);
            current = copy;
            answer = copy;
        }
    }
    pthread_mutex_unlock(&lock);
    return answer;
}

char *bindtextdomain(const char *domainname, const char *dirname)
{
    if (domainname == NULL || domainname[0] == 0) {
        errno = EINVAL;
        return NULL;
    }
    char *answer = NULL;
    pthread_mutex_lock(&lock);
    int slot = -1, free_slot = -1;
    for (int i = 0; i < BINDINGS; i++) {
        if (bindings[i].domain == NULL) {
            if (free_slot < 0)
                free_slot = i;
        } else if (strcmp(bindings[i].domain, domainname) == 0) {
            slot = i;
            break;
        }
    }
    if (dirname == NULL) {
        answer = slot >= 0 ? bindings[slot].dir : NULL;
    } else if (slot >= 0) {
        char *dir = strdup(dirname);
        if (dir == NULL) {
            errno = ENOMEM;
        } else {
            free(bindings[slot].dir);
            bindings[slot].dir = dir;
            answer = dir;
        }
    } else if (free_slot < 0) {
        errno = ENOMEM;
    } else {
        char *domain = strdup(domainname), *dir = strdup(dirname);
        if (domain == NULL || dir == NULL) {
            free(domain);
            free(dir);
            errno = ENOMEM;
        } else {
            bindings[free_slot].domain = domain;
            bindings[free_slot].dir = dir;
            answer = dir;
        }
    }
    pthread_mutex_unlock(&lock);
    return answer;
}

char *bind_textdomain_codeset(const char *domainname, const char *codeset)
{
    if (domainname == NULL || domainname[0] == 0 || (codeset != NULL && strcasecmp(codeset, utf8) != 0)) {
        errno = EINVAL;
        return NULL;
    }
    return utf8;
}
