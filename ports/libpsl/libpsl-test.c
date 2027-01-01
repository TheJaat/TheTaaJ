/* libpsl-test.c - libpsl 0.23.3 on TheTaaJ (webkit-1: libsoup's cookie
 * and site decisions; ports/libpsl/UPSTREAM), with the Public Suffix
 * List built in from publicsuffix/list at one commit.
 *
 *   1. The built-in list is the pinned one: its SHA-1, time and name, and
 *      its rule counts against the list file on the disk.
 *   2. Nothing loads: psl_latest gives the built-in list even with a
 *      newer public_suffix_list.dat in the working directory holding a
 *      rule of its own (upstream loads that file), psl_load_file opens
 *      nothing, psl_builtin_outdated looks at nothing.
 *   3. The list's own test vectors (tests/tests.txt at the same commit),
 *      hosts lowercased as WebKit does before asking; every rule of the
 *      list (normal, wildcard, exception) as a suffix of its section (not
 *      of the other) and names under it as registrable domains.
 *   4. IDN: suffixes and hosts in UTF-8 and in punycode give the same
 *      answers, with no IDNA library at run time.
 *   5. libsoup's decisions, copied from soup-tld.c and
 *      soup-cookie-jar.c: a cookie for a public suffix refused, the base
 *      domain, first or third party; and psl_is_cookie_domain_acceptable.
 *   6. Hostile input: NULL, empty, dots, 300 labels, 100 KB hosts,
 *      random bytes; psl_load_fp on hostile list and DAFSA streams.
 *   7. upstream's five tests, each in a child program, on the same list.
 *
 * tools/build-libpsl.sh defines PSL_SHA1 and PSL_FILE_TIME from the
 * pinned list; LIBPSL_TEST_HOST builds it on the host (no part 7). */
#define PORT_TEST "libpsl-test"
#include <libpsl.h>

#include <fcntl.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include "port-test.h"

#ifndef FUZZ_ROUNDS
#define FUZZ_ROUNDS 20000
#endif

static const psl_ctx_t *builtin;

static uint32_t seed = 0x2545f491;

static uint32_t next_random(void) {
    seed ^= seed << 13;
    seed ^= seed >> 17;
    seed ^= seed << 5;
    return seed;
}

static char *read_all(const char *name) {
    FILE *f = fopen(name, "rb");
    if (!f)
        return NULL;
    size_t room = 1 << 16, n = 0, got;
    char *text = malloc(room + 1);
    while (text && (got = fread(text + n, 1, room - n, f)) > 0) {
        n += got;
        if (n == room) {
            char *bigger = realloc(text, room * 2 + 1);
            if (!bigger) {
                free(text);
                text = NULL;
                break;
            }
            text = bigger;
            room *= 2;
        }
    }
    fclose(f);
    if (text)
        text[n] = 0;
    return text;
}

static int write_all(const char *name, const char *text, size_t length) {
    FILE *f = fopen(name, "wb");
    if (!f)
        return 0;
    int ok = fwrite(text, 1, length, f) == length;
    return fclose(f) == 0 && ok;
}

static int same(const char *a, const char *b) {
    return (!a && !b) || (a && b && strcmp(a, b) == 0);
}

/* ---- part 1: the pinned list ---- */

struct rule {
    char *text;
    int type; /* PSL_TYPE_ICANN or PSL_TYPE_PRIVATE */
};

#define RULE_ROOM 30000
static struct rule rules[RULE_ROOM];
static int rule_count, exceptions, wildcards;

/* The list file's rules, each line's first word, by section. */
static void read_rules(void) {
    char *text = read_all("public_suffix_list.dat");
    if (!check(text != NULL))
        return;
    int type = PSL_TYPE_ICANN;
    for (char *line = strtok(text, "\n"); line; line = strtok(NULL, "\n")) {
        if (strstr(line, "===BEGIN PRIVATE DOMAINS==="))
            type = PSL_TYPE_PRIVATE;
        if (line[0] == '/' || line[0] == ' ' || line[0] == '\t' || line[0] == '\r')
            continue;
        line[strcspn(line, " \t\r")] = 0;
        if (rule_count == RULE_ROOM) {
            check(!"more rules than RULE_ROOM");
            break;
        }
        rules[rule_count].text = strdup(line);
        rules[rule_count].type = type;
        rule_count++;
        if (line[0] == '!')
            exceptions++;
        else if (line[0] == '*')
            wildcards++;
    }
    free(text);
}

