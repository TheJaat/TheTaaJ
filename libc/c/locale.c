/* locale.c - the locales there are, "C" and C.UTF-8 (locale.h), their
 * locale object, and the two string functions that depend on a locale:
 * in "C", comparing letters is comparing their codes, so strcoll is
 * strcmp and strxfrm a copy. */

#include <errno.h>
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
    return __taaj_utf8 ? 4 : 1;
}

/* The names setlocale takes: "C", "POSIX", "" and a UTF-8 one. */
static int known(const char *name)
{
    return strcmp(name, "C") == 0 || strcmp(name, "POSIX") == 0 || name[0] == '\0' || utf8_name(name);
}

/* The locale objects (POSIX 2008), libc++'s way to its locale: one for
 * each locale, as the two differ in LC_CTYPE (one byte a character, or
 * UTF-8) - kept in `utf8` for what the object is, though nothing reads
 * it yet: nl_langinfo_l answers for the program (below). The *_l functions (and
 * musl's multibyte ones) use the program's LC_CTYPE, setlocale's: a
 * thread's uselocale does not change how it reads text (locale.h). The
 * objects are never changed or freed; every locale_t there is points to
 * one of the two. */
struct __locale_struct {
    char name[8];
    int utf8;
};
static struct __locale_struct c_locale = { "C", 0 };
static struct __locale_struct utf8_locale = { "C.UTF-8", 1 };

locale_t newlocale(int parts, const char *name, locale_t base)
{
    if ((parts & ~LC_ALL_MASK) != 0 || name == NULL) {
        errno = EINVAL;
        return 0;
    }
    if (!known(name)) {
        errno = ENOENT;
        return 0;
    }
    if (!(parts & LC_CTYPE_MASK)) /* LC_CTYPE from base, the only part that differs */
        return base != 0 && base != LC_GLOBAL_LOCALE ? base : &c_locale;
    if (name[0] == '\0') {
        /* The environment's, as setlocale(LC_CTYPE, "") reads it. */
        const char *from[] = {getenv("LC_ALL"), getenv("LC_CTYPE"), getenv("LANG")};
        name = "C.UTF-8";
        for (int i = 0; i < 3; i++)
            if (from[i] != NULL && from[i][0] != '\0') {
                name = from[i];
                break;
            }
        if (!known(name) || name[0] == '\0') {
            errno = ENOENT;
            return 0;
        }
    }
    return utf8_name(name) ? &utf8_locale : &c_locale;
}

locale_t duplocale(locale_t locale)
{
    if (locale == LC_GLOBAL_LOCALE)
        return __taaj_utf8 ? &utf8_locale : &c_locale;
    return locale;
}

void freelocale(locale_t locale)
{
    (void)locale; /* the objects are static: nothing to free */
}

/* Each thread's locale, kept in its thread record by the Rust half
 * (threads.rs): not _Thread_local, which tcc's AArch64 linker cannot
 * place. Takes the new one (0: only asks) and gives the one before. */
locale_t __taaj_uselocale(locale_t locale);

locale_t uselocale(locale_t locale)
{
    return __taaj_uselocale(locale);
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
    static char currency[] = "-", yes[] = "^[yY]", no[] = "^[nN]";
    if (item >= ABDAY_1 && item <= MON_12)
        return names[item - ABDAY_1];
    switch (item) {
    case T_FMT_AMPM: return ampm;
    case AM_STR: return am;
    case PM_STR: return pm;
    case CRNCYSTR: return currency;
    case YESEXPR: return yes;
    case NOEXPR: return no;
    case CODESET: return codeset;
    case RADIXCHAR: return point;
    case D_T_FMT: return date_time;
    case D_FMT: return date;
    case T_FMT: return time;
    default: return none;
    }
}

/* nl_langinfo_l: as nl_langinfo, whatever the object. The objects
 * differ only in LC_CTYPE, and text is converted by the program's
 * locale whatever object a thread uses (locale.h) - so the codeset that
 * conversions under `locale` really use is the program's, and saying
 * the object's would be untrue under uselocale (the review of
 * libc-conf-1). */
char *nl_langinfo_l(nl_item item, locale_t locale)
{
    (void)locale;
    return nl_langinfo(item);
}
