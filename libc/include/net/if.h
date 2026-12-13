/* net/if.h - network interfaces by name and number (POSIX).
 *
 * TheTaaJ's sockets are not bound to named interfaces: the network
 * service has its card, and a program does not see it by name. So no
 * name is known: if_nametoindex says 0, if_indextoname NULL (ENXIO), and
 * if_nameindex an empty list. */
#ifndef _NET_IF_H
#define _NET_IF_H

#ifdef __cplusplus
extern "C" {
#endif

#define IF_NAMESIZE 16
#define IFNAMSIZ IF_NAMESIZE

struct if_nameindex {
    unsigned int if_index; /* 0 ends the list */
    char *if_name;
};

unsigned int if_nametoindex(const char *name);
char *if_indextoname(unsigned int index, char *name);
struct if_nameindex *if_nameindex(void);
void if_freenameindex(struct if_nameindex *list);

#ifdef __cplusplus
}
#endif

#endif
