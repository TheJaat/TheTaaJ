/* scan.c - sscanf: reading numbers and words out of a string, by a
 * format like printf's, the other way round.
 *
 *   sscanf("12 apples, 3.5 kg", "%d %s %lf", &n, word, &kg)
 *
 * sets n to 12, word to "apples," and kg to 3.5, and returns 3: how
 * many it set. It stops at the first thing that does not match, and
 * returns how many it had set by then - or EOF if the text ran out
 * before the first.
 *
 * What the format can say:
 *
 *   a space        any amount of white space in the text, even none
 *   a character    that character
 *   %%             a %
 *   %d %i %u %o %x integers: ten, as C reads them (0x..., 0...), ten
 *                  unsigned, eight, sixteen
 *   %f %e %g %a    a floating-point number, as strtod reads it
 *   %s             a word: up to the next white space
 *   %c             one character - or as many as the width says -
 *                  white space included, and no zero after them
 *   %[abc] %[^abc] the longest run of the listed characters (or of
 *                  any others), as a string; %[]..] lists the ]
 *   %p             a pointer, as %p printed it
 *   %n             nothing read: stores how many characters have been
 *
 * and between the % and the letter: * (read it, store it nowhere), a
 * width (read at most that many characters), and the size of what the
 * pointer points to - hh h l ll j z t for integers, l and L for double
 * and long double.
 *
 * From a string (sscanf), or a stream (fscanf, scanf; J32). Either way
 * the text is read a character at a time, and at most one character is
 * read too far and given back - all a stream promises (ungetc). So a
 * number is read by its grammar, not by looking ahead: as C says, the
 * longest run of characters that is the start of a number is taken,
 * and then it must be a whole one. "10e" is taken whole by %f, and is
 * not a number: a matching failure, with the three characters gone. */

#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The sizes %d and its kin can store. */
enum size { SIZE_CHAR, SIZE_SHORT, SIZE_INT, SIZE_LONG, SIZE_LONG_LONG, SIZE_LONG_DOUBLE };

/* Stores an integer through the next argument, in the size it names. */
static void store_integer(va_list *arguments, enum size size, unsigned long long value)
{
    switch (size) {
    case SIZE_CHAR: *va_arg(*arguments, char *) = (char)value; break;
    case SIZE_SHORT: *va_arg(*arguments, short *) = (short)value; break;
    case SIZE_INT: *va_arg(*arguments, int *) = (int)value; break;
    case SIZE_LONG: *va_arg(*arguments, long *) = (long)value; break;
    default: *va_arg(*arguments, long long *) = (long long)value; break;
    }
}

/* Is c in the set of a %[...]? The set is from `set` to `end`, its
 * leading ^ already taken off. */
static int in_set(const char *set, const char *end, unsigned char c)
{
    for (const char *s = set; s < end; s++) {
        /* a-z: a range, unless the - is first or last */
        if (s + 2 < end && s[1] == '-') {
            if ((unsigned char)s[0] <= c && c <= (unsigned char)s[2])
                return 1;
            s += 2;
        } else if ((unsigned char)*s == c) {
            return 1;
        }
    }
    return 0;
}

/* Where the characters come from: a string, or a stream. One character
 * may be given back (the last one read). */
struct input {
    const char *text;
    FILE *stream;
    size_t count; /* characters taken, for %n */
};

static int get(struct input *in)
{
    int c;
    if (in->stream) {
        c = getc(in->stream);
    } else {
        c = (unsigned char)*in->text;
        if (c == 0)
            c = EOF;
        else
            in->text++;
    }
    if (c != EOF)
        in->count++;
    return c;
}

static void unget(struct input *in, int c)
{
    if (c == EOF)
        return;
    in->count--;
    if (in->stream)
        ungetc(c, in->stream);
    else
        in->text--;
}

/* The characters of a number, gathered while they can still be the start
 * of one, at most `width` (0: any). */
struct token {
    char text[512];
    size_t length;
    size_t width;
    struct input *in;
    int next; /* the character looked at and not yet taken */
};

static void token_start(struct token *t, struct input *in, size_t width)
{
    t->length = 0;
    t->width = width;
    t->in = in;
    t->next = get(in);
}

static int room(const struct token *t)
{
    return (t->width == 0 || t->length < t->width) && t->length < sizeof t->text - 1;
}

/* Takes the next character if it is one of `set` (NULL: any letter or
 * digit, as in nan(...)) and there is room. */
