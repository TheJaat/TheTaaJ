/* locale.c - the one locale there is, "C" (locale.h), and the two
 * string functions that depend on a locale: in "C", comparing letters
 * is comparing their codes, so strcoll is strcmp and strxfrm a copy. */

#include <langinfo.h>
#include <limits.h>
#include <locale.h>
#include <string.h>
#include <strings.h>
#include <stdlib.h>

/* LC_CTYPE: 0 for "C", one byte a character (as a program starts, C
 * says); 1 for UTF-8 (J87), which setlocale chooses. One for the whole
 * program: uselocale's per-thread locales are not here yet. musl's
 * multibyte functions read it (libc/c/musl/locale_impl.h). */
int __taaj_utf8;

/* UTF-8 for this thread alone, whatever LC_CTYPE says: iconv's, while it
 * converts (musl switches the thread's locale for that; here there is
 * no per-thread locale to switch). */
_Thread_local int __taaj_utf8_here;

/* "UTF-8" or "utf8", alone or after the dot: C.UTF-8, en_US.utf8. */
static int utf8_name(const char *name)
{
    const char *dot = strchr(name, '.');
    const char *set = dot ? dot + 1 : name;
    return strcasecmp(set, "UTF-8") == 0 || strcasecmp(set, "utf8") == 0;
}

/* setlocale(part, name): "C" and "POSIX" are the one-byte locale; any
 * name of a UTF-8 one is TheTaaJ's UTF-8 locale, whatever language it
 * names (there are no languages: everything else stays "C"). "" asks the
 * environment - LC_ALL, the part's own variable, LANG - and with none
 * set, as musl does, is C.UTF-8. NULL only asks. Only LC_CTYPE changes
 * anything; the other parts accept the same names. */
char *setlocale(int part, const char *name)
{
    static char c[] = "C", utf8[] = "C.UTF-8";
    static const char *const variables[] = {"LC_CTYPE", "LC_NUMERIC", "LC_TIME", "LC_COLLATE", "LC_MONETARY", "LC_MESSAGES", "LC_CTYPE"};
    if (part < LC_CTYPE || part > LC_ALL)
        return NULL;
    if (name == NULL)
        return (part == LC_CTYPE || part == LC_ALL) && __taaj_utf8 ? utf8 : c;
    if (name[0] == '\0') {
        const char *from[] = {getenv("LC_ALL"), getenv(variables[part]), getenv("LANG")};
        name = utf8;
        for (int i = 0; i < 3; i++)
            if (from[i] != NULL && from[i][0] != '\0') {
                name = from[i];
                break;
            }
    }
    int to_utf8;
    if (strcmp(name, "C") == 0 || strcmp(name, "POSIX") == 0)
        to_utf8 = 0;
    else if (utf8_name(name))
        to_utf8 = 1;
    else
        return NULL;
    if (part == LC_CTYPE || part == LC_ALL)
        __taaj_utf8 = to_utf8;
    return to_utf8 ? utf8 : c;
}

/* MB_CUR_MAX (stdlib.h): the most bytes one character takes now. */
size_t __ctype_get_mb_cur_max(void)
{
    return __taaj_utf8 || __taaj_utf8_here ? 4 : 1;
}

struct lconv *localeconv(void)
{
    static char point[] = ".", none[] = "";
    static struct lconv c = {
        point, none, none, none, none, none, none, none, none, none,
        CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX,
        CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX, CHAR_MAX,
    };
    return &c;
}

int strcoll(const char *a, const char *b)
{
    return strcmp(a, b);
}

/* strxfrm(to, from, size): `from` made into a string that strcmp
 * orders as strcoll orders the original - in "C", itself. Its length
 * is returned; if that is size or more, `to` holds nothing useful. */
size_t strxfrm(char *to, const char *from, size_t size)
{
    size_t length = strlen(from);
    if (length < size)
        memcpy(to, from, length + 1);
    return length;
}

char *nl_langinfo(nl_item item)
{
    static char utf8_codeset[] = "UTF-8";
    if (item == CODESET && __taaj_utf8)
        return utf8_codeset;
    static char codeset[] = "ASCII", point[] = ".", date_time[] = "%a %b %e %H:%M:%S %Y",
                date[] = "%m/%d/%y", time[] = "%H:%M:%S", none[] = "";
    static char *const names[] = {
        "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat",
        "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    };
    static char ampm[] = "%I:%M:%S %p", am[] = "AM", pm[] = "PM";
    if (item >= ABDAY_1 && item <= MON_12)
        return names[item - ABDAY_1];
    switch (item) {
    case T_FMT_AMPM: return ampm;
    case AM_STR: return am;
    case PM_STR: return pm;
    case CODESET: return codeset;
    case RADIXCHAR: return point;
    case D_T_FMT: return date_time;
    case D_FMT: return date;
    case T_FMT: return time;
    default: return none;
    }
}
