# Encrypted TaajFS volumes, the first slice (tfs-crypt-2, K184)

*Journal entry #NNN · tfs-crypt-2, written on TheJat-WSL, 2026-12-12. K184's first step: per-volume keys. Per-user keys wait for K108. Based on `block-arena-1` (the tip of the TaajFS chain); the design (docs/design/taajfs-encryption.md) was approved by the coordinator first. TheKernel unchanged.*

## Why

Since version 8 (J74), TaajFS has checked every block with a CRC32 in the pointer to it. A disk that returns wrong bytes gives an error, not wrong data. But a CRC32 is no secret:
- whoever holds the disk reads every file;
- whoever changes a block can change its pointer's CRC to match.

K184 asks for authenticated encryption in place of the checksums: the whole tree encrypted, and tamper-evident from the superblock down, as ZFS's native encryption is. The design took a day of its own, and is in docs/design/taajfs-encryption.md. This entry is the first slice built from it.

## What it is

**Version 21, FEATURE_ENCRYPTED (32)** (`taajfs/src/format.rs`). An encrypted volume always has a volume id (version 20), because every seal is bound to it. A superblock claiming encryption without an id is not valid.

**The sealed device (`taajfs/src/seal.rs`).** `Sealed<D, C>` is a `BlockDevice` over the disk's. The volume, its cache, `check` and the scrub run on it unchanged, seeing plaintext. A few lines in volume.rs know about it (below).