static int take_if(struct token *t, const char *set)
{
    if (!room(t) || t->next == EOF)
        return 0;
    int c = t->next;
    if (set ? strchr(set, c) == NULL || c == 0 : !isalnum(c) && c != '_')
        return 0;
    t->text[t->length++] = (char)c;
    t->next = get(t->in);
    return 1;
}

/* Takes the letters of `word` (either case) as far as they match: how
 * many it took. */
static size_t take_word(struct token *t, const char *word)
{
    size_t n = 0;
    for (; word[n]; n++) {
        char both[3] = {word[n], (char)toupper((unsigned char)word[n]), 0};
        if (!take_if(t, both))
            break;
    }
    return n;
}

/* Done: the character looked at goes back, and the text is a string. */
static void token_end(struct token *t)
{
    unget(t->in, t->next);
    t->text[t->length] = '\0';
}

static const char *digits_of(int base)
{
    return base == 8 ? "01234567" : base == 10 ? "0123456789" : "0123456789abcdefABCDEF";
}

/* An integer's characters, in `base` (0: as C writes it - 0x for
 * sixteen, 0 for eight). */
static void integer_token(struct token *t, int base)
{
    take_if(t, "+-");
    if ((base == 0 || base == 16) && take_if(t, "0")) {
        if (take_if(t, "xX"))
            base = 16;
        else if (base == 0)
            base = 8;
    }
    if (base == 0)
        base = 10;
    while (take_if(t, digits_of(base)))
        ;
    token_end(t);
}

/* A floating-point number's characters: decimal, hexadecimal, an
 * infinity or a NaN. */
static void float_token(struct token *t)
{
    take_if(t, "+-");
    if (t->next == 'i' || t->next == 'I') {
        if (take_word(t, "inf") == 3)
            take_word(t, "inity");
    } else if (t->next == 'n' || t->next == 'N') {
        if (take_word(t, "nan") == 3 && take_if(t, "(")) {
            while (take_if(t, NULL))
                ;
            take_if(t, ")");
        }
    } else {
        const char *digits = "0123456789", *exponent = "eE";
        if (take_if(t, "0") && take_if(t, "xX")) {
            digits = "0123456789abcdefABCDEF";
            exponent = "pP";
        }
        while (take_if(t, digits))
            ;
        if (take_if(t, "."))
            while (take_if(t, digits))
                ;
        if (take_if(t, exponent)) {
            take_if(t, "+-");
            while (take_if(t, "0123456789"))
                ;
        }
    }
    token_end(t);
}

static void skip_space(struct input *in)
{
    int c;
    do
        c = get(in);
    while (c != EOF && isspace(c));
    unget(in, c);
}

