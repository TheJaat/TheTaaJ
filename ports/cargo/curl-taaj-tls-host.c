/* curl-taaj-tls-host.c - the calls of taaj/tls.h that need the
 * machine (libc/src/tls_trust.rs on TheTaaJ), for the host
 * (tools/curl-taaj-tls-test.sh, k261-tls-1): there the rest of taaj/tls.h
 * is the tls crate's C names (tls/src/c.rs, --features c), the same code
 * as TheTaaJ's C library has. These do as tls_trust.rs does: every
 * *.der file of a directory in byte order of the names, and a client with
 * the clock's time and the kernel's random bytes. */
#define _GNU_SOURCE
#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>
#include <time.h>

#include <taaj/tls.h>

static int by_name(const struct dirent **a, const struct dirent **b)
{
    return strcmp((*a)->d_name, (*b)->d_name);
}

static int is_der(const struct dirent *e)
{
    size_t n = strlen(e->d_name);
    return n > 4 && !strcmp(e->d_name + n - 4, ".der");
}

int taaj_tls_trust_load(taaj_tls_trust *trust, const char *directory)
{
    struct dirent **names;
    int count, i, added = 0;

    if (!trust || !directory)
        return -1;
    count = scandir(directory, &names, is_der, by_name);
    if (count < 0)
        return -1;
    for (i = 0; i < count; i++) {
        char path[4096];
        FILE *f;
        unsigned char *der = NULL;
        long size;

        snprintf(path, sizeof(path), "%s/%s", directory, names[i]->d_name);
        f = fopen(path, "rb");
        if (f && !fseek(f, 0, SEEK_END) && (size = ftell(f)) > 0 && !fseek(f, 0, SEEK_SET)) {
            der = malloc((size_t)size);
            if (der && fread(der, 1, (size_t)size, f) == (size_t)size && taaj_tls_trust_add(trust, der, (size_t)size) == 0)
                added++;
            free(der);
        }
        if (f)
            fclose(f);
        free(names[i]);
    }
    free(names);
    return added;
}

taaj_tls *taaj_tls_client_options(const char *host, const taaj_tls_trust *trust, const struct taaj_tls_options *options)
{
    uint8_t random[TAAJ_TLS_RANDOM];
    taaj_tls *tls;

    if (getrandom(random, sizeof(random), 0) != (ssize_t)sizeof(random))
        return NULL;
    tls = taaj_tls_client_options_with(host, trust, options, (int64_t)time(NULL), random);
    memset(random, 0, sizeof(random));
    return tls;
}

taaj_tls *taaj_tls_client(const char *host, const taaj_tls_trust *trust)
{
    return taaj_tls_client_options(host, trust, NULL);
}