static void part_pinned(void) {
    check(strcmp(psl_get_version(), "0.23.3 (no IDNA support)") == 0);
    check(strcmp(psl_builtin_sha1sum(), PSL_SHA1) == 0);
    check(psl_builtin_file_time() == (time_t)PSL_FILE_TIME);
    check(strcmp(psl_builtin_filename(), "public_suffix_list.dat") == 0);
    read_rules();
    check(rule_count > 10000);
    if (!check(psl_suffix_count(builtin) == rule_count - exceptions &&
               psl_suffix_exception_count(builtin) == exceptions && psl_suffix_wildcard_count(builtin) == wildcards))
        printf("  built in: %d suffixes, %d exceptions, %d wildcards; the file: %d rules, %d exceptions, %d wildcards\n",
            psl_suffix_count(builtin), psl_suffix_exception_count(builtin), psl_suffix_wildcard_count(builtin),
            rule_count, exceptions, wildcards);
}

/* ---- part 2: nothing loads ---- */

static void part_no_loading(void) {
    /* A list of the built-in file's name in the working directory, newer
     * than the built-in data, making "example.com" a public suffix:
     * upstream's psl_latest loads it. */
    const char *fake = "com\nexample.com\n";
    check(rename("public_suffix_list.dat", "public_suffix_list.real") == 0);
    check(write_all("public_suffix_list.dat", fake, strlen(fake)));
    struct stat st;
    check(stat("public_suffix_list.dat", &st) == 0 && st.st_mtime > psl_builtin_file_time());

    psl_ctx_t *latest = psl_latest(NULL);
    check(latest == builtin);
    check(!psl_is_public_suffix(latest, "example.com"));
    psl_free(latest);
    latest = psl_latest("public_suffix_list.dat");
    check(latest == builtin);
    psl_free(latest);
    check(psl_load_file("public_suffix_list.dat") == NULL);
    check(psl_builtin_outdated() == 0);
    check(strcmp(psl_dist_filename(), "") == 0);

    /* The same file given as a stream the program opened itself is
     * parsed: psl_load_fp is the caller's choice. */
    FILE *f = fopen("public_suffix_list.dat", "rb");
    psl_ctx_t *own = f ? psl_load_fp(f) : NULL;
    if (f)
        fclose(f);
    check(own != NULL && psl_is_public_suffix(own, "example.com"));
    psl_free(own);

    check(remove("public_suffix_list.dat") == 0);
    check(rename("public_suffix_list.real", "public_suffix_list.dat") == 0);
}

/* ---- part 3: the list's vectors and every rule ---- */

static void lower_ascii(char *s) {
    for (; *s; s++)
        if (*s >= 'A' && *s <= 'Z')
            *s = (char)(*s - 'A' + 'a');
}

static int is_exception(const char *name) {
    for (int j = 0; j < rule_count; j++)
        if (rules[j].text[0] == '!' && strcmp(rules[j].text + 1, name) == 0)
            return 1;
    return 0;
}