static int scan(struct input *in, const char *format, va_list given)
{
    va_list arguments;
    va_copy(arguments, given);
    int stored = 0;
    int converted_any = 0; /* EOF is only for running out before the first */

    for (const char *f = format; *f; f++) {
        if (isspace((unsigned char)*f)) {
            skip_space(in);
            continue;
        }
        if (*f != '%' || f[1] == '%') {
            if (*f == '%') {
                f++;
                skip_space(in); /* %% skips white space, as a conversion does */
            }
            int c = get(in);
            if (c == EOF)
                goto out_of_text;
            if (c != (unsigned char)*f) {
                unget(in, c);
                break;
            }
            continue;
        }

        /* A conversion: %, then *, width, size, letter. */
        f++;
        int suppress = 0;
        if (*f == '*') {
            suppress = 1;
            f++;
        }
        size_t width = 0;
        while (isdigit((unsigned char)*f))
            width = width * 10 + (size_t)(*f++ - '0');
        enum size size = SIZE_INT;
        switch (*f) {
        case 'h':
            f++;
            size = SIZE_SHORT;
            if (*f == 'h') {
                f++;
                size = SIZE_CHAR;
            }
            break;
        case 'l':
            f++;
            size = SIZE_LONG;
            if (*f == 'l') {
                f++;
                size = SIZE_LONG_LONG;
            }
            break;
        case 'L': f++; size = SIZE_LONG_DOUBLE; break;
        case 'j': case 'z': case 't': f++; size = SIZE_LONG; break; /* all 64-bit here */
        default: break;
        }
        char letter = *f;
        if (letter == '\0')
            break;

        if (letter == 'n') {
            if (!suppress)
                store_integer(&arguments, size, (unsigned long long)in->count);
            continue;
        }
        /* Everything but %c and %[ skips white space first. */
        if (letter != 'c' && letter != '[')
            skip_space(in);
        int first = get(in);
        if (first == EOF)
            goto out_of_text;
        unget(in, first);

        switch (letter) {
        case 'd': case 'i': case 'u': case 'o': case 'x': case 'X': case 'p': {
            struct token t;
            token_start(&t, in, width);
            int base = letter == 'd' || letter == 'u' ? 10 : letter == 'o' ? 8 : letter == 'i' ? 0 : 16;
            integer_token(&t, base);
            /* All of what was taken must be the number: "0x", "-" or
             * nothing are not one (glibc 2.43 says the same of "0x"). */
            char *end;
            unsigned long long value;
            if (letter == 'd' || letter == 'i')
                value = (unsigned long long)strtoll(t.text, &end, base);
            else
                value = strtoull(t.text, &end, base);
            if (t.length == 0 || (size_t)(end - t.text) != t.length)
                goto done;
            if (!suppress) {
                if (letter == 'p')
                    *va_arg(arguments, void **) = (void *)(uintptr_t)value;
                else
                    store_integer(&arguments, size, value);
                stored++;
            }
            break;
        }
        case 'f': case 'F': case 'e': case 'E': case 'g': case 'G': case 'a': case 'A': {
            struct token t;
            token_start(&t, in, width);
            float_token(&t);
            char *end = t.text;
            if (size == SIZE_LONG_DOUBLE) {
                long double value = strtold(t.text, &end);
                if ((size_t)(end - t.text) == t.length && t.length && !suppress)
                    *va_arg(arguments, long double *) = value;
            } else if (size == SIZE_LONG) {
                double value = strtod(t.text, &end);
                if ((size_t)(end - t.text) == t.length && t.length && !suppress)
                    *va_arg(arguments, double *) = value;
            } else {
                float value = strtof(t.text, &end);
                if ((size_t)(end - t.text) == t.length && t.length && !suppress)
                    *va_arg(arguments, float *) = value;
            }
            if (t.length == 0 || (size_t)(end - t.text) != t.length)
                goto done;
            if (!suppress)
                stored++;
            break;
        }
        case 's': {
            char *to = suppress ? NULL : va_arg(arguments, char *);
            size_t n = 0;
            int c;
            while ((!width || n < width) && (c = get(in)) != EOF) {
                if (isspace(c)) {
                    unget(in, c);
                    break;
                }
                if (to)
                    to[n] = (char)c;
                n++;
            }
            if (to) {
                to[n] = '\0';
                stored++;
            }
            break;
        }
        case 'c': {
            size_t count = width ? width : 1;
            char *to = suppress ? NULL : va_arg(arguments, char *);
            size_t n = 0;
            int c;
            while (n < count && (c = get(in)) != EOF) {
                if (to)
                    to[n] = (char)c;
                n++;
            }
            if (n < count)
                goto out_of_text; /* the text ended inside them: C calls that running out, not a mismatch */
            if (to)
                stored++;
            break;
        }
        case '[': {
            f++;
            int negated = 0;
            if (*f == '^') {
                negated = 1;
                f++;
            }
            const char *set = f;
            if (*f == ']') /* a ] first is one of the set */
                f++;
            while (*f && *f != ']')
                f++;
            if (*f == '\0')
                goto done; /* the format never closed the set */
            const char *end = f;
            char *to = suppress ? NULL : va_arg(arguments, char *);
            size_t n = 0;
            int c;
            while ((!width || n < width) && (c = get(in)) != EOF) {
                if (in_set(set, end, (unsigned char)c) == negated) {
                    unget(in, c);
                    break;
                }
                if (to)
                    to[n] = (char)c;
                n++;
            }
            if (n == 0)
                goto done;
            if (to) {
                to[n] = '\0';
                stored++;
            }
            break;
        }
        default:
            goto done; /* not a conversion C knows */
        }
        converted_any = 1;
    }
done:
    va_end(arguments);
    return stored;

out_of_text:
    va_end(arguments);
    return converted_any || stored ? stored : EOF;
}

int vsscanf(const char *text, const char *format, va_list arguments)
{
    struct input in = {text, NULL, 0};
    return scan(&in, format, arguments);
}

int sscanf(const char *text, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int stored = vsscanf(text, format, arguments);
    va_end(arguments);
    return stored;
}

int vfscanf(FILE *stream, const char *format, va_list arguments)
{
    struct input in = {NULL, stream, 0};
    return scan(&in, format, arguments);
}

int fscanf(FILE *stream, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int stored = vfscanf(stream, format, arguments);
    va_end(arguments);
    return stored;
}

int vscanf(const char *format, va_list arguments)
{
    return vfscanf(stdin, format, arguments);
}

int scanf(const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int stored = vfscanf(stdin, format, arguments);
    va_end(arguments);
    return stored;
}
