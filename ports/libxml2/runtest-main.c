/* runtest-main.c - upstream's regression runner (runtest.c of the
 * release, unchanged) for libxml2-test.c (ports/libxml2, webkit-1): its
 * main renamed, and its counts read back. Compiled from the release's
 * tree, with its config.h and private headers, as upstream compiles
 * it; runtest.c runs the tests of every part this build has (its own
 * #ifdefs) against test/ and result/ in the current directory, with
 * libxml2's debugging allocator counting what each test leaves.
 *
 * Two tables of its tests that runtest.c's own leaves out here, run by
 * its own functions (libxml2_runtest_more):
 *   - its error cases (test/errors, test/errors10): runtest.c keeps
 *     them behind LIBXML_VALID_ENABLED, but they parse without
 *     validation (options 0, XML_PARSE_NOENT and XML_PARSE_OLD10, as
 *     runtest.c gives them), and their trees and messages are compared
 *     with upstream's (the file-descriptor variant, fdParseTest, is
 *     compiled only with validation or HTML);
 *   - the SAX2 callbacks of test/xhtml1 and test/xhtmlcomp, which the
 *     test disk keeps apart in xhtml/ (their serialized results need
 *     the XHTML serializer, built only with HTML), with and without
 *     entity substitution. */
#define main libxml2_runtest_main
#include "runtest.c"
#undef main

void libxml2_runtest_counts(int *tests, int *errors, int *leaks);
int libxml2_runtest_more(void);

void libxml2_runtest_counts(int *tests, int *errors, int *leaks) {
    *tests = nb_tests;
    *errors = nb_errors;
    *leaks = nb_leaks;
}

static testDesc more_descriptions[] = {
    {"Error cases regression tests", errParseTest, "./test/errors/*.xml", "result/errors/", "", ".err", 0},
    {"Error cases regression tests with entity substitution", errParseTest, "./test/errors/*.xml", "result/errors/", NULL,
     ".ent", XML_PARSE_NOENT},
    {"Error cases regression tests (old 1.0)", errParseTest, "./test/errors10/*.xml", "result/errors10/", "", ".err",
     XML_PARSE_OLD10},
    {"XHTML SAX2 callbacks regression tests", saxParseTest, "./xhtml/*", "result/", ".sax2", NULL, 0},
    {"XHTML SAX2 callbacks regression tests with entity substitution", saxParseTest, "./xhtml/*", "result/noent/",
     ".sax2", NULL, XML_PARSE_NOENT},
};

/* Runs the tables above as runtest.c's main runs its own, after it (its
 * allocator set up); gives the number of tables that failed, a table
 * that finds no file among them. */
int libxml2_runtest_more(void) {
    int failed = 0;
    for (size_t i = 0; i < sizeof more_descriptions / sizeof more_descriptions[0]; i++) {
        int before = nb_tests;
        printf("## %s\n", more_descriptions[i].desc);
        if (launchTests(&more_descriptions[i]) != 0 || nb_tests == before)
            failed++;
    }
    xmlCleanupParser();
    return failed;
}
