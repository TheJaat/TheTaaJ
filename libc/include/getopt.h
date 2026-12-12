/* getopt.h - long options, as GNU's and the BSDs' getopt_long: words
 * "--name", "--name=value" or "--name value", beside getopt's letters
 * (unistd.h). TheTaaJ's never reorders: the options end at the first
 * word that is not one, as POSIX's getopt does (POSIXLY_CORRECT's
 * behaviour). */
#ifndef _GETOPT_H
#define _GETOPT_H

#include <unistd.h>

#ifdef __cplusplus
extern "C" {
#endif

#define no_argument 0
#define required_argument 1
#define optional_argument 2

struct option {
    const char *name;
    /* no_argument, required_argument or optional_argument. */
    int has_arg;
    /* Not null: *flag is set to val, and getopt_long returns 0. Null:
     * getopt_long returns val. */
    int *flag;
    int val;
};

/* One option a call, as getopt; a word starting "--" is looked for in
 * longopts (ended by an entry whose name is null) by its whole name or
 * by a prefix only one name has. longindex, if not null, is set to the
 * entry's index. Unknown or ambiguous: '?'; a missing argument: ':' if
 * optstring starts with ':', else '?'. */
int getopt_long(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex);
/* As getopt_long, but "-name" is a long option too, if one has that
 * name (or a prefix only one has); else it is letters. "-x", one letter
 * optstring has, is that letter. */
int getopt_long_only(int argc, char *const argv[], const char *optstring, const struct option *longopts, int *longindex);

#ifdef __cplusplus
}
#endif

#endif
