/* search.h - searching tables and trees (POSIX): a hash table (hsearch),
 * a binary tree (tsearch, kept balanced: an AVL tree), a list (lsearch)
 * and a queue (insque). musl's (libc/c/musl, J86), and its header, with
 * its GNU parts - the re-entrant hash table and tdestroy - always there. */
#ifndef _SEARCH_H
#define _SEARCH_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum { FIND, ENTER } ACTION;
typedef enum { preorder, postorder, endorder, leaf } VISIT;

typedef struct entry {
    char *key;
    void *data;
} ENTRY;

int hcreate(size_t count);
void hdestroy(void);
ENTRY *hsearch(ENTRY item, ACTION action);

struct hsearch_data {
    struct __tab *__tab;
    unsigned int __unused1;
    unsigned int __unused2;
};

int hcreate_r(size_t count, struct hsearch_data *table);
void hdestroy_r(struct hsearch_data *table);
int hsearch_r(ENTRY item, ACTION action, ENTRY **found, struct hsearch_data *table);

void insque(void *element, void *previous);
void remque(void *element);

void *lsearch(const void *key, void *base, size_t *count, size_t size, int (*compare)(const void *, const void *));
void *lfind(const void *key, const void *base, size_t *count, size_t size, int (*compare)(const void *, const void *));

void *tdelete(const void *key, void **root, int (*compare)(const void *, const void *));
void *tfind(const void *key, void *const *root, int (*compare)(const void *, const void *));
void *tsearch(const void *key, void **root, int (*compare)(const void *, const void *));
void twalk(const void *root, void (*action)(const void *, VISIT, int));

struct qelem {
    struct qelem *q_forw, *q_back;
    char q_data[1];
};

void tdestroy(void *root, void (*free_node)(void *));

#ifdef __cplusplus
}
#endif

#endif
