# The `mnt_release` protocol

*Version 1. Written by `tools/idl` from `idl/mnt_release.idl`.*

mnt's release (installer-gui-1, the design review's B1 and round 2's S-a): a disk besides the system's let go by mnt before an installer writes it. Served by mnt on "mnt.release", a name of its own - in taaj::session::ADMIN_ONLY, given only to `install` and `installer` by their manifests - not a files request, which any program that may write through /mnt could send. Statuses: 0 OK, 1 BAD (a disk not 1 to 3).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Release (request 1)

Disk `disk` (1 install.disk, 2 install.disk.2, 3 install.disk.3, as init names them) let go: mnt writes the changes of every volume it mounted from it - /mnt itself if it is that disk's, /mnt/disk.N - errors passed over, drops them, and while it runs mounts nothing from it again but, once its installation is over (an EFI system partition in its table, the installer's last write), its TaajFS to be read. Answered Answer OK once nothing of mnt's will write the disk; OK too for a disk mnt never mounted. Asked again at will: the same answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | disk | u8 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: a status.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

