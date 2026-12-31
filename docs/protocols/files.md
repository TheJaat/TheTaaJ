# The `files` protocol

*Version 3. Written by `tools/idl` from `idl/files.idl`.*

The file protocol: what a file service (fs, tmp, dev, proc) is asked, on the root channels init makes and on each opened file's own. Every request is laid out the same: its byte, a path (from the channel's directory, its length in two bytes), a number and data, whose meaning depends on the request; and a channel for the answer first among its handles. Answers in place (j115-13, an addition to version 3): on an opened file's or directory's own channel - never a root channel, which many share - a request whose byte has 128 added (HERE) brings no answer channel, its handles are only its own, and it is answered on that channel itself; a client sends one only on a channel whose Open took flag 256 (HERE). Every request is answered so but a lock's and a Scrub's or Trim's, refused BadRequest; one marked so on a root channel is let go unanswered, its handles closed.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

Reserved, no request's first byte: 127. A listener's connection message (SockConnect) begins with 255: HERE with this byte, which no request is given.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## List (request 65)

The entries of the directory `name`, from entry `number` on: an Answer whose payload is, for each, a text8 name, its kind (u8) and size (u64), as many as fit; an empty payload is the end. With `data` the one byte 1 (LIST_IDS, version 3) each entry is followed by its file (u64, as Described's) and the payload starts with a 0 byte - no name is empty, so an older service's answer, which ignores `data`, is told apart.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 65 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Read (request 66)

Up to READ_MAX bytes of `name` from offset `number`: fewer means the end of the file.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 66 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Write (request 67)

`data` written into `name` at offset `number` (or APPEND), made if not there: a Written. From fs-meta-1 (an addition to version 3) fs answers it with the Described of the file after the write, whose first word is the Written's count, the new size: a client that reads only the Written reads the same; a writer keeps the rest as the answer to a Stat of the file, tagged as J115 says (Changes) with the count after it if that is one more than before it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 67 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Truncate (request 68)

`name`'s size set to `number`, made if not there; growing fills with zeros.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 68 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Remove (request 69)

`name` removed; a directory only if empty. `number` 0: where the service keeps an intent log (fs-meta-1), held as a plain write is - answered before its commit, on the disk within 50 ms or at the next fsync or other change (POSIX's unlink); `number` 2 (REMOVE_COMMIT): on the disk before its answer, for a program that orders other steps after it (a service from before commits every Remove before its answer); bits 4 (REMOVE_FILE) and 8 (REMOVE_DIRECTORY), as RemoveKind's below - which is how a client asks them: a service from before fs-small-1 ignores them here. `number` 1 (k184-wipe-1, `rm --wipe`, for key material): a file - not a directory (IsDirectory), not one open (Busy), not through a user's view (NotPermitted: it writes over the whole free space, as Trim's wipe) - removed and its bytes wiped: the removal and a record that a wipe of the free space is owed go to the disk in one commit, the wipe is stepped between requests, and a crash leaves it owed to the next mount. Answered 0x57495045 ("WIPE", u64 LE) then a byte: 0 the wipe under way, 1 the same but another name or a snapshot still reaches the bytes, 2 removed only (an encrypted volume's free blocks hold nothing readable). A service from before this removes and answers nothing: not wiped. NotSupported where there is no disk of TaajFS's.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 69 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Stat (request 70)

What `name` is: a Described. `number` 1 (STAT_FOLLOW) follows a symbolic link it ends in.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 70 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Stall (request 71)

A test: answered, then nothing for `number` ticks (STALL_MAX at most). Only where files may be changed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 71 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Access (request 72)

What this channel allows: an Answer of one byte, 1 if it is read-only.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 72 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Mkdir (request 73)

An empty directory made at `name`, in a directory that exists.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 73 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Rename (request 74)

`name` given the path in `data` instead, in one step, replacing what is there as POSIX's rename does.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 74 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## ReadInto (request 75)

The memory object fills with `name`'s bytes from offset `number`, at the same offset in it, up to READ_INTO_MAX: a Written of how many.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 75 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, memory.

## Touch (request 76)

`name` marked changed now, nothing in it changed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 76 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## StreamOut (request 77)

`name` as a program's output: each stream DATA on `stream` added to its end until it closes; `number` 0 empties it first, 1 keeps it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 77 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, stream.

## StreamIn (request 78)

`name` as a program's input: its bytes from offset `number` sent on `stream` as DATA, which closes at the end.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 78 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, stream.

## WriteFrom (request 79)

Bytes from the memory object written into `name` at offset `number` (or APPEND): `data` is where in the object, u64, and how many, u64; up to WRITE_FROM_MAX. A Written.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 79 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, memory.

## Open (request 80)

What `name` names, as a channel of its own (`node`): `number` is open's flags. A Described of it. Flag 128 (NOFOLLOW, version 3): a symbolic link as the last name is refused IsLink (30), in this request, not followed; links on the way are. Flag 256 (HERE, j115-13): the client will ask requests on `node` answered in place; a service that cannot refuses the Open BadRequest, having done nothing, as one from before does - asked again without it. Flag 512 (TWIN, j115-13), with the name "" and only HERE besides: a second channel to the directory the request came on, the same in path, rights and view - a client's private root for its path requests in place; refused BadRequest where not served so, Busy past three quarters of the open-files table. Flag 1024 (SOCKETS, unix-named-2), with TWIN: a twin for the client's named sockets' requests, which go on no other channel: Busy only with the open-files table full. Flag 2048 (FIRST, fs-meta-1, an addition to version 3): the Described is followed by the whole file, read in this request, if it is a plain file of 1 to 4096 bytes opened only to read and not through a user's view - nothing more otherwise; a client whose kept Stat answers (Changes) say the file is unchanged answers its reads from those bytes. A service from before refuses the flag BadRequest, having done nothing, and is asked again without it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 80 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, node.

## Watch (request 81)

Each change to `name`, told on `events` after it is on the disk (J69). A Described of it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 81 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, events.

## Chmod (request 82)

`name`'s mode set to `number` (0o7777 at most; kept, not enforced).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 82 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Chown (request 83)

`name`'s owner set to `number`'s low 32 bits, its group to the high.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 83 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Utimes (request 84)

`name`'s times set: `data` is when it was read, then when it changed, u64 nanoseconds since 1970 each; TIME_LEAVE leaves one.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 84 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Symlink (request 85)

A symbolic link made at `name`, pointing at `data` (1 to SYMLINK_MAX bytes).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 85 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Readlink (request 86)

What the symbolic link `name` points at: an Answer of those bytes; BadRequest if it is no link.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 86 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Crash (request 87)

A test of K148: the service dies serving it, unanswered; refused (Poisoned) after it has twice. Only where files may be changed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 87 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Link (request 88)

`name`'s file given a second name (J109), the path in `data`: as Rename. Not a directory (IsDirectory); NotPermitted where the store has no hard links.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 88 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Map (request 89)

`name`'s bytes from offset `number` (a multiple of 4096), for the length in `data` (u64 LE, at most 4 MiB), as a sealed memory object - the same one for everyone asking for the same bytes of the same, unchanged file (J79): a Written of how many of its bytes are the file's, and the object. NotPermitted where the store keeps none; Busy when the service holds all it may.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 89 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Attrs (request 90)

`name`'s attributes (J111), by name: an Answer whose payload is, for each, a text8 name, its type (u32, four letters) and its value's size (u16). None where the store keeps none. A directory has them as a file does where the store keeps them (TaajFS version 23, /tmp; taajfs-attrs-2), the root's at the name "".

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 90 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## AttrRead (request 91)

One attribute of `name`, its name in `data`: an Answer of its type (u32) and value; NoAttribute if there is none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 91 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## AttrWrite (request 92)

`name` given an attribute of type `number`: `data` is its name (text8) and then its value. In place of one of the same name; TooBig if they no longer fit; NotSupported where the store keeps none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 92 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## AttrRemove (request 93)

An attribute taken from `name`, its name in `data`; NoAttribute if there was none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 93 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Query (request 94)

The files under the directory `name` that match the query in `data` (J112: `MAIL:from == "alice" && rating > 3`): an Answer of their paths from that directory, each a text16, from the `number`th match on, as many as fit - none when there are no more. Answered from the volume's indexes: BadQuery if it is not a query, NotIndexed if no index can answer it, NotSupported where the store keeps none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 94 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Indexes (request 95)

The attributes indexed on the volume `name` is on: an Answer of, for each, a text8 name and the type the index holds (u32).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 95 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Mkindex (request 96)

The attribute named in `data` indexed, of type `number`, on the volume `name` is on. Exists if it is already; BadName for name, size and modified, which a query takes for a file's own.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 96 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Rmindex (request 97)

The index of the attribute named in `data` dropped; NoAttribute if there is none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 97 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Live (request 98)

A live query (J113): the files under the directory `name` that match the query in `data`, told on `events` - ENTERED (6) and the path from the directory for each, then CURRENT (8) - and after each commit that changes the answer, ENTERED and LEFT (7); ENDED (9) when it cannot be answered any more. `number` is flags: 1 (LIVE_MOVES, live-links-1, an addition to version 3) asks that a match renamed in the directory that still matches be told as MOVED (10), the old path, a 0 byte and the new - not LEFT and ENTERED; a service of before ignores it and says LEFT and ENTERED, and without it none is sent (a client of before takes an event it does not know for ENDED). Any other bit: BadRequest. Refused as Query is; Busy when the service keeps as many as it may. A Status alone.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 98 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, events.

## Space (request 99)

How big the volume `name` is on is, and how much room is left (K227: df, statvfs): an Answer of the block size (u32), the blocks, the free blocks and those a program may use (u64 each), the longest name (u32) and flags (u32: 1 read-only), little-endian; then (volid-1) the volume's id, 16 bytes, zeros where it has none - a client of before reads the first 36. NotSupported where the store cannot say.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 99 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Scrub (request 100)

A scrub of the volume `name` is on (J116): each metadata block read with its copy, and the bad one of a pair written again from the good one - in steps, between other requests. Answered when it is done: an Answer whose payload is four u64s - pairs read, mended, lost (neither good), unknown (no check to tell). A volume without copies: NotSupported; a channel for reading: ReadOnly; a scrub already running: Busy. (99 is left for Space, df-1's request 35 under version 1.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 100 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Trim (request 101)

Every free block of the volume `name` is on told to its disk (fstools-1: fstrim), but those a tree a crash could come back to reaches - in steps, between other requests. Answered when done: an Answer of how many (u64). NotSupported for a disk that takes no discards; Busy while one runs. Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaGet, QuotaSet and Resize.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 101 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## QuotaGet (request 102)

The quotas of the volume `name` is on (fstools-1): `number` an owner, or all (u64 max). An Answer of, for each, the owner (u32), the limits in blocks and files and the blocks and files used (u64 each). NotSupported where the volume keeps none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 102 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## QuotaSet (request 103)

An owner's limits set (fstools-1): `number` the owner, `data` the limits in blocks and in files (u64 each, 0 for none).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 103 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Resize (request 104)

The volume `name` is on made bigger, online (fstools-1: growfs): to `number` blocks, or (0) as many as its disk or partition holds. An Answer of the old count and the new (u64 each). Smaller only with `data` [1] (shrink-1: shrinkfs) - what is past the new end moved below it first, Full if it does not fit; smaller without it: BadRequest. Past the disk: TooBig.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 104 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Flock (request 105)

flock's lock of the whole of what this channel has open, held by the channel (locks-1): `number` 1 shared or 2 exclusive, + 4 not to wait; or 8 to let go. Ok when held; WouldBlock (26) when another's is in the way and it may not wait; Deadlock (27) when waiting would never end. Otherwise the answer waits until the lock can be had. Let go when the channel closes. (105: after every number version 2 uses.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 105 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Lock (request 106)

fcntl's record locks on this channel's open file, held by the channel: `number` 0 GET, 1 SET, 2 SET_WAIT; `data` the lock, a type (u8: 0 read, 1 write, 2 unlock), its start and length (u64 LE each, length 0 to the end), and optionally the process's key (u64 LE): then the key owns it, on any of its channels, and a close of one lets go of all it holds on the file (POSIX's); else the channel does. GET: an Answer of the first lock in the way, the same three fields (type 2 if none). SET and SET_WAIT: as Flock.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 106 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## WriteWhole (request 107)

`name`'s whole contents made `data`, the file made if it is not there (write-whole-1): a TRUNCATE to 0 and a WRITE at 0 in one request, so one commit. A Written: the size. Refused as Write is. (105 and 106 are locks-1's.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 107 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## ReadIntoAt (request 108)

ReadInto with the object's place named (cp-big-2): `name`'s bytes from offset `number` into the memory object at `data`'s place - where, u64, and how many, u64, up to READ_INTO_MAX - so a big file is read through a window. A Written of how many; a place past the object a BadRequest.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 108 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, memory.

## Snapshot (request 109)

The snapshots of the volume `name` is on (J114, snap-3), by `number`: 0 take, 1 list, 2 delete, 3 list with times (j114-rest-1). Take and delete name the snapshot in `data` (one name, as a path's); list answers an Answer whose payload is each snapshot's name as a text8; list with times, each record when it was taken - nanoseconds since 1970, u64 LE, 0 if not known - then the name as a text8 (an older service: BadRequest). Only on the root channel that may change files, as Resize (ReadOnly on one for reading, NotPermitted on an opened file's); NotSupported where the store keeps none (not TaajFS).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 109 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Clone (request 110)

The writable clones of the volume `name` is on (J114, snap-3), by `number`: 0 make - `data` the snapshot's name as a text8, then the clone's; 1 list, answered as Snapshot's; 2 delete, `data` the clone's name; 3 list with times (when each was made), as Snapshot's. A clone's files are at `.clones/NAME/...` on the volume (j114-rest-1). Refused as Snapshot is.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 110 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Rollback (request 111)

The volume `name` is on rolled back to a snapshot (J114, snap-3): `data` the snapshot's name as a text8, then the name to keep the live tree by as a snapshot, in the same commit (empty: one made from the time, rolled-back-SECONDS); `number` 1 keeps none. Answered an Answer whose payload is the kept snapshot's name (empty for none). Refused as Snapshot is. (112 is snap-3's, spare.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 111 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## UserKey (request 113)

Per-user keys on the volume `name` is on (K184, k184-2), by `number`: 0 add - `data` a user's number (u16 LE) then their 32-byte key, from their key ring (keyring's VolumeKey) - and their files open; since k184-3 each add is a session, counted: a user's second session must bring the same key (Exists if not, nothing counted); 1 remove - `data` the number - one session fewer, and when it was the last: what waits to be written of theirs written first, then what is cached of it forgotten and the key let go; 2 set - `name` an empty directory, `data` the number (0: none) - every file and directory made in it takes that key; since k184-wipe-1 `name` may be a directory with files in it (a home made before per-user keys), which needs the user's key loaded (Locked if not): it takes the key at once and its files are sealed with it one by one between requests, a record on the volume keeping what is left for the user's next log-in if their last session ends first; the Answer's payload a byte, 1 if such a re-seal was begun (or is under way), 0 if not; 3 the volume's 16-byte id, which a user's key is derived for, as the Answer's payload. A file whose user's key is not loaded is refused Locked (29). Refused as Snapshot is; NotSupported on a volume made without per-user keys. (113: 112 is snap-3's, spare.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 113 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## ShmOpen (request 114)

A shared memory object (J59, POSIX shm_open), by name: `name` one name - 1 to 255 bytes, no '/' or NUL, not `.` or `..` (BadName) - in the file service's /shm, kept in memory only: gone when the service is, never on a disk. `number` 1 CREATE (made if not there, `data` its mode, u32 LE, kept as a file's is), 2 EXCLUSIVE (with CREATE: Exists if there), 4 WRITE (to write it). As for files, the channel is the permission: CREATE and WRITE need one that may change files (ReadOnly). A Described: its size (0 until a ShmSize) and mode, and as its stamp the object's id - never given twice while the service runs, and brought back by ShmSize; and, once it has a size, the object - the same one for everyone who opens the name, so what one writes all see: with WRITE and READ if WRITE was asked, READ alone if not. NotFound without CREATE for a name not there; Full past 256 names. Any other service: NotSupported.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 114 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## ShmSize (request 115)

A shared memory object's size (J59, POSIX ftruncate on it), `number` bytes, 1 to 1 GiB (TooBig), `data` the object's id from its ShmOpen (u64 LE; BadRequest without): NotFound if the name is now another object's, so a program never sizes an object it did not open. The object is made then, zero-filled, and given as with ShmOpen - a Written of its size, and the object. Once made its size does not change (others may have it mapped): the same size again is Ok, another NotSupported. Full past the service's limit on all of /shm together (whole pages), or past an eighth of the memory the service has left; ReadOnly on a channel that may not change files; NotFound for a name not there.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 115 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## ShmUnlink (request 116)

A shared memory object's name removed (J59, POSIX shm_unlink): the name is free at once - a ShmOpen with CREATE makes a new object - and the object itself stays for as long as anyone holds it. ReadOnly on a channel that may not change files; NotFound if not there.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 116 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## SockBind (request 117)

A named AF_UNIX socket's name made (unix-named-1, POSIX bind on a path): `name` becomes a socket node - kind 3 in a Described and a listing, holding nothing - where the channel may make a file, as Open with CREATE would (ReadOnly, NotFound; Exists for any name there, socket or not: C's EADDRINUSE). `number` the socket's type, 1 SOCK_STREAM or 5 SOCK_SEQPACKET; `data` its mode (u32 LE) and the binder's pid (u32 LE). After the answer channel, `port`: an end of a channel whose other end the binder keeps - the listener's port, which the service keeps in memory only, for as long as the node is there (a Remove lets go of it; a Rename moves it) and the binder holds its end, and to which it sends nothing but SockConnect's connections. NotSupported where the store has no socket nodes; Full past the service's table of ports, or past 32 ports of one client - the channel the bind came on and every channel opened from it: a session's view and /tmp, shared by all its programs; a program's private root (a program given a root sends its binds there, each its own client); the root's own, shared by every program that sends one there - asked before the node is made, so a refused bind makes nothing; BadRequest for a port that is not a channel's end with SEND and RECEIVE. A socket's node has one name: Link of it is NotPermitted.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 117 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, port.

## SockConnect (request 118)

A connection to the named socket `name` (unix-named-1, POSIX connect on a path): the channel must reach the node and may write it, as opening it to write would need (NotFound, ReadOnly: C's ENOENT, EACCES). `number` the type, as SockBind's; `data` the connector's pid (u32 LE). After the answer channel, `connection`: the connector's end of a channel it made, which the service sends on to the listener's port - one message, the byte 255 (no request's: HERE with 127, reserved below) and the connector's pid (u32 LE), and the end as its one handle - and keeps nothing of. Answered Ok and the listener's pid (u32 LE). Refused (31, ECONNREFUSED) for a node that is no socket, or whose listener is gone, or whose port was bound for another node than the one at the name now (a roll back, a clone or a mount brought it), or for an end the kernel would not move; WrongType (32, EPROTOTYPE) for a listener of another type; WouldBlock if the port's queue is full or the kernel has no room for now; BadRequest for a connection that is not a channel's end. A pid is what the program's library said, never proof.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 118 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, connection.

## DropCache (request 119)

The service's block cache emptied of every block it keeps only to be read again (fs-cache-2, an addition to version 3), each one's page given back to the machine; those held to be written stay, and the cache grows again as it is used; the copies kept for Map go too. `name` empty, `number` 0. An Answer of the bytes given back (u64), what the service's memory fell by; 0 for a service with no cache. For `hibernate`: before the kernel's snapshot, whose image holds every page in use, and before a resume, which needs a free frame for each page of the image. ReadOnly on a channel that may not change files; NotPermitted through a user's view. A service from before refuses it BadRequest.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 119 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Ring (request 120)

A ring for this channel's requests (K251 step 3, k251-rings-1): asked only in place (HERE), on an open file's or directory's own channel, `name` "", with one handle, the service's end of a new channel - the doorbell. Answered Ok with a memory object of 135168 bytes: two rings (the `ring` crate's layout), requests from offset 0 (65536 bytes of data), answers from 65728 (65536). A record's tag is the client's number for a request, and its answer's; a request's bytes are the request as it would be sent without HERE, an answer's the answer as it would come. Only List, Read, Write, Truncate, Remove, Stat, Mkdir, Rename, Touch, Chmod, Chown, Utimes, Symlink, Readlink, Link, Attrs, AttrRead, AttrWrite, AttrRemove and WriteWhole come through it (anything else is answered BadRequest there), each served as on this channel; at most 32 owed answers. The client rings the service - a message of one byte on the doorbell - only when the request ring's sleeping word is set, and after reading answers when its waiting word is; the service wakes a client whose answer ring's sleeping word is set with a shared futex on that word. The ring goes when this channel or the doorbell closes. BadRequest on a root channel or without the doorbell; Busy past 16 rings in the service.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 120 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer, doorbell.

## Changes (request 121)

What changed where (J115, j115-rest-1, an addition to version 3): asked only in place (HERE), on a client's private root - a twin of the root (Open with TWIN), not through a user's view - `name` "", `number` 0, no handle but the channel. Answered Ok with a memory object of at least 524320 bytes the client may only map to read: the service's table of changes (`fileserver::changes`). Word 0 is "TAAJCHG1"; word 1 the count of changes; word 2 the number of the last change that may have changed anything; then 32768 words, per hash of a path, the number of its last change or a change of a name in it; then 32768 more, the number of its last change that may change what is under it. A client keeps a STAT's answer tagged with word 1 read before it asked, and answers from it again while none of the words its path reaches is past the tag. NotSupported where the service keeps no table, or through a view; BadRequest from a service before it, or asked otherwise.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 121 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## RemoveKind (request 122)

Remove with unlink's or rmdir's check (fs-small-1, an addition to version 3), laid out as Remove and served as Remove with its `number`: bit 4 (REMOVE_FILE) only if `name` itself - a symbolic link as itself - is not a directory, IsDirectory and nothing removed if it is; bit 8 (REMOVE_DIRECTORY) only if it is one, NotDirectory if not; one of the two, with bit 2 (REMOVE_COMMIT) or without - neither, both, or any other bit is BadRequest. Checked in the same request as the removal, so a directory put there between a look and the removal is never taken by unlink. A request of its own, not Remove's bits alone, so that a service from before refuses it (BadRequest) rather than removing a directory unlink was asked: a client then looks (Stat) and removes (Remove) as before, and remembers the channel for a while. Not through a ring (BadRequest there).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 122 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Pool (request 123)

A pool's administration (fs-pool-1, phase 3, an addition to version 3): `name` the pool's mount point; `number`'s low byte the kind - 0 STATUS (an Answer of text: the groups, the members with their states and counts, the walk), 1 SCRUB (every block the tree reaches read on every side, a bad side mended, in the background; answered at once), 2 REPLACE (`data` text8s: the member, the new disk), 3 ATTACH (the member, the new disk), 4 DETACH, 5 OFFLINE, 6 ONLINE (text8: the member), 7 ADD (columns u16, sides u16, the stripe unit u32, then a text8 per disk; columns and sides 0 finish the EMPTY group), 8 IMPORT (text8s: the members of the side kept, for a pool refused at start for a split brain); bit 8 (FORCE) a new disk that holds something written over, bit 9 (DISCARD) ONLINE's member taken back as a new disk; any other bit BadRequest. A change is answered with a byte - 0 done, 1 refused (nothing changed) - and the words. A member is named by its id (32 hex digits) or its disk; a disk as /mnt names it (disk, disk.2, disk.2:1). Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaSet; NotSupported for a volume on no pool.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 123 |
| 1 | name | text16 |
| after | number | u64 |
| after | data | bytes |

Handles, in order: answer.

## Answer (a reply)

What most requests are answered: a Status (0 Ok ... 25 NameTooLong, 26 WouldBlock, 27 Deadlock, 28 NoMedium, 29 Locked, 30 IsLink, 31 Refused, 32 WrongType), then what the request says.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | payload | bytes |

## Written (a reply)

What Write, WriteWhole, WriteFrom, ReadInto and ReadIntoAt are answered: the new size, or how many bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | count | u64 |

## Described (a reply)

What Stat, Open and Watch are answered: the kind 0 file, 1 directory, 2 symbolic link, 3 socket (unix-named-1); the change stamp and its time (ns); then the owner, group, mode, the times changed and read (ns), and the link count; then (version 3) which file it is on the service's volume - the same for every name of it, 0 where the path it was reached by says it (a file with one name). An older service sends the first 26 bytes, or (version 2) the first 58.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | size | u64 |
| 9 | kind | u8 |
| 10 | stamp | u64 |
| 18 | modified | u64 |
| 26 | owner | u32 |
| 30 | group | u32 |
| 34 | mode | u32 |
| 38 | changed | u64 |
| 46 | accessed | u64 |
| 54 | links | u32 |
| 58 | file | u64 |

## Linked (a reply)

What a request through a symbolic link is answered (status 16, Link): how many bytes of the name sent reach the link, then its target, for the client to go on from (J77).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | consumed | u16 |
| 3 | length | u16 |
| 5 | target | bytes |

