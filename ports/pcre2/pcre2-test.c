/* pcre2-test.c - PCRE2's boot test on TheTaaJ (webkit-1; ports/pcre2).
 *
 * 1. Upstream's own suite, as its RunTest gives it for this build
 *    (8-bit, Unicode, no JIT): pcre2test, built for TheTaaJ, run on
 *    each test input; its output must be the expected output, byte for
 *    byte. Then pcre2test's -unittest, its heap test and a refused
 *    file, and upstream's pcre2posix_test.
 * 2. What the build is: no JIT (pcre2_jit_compile refuses as GRegex
 *    expects), Unicode, LF, upstream's limits.
 * 3. Known answers through the API GLib's GRegex uses: UTF and UCP,
 *    named groups, caseless Unicode, newline conventions, partial and
 *    DFA matching, substitution, compile errors.
 * 4. Hostile input: catastrophic backtracking stopped by each limit,
 *    nesting past the limits, UTF-8 validation of subjects and
 *    patterns (each error class), and 6000 patterns and subjects
 *    changed at random (a fixed generator: the counts are pinned, the
 *    same on both machines).
 * 5. Threads: one compiled pattern matched from four threads at once.
 * Every allocation of PCRE2's (patterns, match data, contexts) goes
 * through counting functions: none is left at the end. */
#define PORT_TEST "pcre2-test"
#define PCRE2_CODE_UNIT_WIDTH 8
#include "port-test.h"

#include <fcntl.h>
#include <pcre2.h>
#include <pthread.h>
#include <spawn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* Pinned from the host's run of this program on the same release and
 * options; checked on both machines. */
#define PINNED_COMPILED 2557
#define PINNED_REFUSED 3443
#define PINNED_MATCHED 305

/* ---- counting allocator ---- */

static long live_blocks, all_blocks;
static pthread_mutex_t live_lock = PTHREAD_MUTEX_INITIALIZER;

static void *count_malloc(size_t size, void *data) {
    (void)data;
    void *block = malloc(size);
    if (block) {
        pthread_mutex_lock(&live_lock);
        live_blocks++;
        all_blocks++;
        pthread_mutex_unlock(&live_lock);
    }
    return block;
}

static void count_free(void *block, void *data) {
    (void)data;
    if (block) {
        pthread_mutex_lock(&live_lock);
        live_blocks--;
        pthread_mutex_unlock(&live_lock);
    }
    free(block);
}

static pcre2_general_context *general;
static pcre2_compile_context *counted;

/* PATTERN compiled with OPTIONS in CONTEXT (or one counting its
 * allocations); its error and the error's place in ERROR and OFFSET. */
static pcre2_code *compile(const char *pattern, size_t length, uint32_t options, int *error, PCRE2_SIZE *offset,
                           pcre2_compile_context *context) {
    int e = 0;
    PCRE2_SIZE o = 0;
    pcre2_code *code = pcre2_compile((PCRE2_SPTR)pattern, length, options, &e, &o, context ? context : counted);
    if (error)
        *error = e;
    if (offset)
        *offset = o;
    return code;
}

/* ---- 1. upstream's suite ---- */

static int file_equal(const char *a, const char *b) {
    FILE *fa = fopen(a, "rb"), *fb = fopen(b, "rb");
    int same = fa && fb;
    while (same) {
        int ca = getc(fa), cb = getc(fb);
        if (ca != cb)
            same = 0;
        if (ca == EOF || cb == EOF)
            break;
    }
    if (fa)
        fclose(fa);
    if (fb)
        fclose(fb);
    return same;
}

/* Runs ARGS (NULL-ended, the program first, found in this directory),
 * its standard output appended to OUT; gives its exit code, or -1 if
 * it did not start or did not exit. */
static int run(char *const args[], const char *out) {
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, out, O_WRONLY | O_CREAT | O_APPEND, 0644);
    char path[64];
    snprintf(path, sizeof path, "./%s", args[0]);
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, environ) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

struct upstream_test {
    const char *input, *expected, *option;
};

/* RunTest's list for an 8-bit, Unicode build without JIT, link size 2
 * (test 3 needs a French locale, which TheTaaJ lacks; 11-13 are the
 * 16- and 32-bit libraries'; 17 is the JIT's; 23 is for \C disabled;
 * 28 and 29 for EBCDIC). */
