/* float_test.c - strtold (float.c) against the host's, on the host (J33).
 *
 * The host is x86_64 with glibc, whose long double is the x87's 80 bits,
 * as ours is on the PC - so the host's strtold, which is correctly
 * rounded, is the answer for every text: the same bits, the same end,
 * and ERANGE for a result of 0 or infinity. float.c is built with its
 * names prefixed taaj_ (the Makefile); its decimal doubles, which go to
 * the Rust half on TheTaaJ, come from the host's strtod here. */

#include <errno.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

long double taaj_strtold(const char *text, char **end);

uint64_t __taaj_parse_double(const char *text, char **end)
{
    double value = strtod(text, end);
    uint64_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}

uint32_t __taaj_parse_float(const char *text, char **end)
{
    float value = strtof(text, end);
    uint32_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}

static long checks, failures;

/* The 80 bits that matter. */
static int same(long double a, long double b)
{
    return memcmp(&a, &b, 10) == 0 || (isnan(a) && isnan(b));
}

static void compare(const char *text)
{
    char *host_end, *our_end;
    errno = 0;
    long double host = strtold(text, &host_end);
    int host_range = errno == ERANGE && (host == 0 || isinf(host));
    errno = 0;
    long double ours = taaj_strtold(text, &our_end);
    int our_range = errno == ERANGE;
    checks++;
    if (!same(host, ours) || host_end != our_end || (host_range && !our_range) || (our_range && !(ours == 0 || isinf(ours)))) {
        if (failures++ < 20)
            printf("strtold(\"%.80s\"): host %La (end +%td%s), ours %La (end +%td%s)\n", text, host, host_end - text,
                   host_range ? ", ERANGE" : "", ours, our_end - text, our_range ? ", ERANGE" : "");
    }
}

static uint64_t seed = 0x2545f4914f6cdd1dull;

static uint64_t next(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed;
}

int main(void)
{
    static const char *fixed[] = {
        "0", "-0", "0.0", ".5", "5.", "12.345", "0.1", "1e10", "1e-10", "123456789012345678901234567890",
        "1e400", "1e-400", "1.18973149535723176502e+4932", "1.18973149535723176508e+4932", "1.2e4932", "1e4933",
        "3.64519953188247460253e-4951", "3.6e-4951", "1.8e-4951", "1.9e-4951", "1e-4952", "1e-5000", "1e99999999",
        "1e-99999999", "3.36210314311209350626e-4932", "3.3621031431120935062e-4932", "  +42", "-.25e+2", "1e",
        "1e+", "1.5e-", "inf", "-infinity", "nan", "nan(123)", "0x1.8p3", "x", "", "-", ".", ".e5", "0.000000000000001",
        "18446744073709551615", "18446744073709551616", "18446744073709551617", "36893488147419103231",
        /* Ties at the x87's 64 bits: 2^64 + 1 is halfway between 2^64
         * and 2^64 + 2, and goes to the even one; one more digit far
         * down decides it upwards. */
        "18446744073709551617.0", "18446744073709551617.00000000000000000000000000000000000001",
        "18446744073709551619", "0.30000000000000000000000000000000000000000000000001",
    };
    for (size_t i = 0; i < sizeof fixed / sizeof fixed[0]; i++)
        compare(fixed[i]);

    /* A tie decided only by a digit after 12000 others: kept as sticky. */
    static char long_text[13000];
    strcpy(long_text, "18446744073709551617.");
    size_t length = strlen(long_text);
    memset(long_text + length, '0', 12500);
    long_text[length + 12500] = 0;
    compare(long_text);
    long_text[length + 12400] = '1';
    compare(long_text);

    /* Random texts: 1 to 45 digits, a point somewhere or not, and an
     * exponent near 1 or anywhere from beyond the smallest to beyond the
     * largest. */
    char text[128];
    for (int round = 0; round < 60000; round++) {
        int digits = 1 + (int)(next() % 45);
        int point = (int)(next() % (unsigned)(digits + 2)) - 1;
        size_t at = 0;
        if (next() % 4 == 0)
            text[at++] = '-';
        for (int i = 0; i < digits; i++) {
            if (i == point)
                text[at++] = '.';
            text[at++] = (char)('0' + next() % 10);
        }
        /* A quarter anywhere - those are the slow ones, thousands of
         * digits long exactly - the rest near 1. */
        long exponent = (long)(next() % 80) - 40;
        if (next() % 4 == 0)
            exponent = (long)(next() % 9950) - 4990;
        snprintf(text + at, sizeof text - at, "e%ld", exponent);
        compare(text);
    }

    /* Every long double printed to 21 significant digits (enough to come
     * back exactly) and to fewer, and read again. */
    for (int round = 0; round < 8000; round++) {
        uint64_t mantissa = next() | 1ull << 63;
        int field = 1 + (int)(next() % 32766);
        unsigned char bytes[16] = {0};
        memcpy(bytes, &mantissa, 8);
        bytes[8] = (unsigned char)field;
        bytes[9] = (unsigned char)(field >> 8);
        long double value;
        memcpy(&value, bytes, sizeof value);
        snprintf(text, sizeof text, "%.*Le", (int)(next() % 22), value);
        compare(text);
        long double back = taaj_strtold(text, NULL);
        snprintf(text, sizeof text, "%.20Le", value);
        back = taaj_strtold(text, NULL);
        checks++;
        if (!same(back, value) && failures++ < 20)
            printf("strtold: %La printed as %s came back as %La\n", value, text, back);
    }

    if (failures) {
        printf("strtold: %ld of %ld checks differ from the host's\n", failures, checks);
        return 1;
    }
    printf("strtold: %ld checks, all the same as the host's\n", checks);
    return 0;
}
