# Attributes: small typed values kept with a file, TaajFS version 10 (attrs-1)

*Journal entry #358 · attrs-1, written on TheJat-WSL, 2026-12-08, at the user's request: "go ahead with J111 attributes". After pkgfs-1 (J99), which added the item.*

## Why

Haiku's file system keeps **attributes** with a file: a mail's sender and subject, a song's artist, a rating. Programs read them without opening or parsing the file, and with indexes (J112) the system answers "every mail from alice" without walking the disk; with live queries (J113) a window stays up to date as mail comes in. J111 is the first step: the values themselves, on the disk, through the file service, libc and the shell.

## What it is

- **On the disk (TaajFS version 10).**
  - A file's attributes are in one block of their own, the **attribute block** ("JAA8"): a header (magic, count), then for each attribute its type (u32), the lengths of its name and value (u16 each), the name, the value. Sorted by name, one of each.
  - The version-8 inode had 8 spare bytes at 72. They now hold the attribute block's number and CRC32; 0 is none. An inode written before keeps zeros there and has none.
  - One block for all of a file's attributes: names up to 255 bytes, a value up to 4079, all of them together 4088 bytes.
  - Types, as four letters, the same values Haiku's BFS uses: `CSTR` string, `LONG` int32, `LLNG` int64, `DBLE` double, `BOOL`, `TIME`, `RAWT` raw. A fixed-size type checks its value's length (an int32 is 4 bytes).
- **The volume** (`taajfs::Volume`): `attributes`, `attribute`, `set_attribute`, `remove_attribute`, `set_attributes` (a whole list, as a copy gives it).
  - Each change is one commit: the new attribute block, a new copy of the inode, the directories above it. The file's stamp and modified time stay (`make` sees no change); its `ctime` moves.
  - The volume is raised to version 10 before the first attribute is written, as every version is.
  - Every inode rewrite keeps the attribute pointer: writes, truncations, `put` over the file, chmod/chown/utimes, a rename, a second name (J109), the upgrade of an older inode.
  - The attribute block is counted with the file's index blocks (`file_layout8`), so the free map, the walks, removing a file and the commit's diff all know it without code of their own.
  - `taajfs::check` reads it through its CRC, checks its layout, and finds it if it is another file's too.
- **The file protocol**: ATTRS (26), ATTR_READ (27), ATTR_WRITE (28), ATTR_REMOVE (29); statuses NoAttribute (19, ENODATA) and NotSupported (20, ENOTSUP). The two that change are refused on a read-only channel. On a symbolic link they answer Link, and the client follows it, as for READ. A change is a CHANGED event for whoever watches the file.
  - `idl/files.idl` describes them, and `make idl` wrote out the Rust, the C header and `docs/protocols/files.md`.
