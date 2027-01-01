# Backups (K303, backup-1): the design and the format

*Written on MaK-WSL, 2027-01-01, before the code, on `backup-1`; revised after an independent adversarial review (section "The review", at the end), each of whose findings is answered here. The full OS audit (`os-audit-1`, items 7 and 14) found "Backup tool: missing - no program, row or branch"; the user approved building it. This file is two things: the design (why each choice), and the **format**, written out in full so that a backup made today can be read in ten years by someone who has only this file (section "The format"). A second, independent reader (`tools/backup-read.py`, Python and its `cryptography` package) was written from this file alone, to prove it is enough.*

**The rule above every other: a backup that can't be restored is worse than none.** Every choice below is judged first by "can this lose data, or make a backup look good when it is not", then by security, then by speed.

## What it is

`backup` is a program. It copies a tree of files (a user's home by default; the whole system for an administrator) into a **repository**: a directory on any disk TheTaaJ can write - a USB stick (FAT, exFAT), a Linux disk (ext4), a Windows disk (NTFS), another TaajFS disk, or a directory on the system disk. Each run adds a **backup** (called a *snapshot* in the format, as restic and borg say). Files are cut into **chunks** by their content; a chunk already in the repository is not stored again, so every backup after the first stores only what changed, yet each one is complete by itself. Everything in the repository is **compressed, encrypted and authenticated**: a lost stick shows nothing, and any change to it is found.

```text
backup init REPO                          a new repository (asks for its password)
backup run REPO [SOURCE] [--exclude PAT]  a backup of SOURCE (default: the home)
backup list REPO                          the backups, newest last
backup ls REPO BACKUP [PATH]              what one holds
backup restore REPO BACKUP [PATH] --to DIR      into a new (or empty) directory
backup restore REPO BACKUP --over DIR [--yes]   over DIR, where it came from; what was there kept
backup compare REPO BACKUP DIR            a backup against a tree: same or what differs
backup verify REPO [BACKUP] [--repair]    every chunk read, every MAC checked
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

In the administrator's clone, a file that is not found or whose path is refused is an error of the whole run, not a file deleted meanwhile: nothing in a clone changes (review, 7). The clone's name holds the repository's id and the run's (`bkp-` and 12 hex digits: short, as a path in a clone costs two names of the file protocol's 17). Nothing changes silently: a backup that is not a consistent point in time says so (`consistent: no` in `backup list`), and says which files may be torn. A per-user snapshot (a clone that shows only the user's home) needs a file-service request that does not exist yet: **Not done**, in the journal.

**Other volumes** (FAT, ext4, NTFS at `/mnt`, or `/tmp`) keep no snapshots: their backups are live, as a user's.

### 2. Format: content-addressed chunks, as restic and borg do

**What:** a file's bytes are cut into chunks where the content says (content-defined chunking), each chunk named by a keyed hash of its bytes, stored once. A directory is a **tree** object listing its entries; a file's entry lists its chunks' ids; a backup is a **snapshot** object naming the root tree. Unchanged files and directories produce the same ids, so a second backup of an unchanged home stores one new tree and one snapshot.

**Why:** it is the design that two mature tools converged on (restic: blobs, trees, snapshots; borg: chunks, items, archives). It makes every backup a full one for restoring (no chain of increments to replay - the chain is what loses data when one link breaks) while storing only changes. Deleting a backup is just deleting its snapshot and, later, the chunks nothing else uses.

**Chunking:** a gear-hash rolling boundary (FastCDC's idea, without its normalisation): minimum 256 KiB, a boundary when the hash's **high** 20 bits are zero (the low bits would depend on the last 20 bytes only; the high ones on the last 64) (about 1 MiB past the minimum on random data), maximum 4 MiB. The gear table (256 64-bit words) is derived from the repository's key, so chunk boundaries - visible as object sizes - cannot be used to recognise a known file (borg's "chunker seed" reason). **Readers never need the chunker:** only writers cut.

**One object per file**, in 256 directories (`data/00` to `data/ff`), not packs. Packs (restic) are for cloud storage, where a request costs; on a local disk, one object per file makes every step simple and atomic: an object is written, then renamed into place (below), and prune deletes a file. With chunks of about 1 MiB, a FAT32 directory (65,534 entries, a 62-character name taking 6) holds about 10,900 objects, so 256 of them hold about 2.8 million: 2.8 TB of unique data. Small files are one small object each (a home of 50,000 small files is 50,000 objects): packing small objects is **Not done** (journal).

**FAT's 4 GiB file limit:** no object is larger than 16 MiB plus 76 bytes (chunks are at most 4 MiB; trees and lists at most 16 MiB), so a file of any size is stored on FAT.

### 3. Compression: LZ4, not zstd

The brief said zstd. **There is no zstd in TheTaaJ's Rust**: `grep -ri zstd` finds only a comment (`user/src/bin/common/fetch.rs`, "another coding (br, zstd: not asked for)"). The codecs there are LZ4's block format (`taajfs/src/lz4.rs`, J117: TaajFS's compressed extents, no_std, fuzzed with the file system) and DEFLATE (`image/src/deflate.rs`: one block of fixed Huffman codes, written for PNG, "not zlib's ratio"). Writing a zstd encoder and decoder is a project of its own (the reference is 30,000 lines of C), and a home directory's bulk (photos, music, video, archives) is already compressed.

So: **LZ4 blocks** (the format every LZ4 library reads, lz4.org's "LZ4 Block Format Description"), chosen per object: an object is stored compressed only if that makes it smaller. The object header has a codec byte, so zstd (2) can be added later without changing anything else; a reader that meets a codec it does not know says so and stops.

### 4. Encryption and authentication

**ChaCha20-Poly1305 (RFC 8439)**, from the crypto crate (`crypto::chacha20poly1305`, "ours" in K180's table of what real secrets use, `crypto/src/chosen.rs`), for the reasons TaajFS encryption chose it (`docs/design/taajfs-encryption.md`): constant-time without AES instructions, on every CPU TheTaaJ runs on.

**Nonces: synthetic (SIV-style), never random, never a counter.** A repository is written by many runs, from many machines, possibly with a clock that is wrong, and after power cuts; a counter would repeat, and a random 96-bit nonce is safe only up to about 2^32 messages per key. Instead each object's nonce is a keyed hash (BLAKE2b, a key of its own) of everything the object says: its header up to the nonce (kind, codec, lengths, id) and its stored bytes. Two objects get the same nonce only if they are the same bytes - and then their ciphertexts are the same too, which gives away nothing that the object's id does not. It is the nonce of the *stored* bytes, not of the plain ones: a later LZ4 encoder that compresses the same plain bytes differently gets another nonce, never the same nonce for other bytes. This is the SIV construction (RFC 5297's idea; Rogaway and Shrimpton's deterministic authenticated encryption), with a PRF key separate from the cipher key.

**Ids: a keyed hash.** An object's id is BLAKE2b-256 under the repository's id key of its kind and its plain bytes. Unkeyed ids (SHA-256 of the content, as restic's) let anyone holding the stick test whether it holds a given file; keyed ones do not. The id is checked after decrypting, and must also be the object's file name: an object moved, swapped or copied under another name is found.

**Keys.** A random 32-byte **master key**, made at `init` from the kernel's generator (`taaj::random`), never changes. From it, HKDF-SHA256 (RFC 5869, salt = the repository id) makes the object key, the id key, the nonce key and the gear table. The master key is kept only **wrapped**, in key files (`keys/`), as restic does: each key file wraps it under one secret.

- **A password (Argon2id, RFC 9106):** `crypto::argon2`, 64 MiB, 3 passes, 1 lane by default, a random 32-byte salt per key file. The parameters are in the key file, so a later machine can ask for more; a reader refuses more than 256 MiB, 64 passes or 16 lanes, tries at most 8 key files, the cheapest first (a hostile repository cannot make opening it take hours). Always present: **the password is what restores onto a fresh install**, where no keyring exists.
- **The user's keyring (keyd):** a key file may instead hold the master key sealed by a keyd key kept in the user's ring, so a scheduled backup runs with nobody typing a password. **Not done** in backup-1 (the format's key kind 2 is reserved for it; readers skip key files of kinds they do not know).

**Changing the password** would be adding a key file and removing the old one, each step atomic (`backup key add`, `backup key remove`): **Not done** in backup-1. And it would **not revoke anything**: the master key never changes, so whoever had the old password and a copy of the old key file (or of the repository) still opens it. A password that has leaked means a new repository (review, 19).

**What the repository shows without the password** (review, 18, corrected):
- that it is a TheTaaJ backup, its Argon2id parameters, and the lock files' text (machine, process, operation, time);
- how many objects there are and each one's size: an object is its stored bytes and 76 more, so **a file under 256 KiB shows its size** (exactly when it does not compress, about when it does), and the number of objects follows the number of distinct files and directories;
- when objects and backups were written (the target's file times);
- how files were cut: keyed content-defined chunking hides which known file is there, but published attacks (Truong, Backendal and others, 2023, against borg and restic) recover a keyed chunker's secrets from chosen files the attacker can make the victim back up. The chunker here tests the hash's high bits (the low 20 bits of a gear hash depend only on the last 20 bytes).
Not shown: any name, time, owner or byte of any file, the directory shape, or which objects belong together. Padding objects to hide their sizes (Padmé) is **Not done**.

**Tampering:** every object is authenticated, and its id is checked against its name and its contents. An attacker without the key can delete objects or backups, or put back older copies of a whole repository (rollback of the whole, as for TaajFS: not detected), but cannot change one byte without `verify` and `restore` saying which object is damaged.

### 5. Targets

**A directory on any disk TheTaaJ mounts** (`/mnt` by `mnt`: FAT, exFAT, ext4, NTFS, TaajFS; `/mnt/usb` for a stick plugged in): the program uses only create, write, append, read, rename, remove, list, make-directory and sync, which every store does. It does not need rename to replace a file (it never renames onto a name that exists), hard links, symbolic links, modes or attributes **on the target**: those of the backed-up files are inside the objects.

**Later:** SMB (`smb-1`, another lane, not pushed) and SFTP (ssh exists): a repository reached through the same small set of operations. `backup` keeps the target behind a trait (`Target` in the crate), so each is one more implementation: **Not done** (journal).

### 6. What is backed up, and whose rights

- **Default:** the user's home (`/home/NAME`, from the session). The administrator's shell has no home: it names the source.
- **The whole system:** an administrator names `/`. Only the administrator's channel reaches every home and `etc/private`; the file service decides, not `backup`.
- **Always left out, and written into the backup's record:**
  - other file services' mounts, as the program's namespace shows them (`/mnt`, `/tmp`, `/dev`, `/proc`, `/efi`, `/system`...): `/` means the system volume, not the namespace;
  - the repository itself when it is under the source (else each backup would hold the last) - in an administrator's run, its path is looked for inside the clone too (review, 25);
  - `.clones` (other clones).
- **Left out by default** ("caches and build outputs"), each directory so left out **named in the backup's record**, and never the source's top itself (review, 13):
  - any directory named `.cache` (the XDG cache, freedesktop.org's Base Directory spec);
  - any directory holding a `CACHEDIR.TAG` whose first 43 bytes are the Cache Directory Tagging Specification's signature - which cargo writes into every `target/` (so Rust build outputs are out).
  - The review asked for these to be opt-in (borg and restic make them so). They stay on, because the brief asks that caches and build outputs be left out, but nothing is left out silently: `backup list` shows the count and the backup's record each one; `--no-default-excludes` turns both off.
- **`--exclude PATTERN`:** a name (`*.o`, `node_modules`: matched against every name, `*` and `?` wildcards), or a path from the source (`/Downloads`). What was excluded is written in the backup.
- **What cannot be backed up is a problem, never silence** (review, 8). Each is written into the backup, printed, and makes `backup run` exit 3 (the backup is made, but not complete):
  - a file or directory that cannot be read (a per-user-encrypted home whose user is logged out says Locked; a path too deep for the file protocol says BadName);
  - a name longer than 255 bytes (FAT's and NTFS's long names may be up to 765 bytes of UTF-8);
  - attributes that cannot be read (the protocol carries at most `ATTRIBUTE_SENT_MAX` bytes of one);
  - a directory too big for one tree (16 MiB: about 150,000 entries). Trees that continue into more objects are **Not done** (review, 9).
  - Sockets and devices hold nothing to keep: they are listed as skipped, and do not change the exit status.

**Rights.** A user's shell is given a *view* of the volume (`fileserver/src/view.rs`): their home, read and written; the rest read only; other homes and private paths not there at all. So **a user backs up only what they may read, and restores only where they may write** - the file service enforces it, `backup` is not trusted with more. The administrator's shell holds the root's channel: every file.

**Per-user encryption (K184's user keys, tfs-crypt)** (review, 14): the file service decides what may be read, so
- an administrator's backup of `/` cannot read a logged-out user's encrypted home: each file is a problem (Locked), the backup says it is incomplete;
- a logged-in user's files read by the administrator's backup are stored under the **repository's** password, not the user's key: the administrator's repository must be kept as safe as the keys it holds. A user who wants their home under their own secret backs it up into a repository of their own.
- A restore writes plain files wherever it writes; it puts no user key on them. Restoring into an encrypted home puts them under its key as any write does.

**Owners** are kept as numbers (review, 15). On a fresh install users made in the same order have the same numbers; if not, an administrator's restore gives the files to whoever has the number now. Keeping names and mapping by them is **Not done**; until then an administrator restoring a home checks `users list` first, and a user's own restore always makes the files theirs.

**Least privilege for the process.** Its manifest (`user/manifests/backup.manifest`) gives it the file service, `/mnt` and `/tmp`, nothing else: no network, no devices, no keyring (until the keyring key kind is built). Inside, it narrows itself further:
- a restore writes only through a channel **confined to the restore's directory** (`Files::confined`, k264-3): no path can leave it, a symbolic link that leads out is refused by the client library (as Linux's `openat2` with `RESOLVE_BENEATH`), not followed;
- sources are only read.
What manifests cannot say yet is "read this tree, write that one": a manifest grants services, not paths. A backup process that holds only a read-only channel for its sources needs `backup` split into two processes (a reader given `reader from files.look`, and a writer given the target): **Not done**.

### 7. Restore

- **Into a new place** (`--to DIR`): DIR must not exist (it is made) or be empty. Everything is written through DIR's confined channel.
- **One file or folder:** `restore REPO BACKUP PATH --to DIR` restores PATH (and all under it) as `DIR/LASTNAME`.
- **Over the original** (`--over DIR`), as `restore_over` in the crate does it (review, 3 and 10). DIR is typed by the person and must be the backup's source exactly, as the file service resolves it; a backup's own word for where it came from is never enough (code review 1, finding 6):
  1. each top-level entry of the backup is restored **beside** the original, under `.backup-restore-TAG-N` (TAG: the time and random digits) - the same depth as its final place, so a file at the deepest depth the protocol allows still fits;
  2. if anything failed, it stops: nothing is swapped, and the staged copies stay to be looked at;
  3. else, for each top-level name: what the original has by that name is moved into `.before-restore-TAG/`, and the staged copy renamed into its place - two renames on one volume, each atomic; the name is checked again just before the second (RENAME replaces: a file made there in between would be lost).
  - **Nothing is deleted.** What was there is in `.before-restore-TAG/` until the user removes it.
  - **Only the top level is swapped:** a top-level name the backup does not have stays where it is; anything deeper goes with its top-level directory into `.before-restore-TAG/`.
  - It needs room for the whole backup again (the staged copies are whole before anything moves).
  - Cut off in the middle, the names say what happened: the swapped names are restored, the rest are still `.backup-restore-TAG-N`, what they replaced is in `.before-restore-TAG/`. A journal of the swap, to finish it automatically, is **Not done**.
  - It asks "type yes" unless `--yes` is given, and is refused for `/` (it would rename `etc`, `bin`, `home` under the running system).
  - Why not rename the original away whole: a user's view refuses renaming their home itself (view.rs), and this way works for a home and for any folder.
- **Browsing:** `list` and `ls`. A file system view of a repository (`backup mount`, as `restic mount`): **Not done**.
- **Onto a fresh install:** nothing but the repository and the password is needed - no keyring, no record on the system disk. `backup restore /mnt/backups latest --to /home/ann/restored`, or as the administrator `--over` of `/home/ann`. Owners are set when the administrator restores (a user's restore leaves files owned by the user: the file service refuses CHOWN to them), modes and times always.
- **From a read-only disk** (a stick with its lock switch on, or an exFAT or NTFS volume `mnt` mounts read only because a cut left it dirty - exactly the disk a cut backup leaves): `list`, `ls`, `restore`, `compare` and `verify` go on without a lock when the lock cannot be written, and say so (review, 4).
- **Onto FAT, exFAT or NTFS** (review, 11): they keep no symbolic links, hard links, modes or owners, fold "A" and "a" into one name, and refuse some names. Every entry not restored exactly is listed and the restore exits 1; a directory that cannot be made (its name taken by another that differs in case) is a failure, never merged; a hard link the store refuses is written as a copy.

**A hostile or damaged repository must never crash a restore nor write outside its target.** Defences, each tested (host fuzzing of every decoder, and hand-made hostile repositories):
- every object's MAC and id are checked before a byte of it is used;
- every length is checked against what is left before it is read (no panics, no huge allocations: an object's plain size is at most 16 MiB, and is checked before decompressing; Argon2id's memory in a key file at most 256 MiB);
- every name is one name: 1 to 255 bytes of UTF-8, no `/`, no NUL, not `.` or `..`; names in a tree are strictly increasing, so none repeats (a symbolic link and a directory cannot share a name);
- paths are only ever built by joining checked names under the target, and written through the confined channel;
- files are created with CREATE | EXCLUSIVE | NOFOLLOW (never opened through anything already there), and symbolic links are made **last**, after every file and directory, so no write goes through a link the restore made;
- **no mode, owner, time or attribute is ever set on a symbolic link**: set by path, the file service would set it on what the link names (there is no lchmod) (review, 16);
- a file's size is not trusted: the bytes written are the chunks', and if they do not add up to the size the file is reported damaged;
- a hard link is made only to a member of its group already restored with the same size and chunk ids; otherwise the bytes are written (review, 12);
- trees are walked at most 64 deep (TaajFS's deepest path; the file protocol's is 17 names), and at most as many entries as the backup's own authenticated counts say, plus 1000: a tree shared under many names cannot make a walk run for ever (review, 17); verify and prune's walks visit each tree once.

### 8. Retention: forget and prune

- `forget` removes a backup's snapshot file: the backup is gone, its chunks stay.
- `prune --keep-last N --keep-daily N --keep-weekly N --keep-monthly N` keeps, among the backups of each **machine, user and source** (review, 22), the newest N; the newest in each of the N most recent days, weeks (from Monday) and months that have one (restic's rules, in UTC, by when each backup started); forgets the rest; then collects garbage.
  - It refuses to run with no `--keep-*` at all (that would forget every backup), and always keeps the newest backup of each group.
  - A backup whose time is in the future (a clock that was wrong) counts as the newest: it is kept, and the next ones are judged after it. `backup list` shows the times; `forget` removes one by hand.
  - `--dry-run` says what it would do.
- **Garbage collection:**
  1. the repository is locked exclusively (no backup runs meanwhile - else its new chunks, not yet named by any snapshot, would look unused);
  2. the objects in `data/` are listed: only these may be removed at the end (review, 2);
  3. the snapshots to forget are removed;
  4. **mark:** every remaining snapshot is read, and every tree **and list** under it (review, 6), collecting every id used. If any snapshot, tree or list cannot be read or checked, **prune stops and deletes nothing**: an incomplete set of used ids would delete used chunks. A backup that cannot be read must be forgotten by hand first (`backup forget ID`), which prune's message says;
  5. **sweep:** every object listed in step 2 and not marked is removed; then the temporary files of runs that were cut off (section 9).
- **Interrupted at any step** (power cut, disk error, killed): the backups kept are whole - step 3 removes only backups being forgotten, step 5 only objects nothing kept uses - and the next prune finishes the job. Tested by failing each single operation in turn, with and without a power cut (host tests).

### 9. Crash safety

**The commit point is the snapshot file.** A run writes:
1. its lock;
2. the objects, each written under a temporary name **in the directory where it belongs** (`data/XX/.t-...`) and, after a `sync` of the target (every 64 MiB and at the end), renamed to its id - so **no object has its name unless all its bytes were on the disk first**, and a later run, which trusts what it finds in `data/`, never reuses half an object;
3. a check that its lock is still there as it wrote it (else someone ran `backup unlock`, and a prune may be deleting: it stops);
4. the snapshot, written the same way in `snapshots/`, synced;
5. its lock removed.

**Why not a `tmp/` directory** (review, 1): FAT and exFAT rename across directories by adding the new name first and removing the old one second (`fat/src/volume.rs`, "a cut between leaves two names for one file, which fsck mends"), and `mnt` runs no fsck. A cut between would leave `tmp/X` and `data/XX/Y` on one chain of clusters; removing `tmp/X` at the next run would free the object's clusters under it. Within one directory, a cut loses at most a name. And a temporary file is removed (by a run or a prune holding the repository alone) only if no object has the name it was going to get; otherwise it is left, a few bytes lost.

An interruption at any point leaves the earlier backups as they were (nothing of theirs is written or renamed), objects that nothing names yet (kept: the next run still reads the source to find the ids, but does not write those objects again; prune removes any left unused), and temporary files.

**A damaged object is not reused for ever** (review, 5): a run trusts what is in `data/`. `verify` finds a damaged one and says which files it breaks; `verify --repair` moves each object whose own bytes are wrong (its tag, its id, its header) out of `data/` into `damaged/` (never deletes it) - not one that could not be read (a loose cable: it may be good), nor a good object named as another kind (code review 1, finding 4), so the next run, not finding it, stores it again from the source - and the backups made after are whole again. (The old backups that used it stay broken: their bytes are gone.)

**A full target** (the file service's `Full`): the run removes the object it was writing and the ones waiting for their names, says `backup: the target is full (N MiB free): this backup is not made; the earlier ones are intact. Free space on it, or prune.`, and exits 1. No snapshot is written.

**Locks** (`locks/`; review, 2): a run and a prune hold one exclusively; restore, verify and compare hold one shared. A process writes its lock - beside, then renamed into place, so a lock is whole or not there (one torn by a power cut could not be read, and would stop every later run) - then lists the others, and if one conflicts it removes its own and stops (two at once both stop; never both go on). A holder writes its lock again when it is 5 minutes old, at the next step it takes (between files, objects or removals - one long file may take longer), and first checks that it is still there as it wrote it: if not, it stops before writing anything more. A prune also checks its lock before its first removal and every 64 after, whatever the time; and a run, before it writes its snapshot, lists `data/` again and refuses to write one that names an object it found there and is now gone (code review 1, finding 2). A lock is **stale** - and removed by the next process, with a message - only if it was written by this machine in an earlier boot, shown two ways that must both hold (code review 1, finding 1): its boot token - random, made once per boot in `/tmp`, which is memory - is not ours, both being real tokens (a process that could not make or read one uses none, and neither judges nor is judged); and it was last written before this boot began by this machine's clock (the time now less the time since boot). Either alone could be faked: the token file by a person removing it, the time by a clock set forward. A lock of another machine, or an old one, is never taken as stale by itself, because clocks differ and a holder may have slept (hibernation): `backup unlock` removes it, when a person knows nothing is using the repository. Machine names are free text; two machines of the same name sharing one repository at once (a network share, not yet a target) must not happen.

**Leftover TaajFS snapshots:** a run that is cut off leaves its snapshot and clone (`bkp-` and 18 hex digits: the repository id's first 12 and the run's 6). The next administrator's run into the same repository deletes those of that repository, once its own lock is held (so no run of that repository is alive); another repository's are never touched (review, 7).

### 10. Scheduling

**Nothing in TheTaaJ runs jobs at times:** init starts services (`user/services/*.service`, `servicefile`), and none has a timer; there is no cron. So backup-1 builds the half that belongs to `backup`:
- `backup run REPO --if-older 24h`: if REPO is not there (the stick is out), or its newest backup of this source is younger than 24 hours, it says so and exits 0 without doing anything; otherwise it runs. If the newest backup is older than 7 days, it says so loudly each time, so a stick that is never plugged in is noticed (review, 23).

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
  damaged/ID          objects verify --repair moved out of data/ (ignore them)
  */.t-*              unfinished writes, in any of these directories: ignore them
```

A reader ignores every name it does not expect (a temporary `.t-` file, anything else).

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
32  4   Argon2id memory, KiB (8 x lanes to 262144; `backup init` makes none under 8192)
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
  8      changed (the source's ctime when read; not restored: the next run's way to tell an unchanged file)
  8      file (its number on the source's volume when read; not restored; 0: not known)
  1      flags: bit 0 changed during the backup (the copy may be torn);
                bit 1 a hard-link group follows; others 0. Only a file may have flags.
  8      (bit 1 only) link group: entries of one backup with the same number were one file with several names.
         EVERY member holds the file's whole content (its own ids): restoring one name alone works. A reader
         links a member to one restored before only if their sizes and ids are the same; else it writes it.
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

A file's bytes are its chunks' plain bytes, in order; their lengths add up to its size (a reader must not trust the size: it writes the chunks, and says the file is damaged if they do not add up). A chunk of only zero bytes may be restored as a hole. The top tree (a snapshot's) is the source directory itself, with no entry of its own.

A reader must check: the entry count against the bytes left; every name (1 to 255 bytes of UTF-8, no `/`, no NUL, not `.` or `..`), in strictly increasing byte order (no name twice); the mode within 0o7777; no unknown flag, type or content form; flags only on a file; every attribute's name 1 to 255 bytes, no NUL; a link's target 1 to 4095 bytes, no NUL; every length before it is read. A restorer also drops the set-user and set-group bits where it restores files it did not make itself (the host reader does: a backup from elsewhere, restored as root).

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

Plain text, lines `key=value`: `kind=shared|exclusive`, `op=`, `machine=`, `pid=`, `time=` (ns since 1970, when last written), `boot=` (a random token made once per boot of the machine). A reader that only reads may ignore them. Someone holding the stick sees them: which machine, which program, when (design, section 4).

## Tests

- **Host** (`cd backup && cargo test`, in `make kernel64-test`'s list): the codec round trip and every refusal; a fuzzer (`cargo test` runs it for a fixed time, with a fixed seed: hostile objects, trees, key files, lists) - nothing panics, nothing is written outside the target; path traversal, symbolic links, duplicate names, huge sizes; dedup; a wrong password; tampering (every byte of an object flipped in turn); prune's GC with a failure injected at every operation, each followed by a check that every kept backup restores; a backup cut off at every operation, then resumed.
- **Host, two readers** (`make backup-host-test`, `tools/backup-host-test.sh`): a repository written on the host by the crate (`backup/examples/backuphost.rs`) read, verified and restored by **`tools/backup-read.py`**, a reader in Python written from this document alone (its own LZ4 decoder; `cryptography`'s Argon2id, HKDF and ChaCha20-Poly1305; hashlib's BLAKE2b) - the restore compared with the tree by `diff -r`; a wrong password and a changed chunk refused by both.
- **Boot** (`backup64-test`, `tools/backup-test.sh`): files of every kind (text, 8 MiB of random bytes, a sparse file, a symbolic link, a hard link, a file of mode 600, a unicode name, a deep folder, an empty one) backed up to a FAT disk, changed, backed up again (the new bytes measured: dedup), restored whole and in part and compared (`backup compare`: every byte, mode, link target and hard link); a third backup cut by QEMU's `quit` 1 to 3 seconds in - the power cut, nothing flushed - then on the host the FAT disk's repository read by the Python reader, every file's sha256 and mode compared with the originals, and one chunk changed on the disk; booted again: verify finds the chunk and names the file, `--repair` moves it aside, the next run takes the cut run's lock as stale and stores the chunk again, a restore over the original, prune, verify. Then the same on an ext4 disk: e2fsck finds it clean and the Python reader reads it.

## The review

An independent reviewer read this design before any code, in two rounds: **data loss** (can a backup silently miss files, can an interruption lose an earlier one, can prune delete a used chunk, can restore overwrite the wrong thing?) and **security** (can a malicious backup escape the restore's directory, crash it, or make verify lie; is the cryptography sound?). It found 25 things, four of them blockers. Each is answered above; in short:

| # | Finding | Answer |
|---|---|---|
| 1 | blocker: FAT's cross-directory rename plus `tmp/` cleanup frees a live object's clusters | temporaries in the final directory; one removed only if its object is not there (9) |
| 2 | blocker: stale-lock rules let prune delete a live run's chunks | every holder refreshes and checks its lock; stale only by a random boot token; unlock by hand otherwise; a run checks its lock before the snapshot; the sweep removes only what was listed first (8, 9) |
| 3 | blocker: the file protocol's 17-name paths | `--over` stages beside, not inside; too deep is a listed problem; depth limit 64 (7, 6) |
| 4 | blocker: no restore from a read-only disk | readers go on without a lock (7) |
| 5 | a damaged object reused for ever | `verify --repair` moves it aside (9) |
| 6 | prune's mark must read lists | it does, and stops if one cannot be read (8) |
| 7 | leftover clones of another repository | the repository's id in the clone's name; clone errors are fatal (1, 9) |
| 8 | silent misses | every one a problem, exit 3 (6) |
| 9 | a directory over 16 MiB of tree | a listed problem; continuation Not done (6) |
| 10 | `--over`'s semantics | written out, checked before each swap, refused for `/` (7) |
| 11 | restoring onto FAT, exFAT, NTFS | every inexact entry listed, exit 1, MKDIR's Exists a failure (7) |
| 12 | hard-link groups | every member holds its content; linked only if the same (format) |
| 13 | CACHEDIR.TAG silently drops trees | kept on (the brief), never the top, every one recorded (6) |
| 14 | per-user encrypted homes | decided and written (6) |
| 15 | owners by number | written; names Not done (6) |
| 16 | metadata set on a link lands on its target | never set on links (7) |
| 17 | a tree shared under many names | the walk's budget from the authenticated counts (7). Code review 1 (finding 5): the counts are the writer's, so the budget catches damage, not a key holder - against one, memory is bounded instead (one list of chunk ids held at a time, a file stopped past its size, a restore's failures kept to 1000 and counted) and a hostile backup can make a restore long, not make it run out of memory |
| 18 | what the repository shows | corrected; high bits for the chunker; padding Not done (4) |
| 19 | a new password revokes nothing | written (4) |
| 20 | hostile key files stall opening | at most 8 tried, cheapest first (4) |
| 21 | a resumed run still reads the source | corrected (9) |
| 22 | prune's groups and clock | grouped by machine, user and source; the future's handling written (8) |
| 23 | `--if-older` with the stick never plugged in | a warning after 7 days (10) |
| 24 | `/tmp` not in the manifest | added (6) |
| 25 | the repository inside a clone | looked for there (6) |

### Code review, round 1 (of the crate, the program and the reader)

An independent reviewer read the code against this document: 18 findings, one blocker. Each, and what was done:

| # | Finding | Answer |
|---|---|---|
| 1 | blocker: the fallback boot token made live locks look stale | stale needs a different real token and a lock written before this boot began; the token made by one process only, the others wait for it |
| 2 | a prune went on removing with its lock gone; a run never looked again at what it reused | the prune checks its lock before the sweep and every 64 removals; a run lists `data/` again before its snapshot and refuses if a reused object is gone |
| 3 | a write the file service took but could not commit is told only to a sync of that file | each object synced through its own handle before it is renamed into place; each restored file synced before it counts |
| 4 | `--repair` moved objects on a read error | only objects whose own bytes are wrong |
| 5 | a hostile backup could exhaust memory | lists held one at a time, a file stopped past its size, failures capped; the budget's claim corrected (17 above) |
| 6 | `--over` trusted the backup's source | `--over DIR`, DIR typed and equal to the source |
| 7 | a clock set back makes new backups the oldest | a run refuses while the clock is before the source's newest backup |
| 8 | flushing a batch was quadratic | taken whole |
| 9 | a reader went on without a lock on any write error; another's lock temporary could be cleaned | only on a read-only target; `locks/` temporaries left to `backup unlock` |
| 10 | the Python reader's restore | sizes checked, unreadable backups and directories said and skipped, set-user/set-group bits dropped, exit 1 if anything is not exact |
| 11 | the sweep could remove an object that still has a temporary beside it | Not done: only if directory sectors reach a FAT disk out of order (journal) |
| 12, 13 | counts that overflow, attributes dropped in silence | refused or said as problems |
| 14 | quadratic lookups in a run | the parent's entry found by halves |
| 15 | the document, the code and the reader | agreed: this section, the key file's bound, the reader's checks |
| 16 | junk key files could hide the real one | said, not taken as a wrong password |
| 17 | a control character in the machine name stopped every run | the lock kept as the file says it |
| 18 | small points | `--argon-memory` at least 8192; 48 bits of the repository's id in clone names; the rest in the code |

### Code review, round 2 (of the fixes)

The same reviewer: every round-1 fix held; no blocker; 12 smaller findings.

| # | Finding | Answer |
|---|---|---|
| 1 | one backup dated in the future (a clock that jumped) stopped every later run | the refusal names it and says `backup forget ID` if its time is the wrong one |
| 2 | the lock was looked at before the re-listing, not after | looked at again just before the snapshot is written, and once after (a removed lock then says: verify it) |
| 3 | 256 held open files is a third of a file service's table | 32 |
| 4 | `latest` skipped an unreadable, perhaps newer, backup in silence | refused while any backup cannot be read (both readers) |
| 5 | the sweep looked at its lock every 64 removals | before each |
| 6 | every restored file is synced alone: slow for many small files | Not done (journal): correctness first |
| 7 | an object that does not decompress was never moved by `--repair` | it is |
| 8 | a hostile backup of holes can keep a restore busy for ever | known: Ctrl-C ends it; memory stays bounded |
| 9 | `compare` refuses a file of over a million chunks (about 1 TiB) | Not done (journal) |
| 10 | a token file left empty (its maker killed between its two steps) makes every backup of that boot wait, then go on without a token | safe (no token: no lock judged); the wait is 50 ticks. Not done: made by rename (journal) |
| 11 | "when this boot began" assumes the time since boot counts hibernation, and a clock stepped forward after boot moves it later | the second proof only: it matters only with the token file removed too |
| 12 | the Python reader: a link that cannot be made stopped its restore | said, the rest restored |
