/* wide_test.c - the wide printf family (wide.c, J40) against this
 * machine's, in its UTF-8 locale: every format below given to both, the
 * same wide text and the same count (-1 for what does not fit).
 *
 * Built and run by `make libc-test`: wide.c compiled for the host with
 * its functions renamed (taaj_swprintf for swprintf). */

#include <locale.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include <stdarg.h>
int taaj_swprintf(wchar_t *to, size_t size, const wchar_t *format, ...);
static int checks, failures;
#define SAME(size, ...) do { wchar_t a[256], b[256]; wmemset(a, L'#', 256); wmemset(b, L'#', 256); \
  int x = swprintf(a, size, __VA_ARGS__), y = taaj_swprintf(b, size, __VA_ARGS__); checks++; \
  if (x != y || (x >= 0 && wmemcmp(a, b, x + 1) != 0)) { failures++; printf("line %d: glibc %d \"%ls\" ours %d \"%ls\"\n", __LINE__, x, x>=0?a:L"", y, y>=0?b:L""); } } while (0)
int main(void) {
  setlocale(LC_ALL, "C.UTF-8");
  SAME(100, L"%d %5d|%-5d|%05d|%+d %x %X %o %#x %lu %lld %hhd %zu", 42, 7, 7, 7, 3, 255, 255, 8, 255, 9ul, -5ll, 300, (size_t)4);
  SAME(100, L"%f %.2f %e %g %10.3f|%-10.1e|%a", 3.14159, 2.5, 12345.678, 0.0001, 1.5, 2.25, 1.0);
  SAME(100, L"%Lf %Lg", 1.25L, 3.5L);
  SAME(100, L"%s|%10s|%-10s|%.2s", "abc", "abc", "abc", "abc");
  SAME(100, L"%s|%.1s|%3s", "\xc3\x80!", "\xc3\x80!", "\xc3\x80");
  SAME(100, L"%ls|%5ls|%-5ls|%.1ls", L"üx", L"ü", L"ü", L"€ü");
  SAME(100, L"%c%c|%lc|%3lc|%-3c|", 'a', 'b', (wint_t)0x20ac, (wint_t)0x41, 'z');
  SAME(100, L"%*d|%-*d|%.*f|%*.*s", 5, 1, 4, 2, 2, 3.14159, 6, 2, "abcdef");
  SAME(100, L"100%% %%d");
  SAME(4, L"%d", 123456);
  SAME(2, L"%lc", (wint_t)0xc0);
  SAME(3, L"%s", "\xc3\x80!");
  SAME(2, L"%.1s", "\xc3\x80!");
  SAME(100, L"%p", (void *)0x1234);
  int n = 0; wchar_t b[50]; taaj_swprintf(b, 50, L"abc%n", &n); checks++; if (n != 3) { failures++; printf("%%n: %d\n", n); }
  if (failures)
    printf("wide: %d of %d checks failed\n", failures, checks);
  else
    printf("wide: %d checks, all the same as the host's swprintf\n", checks);
  return failures != 0;
}