static const struct upstream_test upstream[] = {
    {"testinput1", "testoutput1", NULL},     {"testinput2", "testoutput2", NULL},
    {"testinput4", "testoutput4", NULL},     {"testinput5", "testoutput5", NULL},
    {"testinput6", "testoutput6", NULL},     {"testinput7", "testoutput7", NULL},
    {"testinput8", "testoutput8-8-2", NULL}, {"testinput9", "testoutput9", NULL},
    {"testinput10", "testoutput10", NULL},   {"testinput14", "testoutput14-8", NULL},
    {"testinput15", "testoutput15", NULL},   {"testinput16", "testoutput16", NULL},
    {"testinput18", "testoutput18", NULL},   {"testinput19", "testoutput19", NULL},
    {"testinput20", "testoutput20", NULL},   {"testinput21", "testoutput21", NULL},
    {"testinput21", "testoutput21", "-dfa"}, {"testinput22", "testoutput22-8", NULL},
    {"testinput24", "testoutput24", NULL},   {"testinput25", "testoutput25", NULL},
    {"testinput26", "testoutput26", NULL},   {"testinput27", "testoutput27", NULL},
};

static void upstream_suite(void) {
    for (size_t i = 0; i < sizeof upstream / sizeof upstream[0]; i++) {
        const struct upstream_test *t = &upstream[i];
        char out[64];
        snprintf(out, sizeof out, "out-%s%s", t->expected, t->option ? t->option : "");
        unlink(out);
        char *args[8];
        int n = 0;
        args[n++] = "pcre2test";
        args[n++] = "-q";
        args[n++] = "-8";
        if (t->option)
            args[n++] = (char *)t->option;
        args[n++] = (char *)t->input;
        args[n++] = out;
        args[n] = NULL;
        int code = run(args, "out-stdout");
        if (code == 0 && strcmp(t->input, "testinput2") == 0) {
            /* RunTest appends the error texts to test 2's output. */
            char *errors[] = {"pcre2test", "-q", "-8", "-error", "-80,-62,-2,-1,0,100,101,191,300", NULL};
            code = run(errors, out);
        }
        int same = code == 0 && file_equal(out, t->expected);
        check(code == 0);
        if (!check(same))
            printf("pcre2-test: upstream %s %s gave %d, or its output differs from %s\n", t->input,
                   t->option ? t->option : "", code, t->expected);
        unlink(out);
    }
    char *unit[] = {"pcre2test", "-8", "-unittest", NULL};
    check(run(unit, "out-stdout") == 0);
    char *heap[] = {"pcre2test", "-8", "testinputheap", NULL};
    check(run(heap, "out-stdout") == 0);
    char *missing[] = {"pcre2test", "-8", "reallydoesnotexist", NULL};
    check(run(missing, "out-stdout") == 1);
    char *posix[] = {"pcre2posix_test", NULL};
    check(run(posix, "out-stdout") == 0);
    unlink("out-stdout");
}

/* ---- 2. the build ---- */

static void build(void) {
    uint32_t value = 99;
    check(pcre2_config(PCRE2_CONFIG_JIT, &value) == 0 && value == 0);
    check(pcre2_config(PCRE2_CONFIG_UNICODE, &value) == 0 && value == 1);
    check(pcre2_config(PCRE2_CONFIG_NEWLINE, &value) == 0 && value == PCRE2_NEWLINE_LF);
    check(pcre2_config(PCRE2_CONFIG_LINKSIZE, &value) == 0 && value == 2);
    check(pcre2_config(PCRE2_CONFIG_MATCHLIMIT, &value) == 0 && value == 10000000);
    check(pcre2_config(PCRE2_CONFIG_DEPTHLIMIT, &value) == 0 && value == 10000000);
    check(pcre2_config(PCRE2_CONFIG_HEAPLIMIT, &value) == 0 && value == 20000000);
    check(pcre2_config(PCRE2_CONFIG_PARENSLIMIT, &value) == 0 && value == 250);
    char version[64];
    check(pcre2_config(PCRE2_CONFIG_VERSION, version) > 0 && strncmp(version, "10.50 ", 6) == 0);
    /* The JIT refuses, as GRegex's G_REGEX_OPTIMIZE expects (it falls
     * back to the interpreter on PCRE2_ERROR_JIT_BADOPTION). */
    pcre2_code *code = compile("a+b", PCRE2_ZERO_TERMINATED, PCRE2_UTF, NULL, NULL, NULL);
    check(code != NULL);
    check(code && pcre2_jit_compile(code, PCRE2_JIT_COMPLETE) == PCRE2_ERROR_JIT_BADOPTION);
    pcre2_code_free(code);
}

