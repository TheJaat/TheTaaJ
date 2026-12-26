/* sys/un.h - addresses of sockets that are names in the file system
 * (AF_UNIX, unix-named-1): bind makes a socket node at sun_path, connect
 * reaches whoever listens there (libc's sockets.rs says how). */

#ifndef _SYS_UN_H
#define _SYS_UN_H

#include <sys/socket.h>

#ifdef __cplusplus
extern "C" {
#endif

struct sockaddr_un {
    sa_family_t sun_family; /* AF_UNIX */
    char sun_path[108];
};

#ifdef __cplusplus
}
#endif

#endif
