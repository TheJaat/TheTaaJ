/* The `mnt_release` protocol, version 1. mnt's release (installer-gui-1, the design review's B1 and round 2's S-a): a disk besides the system's let go by mnt before an installer writes it. Served by mnt on "mnt.release", a name of its own - in taaj::session::ADMIN_ONLY, given only to `install` and `installer` by their manifests - not a files request, which any program that may write through /mnt could send. Statuses: 0 OK, 1 BAD (a disk not 1 to 3).
 * Written by tools/idl from idl/mnt_release.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_MNT_RELEASE_H
#define TAAJ_PROTOCOL_MNT_RELEASE_H

#include <taaj/wire.h>

#define MNT_RELEASE_VERSION 1
#define MNT_RELEASE_OP_VERSION 0
#define MNT_RELEASE_OP_RELEASE 1

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mnt_release_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Disk `disk` (1 install.disk, 2 install.disk.2, 3 install.disk.3, as init names them) let go: mnt writes the changes of every volume it mounted from it - /mnt itself if it is that disk's, /mnt/disk.N - errors passed over, drops them, and while it runs mounts nothing from it again but, once its installation is over (an EFI system partition in its table, the installer's last write), its TaajFS to be read. Answered Answer OK once nothing of mnt's will write the disk; OK too for a disk mnt never mounted. Asked again at will: the same answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mnt_release_release_encode(unsigned char *out, size_t room, uint8_t disk)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u8(out, room, &at, disk))
        return 0;
    return at;
}

/* What a request is answered: a status. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mnt_release_answer_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

#endif