- **A block written** (2 up to the volume's last):
  1. A nonce of 16 bytes is drawn: BLAKE2b over 32 random bytes, the mount's id and a count of nonces in this mount. That is the hedge: distinct even from a stuck random source.
  2. A key is made for this block alone: BLAKE2b keyed by the data key over "TaajFS block" and the nonce.
  3. The block is sealed with ChaCha20-Poly1305 under that key and a zero nonce (each key seals once). The aad is the volume id, the block's number and the version.
  
  The nonce and the tag are the block's seal.
- **The seal tree.** The seals live in a tree of their own, past the volume's last block, outside the free map:
  - leaves hold 128 seals each;
  - nodes hold 102 children, each a seal and which of the child's two places holds it;
  - the root's seal is in the superblock.
  
  Every leaf and node has two fixed places. A commit writes each changed one to the place the committed tree doesn't use, sealed as itself (its number with bit 63 set, its level, index and place). So nothing the last commit reaches is overwritten. The tree takes 130 blocks of an 8192-block disk, about 1.6%.
- **A superblock written** (blocks 0 and 1, by the volume's commit):
  1. The seal tree's changed leaves and nodes are written, bottom up, and flushed.
  2. Then the superblock, with the crypto header after version 20's 92 bytes: where the tree is and its shape, the root's seal, this mount's id, two key slots (a name, and the master key wrapped).
  3. Its root and free-map checks are masked (below).
  4. A BLAKE2b MAC under the superblock key covers bytes 0-455.
  
  The volume's own flush after it ends the commit, as for any volume.
- **Read back:**
  - a block is opened with the seal its leaf holds;
  - a tag that doesn't hold is `SEAL_FAILED`, which the volume reports as `Error::Checksum`, so version 16's copies mend it as they mend a bad CRC;
  - a block whose seal is all zeros has never been written, and reads as zeros;
  - a superblock whose MAC doesn't hold reads as nothing, so the volume takes the other slot or finds none.
- **Opening** (`Sealed::open`): the caller is asked to unwrap each key slot's master key. A wrong key is `WrongKey` (naming the slots' keys) before any block of the volume is read. A right key whose superblocks don't MAC is `Damaged`. The data key and superblock key are made from the master key with BLAKE2b, over a label and the volume id.
- **The cryptography is given, not linked.** The trait `Crypto` covers ChaCha20-Poly1305, keyed BLAKE2b and a random source. TaajFS keeps its rule of core and alloc only. On TheTaaJ the audited library is given (K177's rule for real secrets), and on the host too.

**The volume (`volume.rs`):**
- `format_encrypted`;
- `encrypted()`;
- FEATURE_ENCRYPTED kept at every commit;
- a seal failure is `Error::Checksum(block)` (the read of one block, and runs);
- the new `Error::Encrypted(why)` for what an encrypted volume refuses:
  - `resize` (the seal tree sits after the last block);
  - TRIM, unless the device was told to allow discards.

  The file service maps it to NotSupported.

**tfstool (`tools/tfstool-rs/src/sealed.rs`, `main.rs`):**
- `tfstool --key-file FILE <command>`: the key file is 32 bytes, the key a slot names.
- `mkfs ... --encrypt` makes a new master key. It is wrapped under the file's key exactly as keyd's seal wraps (`keyring::seal`: a nonce of 24, a key from HKDF, ChaCha20-Poly1305) and bound to the volume id.
- Every command opens the volume through the key.
- Without a key, an encrypted volume is refused, saying so. With another key, refused.
- `dump` names the feature. `grow`, `shrink` and `trim` are refused.

**On TheTaaJ (`user/src/bin/tfscrypt.rs`, the boot test's program).** It is given a key file and the second and third disks, and with the audited library:
1. another key is refused;
2. the host's volume is mounted, read and written;
3. the volume is mounted again and everything read back;
4. a new encrypted volume is made on the blank third disk, written and read back.

`tools/tfscrypt-test.sh` (make `tfscrypt64-test` and `aarch64-tfscrypt-test`, both in test64) then reads both volumes on the host with the same key and fscks them. It also checks that neither opens without the key and that neither disk holds any of the text in the clear.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the seals live | A seal tree of its own, with two places per leaf and node (the design's choice, approved) | A 44-byte pointer: a new layout for twenty versions' structures, and a third of the pointers per block |
| Where the tree is | Past the volume's last block: the volume's block count stops before it | Inside the volume, marked used in the free map (the design's first wording): the free map's own blocks are sealed in the tree, so keeping the tree outside it makes nothing circular, and `check`'s count of used blocks stays the volume's own |
| The superblock's two plaintext checks | **Masked**: XORed with BLAKE2b(superblock key, "TaajFS checks" ‖ generation), a different mask each commit, unmasked as read | Written as 0, "not checked" (the design's first wording): it lost version 16's fall-back to the root's copy when the root reads wrong; a CRC of the plaintext left in the clear would tell something |
| Where encryption sits | A device under the volume (and under its cache, so a cached read costs no cryptography) | Inside the volume's read and write: dozens of places, every structure's code |
| The cryptography | A trait the opener gives (audited library on TheTaaJ and in tfstool, ours in the tests) | taajfs depending on `crypto`: the crate is core and alloc only, and the audited one needs a C compiler |
| AES-GCM | Not used: ChaCha20-Poly1305 with a key per block | AES-GCM: its 96-bit nonce is too small to draw at random for a disk's life of writes, and it is constant-time and fast only with AES instructions (`aes-ni-1` brings them to our crypto crate; a machine without them would still pay) |
| A block never written | Reads as zeros (its seal is all zeros) | An error: the volume reads its device's last block to learn its size, and a new volume reads blocks it never wrote; zeros are what a new disk gives, and nobody can make a seal of zeros hold |
| The wrapped master key | keyd's sealed form (nonce 24, key 32, tag 16), bound to "TaajFS master key" ‖ volume id | A form of our own: keyd could not open it |
| The key on TheTaaJ in this slice | A key file the boot test puts on the system disk | keyd: a key made in keyd cannot be put into a volume made on the host (keyd has no import), see Not done |

## For the user

Four decisions the design left to you. Each is built with the default shown, and each can be changed later without changing the format.

| Decision | Default built | The other way |
|---|---|---|
| **Scrub without the key** | **None.** The structure is sealed, so a locked volume can't be walked; `fsck` and the scrub ask for the key. | ZFS's way, which needs pointers in the clear: it would undo the sealed structure. |
| **TRIM on an encrypted volume** | **Off,** with an opt-in (`Sealed::allow_discards`; the file service's mount option comes with its mounting). TRIM tells anyone reading the disk which blocks are free. | On by default, as many SSD users want for wear and speed (dm-crypt's `allow_discards`). |
| **Compression with encryption** | **Allowed,** as J117 asks per file: compress, then seal. A compressed cluster's size shows how compressible it was (the CRIME leak). | Refused on encrypted volumes. |
| **Rollback protection** | **Later.** Putting the whole disk back to an older state is not caught. | keyd remembering each volume's newest generation, so a rollback is caught when keyd is reachable. |

## Bugs

- **A block never written passed a flipped bit.** The first run of the tamper test said that block 339, "in use", was damaged and still read without an error. That block was never written: the volume reads its device's last block, and the seal of a never-written block is zeros, so it reads as zeros whatever the disk holds there. That is right: no attacker's bytes are ever returned. The fault was the test's count of "in use". It now counts only blocks with a seal (`Sealed::written`), and only reads after the mount. The mount also reads the older slot's tree, to keep it for repairs, and a fault there is passed over correctly.
- **`blocks()` was ambiguous in tfstool's `Disk`.** `Sealed` has an inherent `blocks(&self) -> u32` (the volume's size) and the trait's `blocks(&mut self) -> Option<u32>`. In the delegating macro, method syntax picked the inherent one. The trait's is now named explicitly.
- **The nonce test ran fewer seals than it said.** It asserted over 10,000 seals and ran 6,233. It now runs 12,000 commits, over a hundred thousand seals, as the design asks.
- **`read_blocks` and `write_runs` were never run.** Coverage showed the volume on a bare `Sealed` never calls them, but the file service's cache does. A test through `Cache<Sealed>` now runs them, with a scrub mending a damaged block from its copy (`read_medium`).

## How I checked it

**Host, `cd taajfs && cargo test`** (crypto built at opt-level 3 for the tests):
- the unit tests: 290 passed, including format.rs's checks of the newest version (now 21);
- `tests/sealed.rs`: 8 passed:
  - **a round trip:** every kind of block (directories, a small file, a big file with index blocks, a symbolic link, a hard link, an attribute, a snapshot, the free map) written, mounted again and read back. fsck is clean, and none of the text, names or a slice of the big file is on the disk in the clear.
  - **a wrong key:** no key, another key and another master key are each refused; plain `Volume::mount` refuses the disk; a plain volume opened sealed is `NotEncrypted`.
  - **a flipped bit in a block of every kind**, with copies and without: every block the reading reaches, both superblocks, all of the seal tree, and one in eight of the rest. A volume with each one damaged reads exactly as before or fails. A block in use never reads without an error when there are no copies.
    - without copies: 330 in use, 34 seal tree, 2 superblocks and 210 free damaged; 334 found;
    - with copies: 324 found, and the rest read from their copies, the other slot, or unused.
  - **a cut at every write** of five changes: a file made, a big file written, a file removed, a directory moved, copies made. That is 7, 82, 5, 5 and 44 writes, the seal tree's included. Every cut reads as before or after, and a volume cut halfway is written on and fscks clean.
  - **no block key used twice** (every key a seal used is recorded): 12,000 commits rewriting the same few files; 30 remounts with cuts among them; a cloned disk mounted on two "machines" of their own; and a random source that gives only zeros, over five mounts. That is over a hundred thousand seals, and no key repeats.
  - **through a cache:** runs of blocks read and written; a damaged root directory mended by the scrub from its copy; blocks outside the volume refused.
  - **refusals:** resize, TRIM unless allowed, too small a device, no volume id, a bad key name.
- **tfstool:** 13 tests (11 + 2). The new one makes a volume with `--encrypt`, puts a file, and finds no plaintext on the image; it is refused without the key and with another; fsck is clean.
- **fileserver** builds and its tests pass (the new `Error::Encrypted` mapped).

**Coverage** (`tools/coverage.py`): fileserver 88.9% (floor 88). taajfs was 94.6% before the cache test, under its floor of 95. After it: 95.2%.

**Boots, one at a time under the lock:**
- `make tfscrypt64-test` passed (the PC; run again after the third disk was added, passed, `[tfscrypt] made here: 4030 blocks, encrypted, read back`):
  ```
  [tfscrypt] another key refused: it opens none of the key slots (key-file)
  [tfscrypt] mounted: version 21, 8062 blocks, 8056 free
  [tfscrypt] hello.txt: hello from the host, sealed
  [tfscrypt] every check held
  ```
- `make aarch64-tfscrypt-test` passed, the third disk included (the volume made on AArch64 read back on the host).
- `make mnt64-test`, `aarch64-mnt-test`, `boot64-test` (with `-o smp64-test`) and `aarch64-test`: all passed. Logs in ~/.cache/tfs-crypt-2.

## Not done

- **keyd.** The design has the master key wrapped by keyd, under a key derived for the volume, and the file service asking keyd to unwrap it. Two things block it:
  - keyd has no import, so a volume made on the host (with a key file) can't be opened through a keyd key;
  - the file service doesn't mount a second TaajFS volume yet.
  
  The wrapped form is keyd's own, so when both exist, a slot sealed by keyd (Seal kind) opens as these do. This slice uses a key file on TheTaaJ too.
- **The file service mounting an encrypted volume** (`fs`, or `mnt` for a second disk), with TRIM as a mount option. The boot test's program mounts it directly.
- **The file service refusing a random source that repeats** (the design's mount-time check). The hedge makes repeats harmless within a mount and across mounts; the check is the file service's, with its mounting.
- **Rotation** (the second key slot, rewrapping): the slot is in the format, empty and kept as it is.
- **Growing, shrinking, converting** a volume: refused.
- **check::repair falling back to the older slot** on an encrypted volume. Repair reads through the sealed device (an open needs the key), and the older slot's tree is kept intact by the two places, but the fallback hasn't been tested encrypted.
- **The seal tree's leaves are held in memory** for as long as the volume is mounted, one block per 128 blocks read or written (32 KiB per 16 MiB touched). They are not evicted.
- **Scrub of the seal tree itself:** its leaves and nodes have no copies. A damaged leaf makes its 128 blocks unreadable, even where those blocks have copies (the copy's seal is in another leaf, usually). Copies of the seal tree are the next step for volumes with copies.
- **Per-user keys** wait for K108.

## Testing note

- **`cd taajfs && cargo test`:** the sealed tests take about 15 seconds with crypto built optimised (set in taajfs's Cargo.toml for the dev and test profiles). Unoptimised they took minutes.
- **tfstool now needs a C compiler**, because the audited library is built from C (clang, or $CC, and llvm-ar or ar), as the user programs already need.
- **`make tfscrypt64-test`** (and `aarch64-tfscrypt-test`): a key file of 32 random bytes, an encrypted volume of 32 MiB made by tfstool, a blank third disk of 16 MiB. Both are in test64's parts.
- **An encrypted image from the host:** `head -c 32 /dev/urandom > key; tfstool --key-file key mkfs vol.img 8192 --encrypt`.
