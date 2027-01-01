# Backups (K303, backup-1): the design and the format

*Written on MaK-WSL, 2027-01-01, before the code, on `backup-1`. The full OS audit (`os-audit-1`, items 7 and 14) found "Backup tool: missing - no program, row or branch"; the user approved building it. This file is two things: the design (why each choice), and the **format**, written out in full so that a backup made today can be read in ten years by someone who has only this file (section "The format"). A second, independent reader (`tools/backup-read.py`, Python and its `cryptography` package) was written from this file alone, to prove it is enough.*

**The rule above every other: a backup that can't be restored is worse than none.** Every choice below is judged first by "can this lose data, or make a backup look good when it is not", then by security, then by speed.

## What it is

`backup` is a program. It copies a tree of files (a user's home by default; the whole system for an administrator) into a **repository**: a directory on any disk TheTaaJ can write - a USB stick (FAT, exFAT), a Linux disk (ext4), a Windows disk (NTFS), another TaajFS disk, or a directory on the system disk. Each run adds a **backup** (called a *snapshot* in the format, as restic and borg say). Files are cut into **chunks** by their content; a chunk already in the repository is not stored again, so every backup after the first stores only what changed, yet each one is complete by itself. Everything in the repository is **compressed, encrypted and authenticated**: a lost stick shows nothing, and any change to it is found.

```text
backup init REPO                          a new repository (asks for its password)
backup run REPO [SOURCE] [--exclude PAT]  a backup of SOURCE (default: the home)
backup list REPO                          the backups, newest last
backup ls REPO BACKUP [PATH]              what one holds
backup restore REPO BACKUP [PATH] --to DIR      into a new (or empty) directory
backup restore REPO BACKUP --over [--yes]       over the original, what was there kept
backup compare REPO BACKUP DIR            a backup against a tree: same or what differs
backup verify REPO [BACKUP]               every chunk read, every MAC checked
backup prune REPO --keep-last N --keep-daily N --keep-weekly N --keep-monthly N
backup forget REPO BACKUP                 one backup taken out (its chunks go at the next prune)
backup unlock REPO                        a lock left by a machine that stopped
```

## Decisions, and the evidence for each

### 1. Method: a TaajFS snapshot, then copy from it

**What:** an administrator's backup of a TaajFS volume takes a TaajFS snapshot first (`snap.rs`, file request 109), makes a writable clone of it (request 110, at `/.clones/NAME`, j114-rest-1), reads every file from the clone, and deletes both at the end. So every file is read as it was at one instant: no file changes mid-backup, and files that must agree with each other (a database and its journal, a mail folder and its index) agree.

**Why a clone and not the snapshot:** TaajFS snapshots are not reachable by path; clones are (`fileserver/src/disk.rs`, "A writable clone's files are at `.clones/NAME/...`"). A clone of a snapshot costs no copying (copy-on-write) and is never written by the backup.

**A user cannot:** the file service shows `.clones` only to the administrator's channel, and refuses SNAPSHOT to the channel for reading and to a user's view (`fileserver/src/view.rs`: a clone "holds a whole tree as it was, every home and private path in it"). TaajFS snapshots are of the whole volume, so letting a user take one would let them read other homes through it. So **a user's backup reads the live tree**, and makes up for it file by file:

- each file's size, modified time, change time and identity are read before it is read and again after;
- if they differ, it is read again (up to three times);
- if it still changes, the last copy is kept, marked **"changed during the backup"** in the backup, and named in the run's summary and in the backup's list of problems.

Nothing changes silently: a backup that is not a consistent point in time says so (`consistent: no` in `backup list`), and says which files may be torn. A per-user snapshot (a clone that shows only the user's home) needs a file-service request that does not exist yet: **Not done**, in the journal.

**Other volumes** (FAT, ext4, NTFS at `/mnt`, or `/tmp`) keep no snapshots: their backups are live, as a user's.

### 2. Format: content-addressed chunks, as restic and borg do

**What:** a file's bytes are cut into chunks where the content says (content-defined chunking), each chunk named by a keyed hash of its bytes, stored once. A directory is a **tree** object listing its entries; a file's entry lists its chunks' ids; a backup is a **snapshot** object naming the root tree. Unchanged files and directories produce the same ids, so a second backup of an unchanged home stores one new tree and one snapshot.

**Why:** it is the design that two mature tools converged on (restic: blobs, trees, snapshots; borg: chunks, items, archives). It makes every backup a full one for restoring (no chain of increments to replay - the chain is what loses data when one link breaks) while storing only changes. Deleting a backup is just deleting its snapshot and, later, the chunks nothing else uses.

**Chunking:** a gear-hash rolling boundary (FastCDC's idea, without its normalisation): minimum 256 KiB, a boundary when the hash's low 20 bits are zero (about 1 MiB past the minimum on random data), maximum 4 MiB. The gear table (256 64-bit words) is derived from the repository's key, so chunk boundaries - visible as object sizes - cannot be used to recognise a known file (borg's "chunker seed" reason). **Readers never need the chunker:** only writers cut.

**One object per file**, in 256 directories (`data/00` to `data/ff`), not packs. Packs (restic) are for cloud storage, where a request costs; on a local disk, one object per file makes every step simple and atomic: an object is written, then renamed into place (below), and prune deletes a file. With chunks of about 1 MiB, a FAT32 directory (65,534 entries, a 62-character name taking 6) holds about 10,900 objects, so 256 of them hold about 2.8 million: 2.8 TB of unique data. Small files are one small object each (a home of 50,000 small files is 50,000 objects): packing small objects is **Not done** (journal).

**FAT's 4 GiB file limit:** no object is larger than 16 MiB plus 76 bytes (chunks are at most 4 MiB; trees and lists at most 16 MiB), so a file of any size is stored on FAT.

### 3. Compression: LZ4, not zstd

The brief said zstd. **There is no zstd in TheTaaJ's Rust**: `grep -ri zstd` finds only a comment (`user/src/bin/common/fetch.rs`, "another coding (br, zstd: not asked for)"). The codecs there are LZ4's block format (`taajfs/src/lz4.rs`, J117: TaajFS's compressed extents, no_std, fuzzed with the file system) and DEFLATE (`image/src/deflate.rs`: one block of fixed Huffman codes, written for PNG, "not zlib's ratio"). Writing a zstd encoder and decoder is a project of its own (the reference is 30,000 lines of C), and a home directory's bulk (photos, music, video, archives) is already compressed.

So: **LZ4 blocks** (the format every LZ4 library reads, lz4.org's "LZ4 Block Format Description"), chosen per object: an object is stored compressed only if that makes it smaller. The object header has a codec byte, so zstd (2) can be added later without changing anything else; a reader that meets a codec it does not know says so and stops.

### 4. Encryption and authentication

**ChaCha20-Poly1305 (RFC 8439)**, from the crypto crate (`crypto::chacha20poly1305`, "ours" in K180's table of what real secrets use, `crypto/src/chosen.rs`), for the reasons TaajFS encryption chose it (`docs/design/taajfs-encryption.md`): constant-time without AES instructions, on every CPU TheTaaJ runs on.

**Nonces: synthetic (SIV-style), never random, never a counter.** A repository is written by many runs, from many machines, possibly with a clock that is wrong, and after power cuts; a counter would repeat, and a random 96-bit nonce is safe only up to about 2^32 messages per key. Instead each object's nonce is a keyed hash (BLAKE2b, a key of its own) of everything the object says: its kind, its codec and its stored bytes. Two objects get the same nonce only if they are the same bytes - and then their ciphertexts are the same too, which gives away nothing that the object's id (below) does not. This is the SIV construction (RFC 5297's idea; Rogaway and Shrimpton's deterministic authenticated encryption), with a PRF key separate from the cipher key.

**Ids: a keyed hash.** An object's id is BLAKE2b-256 under the repository's id key of its kind and its plain bytes. Unkeyed ids (SHA-256 of the content, as restic's) let anyone holding the stick test whether it holds a given file; keyed ones do not. The id is checked after decrypting, and must also be the object's file name: an object moved, swapped or copied under another name is found.

**Keys.** A random 32-byte **master key**, made at `init` from the kernel's generator (`taaj::random`), never changes. From it, HKDF-SHA256 (RFC 5869, salt = the repository id) makes the object key, the id key, the nonce key and the gear table. The master key is kept only **wrapped**, in key files (`keys/`), as restic does: each key file wraps it under one secret.

- **A password (Argon2id, RFC 9106):** `crypto::argon2`, 64 MiB, 3 passes, 1 lane by default, a random 32-byte salt per key file. The parameters are in the key file, so a later machine can ask for more. Always present: **the password is what restores onto a fresh install**, where no keyring exists.
- **The user's keyring (keyd):** a key file may instead hold the master key sealed by a keyd key kept in the user's ring (`backup key add-keyring`), so a scheduled backup runs with the ring unlocked and nobody typing a password. **Not done** in backup-1 (the format's key kind 2 is reserved for it; readers that do not know it skip that key file).

**Changing the password** is adding a key file and removing the old one: each step atomic, never a moment with none (`backup key add`, `backup key remove`, refusing to remove the last: **Not done** in backup-1, journal).

**What the repository shows without the password:** how many objects there are and each one's size (about the chunks' sizes, after compression), how many backups there are and when they were written (file times), the Argon2id parameters, and that it is a TheTaaJ backup. Not: any name, size, time, owner or byte of any backed-up file, or how many files there are.

**Tampering:** every object is authenticated, and its id is checked against its name and its contents. An attacker without the key can delete objects or backups, or put back older copies of a whole repository (rollback of the whole, as for TaajFS: not detected), but cannot change one byte without `verify` and `restore` saying which object is damaged.

### 5. Targets

**A directory on any disk TheTaaJ mounts** (`/mnt` by `mnt`: FAT, exFAT, ext4, NTFS, TaajFS; `/mnt/usb` for a stick plugged in): the program uses only create, write, append, read, rename, remove, list, make-directory and sync, which every store does. It does not need rename to replace a file (it never renames onto a name that exists), hard links, symbolic links, modes or attributes **on the target**: those of the backed-up files are inside the objects.

**Later:** SMB (`smb-1`, another lane, not pushed) and SFTP (ssh exists): a repository reached through the same small set of operations. `backup` keeps the target behind a trait (`Target` in the crate), so each is one more implementation: **Not done** (journal).

### 6. What is backed up, and whose rights

- **Default:** the user's home (`/home/NAME`, from the session; `/` for the administrator's shell, which has no home, so it must be named).
- **The whole system:** an administrator names `/`. Only the administrator's channel reaches every home and `etc/private`; the file service decides, not `backup`.
- **Always excluded:**
  - other file services' mounts (`/mnt`, `/tmp`, `/proc`, `/dev`, `/efi`, `/system`): `/` means the volume, not the namespace;
  - the repository itself, when it is under the source (else each backup would back up the last one);
  - `.clones` (other clones), and the file service's own `.taaj-removed`.
- **Excluded by default** ("caches and build outputs"): any directory named `.cache` (the XDG cache, freedesktop.org's Base Directory spec), and **any directory holding a `CACHEDIR.TAG` file** whose first 43 bytes are the Cache Directory Tagging Specification's signature - which cargo writes into every `target/` (so Rust build outputs are out), as do many other tools. `--no-default-excludes` turns both off.
- **`--exclude PATTERN`:** a name (`*.o`, `node_modules`: matched against every name, `*` and `?` wildcards), or a path from the source (`/Downloads`). What was excluded is written in the backup.

**Rights.** A user's shell is given a *view* of the volume (`fileserver/src/view.rs`): their home, read and written; the rest read only; other homes and private paths not there at all. So **a user backs up only what they may read, and restores only where they may write** - the file service enforces it, `backup` is not trusted with more. The administrator's shell holds the root's channel: every file.

**Least privilege for the process.** Its manifest (`user/manifests/backup.manifest`) gives it the file service and `/mnt`, nothing else: no network, no devices, no keyring (until the keyring key kind is built). Inside, it narrows itself further:
- a restore writes only through a channel **confined to the restore's directory** (`Files::confined`, k264-3): no path can leave it, a symbolic link that leads out is refused by the client library (as Linux's `openat2` with `RESOLVE_BENEATH`), not followed;
- sources are only read.
What manifests cannot say yet is "read this tree, write that one": a manifest grants services, not paths. A backup process that holds only a read-only channel for its sources needs `backup` split into two processes (a reader given `reader from files.look`, and a writer given the target): **Not done**.

### 7. Restore

- **Into a new place** (`--to DIR`): DIR must not exist (it is made) or be empty. Everything is written through DIR's confined channel.
- **One file or folder:** `restore REPO BACKUP PATH --to DIR` restores PATH (and all under it) as `DIR/LASTNAME`.
- **Over the original** (`--over`): the backup is restored into a new directory inside the original (`.backup-restore-TIME`); then, for each name at the top of the backup, what the original has by that name is **moved** into `.before-restore-TIME` inside it, and the restored one moved into its place - two renames on one volume, each atomic. **Nothing is deleted**: what was there is in `.before-restore-TIME` until the user removes it. Files the original has that the backup does not stay (as restic's restore). It asks "type yes" unless `--yes` is given. Why not rename the original away whole: a user's view refuses renaming their home itself (view.rs), and this way works for a home and for any folder.
- **Browsing:** `list` and `ls`. A file system view of a repository (`backup mount`, at `/mnt/backup`, as `restic mount`): **Not done**.
- **Onto a fresh install:** nothing but the repository and the password is needed - no keyring, no record on the system disk. `backup restore /mnt/usb/backups latest --to /home/ann/restored`, or as the administrator `backup restore ... --over` of `/home/ann`. Owners are set when the administrator restores (a user's restore leaves files owned by the user: the file service refuses CHOWN to them), modes and times always.

**A hostile or damaged repository must never crash a restore nor write outside its target.** Defences, each tested (host fuzzing of every decoder, and hand-made hostile repositories):
- every object's MAC and id are checked before a byte of it is used;
- every length is checked against what is left before it is read (no panics, no huge allocations: an object's plain size is at most 16 MiB, and is checked before decompressing; Argon2id's memory in a key file at most 256 MiB);
- every name is one name: 1 to 255 bytes of UTF-8, no `/`, no NUL, not `.` or `..`; names in a tree are strictly increasing, so none repeats (a symbolic link and a directory cannot share a name);
- paths are only ever built by joining checked names under the target, and written through the confined channel;
- files are created with CREATE | EXCLUSIVE | NOFOLLOW (never opened through anything already there), and symbolic links are made **last**, after every file and directory, so no write goes through a link the restore made;
- a file's size is not trusted: the bytes written are the chunks', and if they do not add up to the size the file is reported damaged;
- trees are walked with a depth limit (256) and, in verify and prune, each tree once.

### 8. Retention: forget and prune

- `forget` removes a backup's snapshot file: the backup is gone, its chunks stay.
- `prune --keep-last N --keep-daily N --keep-weekly N --keep-monthly N` keeps, among the backups of each source, the newest N; the newest in each of the N most recent days, ISO weeks and months that have one (restic's rules, in UTC); forgets the rest; then collects garbage.
  - It refuses to run with no `--keep-*` at all (that would forget every backup), and always keeps the newest backup of each source.
  - `--dry-run` says what it would do.
- **Garbage collection:**
  1. the repository is locked exclusively (no backup runs meanwhile - else its new chunks, not yet named by any snapshot, would look unused);
  2. the snapshots to forget are removed;
  3. **mark:** every remaining snapshot is read, and every tree under it, collecting every id used. If any snapshot or tree cannot be read or checked, **prune stops and deletes nothing**: an incomplete set of used ids would delete used chunks;
  4. **sweep:** every object not in the set is removed.
- **Interrupted at any step** (power cut, disk error, killed): the backups kept are whole - step 2 removes only backups being forgotten, step 4 only objects nothing kept uses - and the next prune finishes the job. Tested by failing each single operation in turn (host tests).

### 9. Crash safety

**The commit point is the snapshot file.** A run writes:
1. its lock;
2. the objects, each written to `tmp/` and, after a `sync` of the target (every 64 MiB and at the end), renamed into `data/XX/` - so **no object is ever in `data/` unless all its bytes were on the disk first**, and a later run, which trusts what it finds in `data/`, never reuses half an object;
3. a `sync`, then the snapshot, written to `tmp/`, synced, renamed into `snapshots/`, synced;
4. its lock removed.

An interruption at any point leaves the earlier backups as they were (nothing of theirs is written or renamed), some objects in `data/` that nothing names yet (kept - the next run reuses them, so it **resumes** where the last stopped, without reading them again from the source; prune removes any left unused), and files in `tmp/` (removed by the next run or prune).

**A full target** (the file service's `Full`): the run removes the object it was writing, says `backup: the target is full (N MiB free): this backup is not made; the earlier ones are intact. Free space on it, or prune.`, and exits 1. No snapshot is written.

**Locks** (`locks/`): a run and a prune hold one exclusively; restore, verify and compare hold one shared. A process writes its lock, then lists the others, and if one conflicts it removes its own and stops (two at once both stop; never both go on). A lock says which machine, process, operation and boot wrote it, and when; a run refreshes it every 5 minutes. **A lock is stale** - and removed by the next run, with a message - if it was written in an earlier boot of this machine, or was not refreshed for 30 minutes. `backup unlock` removes any by hand.

**Leftover TaajFS snapshots:** a run that is cut off leaves its snapshot and clone (`bkp-` and the run's id). The next run of the administrator deletes any `bkp-` snapshot and clone whose lock is gone or stale.

### 10. Scheduling

**Nothing in TheTaaJ runs jobs at times:** init starts services (`user/services/*.service`, `servicefile`), and none has a timer; there is no cron. So backup-1 builds the half that belongs to `backup`:
- `backup run REPO --if-older 24h`: if REPO is not there (the stick is out), or its newest backup of this source is younger than 24 hours, it says so and exits 0 without doing anything; otherwise it runs.

The other half - something that starts it each hour, or when a disk is plugged in (`mnt` says when a stick is mounted) - is **Not done**: a `timer` line for service files (`every 1h`) in init, and a keyring key so that it needs no password. Both in the journal's Not done and K303's row.

### 11. The user interface

The `backup` command (above) is the interface. A Backup window (on the toolkit) is **Not done**.

## The format (version 1)

Everything a reader needs. All integers are **little-endian**, unsigned. "str16" is a u16 length and that many bytes of UTF-8; "bytes32" is a u32 length and that many bytes. Hex is lower case.

### The repository's directory

```text
REPO/
  README.txt          plain text: what this is, and where this document is
  config              the repository's id and settings
  keys/KEYNAME        the master key, wrapped (one file per password or keyring key)
  data/XX/REST        an object: XX its id's first 2 hex digits, REST the other 62
  snapshots/ID        a snapshot object (ID its id, 64 hex digits)
  locks/NAME          a lock (plain text)
  tmp/NAME            unfinished writes: ignore
```

### The algorithms

| What | Algorithm | Reference |
|---|---|---|
| Password to key | Argon2id, version 0x13 | RFC 9106 |
| Key derivation | HKDF-SHA256 | RFC 5869 |
| Encryption | ChaCha20-Poly1305 (96-bit nonce) | RFC 8439 |
| Ids and nonces | BLAKE2b (keyed) | RFC 7693 |
| Compression | LZ4 block format (no frame) | lz4.org, "LZ4 Block Format Description" |

### config

```text
offset size  field
0      8     magic "TAAJBKUP"
8      4     format version: 1
12     16    repository id (random)
28     ...   an object (below) of kind 5, the config body
```

The config body, once opened (plain bytes):

```text
4   chunker minimum (262144)
4   chunker mask bits (20)
4   chunker maximum (4194304)
8   made: nanoseconds since 1970 (UTC), 0 if not known
str16  made by (program and version, free text)
```

### Keys

From the master key `M` (32 bytes) and the repository id `R` (16 bytes), with HKDF-SHA256 (salt `R`, input key `M`), each its own `info`:

| Key | info (ASCII) | Length |
|---|---|---|
| object key `KE` | `taaj-backup 1 object key` | 32 |
| id key `KI` | `taaj-backup 1 id key` | 32 |
| nonce key `KN` | `taaj-backup 1 nonce key` | 32 |
| gear table | `taaj-backup 1 gear` | 2048: 256 u64s (writers only) |

### A key file (keys/KEYNAME)

```text
0   8   magic "TBKEY\0\0\0"
8   4   version: 1
12  4   kind: 1 password (Argon2id); 2 keyring (reserved); others: skip the file
16  16  the repository id (must be config's)
kind 1:
32  4   Argon2id memory, KiB (8 to 262144)
36  4   passes (1 to 64)
40  4   lanes (1 to 16)
44  32  salt
76  12  nonce
88  32  the master key, encrypted
120 16  Poly1305 tag
(136 bytes in all)
```

`K = Argon2id(password, salt, memory, passes, lanes, 32 bytes out, no secret, no associated data)`; `M = ChaCha20-Poly1305-Open(K, nonce, aad = bytes 0 to 75, ciphertext, tag)`. A wrong password is a tag that does not match. To open a repository, try every key file of kind 1. KEYNAME is 16 hex digits, random; it means nothing.

### An object

Every object - in `data/`, in `snapshots/`, and config's body - is:

```text
0   4   magic "TBOB"
4   1   kind: 1 chunk, 2 tree, 3 list, 4 snapshot, 5 config
5   1   codec: 0 stored as is, 1 LZ4 block
6   2   0
8   4   plain length P (at most 16 MiB = 16777216)
12  4   stored length S (codec 0: S = P; codec 1: S < P, S >= 1)
16  32  id
48  12  nonce
60  S   the stored bytes, encrypted
60+S 16 Poly1305 tag
(76 + S bytes in all; the file is exactly that long)
```

To read one:
1. check the magic, a kind you expected, the reserved 0, P and S within their limits, and the file's length;
2. `stored = ChaCha20-Poly1305-Open(KE, nonce, aad = bytes 0 to 59, ciphertext, tag)`;
3. codec 1: `plain = LZ4-block-decompress(stored)`, which must give exactly P bytes; codec 0: `plain = stored`;
4. `id = BLAKE2b(out 32, key KI, message = [kind] || plain)` must equal the header's id, and the file's name (for `data/` and `snapshots/`).

Writers: `nonce = BLAKE2b(out 12, key KN, message = bytes 0 to 47 of the header || stored)`. (Readers need not check it.)

### A chunk (kind 1)

A piece of a file's bytes. Nothing else.

### A tree (kind 2)

A directory: its entries, in strictly increasing byte order of their names.

```text
4   entry count
then each entry:
  str16  name (1 to 255 bytes; no "/", no NUL; not "." or "..")
  1      type: 1 file, 2 directory, 3 symbolic link
  4      mode (permission bits, the low 12 bits: 0o7777)
  4      owner (user id)
  4      group
  8      modified, ns since 1970 (0: not known)
  1      flags: bit 0 changed during the backup (the copy may be torn);
                bit 1 a hard-link group follows; others 0
  8      (bit 1 only) link group: entries of one backup with the same number are one file with several names
  2      attribute count
         each: str16 name, 4 type (TaajFS's four letters, J111), bytes32 value (at most 65535 bytes)
  file:
    8    size
    1    content form: 0 the ids here; 1 the ids of lists (kind 3), whose ids, in order, are the file's
    4    id count
    32 x count   ids
  directory:
    32   the tree's id
  symbolic link:
    bytes32  its target (1 to 4095 bytes)
```

A file's bytes are its chunks' plain bytes, in order; their lengths add up to its size. A chunk of only zero bytes may be restored as a hole.

### A list (kind 3)

```text
4   count (at most 131072)
32 x count   chunk ids
```

### A snapshot (kind 4)

```text
4   version: 1
8   started, ns since 1970
8   finished
32  the root tree's id (the source directory itself)
str16  source path (as given, resolved: "/home/ann")
str16  machine (free text)
str16  user
1   consistent: 1 read from a TaajFS snapshot; 0 read live
8   files, 8 directories, 8 symbolic links, 8 bytes (the files' sizes added)
8   bytes stored new by this run, 8 objects stored new
4   problem count; each: str16 path, str16 what (files not backed up, or changed during it)
2   exclusion count; each: str16 pattern
32  the parent backup's id (the one compared against for speed), or 32 zero bytes
```

### Locks (locks/NAME)

Plain text, lines `key=value`: `kind=shared|exclusive`, `op=`, `machine=`, `pid=`, `time=` (ns since 1970), `boot=` (this boot's start, ns since 1970). Readers of the backups ignore them.

## Tests

- **Host** (`cd backup && cargo test`, in `make kernel64-test`'s list): the codec round trip and every refusal; a fuzzer (`cargo test` runs it for a fixed time, with a fixed seed: hostile objects, trees, key files, lists) - nothing panics, nothing is written outside the target; path traversal, symbolic links, duplicate names, huge sizes; dedup; a wrong password; tampering (every byte of an object flipped in turn); prune's GC with a failure injected at every operation, each followed by a check that every kept backup restores; a backup cut off at every operation, then resumed.
- **Boot** (`backup64-test`, `tools/backup-test.sh`): files of every kind backed up to a FAT disk and an ext4 one, changed, backed up again (the dedup measured), restored whole and in part, compared; a chunk damaged and found; QEMU killed during a backup, booted again: the old backups verify and the next run succeeds; prune, verify. And the FAT disk's repository read **on the host by the Python reader**, its files compared with the originals.
