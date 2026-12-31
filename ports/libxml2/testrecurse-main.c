/* testrecurse-main.c - upstream's entity recursion tests (testrecurse.c
 * of the release, unchanged) for libxml2-test.c (ports/libxml2,
 * webkit-1): its main renamed, and its counts read back. Compiled from
 * the release's tree with its config.h and private headers, as
 * upstream compiles it; it parses test/recurse in the current
 * directory - entity loops that must be caught, documents that must
 * not be taken for loops, and a huge document and DTD served by its
 * own input callbacks - with and without entity substitution and SAX,
 * libxml2's debugging allocator counting what each leaves. */
#define main libxml2_testrecurse_main
#include "testrecurse.c"
#undef main

void libxml2_testrecurse_counts(int *tests, int *errors, int *leaks);

void libxml2_testrecurse_counts(int *tests, int *errors, int *leaks) {
    *tests = nb_tests;
    *errors = nb_errors;
    *leaks = nb_leaks;
}
