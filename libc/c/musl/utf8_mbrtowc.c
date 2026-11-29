/* utf8_mbrtowc.c - TheTaaJ's own: musl's mbrtowc as it is in a UTF-8
 * locale, whatever the locale is, for iconv. musl gives iconv a UTF-8
 * locale of its thread's own while it converts; TheTaaJ's locale is one
 * for the program, so iconv calls this instead, and changes no locale. */
#include <stdlib.h>
#include "internal.h"
#undef MB_CUR_MAX
#define MB_CUR_MAX 4
#undef CURRENT_UTF8
#define CURRENT_UTF8 1
#define mbrtowc __taaj_mbrtowc_utf8
#include "mbrtowc.c"
