/* assert.h - assert(condition): if the condition is false, says which
 * one, where, and ends the program (abort). With NDEBUG defined before
 * this is included, assert does nothing and the condition is not even
 * evaluated. Not guarded against being included twice, on purpose: C
 * lets a program include it again after changing NDEBUG. */
#undef assert

#ifdef NDEBUG
#define assert(condition) ((void)0)
#else
#ifdef __cplusplus
extern "C" [[noreturn]] void __taaj_assert_failed(const char *condition, const char *file, int line, const char *function);
#else
_Noreturn void __taaj_assert_failed(const char *condition, const char *file, int line, const char *function);
#endif
#define assert(condition) ((condition) ? (void)0 : __taaj_assert_failed(#condition, __FILE__, __LINE__, __func__))
#endif

/* C11's static_assert (7.2): _Static_assert by the name C11 gives it in
 * this header. A keyword of C23 and of C++, so only before them. Mesa's
 * code uses it everywhere (mesa-1). */
#if !defined(__cplusplus) && defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L && __STDC_VERSION__ < 202311L
#undef static_assert
#define static_assert _Static_assert
#endif