/* ---- 3. known answers ---- */

/* The first match of PATTERN in SUBJECT: gives pcre2_match's answer,
 * the match's start and end in START and END. */
static int first_match(const char *pattern, uint32_t options, const char *subject, size_t length, PCRE2_SIZE *start,
                       PCRE2_SIZE *end) {
    pcre2_code *code = compile(pattern, PCRE2_ZERO_TERMINATED, options, NULL, NULL, NULL);
    if (!code)
        return -1000;
    pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
    int rc = md ? pcre2_match(code, (PCRE2_SPTR)subject, length, 0, 0, md, NULL) : -1001;
    *start = *end = 9999;
    if (rc > 0) {
        PCRE2_SIZE *ov = pcre2_get_ovector_pointer(md);
        *start = ov[0];
        *end = ov[1];
    }
    pcre2_match_data_free(md);
    pcre2_code_free(code);
    return rc;
}

static void known_answers(void) {
    PCRE2_SIZE s = 0, e = 0;
    /* GRegex compiles with PCRE2_UTF and adds PCRE2_UCP. */
    const uint32_t glib = PCRE2_UTF | PCRE2_UCP;
    /* Unicode classes and properties, by character. */
    const char *greek = "abc \xce\xb1\xce\xb2\xce\xb3 def";
    check(first_match("\\p{Greek}+", glib, greek, strlen(greek), &s, &e) == 1 && s == 4 && e == 10);
    check(first_match("\\w+", glib, "\xc3\xa9t\xc3\xa9!", 6, &s, &e) == 1 && s == 0 && e == 5);
    check(first_match("\\w+", PCRE2_UTF, "\xc3\xa9t\xc3\xa9!", 6, &s, &e) == 1 && s == 2 && e == 3);
    check(first_match("\\d+", glib, "x\xd9\xa3\xd9\xa4y", 6, &s, &e) == 1 && s == 1 && e == 5);
    /* Caseless Unicode: sigma's three forms; the Kelvin sign is k. */
    check(first_match("\xcf\x83+", glib | PCRE2_CASELESS, "\xce\xa3\xcf\x82\xcf\x83", 6, &s, &e) == 1 && s == 0 && e == 6);
    check(first_match("k", glib | PCRE2_CASELESS, "\xe2\x84\xaa", 3, &s, &e) == 1 && e == 3);
    check(first_match("k", glib, "\xe2\x84\xaa", 3, &s, &e) == PCRE2_ERROR_NOMATCH);
    /* . is one character, not one byte; \X one grapheme cluster. */
    check(first_match("^.$", glib, "\xf0\x9f\x98\x80", 4, &s, &e) == 1 && e == 4);
    check(first_match("^.$", 0, "\xf0\x9f\x98\x80", 4, &s, &e) == PCRE2_ERROR_NOMATCH);
    check(first_match("^\\X$", glib, "e\xcc\x81", 3, &s, &e) == 1 && e == 3);
    check(first_match("^\\X$", glib, "\xf0\x9f\x91\xa9\xe2\x80\x8d\xf0\x9f\x92\xbb", 11, &s, &e) == 1 && e == 11);
    /* Named groups. */
    pcre2_code *code = compile("(?<year>\\d{4})-(?<month>\\d\\d)", PCRE2_ZERO_TERMINATED, glib, NULL, NULL, NULL);
    if (check(code != NULL)) {
        pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
        check(pcre2_match(code, (PCRE2_SPTR) "on 2026-12-31", 13, 0, 0, md, NULL) == 3);
        check(pcre2_substring_number_from_name(code, (PCRE2_SPTR) "month") == 2);
        check(pcre2_substring_number_from_name(code, (PCRE2_SPTR) "day") == PCRE2_ERROR_NOSUBSTRING);
        PCRE2_UCHAR buffer[16];
        PCRE2_SIZE size = sizeof buffer;
        check(pcre2_substring_copy_byname(md, (PCRE2_SPTR) "year", buffer, &size) == 0 && size == 4 &&
              memcmp(buffer, "2026", 4) == 0);
        size = 2;
        check(pcre2_substring_copy_byname(md, (PCRE2_SPTR) "year", buffer, &size) == PCRE2_ERROR_NOMEMORY);
        uint32_t count = 0;
        check(pcre2_pattern_info(code, PCRE2_INFO_NAMECOUNT, &count) == 0 && count == 2);
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    /* Newline conventions, as GRegex sets them in a compile context. */
    pcre2_compile_context *cc = pcre2_compile_context_create(general);
    check(cc != NULL && pcre2_set_newline(cc, PCRE2_NEWLINE_CRLF) == 0);
    code = compile("^b$", PCRE2_ZERO_TERMINATED, glib | PCRE2_MULTILINE, NULL, NULL, cc);
    if (check(code != NULL)) {
        pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
        check(pcre2_match(code, (PCRE2_SPTR) "a\r\nb\r\nc", 7, 0, 0, md, NULL) == 1 && pcre2_get_ovector_pointer(md)[0] == 3);
        check(pcre2_match(code, (PCRE2_SPTR) "a\nb\nc", 5, 0, 0, md, NULL) == PCRE2_ERROR_NOMATCH);
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    check(cc && pcre2_set_newline(cc, PCRE2_NEWLINE_ANY) == 0);
    code = compile("^b$", PCRE2_ZERO_TERMINATED, glib | PCRE2_MULTILINE, NULL, NULL, cc);
    if (check(code != NULL)) {
        pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
        /* U+2028 and U+0085 end lines too. */
        check(pcre2_match(code, (PCRE2_SPTR) "a\xe2\x80\xa8" "b\xc2\x85", 7, 0, 0, md, NULL) == 1 &&
              pcre2_get_ovector_pointer(md)[0] == 4);
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    pcre2_compile_context_free(cc);
    /* Partial matching (GRegex's G_REGEX_MATCH_PARTIAL_HARD and _SOFT). */
    code = compile("abc\\d{3}", PCRE2_ZERO_TERMINATED, glib, NULL, NULL, NULL);
    if (check(code != NULL)) {
        pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
        check(pcre2_match(code, (PCRE2_SPTR) "xxabc1", 6, 0, PCRE2_PARTIAL_HARD, md, NULL) == PCRE2_ERROR_PARTIAL &&
              pcre2_get_ovector_pointer(md)[0] == 2);
        check(pcre2_match(code, (PCRE2_SPTR) "xxabc123", 8, 0, PCRE2_PARTIAL_SOFT, md, NULL) == 1);
        check(pcre2_match(code, (PCRE2_SPTR) "xxabd", 5, 0, PCRE2_PARTIAL_SOFT, md, NULL) == PCRE2_ERROR_NOMATCH);
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    /* DFA matching: every match at the first place, longest first (a+
     * not made possessive, as PCRE2 would by itself). */
    code = compile("a+", PCRE2_ZERO_TERMINATED, glib | PCRE2_NO_AUTO_POSSESS, NULL, NULL, NULL);
    if (check(code != NULL)) {
        pcre2_match_data *md = pcre2_match_data_create(10, general);
        int workspace[100];
        check(pcre2_dfa_match(code, (PCRE2_SPTR) "baaa", 4, 0, 0, md, NULL, workspace, 100) == 3);
        PCRE2_SIZE *ov = pcre2_get_ovector_pointer(md);
        check(ov[0] == 1 && ov[1] == 4 && ov[2] == 1 && ov[3] == 3 && ov[4] == 1 && ov[5] == 2);
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    /* Substitution, global, with group references; and a buffer too
     * small, refused. */
    code = compile("(\\w+)@(\\w+)", PCRE2_ZERO_TERMINATED, glib, NULL, NULL, NULL);
    if (check(code != NULL)) {
        PCRE2_UCHAR out[64];
        PCRE2_SIZE length = sizeof out;
        int rc = pcre2_substitute(code, (PCRE2_SPTR) "a@b c@d", 7, 0, PCRE2_SUBSTITUTE_GLOBAL, NULL, NULL,
                                  (PCRE2_SPTR) "$2@$1", 5, out, &length);
        check(rc == 2 && length == 7 && memcmp(out, "b@a d@c", 7) == 0);
        length = 3;
        rc = pcre2_substitute(code, (PCRE2_SPTR) "a@b c@d", 7, 0, PCRE2_SUBSTITUTE_GLOBAL, NULL, NULL,
                              (PCRE2_SPTR) "$2@$1", 5, out, &length);
        check(rc == PCRE2_ERROR_NOMEMORY);
        pcre2_code_free(code);
    }
    /* A compile error names its place, and its message. */
    int error = 0;
    PCRE2_SIZE offset = 0;
    check(compile("ab(c", PCRE2_ZERO_TERMINATED, glib, &error, &offset, NULL) == NULL && error == 114 && offset == 4);
    PCRE2_UCHAR message[128];
    check(pcre2_get_error_message(114, message, sizeof message) > 0 && strstr((char *)message, "missing closing") != NULL);
    check(pcre2_get_error_message(114, message, 4) == PCRE2_ERROR_NOMEMORY);
}

/* ---- 4. hostile input ---- */

static void limits(void) {
    /* Catastrophic backtracking: (a+)+$ on 30 a's and a b would take
     * 2^30 paths. A match limit stops it, and so does the build's
     * default (10 000 000), well before. */
    char subject[64];
    memset(subject, 'a', 30);
    subject[30] = 'b';
    pcre2_code *code = compile("(a+)+$", PCRE2_ZERO_TERMINATED, PCRE2_UTF | PCRE2_UCP, NULL, NULL, NULL);
    if (!check(code != NULL))
        return;
    pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
    pcre2_match_context *mc = pcre2_match_context_create(general);
    check(pcre2_set_match_limit(mc, 100000) == 0);
    check(pcre2_match(code, (PCRE2_SPTR)subject, 31, 0, 0, md, mc) == PCRE2_ERROR_MATCHLIMIT);
    check(pcre2_match(code, (PCRE2_SPTR)subject, 31, 0, 0, md, NULL) == PCRE2_ERROR_MATCHLIMIT);
    /* The same on a shorter subject finishes: no match, not a limit. */
    check(pcre2_match(code, (PCRE2_SPTR)subject + 20, 11, 0, 0, md, mc) == PCRE2_ERROR_NOMATCH);
    pcre2_match_data_free(md);
    pcre2_code_free(code);
    /* The depth and heap limits, on a recursion one level per
     * character. */
    pcre2_code *rec = compile("^(a(?1)?)$", PCRE2_ZERO_TERMINATED, 0, NULL, NULL, NULL);
    check(rec != NULL);
    static char many[4001];
    memset(many, 'a', 4000);
    md = pcre2_match_data_create(4, general);
    check(pcre2_set_match_limit(mc, 10000000) == 0 && pcre2_set_depth_limit(mc, 100) == 0);
    check(rec && pcre2_match(rec, (PCRE2_SPTR)many, 4000, 0, 0, md, mc) == PCRE2_ERROR_DEPTHLIMIT);
    check(pcre2_set_depth_limit(mc, 10000000) == 0);
    check(rec && pcre2_match(rec, (PCRE2_SPTR)many, 4000, 0, 0, md, mc) == 2);
    /* The heap limit on fresh match data (match data keeps the frames
     * a match grew, and the limit counts growth). */
    pcre2_match_data_free(md);
    md = pcre2_match_data_create(4, general);
    check(pcre2_set_heap_limit(mc, 16) == 0);
    check(rec && pcre2_match(rec, (PCRE2_SPTR)many, 4000, 0, 0, md, mc) == PCRE2_ERROR_HEAPLIMIT);
    /* DFA: its recursion is on the C stack, one level per character
     * here, and only the depth limit bounds it (without one, 4000 a's
     * take about 2 MB of stack before PCRE2's own workspace runs out):
     * with a limit of 1000 it is refused. */
    static int workspace[1000];
    check(pcre2_set_heap_limit(mc, 20000000) == 0 && pcre2_set_depth_limit(mc, 1000) == 0);
    check(rec && pcre2_dfa_match(rec, (PCRE2_SPTR)many, 4000, 0, 0, md, mc, workspace, 1000) == PCRE2_ERROR_DEPTHLIMIT);
    pcre2_match_data_free(md);
    pcre2_code_free(rec);
    /* DFA: the caller's workspace too small (20 ints keep three states
     * per list) is refused, not overrun; 1000 is enough. */
    pcre2_code *states = compile("(?:a|aa)*b", PCRE2_ZERO_TERMINATED, 0, NULL, NULL, NULL);
    md = pcre2_match_data_create(4, general);
    memset(subject, 'a', 40);
    subject[40] = 'b';
    check(states && pcre2_dfa_match(states, (PCRE2_SPTR)subject, 41, 0, 0, md, NULL, workspace, 20) == PCRE2_ERROR_DFA_WSSIZE);
    check(states && pcre2_dfa_match(states, (PCRE2_SPTR)subject, 41, 0, 0, md, NULL, workspace, 1000) == 1);
    pcre2_match_data_free(md);
    pcre2_code_free(states);
    pcre2_match_context_free(mc);
    /* Nesting past the build's limit (250), and within it. */
    static char nest[1024];
    int n = 0;
    for (int i = 0; i < 300; i++)
        nest[n++] = '(';
    nest[n++] = 'a';
    for (int i = 0; i < 300; i++)
        nest[n++] = ')';
    int error = 0;
    check(compile(nest, (size_t)n, 0, &error, NULL, NULL) == NULL && error == 119);
    pcre2_code *ok = compile(nest + 60, (size_t)(n - 120), 0, &error, NULL, NULL);
    check(ok != NULL);
    pcre2_code_free(ok);
    /* A compile context's own lower limits: nesting, and the pattern's
     * length. */
    pcre2_compile_context *cc = pcre2_compile_context_create(general);
    check(cc && pcre2_set_parens_nest_limit(cc, 10) == 0 && pcre2_set_max_pattern_length(cc, 100) == 0);
    check(cc && compile(nest + 280, 41, 0, &error, NULL, cc) == NULL && error == 119);
    check(cc && compile(nest, (size_t)n, 0, &error, NULL, cc) == NULL && error == 188);
    pcre2_compile_context_free(cc);
}

struct utf_case {
    const char *bytes;
    size_t length;
    int error;
};

/* One or more of each UTF-8 error class PCRE2 reports. */
static const struct utf_case utf_cases[] = {
    {"\xc3", 1, PCRE2_ERROR_UTF8_ERR1},                  /* one byte missing at the end */
    {"\xe2\x82", 2, PCRE2_ERROR_UTF8_ERR1},
    {"\xf0\x9f\x98", 3, PCRE2_ERROR_UTF8_ERR1},
    {"\xf0\x9f", 2, PCRE2_ERROR_UTF8_ERR2},              /* two missing */
    {"\xf0", 1, PCRE2_ERROR_UTF8_ERR3},                  /* three missing */
    {"\xc3(", 2, PCRE2_ERROR_UTF8_ERR6},                 /* second byte not 10xxxxxx */
    {"\xe2(\xa1", 3, PCRE2_ERROR_UTF8_ERR6},
    {"\xe2\x82(", 3, PCRE2_ERROR_UTF8_ERR7},             /* third byte */
    {"\xf0\x9f\x98(", 4, PCRE2_ERROR_UTF8_ERR8},         /* fourth byte */
    {"\xf8\x88\x80\x80\x80", 5, PCRE2_ERROR_UTF8_ERR11}, /* a five-byte form */
    {"\xfc\x84\x80\x80\x80\x80", 6, PCRE2_ERROR_UTF8_ERR12},
    {"\xf4\x90\x80\x80", 4, PCRE2_ERROR_UTF8_ERR13},     /* past U+10FFFF */
    {"\xed\xa0\x80", 3, PCRE2_ERROR_UTF8_ERR14},         /* a surrogate */
    {"\xed\xbf\xbf", 3, PCRE2_ERROR_UTF8_ERR14},
    {"\xc0\xaf", 2, PCRE2_ERROR_UTF8_ERR15},             /* overlong forms */
    {"\xc1\xbf", 2, PCRE2_ERROR_UTF8_ERR15},
    {"\xe0\x80\xaf", 3, PCRE2_ERROR_UTF8_ERR16},
    {"\xf0\x80\x80\xaf", 4, PCRE2_ERROR_UTF8_ERR17},
    {"\x80", 1, PCRE2_ERROR_UTF8_ERR20},                 /* a lone continuation byte */
    {"\xbf", 1, PCRE2_ERROR_UTF8_ERR20},
    {"\xfe", 1, PCRE2_ERROR_UTF8_ERR21},                 /* never in UTF-8 */
    {"\xff", 1, PCRE2_ERROR_UTF8_ERR21},
};

static void utf8(void) {
    pcre2_code *code = compile("x", PCRE2_ZERO_TERMINATED, PCRE2_UTF, NULL, NULL, NULL);
    if (!check(code != NULL))
        return;
    pcre2_match_data *md = pcre2_match_data_create(2, general);
    for (size_t i = 0; i < sizeof utf_cases / sizeof utf_cases[0]; i++) {
        const struct utf_case *c = &utf_cases[i];
        char subject[16] = "ab";
        memcpy(subject + 2, c->bytes, c->length);
        int rc = pcre2_match(code, (PCRE2_SPTR)subject, c->length + 2, 0, 0, md, NULL);
        if (!check(rc == c->error))
            printf("pcre2-test: UTF-8 case %zu gave %d, expected %d\n", i, rc, c->error);
        /* The bad character's place. */
        check(pcre2_get_startchar(md) == 2);
        /* The same bytes in a pattern are refused, at their place. */
        int error = 0;
        PCRE2_SIZE offset = 99;
        pcre2_code *bad = compile(subject, c->length + 2, PCRE2_UTF, &error, &offset, NULL);
        if (!check(bad == NULL && error == c->error && offset == 2))
            printf("pcre2-test: UTF-8 pattern case %zu gave %d at %zu\n", i, error, (size_t)offset);
        pcre2_code_free(bad);
    }
    /* The boundaries are valid: U+007F, U+0080, U+07FF, U+0800, U+FFFF,
     * U+10000, U+10FFFF, and U+FFFE (a noncharacter, valid UTF-8). */
    const char valid[] = "\x7f\xc2\x80\xdf\xbf\xe0\xa0\x80\xef\xbf\xbf\xf0\x90\x80\x80\xf4\x8f\xbf\xbf\xef\xbf\xbe";
    check(pcre2_match(code, (PCRE2_SPTR)valid, sizeof valid - 1, 0, 0, md, NULL) == PCRE2_ERROR_NOMATCH);
    /* A start offset inside a character is refused. */
    check(pcre2_match(code, (PCRE2_SPTR) "\xc3\xa9x", 3, 1, 0, md, NULL) == PCRE2_ERROR_BADUTFOFFSET);
    /* Without UTF, the same bytes are plain bytes. */
    pcre2_code *bytes = compile("\\xff", PCRE2_ZERO_TERMINATED, 0, NULL, NULL, NULL);
    check(bytes && pcre2_match(bytes, (PCRE2_SPTR) "ab\xff", 3, 0, 0, md, NULL) == 1);
    pcre2_code_free(bytes);
    pcre2_match_data_free(md);
    pcre2_code_free(code);
}

static uint64_t rng = 0x9e3779b97f4a7c15u;
static uint32_t next(void) {
    rng ^= rng << 13;
    rng ^= rng >> 7;
    rng ^= rng << 17;
    return (uint32_t)(rng >> 16);
}

static const char *const seeds[] = {
    "(a|b)*c", "^(?:\\d{1,3}\\.){3}\\d{1,3}$", "(?<n>\\w+)\\s+\\k<n>", "(?i)\\p{L}+\\X*", "a(?=b)c?(?!d)",
    "(?(1)a|b)(x)?", "[[:alpha:]\\x{100}-\\x{2FF}]+", "(a+)+$", "(?R)?a", "\\b\\w+(?:'\\w+)?\\b",
    "(?>a+)b", "x{2,5}?y", "(*UTF)\\N{U+263A}", "(?|(a)|(b))\\1", "(?:(?<=ab)c|d)+", "\\Qa.b\\E+",
};

static void random_patterns(void) {
    static const char alphabet[] = "()[]{}|*+?^$.\\-:,=!<>#'0123456789abcdxyzPpQEKRgkNuX\xc3\xa9\xe2\x80\xa8\xff\x80";
    static const char letters[] = "aabbcdxy0123 .\xc3\xa9\n";
    pcre2_match_context *mc = pcre2_match_context_create(general);
    check(mc && pcre2_set_match_limit(mc, 20000) == 0 && pcre2_set_depth_limit(mc, 1000) == 0 &&
          pcre2_set_heap_limit(mc, 1024) == 0);
    int compiled = 0, matched = 0, refused = 0, wrong = 0;
    char pattern[96], subject[128];
    for (int round = 0; round < 6000; round++) {
        const char *seed = seeds[next() % (sizeof seeds / sizeof seeds[0])];
        size_t length = strlen(seed);
        memcpy(pattern, seed, length);
        int edits = 1 + (int)(next() % 4);
        for (int i = 0; i < edits; i++) {
            size_t at = next() % (length + 1);
            uint32_t kind = next() % 3;
            char c = alphabet[next() % (sizeof alphabet - 1)];
            if (kind == 0 && length < sizeof pattern - 1) {
                memmove(pattern + at + 1, pattern + at, length - at);
                pattern[at] = c;
                length++;
            } else if (kind == 1 && at < length) {
                pattern[at] = c;
            } else if (at < length) {
                memmove(pattern + at, pattern + at + 1, length - at - 1);
                length--;
            }
        }
        uint32_t options = (next() & 1) ? PCRE2_UTF | PCRE2_UCP : 0;
        if (next() & 1)
            options |= PCRE2_CASELESS;
        size_t slen = next() % sizeof subject;
        for (size_t i = 0; i < slen; i++)
            subject[i] = letters[next() % (sizeof letters - 1)];
        pcre2_code *code = compile(pattern, length, options, NULL, NULL, NULL);
        if (!code) {
            refused++;
            continue;
        }
        compiled++;
        pcre2_match_data *md = pcre2_match_data_create_from_pattern(code, general);
        int rc = pcre2_match(code, (PCRE2_SPTR)subject, slen, 0, 0, md, mc);
        int workspace[200];
        int rd = pcre2_dfa_match(code, (PCRE2_SPTR)subject, slen, 0, 0, md, mc, workspace, 200);
        if (rc >= 0)
            matched++;
        /* An answer is a count or one of PCRE2's errors, never more
         * groups than the pattern has. */
        uint32_t groups = 0;
        pcre2_pattern_info(code, PCRE2_INFO_CAPTURECOUNT, &groups);
        if (rc < -80 || rd < -80 || rc > (int)groups + 1) {
            wrong++;
            printf("pcre2-test: random round %d gave %d and %d\n", round, rc, rd);
        }
        pcre2_match_data_free(md);
        pcre2_code_free(code);
    }
    pcre2_match_context_free(mc);
    printf("pcre2-test: random patterns: %d compiled, %d refused, %d matched\n", compiled, refused, matched);
    check(wrong == 0);
    check(compiled == PINNED_COMPILED && refused == PINNED_REFUSED && matched == PINNED_MATCHED);
}

/* ---- 5. threads ---- */

static pcre2_code *shared_code;

static void *matcher(void *arg) {
    long id = (long)arg, good = 0;
    pcre2_match_data *md = pcre2_match_data_create_from_pattern(shared_code, general);
    if (!md)
        return (void *)0;
    char subject[64], number[16];
    for (int i = 0; i < 2000; i++) {
        int len = snprintf(subject, sizeof subject, "thread %ld item %d \xce\xb1\xce\xb2 end", id, i);
        int rc = pcre2_match(shared_code, (PCRE2_SPTR)subject, (size_t)len, 0, 0, md, NULL);
        PCRE2_SIZE *ov = pcre2_get_ovector_pointer(md);
        int nlen = snprintf(number, sizeof number, "%d", i);
        if (rc == 3 && ov[3] - ov[2] == (PCRE2_SIZE)nlen && memcmp(subject + ov[2], number, (size_t)nlen) == 0 &&
            ov[5] - ov[4] == 4)
            good++;
    }
    pcre2_match_data_free(md);
    return (void *)good;
}

static void threads(void) {
    shared_code = compile("item (\\d+) (\\p{Greek}+)", PCRE2_ZERO_TERMINATED, PCRE2_UTF | PCRE2_UCP, NULL, NULL, NULL);
    if (!check(shared_code != NULL))
        return;
    pthread_t t[4];
    int started = 0;
    for (long i = 0; i < 4; i++)
        started += pthread_create(&t[started], NULL, matcher, (void *)i) == 0;
    check(started == 4);
    for (int i = 0; i < started; i++) {
        void *good = NULL;
        check(pthread_join(t[i], &good) == 0 && (long)good == 2000);
    }
    pcre2_code_free(shared_code);
}

int main(void) {
    port_start();
    upstream_suite();
    general = pcre2_general_context_create(count_malloc, count_free, NULL);
    counted = general ? pcre2_compile_context_create(general) : NULL;
    if (!check(general != NULL && counted != NULL))
        return port_done();
    build();
    known_answers();
    limits();
    utf8();
    random_patterns();
    threads();
    pcre2_compile_context_free(counted);
    pcre2_general_context_free(general);
    check(all_blocks > 1000 && live_blocks == 0);
    return port_done();
}
