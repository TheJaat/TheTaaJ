/* docread - an .odt or .docx document as Markdown or plain text on
 * standard output (docread.h; ports/docread, office-docread-1).
 *
 *   usage: docread [-t | -m] [-l NAME=BYTES]... FILE
 *
 *   -m   Markdown (the default)
 *   -t   plain text
 *   -l   a limit of docread.h's struct docread_limits by its name
 *        (archive, total, entry, ratio, ratio_grace, entries, depth,
 *        attributes, attribute, output), for this run
 *
 * Exit status: 0 read; 1 a document refused (its reason on standard
 * error, "limit NAME: ..." when it is a limit); 2 a usage error. */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "docread.h"

static int usage(void) {
    fputs("usage: docread [-t | -m] [-l NAME=BYTES]... FILE\n", stderr);
    return 2;
}

int main(int argc, char **argv) {
    enum docread_format format = DOCREAD_MARKDOWN;
    struct docread_limits limits;
    docread_default_limits(&limits);
    const char *path = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-t") == 0) {
            format = DOCREAD_TEXT;
        } else if (strcmp(argv[i], "-m") == 0) {
            format = DOCREAD_MARKDOWN;
        } else if (strcmp(argv[i], "-l") == 0 && i + 1 < argc) {
            char name[32];
            const char *eq = strchr(argv[++i], '=');
            if (!eq || (size_t)(eq - argv[i]) >= sizeof name)
                return usage();
            memcpy(name, argv[i], (size_t)(eq - argv[i]));
            name[eq - argv[i]] = 0;
            char *end;
            errno = 0;
            unsigned long long value = strtoull(eq + 1, &end, 10);
            if (errno || end == eq + 1 || *end || eq[1] == '-' || value > (size_t)-1
                || docread_set_limit(&limits, name, (size_t)value) < 0) {
                fprintf(stderr, "docread: not a limit: %s\n", argv[i]);
                return 2;
            }
        } else if (argv[i][0] == '-' && argv[i][1]) {
            return usage();
        } else if (path) {
            return usage();
        } else {
            path = argv[i];
        }
    }
    if (!path)
        return usage();
    char *out;
    size_t size;
    char why[300];
    if (docread_file(path, format, &limits, &out, &size, why, sizeof why) != DOCREAD_OK) {
        fprintf(stderr, "docread: %s: %s\n", path, why);
        return 1;
    }
    int rc = 0;
    if (fwrite(out, 1, size, stdout) != size || fflush(stdout) != 0) {
        fprintf(stderr, "docread: standard output: %s\n", strerror(errno));
        rc = 1;
    }
    free(out);
    return rc;
}
