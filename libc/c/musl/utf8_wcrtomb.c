/* utf8_wcrtomb.c - TheTaaJ's own: musl's wcrtomb as it is in a UTF-8
 * locale, whatever the locale is, for iconv (utf8_mbrtowc.c says why). */
#include <stdlib.h>
#include "internal.h"
#undef MB_CUR_MAX
#define MB_CUR_MAX 4
#undef CURRENT_UTF8
#define CURRENT_UTF8 1
#define wcrtomb __taaj_wcrtomb_utf8
#include "wcrtomb.c"