- **The stores**: TaajFS's (`DiskStore`) and `/tmp`'s memory (`RamStore`, the same limits, kept by renames and dropped with the file). The others - /dev, /proc, FAT, packages - list none and refuse to set one (NotSupported).
- **`taaj::files`**: `Files::attributes`, `read_attribute`, `write_attribute`, `remove_attribute`, `copy_attributes`, and the same on an open `File`.
- **libc**: `sys/xattr.h`, with `getxattr`, `setxattr`, `listxattr` and `removexattr`, each also in its `l` and `f` forms.
  - They read and write bytes. A new attribute is of type raw; one that is there already keeps its type if the new bytes suit it.
  - `XATTR_CREATE` and `XATTR_REPLACE` are honoured.
  - Errors are as Linux gives them: ERANGE, ENODATA, EEXIST, E2BIG, ENOSPC (the file's attributes full), ENOTSUP. A symbolic link itself has none, and `lsetxattr` on one is EPERM.
  - `ENOTSUP` is in `errno.rs` now, and `EOPNOTSUPP`'s text says files too.
- **`attr`** (on every disk): `attr FILE...` lists name, type and value; `attr get FILE NAME`; `attr set [-t TYPE] FILE NAME VALUE` (string, int32, int64, double, bool, time, raw); `attr rm FILE NAME...`.
- **`cp`** copies a file's attributes with it, and says so when the copy's store keeps none. **`mv`** is a rename: the same file, its attributes with it.
- **`tfstool`**: `attrs IMAGE PATH` lists them, `setattr IMAGE PATH NAME TEXT` gives a string attribute; `dump` shows a file's attribute block.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where they live | One block per file, named by the inode's spare bytes | Inside the inode's pointer area (BFS's "small data"): its room depends on the file's size, and a file growing would have to move them. A hidden directory of attributes, as the inode table: a lookup per file, and a second tree to keep in step with every rename |
| How much | 4 KiB per file in all | Values of any size, as BFS's big attributes in a file of their own: J111's uses (mail headers, ratings, a song's tags) are small, and one block keeps a change one block. Bigger can come as a version of its own |
| Typed | Yes, BFS's four-letter types | Bytes only, as Linux's xattrs: J112's queries compare values (`rating > 3`), and need to know what a value is |
| Names | Any UTF-8, 1 to 255 bytes | Linux's `user.` namespace rule: there is one kind of attribute here, and Haiku's names (`MAIL:from`) have none |
| Directories | None in J111 (IsDirectory, EPERM in libc) | Their metadata lives in their first block's header, with no spare room; a version of its own when something needs them (Haiku keeps a folder's window position in one) |
| A symbolic link | The protocol follows it; the volume could keep them | As Linux, where user attributes on links are refused |
| ctime and stamp | ctime moves, stamp stays | A new stamp would make `make` rebuild everything whose source had a tag added |
| /tmp | Keeps them, as TaajFS does | Refusing would lose a file's attributes on every copy through /tmp |

## How it was written

Bottom up, each layer tested before the next: the block's layout and its tests (`format.rs`), the volume (`volume.rs`, `check.rs`), the protocol and the two stores (`fileserver`), the client (`user/src/files.rs`), then `attr`, `cp`, libc, `tfstool`, and the boot test.

## Bugs

### 1. getxattr through a symbolic link said ENODATA

- **Evidence.** The first boot64-test with clib's new checks: `clib: FAILED: getxattr through a symbolic link`, `library: 1 of 289 checks failed`.
- **Cause.** The file service answered attribute requests on a symbolic link about the link itself, which has none. A request that should act on what a link points to has to answer Link, so that the client follows it (J77). STAT does this; the new requests did not.
- **Fix.** `answer_request` answers Link to all four attribute requests on a link. The nodes test of paths through links now also asks ATTRS and ATTR_READ through one.
- **Proof.** boot64-test: `library: 289 checks, all passed`.

### 2. The night test: the protocols crate fell below its coverage floor

- **Evidence.** The night test's `make coverage` (2026-12-08): `protocols  96.0%  ...  96  BELOW ITS FLOOR`.
- **Cause.** Each message `tools/idl` writes has a `decode` whose first line refuses another message's bytes, and no test gave any message another's bytes: 162 such lines were never run. The four attribute messages added four more, and that was enough to cross the floor.
- **Fix.** One test in `protocols/src/tests.rs`, `a_message_refuses_another_ones_bytes`: every message of every protocol decodes a byte that is not its own, and each protocol's `Request` a byte that is none of its messages'. A new message goes in its list.
- **Proof.** `python3 tools/coverage.py protocols`: 100.0% of lines (floor 96).

## How I checked it

- **`cargo test` in `taajfs/`: 180 tests.** The new ones:
  - attributes survive a remount, and the volume becomes version 10 only at the first one;
  - setting one keeps the stamp, the time and the data blocks, and the same value again writes nothing;
  - writes, truncations, `put`, chmod, utimes, rename and a hard link keep them, and a change through one name is seen through the other;
  - removing the file, or its last attribute, gives back every block;
  - too much (TooBig), a bad name, a value of the wrong size, a directory and a missing file are refused and change nothing;
  - an older volume's file is upgraded when it gets one;
  - a damaged attribute block is an error (Checksum), and the file itself is still read;
  - a power cut at every write of a `set_attribute` leaves the old attributes or the new ones, and a free map that matches the tree;
  - the format's tests (round trip, the largest value that fits, damaged blocks, names and types);
  - the checker: a version-10 volume checks clean, and a damaged attribute block is found on its file.