static void part_vectors(void) {
    char *text = read_all("tests.txt");
    if (!check(text != NULL))
        return;
    int vectors = 0, wrong = 0;
    for (char *line = strtok(text, "\n"); line; line = strtok(NULL, "\n")) {
        char domain[256], expected[256];
        if (line[0] == '/' || sscanf(line, "%255s %255s", domain, expected) != 2)
            continue;
        vectors++;
        const char *input = strcmp(domain, "null") == 0 ? NULL : domain;
        const char *want = strcmp(expected, "null") == 0 ? NULL : expected;
        if (input)
            lower_ascii(domain);
        const char *got = psl_registrable_domain(builtin, input);
        if (!same(got, want)) {
            wrong++;
            printf("  tests.txt: %s gave %s, not %s\n", input ? input : "null", got ? got : "null",
                want ? want : "null");
        }
    }
    free(text);
    check(vectors == 78);
    check(wrong == 0);

    /* Every rule: a suffix of its own section and of no other, and
     * names under it registrable. */
    int bad = 0;
    char name[600];
    for (int i = 0; i < rule_count; i++) {
        const char *r = rules[i].text;
        int type = rules[i].type, other = type == PSL_TYPE_ICANN ? PSL_TYPE_PRIVATE : PSL_TYPE_ICANN;
        int was = bad;
        if (r[0] == '!') {
            /* !www.ck: www.ck is registrable, not a suffix. */
            if (psl_is_public_suffix2(builtin, r + 1, PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE) ||
                !same(psl_registrable_domain(builtin, r + 1), r + 1))
                bad++;
        } else if (r[0] == '*' && r[1] == '.') {
            /* *.ck: y.ck a suffix of its section, z.y.ck registrable. */
            snprintf(name, sizeof name, "y.%s", r + 2);
            if (!psl_is_public_suffix2(builtin, name, type | PSL_TYPE_NO_STAR_RULE))
                bad++;
            snprintf(name, sizeof name, "z.y.%s", r + 2);
            if (!same(psl_registrable_domain(builtin, name), name))
                bad++;
        } else {
            snprintf(name, sizeof name, "x.%s", r);
            if (!psl_is_public_suffix2(builtin, r, type | PSL_TYPE_NO_STAR_RULE))
                bad++;
            /* Not a suffix of the other section, unless listed there too
             * (a TLD is one of both by the star rule: left out). */
            int in_other = 0;
            for (int j = 0; j < rule_count && !in_other; j++)
                in_other = rules[j].type == other && strcmp(rules[j].text, r) == 0;
            if (!in_other && strchr(r, '.') && psl_is_public_suffix2(builtin, r, other | PSL_TYPE_NO_STAR_RULE))
                bad++;
            /* x.RULE is registrable unless a wildcard over RULE makes it
             * a suffix too (and no exception takes it back). */
            if (!psl_is_public_suffix2(builtin, name, PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE) &&
                !same(psl_registrable_domain(builtin, name), name))
                bad++;
        }
        if (bad != was && bad <= 5)
            printf("  rule %s answered wrong\n", r);
    }
    if (!check(bad == 0))
        printf("  %d rule checks wrong\n", bad);
    check(is_exception("city.kawasaki.jp"));
    /* A suffix of one section is not one of the other. */
    check(psl_is_public_suffix2(builtin, "github.io", PSL_TYPE_PRIVATE | PSL_TYPE_NO_STAR_RULE));
    check(!psl_is_public_suffix2(builtin, "github.io", PSL_TYPE_ICANN | PSL_TYPE_NO_STAR_RULE));
    check(psl_is_public_suffix2(builtin, "co.uk", PSL_TYPE_ICANN | PSL_TYPE_NO_STAR_RULE));
    check(!psl_is_public_suffix2(builtin, "co.uk", PSL_TYPE_PRIVATE | PSL_TYPE_NO_STAR_RULE));
    /* The star rule: an unlisted TLD is a suffix only with it. */
    check(psl_is_public_suffix(builtin, "notatld"));
    check(!psl_is_public_suffix2(builtin, "notatld", PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE));
}

/* ---- part 4: IDN ---- */