- **`cargo test` in `fileserver/`: 79 tests.** The same requests on the disk store and on `/tmp`'s, through `serve`:
  - given, read, listed, replaced, removed;
  - refused when read-only, a directory, missing, too big, or the wrong size;
  - kept by a rename, and kept on the disk after a remount;
  - a store that keeps none lists none and refuses;
  - through a symbolic link, the answer is Link.
- `make idl-check`; `cargo test` in `protocols/` (40) and `tools/tfstool-rs` (11).
- **boot64-test**: clib's new `attributes()`, 21 checks of the libc calls on TheTaaJ:
  - set, get, list, the size-0 forms and ERANGE;
  - XATTR_CREATE and XATTR_REPLACE;
  - the `f` forms on an open file;
  - E2BIG and ENOSPC;
  - through a symbolic link, and on the link itself;
  - remove, and remove again.
- **`make attrs64-test`** (new, in test64 after fsbench64-test), on x86_64 and AArch64. The host gives `mail` an attribute, then the shell types:

| Typed | Says |
|---|---|
| `attr mail` | `MAIL:from  string  alice` (given on the host) |
| `attr set -t int32 mail rating 7`, `attr set mail MAIL:subject lunch` | nothing |
| `cp mail copy`, `attr copy` | `copy: 6 bytes`, then all three, `rating  int32  7` among them |
| `cp mail tmp/m`, `attr tmp/m` | `tmp/m: 6 bytes`, and all three, from memory |
| `mv copy moved` | nothing |
| `attr rm mail MAIL:subject`, `attr get mail MAIL:subject` | `attr: mail: MAIL:subject: no such attribute` |
| `attr set -t int32 mail bad x` | `attr: x: not a number` |
| `attr set docs a b` | `attr: docs: a: is a directory` |
| `attr set dev/null a b` | `attr: dev/null: a: this file system keeps no attributes` |
| `attr set -t double moved score 2.5`, `attr moved` | `score  double  2.5` |

  Then on the host:
  - `tfstool fsck` passes on each disk;
  - `tfstool attrs` shows `mail` with exactly `MAIL:from` and `rating` (`LONG 4 07000000`);
  - `moved` has the subject and `score  DBLE  8  0000000000000440`;
  - `copy` is gone.

## Not done

- **Directories have no attributes.** They need room in a directory's first block, a version of its own.
- **One block per file.** A value bigger than 4079 bytes (an icon, a thumbnail) needs attributes kept in a file of their own, as BFS's big ones.
- **Indexes and queries are J112; live queries are J113.** A CHANGED event for every attribute change is already sent, for J113 to build on.
- **`ls` does not show attributes.** `attr` does.
- **FAT keeps none.** Copying to a USB stick says so, and copies the bytes.
- **XATTR_CREATE and XATTR_REPLACE are two requests**, a look and then a write. A program changing the same attribute in between could slip through.

## What I learned

- An operation added to the file protocol must say Link for a symbolic link if it acts on what the link points to. The client's link following depends on that answer.
- A new libc header changes rustc's stamp (`tools/build-rustc.sh` hashes every `libc/include` header): the first night test of this branch rebuilds the TheTaaJ rustc, about an hour.

## Testing note

- `make attrs64-test`: "attrs64-test passed". Its logs are `build/attrs64.log.x86_64` and `.aarch64`, with the disks' `fsck`, `attrs` and `ls` beside them.
- On TheTaaJ: `attr set -t int32 FILE rating 5`, `attr FILE`, `attr get FILE rating`, `attr rm FILE rating`. In C: `#include <sys/xattr.h>`.
- On the host: `tfstool attrs IMAGE PATH`, `tfstool setattr IMAGE PATH NAME TEXT`.