static void part_idn(void) {
    /* Suffixes in the list, UTF-8 and punycode: each form a suffix, each
     * giving the registrable domain in its own form. */
    static const char *const pairs[][2] = {
        {"\xe5\x85\xac\xe5\x8f\xb8.cn", "xn--55qx5d.cn"}, /* 公司.cn */
        {"\xe4\xb8\xad\xe5\x9b\xbd", "xn--fiqs8s"},       /* 中国 */
        {"\xc3\xb8yer.no", "xn--yer-zna.no"},             /* øyer.no */
        {"\xd1\x80\xd1\x84", "xn--p1ai"},                 /* рф */
    };
    for (size_t i = 0; i < sizeof pairs / sizeof *pairs; i++) {
        for (int form = 0; form < 2; form++) {
            const char *suffix = pairs[i][form];
            char host[128], want[128];
            snprintf(host, sizeof host, "www.shishi.%s", suffix);
            snprintf(want, sizeof want, "shishi.%s", suffix);
            if (!check(psl_is_public_suffix2(builtin, suffix, PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE) &&
                       same(psl_registrable_domain(builtin, host), want)))
                printf("  IDN %zu, form %d: %s\n", i, form, suffix);
        }
    }
    /* 食狮.公司.cn, the list's own vector, in punycode as WebKit's URL
     * parser gives hosts. */
    check(same(psl_registrable_domain(builtin, "www.xn--85x722f.xn--55qx5d.cn"), "xn--85x722f.xn--55qx5d.cn"));
    check(psl_registrable_domain(builtin, "xn--55qx5d.cn") == NULL);
    /* Not lowercased at run time (no IDNA library): ØYER.no is not
     * øyer.no; ASCII is lowercased, other text refused. WebKit's hosts
     * are punycode, ASCII, lowercased before they are asked. */
    check(!psl_is_public_suffix2(builtin, "\xc3\x98yer.no", PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE));
    char *lower = NULL;
    check(psl_str_to_utf8lower("WWW.Example.COM", NULL, NULL, &lower) == PSL_SUCCESS && lower &&
          strcmp(lower, "www.example.com") == 0);
    psl_free_string(lower);
    lower = NULL;
    check(psl_str_to_utf8lower("\xc3\x98yer.no", "utf-8", NULL, &lower) != PSL_SUCCESS && lower == NULL);
}

/* ---- part 5: libsoup's decisions ---- */

/* soup_tld_domain_is_public_suffix (soup-tld.c). */
static int soup_is_public_suffix(const char *domain) {
    return psl_is_public_suffix2(psl_latest(NULL), domain, PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE);
}

enum { BASE_OK, NO_BASE, NOT_ENOUGH, INVALID };

/* soup_tld_get_base_domain_internal (soup-tld.c), less GLib's IP check
 * (no host here is an address) and its punycode check, which only
 * refuses hosts g_hostname_to_unicode cannot read (every host here is
 * valid). */
static int soup_base_domain(const char *host, const char **base) {
    const psl_ctx_t *psl = psl_latest(NULL);
    *base = NULL;
    if (*host == '.')
        return INVALID;
    const char *unregistrable = psl_unregistrable_domain(psl, host);
    if (!psl_is_public_suffix2(psl, unregistrable, PSL_TYPE_ANY | PSL_TYPE_NO_STAR_RULE))
        return NO_BASE;
    *base = psl_registrable_domain(psl, host);
    return *base ? BASE_OK : NOT_ENOUGH;
}

/* soup_host_matches_host (soup-misc.c), as it is: the same, ignoring
 * ASCII case; or HOST starts with a dot and is COMPARE with a dot before
 * it (ignoring case) or the end of COMPARE (case kept, g_str_has_suffix). */
static int host_matches_host(const char *host, const char *compare) {
    if (strcasecmp(host, compare) == 0)
        return 1;
    if (*host != '.')
        return 0;
    if (strcasecmp(host + 1, compare) == 0)
        return 1;
    size_t n = strlen(host), m = strlen(compare);
    return m >= n && strcmp(compare + m - n, host) == 0;
}

/* incoming_cookie_is_third_party with SOUP_COOKIE_JAR_ACCEPT_NO_THIRD_PARTY. */
static int soup_third_party(const char *cookie_domain, const char *first_party_host) {
    const char *normalized = cookie_domain[0] == '.' ? cookie_domain + 1 : cookie_domain;
    const char *cookie_base, *first_base;
    if (soup_base_domain(normalized, &cookie_base) != BASE_OK)
        cookie_base = cookie_domain;
    if (soup_base_domain(first_party_host, &first_base) != BASE_OK)
        first_base = first_party_host;
    return !host_matches_host(cookie_base, first_base);
}

static void part_libsoup(void) {
    /* soup_cookie_jar_add_cookie_full: never a cookie for a public
     * suffix, ICANN or PRIVATE. */
    static const char *const refused[] = {"com", ".com", "co.uk", ".co.uk", "github.io", ".github.io", "appspot.com",
        "blogspot.com", "xn--55qx5d.cn", "foo.kawasaki.jp"};
    for (size_t i = 0; i < sizeof refused / sizeof *refused; i++)
        if (!check(soup_is_public_suffix(refused[i])))
            printf("  a cookie for %s taken\n", refused[i]);
    static const char *const taken[] = {"example.com", ".example.com", "example.co.uk", "alice.github.io",
        "city.kawasaki.jp", "notatld", "localhost"};
    for (size_t i = 0; i < sizeof taken / sizeof *taken; i++)
        if (!check(!soup_is_public_suffix(taken[i])))
            printf("  a cookie for %s refused\n", taken[i]);

    const char *base;
    check(soup_base_domain("www.example.co.uk", &base) == BASE_OK && same(base, "example.co.uk"));
    check(soup_base_domain("a.b.alice.github.io", &base) == BASE_OK && same(base, "alice.github.io"));
    check(soup_base_domain("www.city.kawasaki.jp", &base) == BASE_OK && same(base, "city.kawasaki.jp"));
    check(soup_base_domain("co.uk", &base) == NOT_ENOUGH);
    check(soup_base_domain("localhost", &base) == NO_BASE);
    check(soup_base_domain("foo.notatld", &base) == NO_BASE);
    check(soup_base_domain(".example.com", &base) == INVALID);

    check(!soup_third_party(".example.com", "www.example.com"));
    check(!soup_third_party("a.example.co.uk", "b.example.co.uk"));
    check(soup_third_party("ads.tracker.com", "www.example.com"));
    check(soup_third_party("alice.github.io", "bob.github.io")); /* a PRIVATE rule: two sites */
    check(soup_third_party("example.co.uk", "example.org.uk"));
    check(!soup_third_party("www.xn--85x722f.xn--55qx5d.cn", "xn--85x722f.xn--55qx5d.cn"));
    /* No base domain (an unlisted TLD): libsoup compares the cookie's
     * domain as given, a leading dot matching the end of the host. */
    check(!soup_third_party(".intranet", "www.intranet"));
    check(!soup_third_party(".localhost", "localhost"));
    check(soup_third_party("a.b.notatld", "b.notatld"));
    check(!soup_third_party("Example.COM", "www.example.com"));

    check(psl_is_cookie_domain_acceptable(builtin, "www.example.co.uk", "example.co.uk"));
    check(psl_is_cookie_domain_acceptable(builtin, "www.example.co.uk", ".example.co.uk"));
    check(!psl_is_cookie_domain_acceptable(builtin, "www.example.co.uk", "co.uk"));
    check(!psl_is_cookie_domain_acceptable(builtin, "alice.github.io", "github.io"));
    check(!psl_is_cookie_domain_acceptable(builtin, "www.example.com", "other.com"));
    check(!psl_is_cookie_domain_acceptable(builtin, "www.example.com", "ample.com"));
    check(psl_is_cookie_domain_acceptable(builtin, "192.168.1.1", "192.168.1.1"));
    check(!psl_is_cookie_domain_acceptable(builtin, "192.168.1.1", "168.1.1"));
}

/* ---- part 6: hostile input ---- */

/* A registrable or unregistrable answer is the end of the host. */
static int within(const char *result, const char *input) {
    if (!result)
        return 1;
    size_t n = strlen(input), r = strlen(result);
    return r <= n && result == input + (n - r);
}

static int ask_all(const char *host) {
    const char *r = psl_registrable_domain(builtin, host);
    const char *u = psl_unregistrable_domain(builtin, host);
    psl_is_public_suffix(builtin, host);
    psl_is_public_suffix2(builtin, host, PSL_TYPE_ICANN);
    psl_is_cookie_domain_acceptable(builtin, host, host);
    psl_is_cookie_domain_acceptable(builtin, "www.example.com", host);
    return !host || (within(r, host) && within(u, host));
}

static void part_hostile(void) {
    check(ask_all(NULL) && ask_all("") && ask_all(".") && ask_all("..") && ask_all("...com"));
    check(ask_all("com.") && ask_all("example.com."));
    check(psl_is_public_suffix(builtin, "co.uk.") && psl_is_public_suffix(builtin, ".co.uk"));
    /* No list or no name: "a suffix" (the safe answer for cookies). */
    check(psl_is_public_suffix(NULL, "com") && psl_is_public_suffix(builtin, NULL));
    check(psl_registrable_domain(NULL, "www.example.com") == NULL);
    check(!psl_is_cookie_domain_acceptable(builtin, NULL, "example.com") &&
          !psl_is_cookie_domain_acceptable(builtin, "example.com", NULL));

    /* 300 labels (upstream stops counting at 255), and 100 KB hosts. */
    size_t big = 100 * 1024;
    char *host = malloc(big + 16);
    if (!check(host != NULL))
        return;
    for (size_t i = 0; i < 600; i += 2) {
        host[i] = 'a';
        host[i + 1] = '.';
    }
    strcpy(host + 600, "co.uk");
    check(ask_all(host));
    memset(host, 'a', big);
    strcpy(host + big, ".com");
    check(ask_all(host));
    memset(host, '.', big);
    host[big] = 0;
    check(ask_all(host));
    for (size_t i = 0; i < big; i++)
        host[i] = (char)(0x80 | (next_random() & 0x7f));
    host[big] = 0;
    check(ask_all(host));
    free(host);

    /* Random short hosts, mostly from the list's own characters. */
    static const char alphabet[] = "abcko.-*!xn\xc3\xb8\xe5\x85\xac";
    int right = 1;
    for (int round = 0; round < FUZZ_ROUNDS; round++) {
        char h[64];
        size_t n = next_random() % (sizeof h - 1);
        for (size_t i = 0; i < n; i++) {
            h[i] = next_random() % 16 == 0 ? (char)(1 + next_random() % 255)
                                           : alphabet[next_random() % (sizeof alphabet - 1)];
        }
        h[n] = 0;
        right &= ask_all(h);
    }
    check(right);

    /* psl_load_fp on hostile streams: list text and DAFSA blobs. */
    const char *name = "hostile.dat";
    char *data = malloc(70000);
    if (!check(data != NULL))
        return;
    int loaded = 0;
    for (int round = 0; round < FUZZ_ROUNDS / 100; round++) {
        size_t start = round % 2 ? 16 : 0, n = start + next_random() % 60000;
        memcpy(data, ".DAFSA@PSL_0   \n", 16);
        for (size_t at = start; at < n; at++)
            data[at] = round % 3 == 0 ? (char)next_random() : alphabet[next_random() % (sizeof alphabet - 1)];
        if (round % 5 == 0)
            memset(data + start, 'a', n - start); /* one long line */
        if (!write_all(name, data, n))
            continue;
        FILE *f = fopen(name, "rb");
        psl_ctx_t *psl = f ? psl_load_fp(f) : NULL;
        if (f)
            fclose(f);
        if (psl) {
            loaded++;
            psl_is_public_suffix(psl, "a.b.com");
            psl_registrable_domain(psl, "www.a.b.com");
            psl_free(psl);
        }
    }
    remove(name);
    free(data);
    check(loaded > 0);
}

/* ---- part 7: upstream's tests ---- */

#ifndef LIBPSL_TEST_HOST
static int run_upstream(const char *test) {
    char path[128];
    snprintf(path, sizeof path, "./upstream/%s", test);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    char *args[] = {path, "run", NULL}; /* an argument: never valgrind */
    char *env[] = {NULL};
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

static void part_upstream(void) {
    static const char *const tests[] = {"test-is-public", "test-is-public-all", "test-is-cookie-domain-acceptable",
        "test-is-public-builtin", "test-registrable-domain"};
    for (size_t i = 0; i < sizeof tests / sizeof *tests; i++) {
        int status = run_upstream(tests[i]);
        char *out = read_all("upstream.out");
        int passed = out && strstr(out, "Summary: All ") && strstr(out, " tests passed");
        if (!check(status == 0 && passed)) {
            printf("  upstream %s: %d\n", tests[i], status);
            if (out) {
                size_t n = strlen(out);
                printf("  | %s\n", n > 1500 ? out + n - 1500 : out);
            }
        }
        free(out);
    }
}
#endif

int main(void) {
    port_start();
    builtin = psl_builtin();
    if (!check(builtin != NULL))
        return port_done();
    part_pinned();
    part_no_loading();
    part_vectors();
    part_idn();
    part_libsoup();
    part_hostile();
#ifndef LIBPSL_TEST_HOST
    part_upstream();
#endif
    for (int i = 0; i < rule_count; i++)
        free(rules[i].text);
    return port_done();
}
