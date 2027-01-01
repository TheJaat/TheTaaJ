# TaajFS encryption (K184): the design

*Written on TheJat-WSL, 2026-12-12, before any code (first on `tfs-crypt-1`, now on `tfs-crypt-2`). K184's first step: per-volume keys. Per-user keys wait for K108. Status: approved by the coordinator, 2026-12-12, the seal tree included; the decisions marked **(user)** have a recommended default, which is what the first slice builds.*

## What it is for

TaajFS has checked every block since version 8 (J74). A pointer carries the CRC32 of the block it points to, so a disk that returns wrong bytes is an error, not wrong data. A CRC32 is not a secret, though: anyone holding the disk can read every file, and can change a block and its pointer's CRC together without being caught.

Encryption replaces that check with authenticated encryption. Every block but the superblock is sealed: its bytes encrypted, and a tag that only the volume's key can make kept where the block's parent can check it. The tags chain up to the superblock, which is authenticated too. So the whole tree is secret and tamper-evident from the superblock down, as ZFS's native encryption is. This is one step past ZFS, which leaves its block-pointer tree readable (below).

## Threat model

**Protected:**
- **A disk taken (theft, a lost stick, a disk thrown away):** no file's bytes, names, sizes, owners, times, attributes, directory shape or link counts can be read without the key.
- **A disk changed while away from its owner:** any change to any block (data, metadata, the encryption's own tree, the superblock's authenticated fields) is found when that block is read, and reported as a checksum error. That includes putting back an older copy of a block, moving a block to another address, and splicing in blocks from another volume. Where version 16's copies exist, a block that fails is read from its copy, as today.

**Not protected:**
- **A running system:** while the volume is mounted, the file service holds its key in memory, and anything that can read that memory or ask the file service has the files. That is the job of the kernel's isolation, K108's users and keyd.
- **Rollback of the whole volume:** both superblocks and every block put back to an older state together is a valid older volume, so it is not detected. Detecting it needs a counter the attacker cannot reset (a TPM, or keyd remembering the newest generation it has seen per volume id). Noted for later.
- **What the layout shows:**
  - the volume's size, block size and features;
  - how many commits it has had (the generation);
  - its volume id and the name of the key it uses;
  - which blocks are in use, if TRIM is on (see Interactions);
  - with two or more images of the same disk taken over time, which blocks changed between them, though not what they hold.
- **Traffic:** how much is written and when.
- **Denial:** an attacker can always destroy the disk or make blocks unreadable; that is detected, not prevented.
- **A weak passphrase:** the key is only as strong as what keyd's ring is unlocked with (Argon2id).

## On disk

### Version and feature

- **Version:** the next free TaajFS format number. The branches merged or queued for merging reach version 20 (`volid-1`, FEATURE_VOLUME_ID), so encryption is version 21, `VERSION_ENCRYPTED`.
- **Feature:** `FEATURE_ENCRYPTED = 32` in version 17's features word. Code of 20 or older refuses the volume by its version, as every format change has done.
- **A volume id is required** (version 20's FEATURE_VOLUME_ID): it is bound into every block's seal and into the key's wrapping.

A volume is made encrypted by mkfs. Encrypting a volume that exists, or decrypting one, is a later step (Not in the first slice).

### The algorithm

**ChaCha20-Poly1305 (RFC 8439), with a key for each block, made from a random 128-bit nonce:**

```
nonce     = 16 bytes: BLAKE2b-128(32 random bytes || mount id || write count)
block key = BLAKE2b-256(key = data key, message = "TaajFS block" || nonce)
sealed    = ChaCha20-Poly1305(block key, 12 zero bytes, aad, block) -> ciphertext (4096 bytes), tag (16 bytes)
aad       = volume id (16) || block number (u64 LE) || version (u32 LE)
```

This is the construction keyd already uses for its seals (K182, `keyring`): one random nonce, a key made from it for one message, then the AEAD with a zero nonce. keyd uses HKDF-SHA256 and 24 bytes; here BLAKE2b and 16 bytes keep the cost per 4 KiB block small (one BLAKE2b compression, not four SHA-256 ones) and the seal 32 bytes. Both libraries have both primitives: Monocypher (the audited suite, which real secrets must use until K180) and ours.

**Why ChaCha20-Poly1305 and not AES-256-GCM:**
- **Constant time without hardware:** AES is constant-time and fast only with AES instructions (AES-NI, ARMv8's AES, which `aes-ni-1` brings to the crypto crate). Without them it must compute its S-box (ours) or use a bitsliced form (BearSSL's), both slow. ChaCha20 is constant-time and fast with plain integer instructions on every CPU TheTaaJ runs on, with or without them.
- **The nonce limit:** with GCM's 96-bit nonce drawn at random, one key may seal at most 2^32 blocks (NIST SP 800-38D). That is 16 TiB of writes, which a busy disk reaches over its life. So GCM would need per-block keys anyway, and then it brings nothing ChaCha20-Poly1305 lacks.
- **One construction across TheTaaJ:** it is already keyd's and swapd's (K183).

XChaCha20-Poly1305 (24-byte nonces, no derived key) would also do, but neither suite has HChaCha20, and its nonce costs 8 bytes more per block. The derived key gives the same safety with what is there.

**Nonce uniqueness under copy-on-write.** Copy-on-write writes a block at an address that held another block before: freed in one commit, given out again in a later one. With a nonce made from the address and the generation, three things would reuse a (key, nonce) pair with different bytes, which for ChaCha20-Poly1305 gives away both plaintexts' XOR and lets an attacker forge tags:
- a commit cut before its superblock is written, so the next commit reuses its generation;
- a disk image cloned and both copies mounted;
- a superblock that fell back to the older slot.

A random nonce depends on none of them. 128 random bits per write make two writes share a block key with probability at most n²/2^129: after 2^48 block writes (an exbibyte) that is about 2^-33.

The nonce is **hedged**: the random bytes are hashed with a mount id and a count of writes in this mount. A weak or stuck random source then still gives distinct nonces within a mount, and the mount id (random, and checked to differ from the last one, which the superblock keeps) gives distinct ones across mounts. At mount the file service also refuses a random source that returns the same 32 bytes twice.

### Where the tags live: the seal tree

**The choice.** A tag and its nonce are 32 bytes per block. ZFS keeps them in its 128-byte block pointer, which had the room. TaajFS's pointer is 12 bytes (a u64 block number and the CRC32), and it is part of every layout from version 8 to 20: directory slots, inodes, index blocks, the free map's two levels, attribute blocks, the index and name B+trees, snapshots and quotas. Widening it to 44 bytes would mean a new layout for each of them, twenty versions' worth of code, and fewer pointers per block (341 in an index block now, 93 then).

So the seals live in a tree of their own, beside the tree they protect, and every layout stays as it is.

**The seal tree:**
- **Leaves:** a leaf block holds the seals (nonce 16, tag 16) of 128 consecutive block addresses, in address order. The leaf for address *n* is *n* / 128, its place *n* % 128.
- **Nodes:** a node holds the seals of up to 102 children (nonce 16, tag 16, which of the child's two places holds it: 1 byte, then 7 spare). Levels are added until one node covers every leaf. A 4 GiB volume (2^20 blocks) has 8192 leaves under 81 nodes under one root, three levels. A 10.6 TiB one (version 17's most) has five: leaves and four levels of nodes.
- **The root's seal and place** are in the superblock (below).
- **Leaves and nodes are sealed like any block,** their aad naming them as the seal tree's (block number ORed with 1 << 63), so a seal block can never pass for a data block or the reverse.
- **The region:** every leaf and node has two fixed places, A and B, in a region after the volume's last block: the device holds the volume's blocks, then the region, so the region is outside the free map altogether (the volume's block count stops before it). The superblock records where the region is. It costs about 1.6% of the volume (two places of 32 bytes per block), and nothing is ever allocated for it at a commit. That is what keeps it out of the free map's way: the free map's own blocks are sealed in the tree, and the tree never takes a block from the map.

- **Copies (crypto version 2, `tfs-crypt-3`):** every leaf and node is written twice at each commit, the same sealed bytes in two copies of the region, half the region apart. One damaged leaf would otherwise lose the 128 blocks under it, copies of them or not: worse than a volume without encryption, where version 16's copies limit a fault to one block. A piece whose seal does not hold in its first copy is read from the second and the first written again from it; the volume's scrub ends by reading every piece of the committed tree in both copies and mending (`Sealed::scrub_seals`). Two copies always, whether or not the volume keeps copies of its metadata: the tree is the encryption's own, and costs 3.1% of the device with them. A volume of crypto version 1 (one copy) still opens and is written as it is.

**A commit:**
1. Writing a block (any of TaajFS's, by its usual code) seals it with a fresh nonce and puts its seal in its leaf, in memory.
2. Before the superblock is written:
   - each leaf changed since the last commit is written, sealed, to whichever of its two places the committed tree does **not** use;
   - then each node above a changed leaf, the same way, its entry naming the leaf's new place and seal;
   - then the root.
3. The superblock is written with the root's place and seal, as today, alternating between blocks 0 and 1.

Nothing the committed superblock reaches is overwritten, so a cut at any write leaves the last committed tree whole:
- a cut before the superblock leaves the old superblock, whose tree is untouched;
- a cut in the superblock's own write leaves the other slot.

This is the copy-on-write rule TaajFS already keeps, applied to the seal tree with two fixed places instead of allocation. The older superblock slot's tree stays intact for as long as that slot can be fallen back to: a commit writes into the place the newest committed tree does not use, which is the place only the superblock being overwritten might still use.

**Reading a block:** its leaf, then the leaf's node and so on up, are opened first (and kept in the cache). The block is then opened with its seal. A tag that fails is `Error::Checksum`, which the copies of version 16 already catch: the block is read from its copy, which has a seal of its own at its own address.

**The CRC32 in pointers stays,** checked after opening. It costs little, keeps every layout and its code, and is itself inside sealed blocks, so it gives nothing away. The superblock's two plaintext checks (root, free map) are written **masked** on an encrypted volume: XORed with 8 bytes of BLAKE2b keyed by the superblock key over "TaajFS checks" and the generation, a key stream that differs at every commit. A CRC of a block's plaintext in the clear would tell something about it; masked, it tells nothing, and the device unmasks it on read, so the volume sees the check as it does on any volume. (The first draft wrote them as 0, "not checked"; masking keeps what a check of the root gives: version 16's fall-back to the root's copy when the root reads wrong.) The superblock's own CRC32s are computed over the masked bytes, so the superblock still parses as one without the key.

**Compared with ZFS's.** ZFS's indirect blocks hold its block pointers unencrypted but authenticated (a SHA-512 of the MACs below), and its dnodes are only partly encrypted. A scrub can walk it without the key, but anyone can read the shape of every file. Here the structure is sealed too, and the seal tree carries the authentication. A scrub then needs the key (Interactions), and gives nothing away.

### The superblock

Plaintext, because a mount must read it before it has a key. In one 512-byte sector, after version 20's 92 bytes:

| Bytes | What |
|---|---|
| 92 | crypto version (1) and algorithm (1: ChaCha20-Poly1305 with BLAKE2b block keys) |
| 96 | the seal region: first block (u64), leaves (u64), nodes per level (u32 ×4) |
| 128 | the seal tree's root: its place (A or B), its nonce and tag (33, padded to 40) |
| 168 | the last mount id (16): the next must differ |
| 184 | key slot 1: the key's name in keyd (up to 64, NUL-padded), then the wrapped master key (keyd's sealed form: nonce 24, key 32, tag 16 = 72) |
| 320 | key slot 2: the same, empty unless a key is being changed (rotation below) |
| 456 | the superblock's MAC: BLAKE2b-256 keyed by the superblock key over bytes 0-455 |
| 488 | end (24 bytes spare in the sector) |

Everything a mount needs before the key stays readable:
- the magic, version, features, block size and block count;
- the generation;
- the root directory's and free map's block numbers (their checks masked);
- the volume id and the crypto header.

The rest of the volume is sealed. The MAC is checked as soon as the master key is unwrapped: a superblock changed in any field, or pointing at another seal root, is refused before a block is read.

## Keys

**Three keys, as ZFS and fscrypt both have:**
- **The master key:** 32 random bytes, made by mkfs, never stored in the clear and never changed. A volume's data stays readable across a key change without re-encrypting it.
- **Keys made from it with BLAKE2b** (keyed by the master key, over a label and the volume id):
  - the data key, which seals blocks;
  - the superblock key, which MACs the superblock;
  - later, per-user keys' wrapping (K108).
- **The wrapping key:** held by keyd, never by the file service. The master key is kept wrapped in a key slot: sealed by keyd under a key derived for this volume (`derive(machine or user key, Seal, "TaajFS volume " || volume id)`, keyd's Derive kind, K182). The slot names that key.
  - To mount, the file service asks keyd to open the wrapped key, and gets the master key's bytes back. It needs them to seal blocks; that is the running-system limit in the threat model.
  - A wrong key is the wrapped key's tag failing in keyd. It is told as "wrong key" before anything else is read, and the volume is not mounted.

**On the host and in tests,** `tfstool` takes the wrapping key as 32 bytes from a file (`--key-file`), in place of keyd. The same seal format, so a volume made on the host mounts on TheTaaJ through keyd once the same key is kept there under the slot's name.

**As built (tfs-crypt-4):**
- **A slot named `keyd:NAME` is the key ring's.** Its master key is wrapped (keyd's seal, bound to "TaajFS master key" and the volume id) under the kept key NAME. mnt asks keyd to open NAME and `Unseal` the slot; the wrapping key never leaves keyd. Any other slot name is a key file's (`/etc/mnt/key`, the fallback, with a warning that it is in the clear).
- **The key is made where the volume is made, and taken into the ring once.** `tfstool --key-file KEY mkfs IMAGE --encrypt=keyd:NAME` (or `rekey IMAGE KEY keyd:NAME`, the same key, to rename an existing slot), then on TheTaaJ `keyring import seal NAME FILE` (keyring protocol 3's `Import`) and the file removed. Nothing of keyd's is ever exported: the key goes in, never out.
- **The ring locked at boot:** mnt sends keyd `WaitUnlocked NAME`, which keyd answers once the ring is unlocked and NAME kept. Until then /mnt is absent and mnt says it is waiting for the key ring; the first request after keyd's answer mounts it.
- The derived key above (`derive(machine key, Seal, "TaajFS volume " || id)`) is not used yet: an imported seal key is simpler and is what a volume made on the host needs. A volume made on TheTaaJ could use either.

**Rotation is rewrapping:**
1. The master key is opened with the old slot's key and sealed under the new key into the empty slot.
2. A commit writes the superblock with both slots.
3. A second commit empties the old slot.

A cut between the commits leaves a volume either key opens. The data is not touched, as with ZFS's `change-key`. Changing the master key itself (re-encrypting every block) is not part of this design; with copy-on-write it would be a background rewrite, later if ever.

**Per-user keys (K108, later).** fscrypt's shape: a directory gets its own key, a user's, derived and wrapped like the volume's, and the blocks under it are sealed with it instead of the data key. The seal tree stays one tree. The volume's key still authenticates the structure, so a user's files are secret from other users and still tamper-evident to all.

**Per-user keys, as built in k184-2 (2026-12-15, after users-4):**
- **Which key sealed a block** is in its seal. On a volume made with the feature `FEATURE_USER_KEYS` (128), a nonce's first byte is 0 for the volume's data key, with the other 15 drawn as before (120 bits). It is 1 for a user's key, with the user's number in the next two bytes and 13 drawn (104 bits). Reading needs no hint: the seal names the key.
  - A block whose key is not loaded reads as `KEY_ABSENT`, the volume's `Error::Locked` (the file service's `Locked`, C's EACCES), never as a seal failure. So neither the copies' fallback nor the scrub takes it for damage.
  - Volumes made before keep their random first byte and have no user keys. The feature is chosen at mkfs only (`Sealed::start_user_keys` before the first write, then `format_encrypted_with`), and every commit keeps it.
- **Which key seals a block written:** the volume says. `Meta::key`, the two bytes after the mode (0 before, so every older file has none), is the user whose key seals a file's data; 0 is the volume's. The volume passes it with each data block it writes (`BlockDevice::key_block`, through the cache to `Sealed`), and every other write passes 0, so a block number reused for anything else is never sealed with a user's key by a hint left from before. Every other block (directories, inodes, indexes, the free map, the seal tree) is the volume's.
  - A file or directory made in a directory with a key takes that key, as with fscrypt's inheritance.
  - `Volume::set_key` gives an empty directory a key.
  - A file with a key is never kept inline: its inode is a volume block.
- **Without the key:** a file's data cannot be read or written (Locked), and nothing can be made in its directory. Its name, size and times can still be seen.
- **The keys:** each user's is 32 bytes. `Sealed::add_user_key` makes its data key from it (keyed BLAKE2b over "TaajFS user data key", the volume id and the user's number), so each user's is their own and bound to this volume. `remove_user_key` lets it go, and `forget_cached` drops what the cache holds opened.
  - Still to build: the key is to come from the user's key ring (a derived key, "TaajFS user key" and the volume id), given to the file service at log-in by a new admin request, and removed at their last session's end.
- **What it gives:** an administrator, or anyone with the volume's key (the system disk's passphrase), sees a user's file names and sizes but not their contents. A user's own files open only while their key is loaded.
- **Contents only, in this slice.** Names in a user's directories stay under the volume key. Sealing a keyed directory's blocks with its key, as fscrypt encrypts names, is the next step.

**K184's rest, part 2: volumes made through keyd (design, 2026-12-19, before any code; `k184-rest-2`, on `k184-rest-1`).** Three of K184's leftovers are left: the per-volume derived key of this design (above, "not used yet"), a volume made on TheTaaJ through keyd (804's Not done), and an administrator's own key (890's Not done).

*1. A per-volume key derived from the system ring: a slot named `keyd-volume`.*
- **The key:** `derive(the system ring's master, Seal, "TaajFS volume key" || volume id)`. It is HKDF-SHA256, as every derived key is (`keyring::derive`). Its label differs from the per-user key's ("TaajFS user key"), so the two can never be the same key. It is made inside keyd for each request and never kept or sent.
- **The wrap:** keyd seals the volume's master key under it, bound to `WRAP_AAD || volume id`. That is exactly what `taaj::sealed::wrap` makes (72 bytes), so the slot is an ordinary key slot. Only its name, `keyd-volume`, tells who opens it.
- **Two new requests in keyring version 6:**
  - `WrapVolume {volume, master}` is keyring.admin's only (making a volume is an administrator's act). It answers the 72 wrapped bytes, and the master key in the request is wiped after use.
  - `UnwrapVolume {volume, wrapped}` is keyring.admin's and keyring.volumes's. It answers the master key, as Unseal on a kept key does now; a wrapped key that does not open is FORGED.
  - Both answer LOCKED while the system ring is locked.
- **Why not a kept key per volume (`keyd:NAME`)?** That still works and stays. But each volume would need a key made and named by hand, and the ring holds every one forever. A derived key needs nothing kept: the volume id names it.
- **mnt:** a `keyd-volume` slot is opened with UnwrapVolume on keyring.volumes. While the ring is locked, mnt waits as it does for `keyd:NAME` (`WaitUnlocked` with no name). keyring.volumes allows UnwrapVolume, and nothing else of the new requests.
- **The limit, said plainly:** a `keyd-volume` volume opens only on the machine whose system ring made it. If that ring is lost (the passphrase forgotten, no TPM copy), so is the volume, unless it has a second slot. Hence 2's `--recovery`.

*2. A volume made on TheTaaJ: `mkvol`.*
- `mkvol DISK --encrypt [--recovery] [--erase-target]`, where DISK is one of the disks besides the system's: `install.disk`, `.2`, `.3`, as the installer's.
  - Without `--erase-target` it says what it would do and writes nothing, as `install` does.
  - **Encrypted only** (decided while building): a plain whole-disk volume on these disks is mounted read only, as an installed system's (mnt-disks-1), so a plain mode would make a volume no one could write. `--encrypt` is still asked for by name, so that a plain mode can come later without changing what the words mean.
  - A random master key and volume id. keyd's `WrapVolume` makes the `keyd-volume` slot, then `Sealed::create` and `format_encrypted`.
  - `--recovery` adds a second slot, `recovery`, wrapped under a new random key. That key is printed once, as 64 hex digits, and never stored. It opens the volume on the host (`tfstool --key-file`) or through mnt's key file, if the ring is ever lost.
- **What it refuses:**
  - a disk that already holds a TaajFS volume, plain or encrypted: mnt may have it mounted, and two writers would ruin it. Such a disk is emptied first by another means, which is not part of this step;
  - the system's own disk, which it is not given (its manifest names only the other disks).
- **Afterwards: mnt mounts it.**
  - Today mnt's other disks (mnt-disks-1) are only installed ones, a GPT with TaajFS, mounted read only. A whole-disk volume is mounted only if it is the first disk with one at mnt's start, as /mnt itself.
  - So their look grows. A disk that is not an installed one but holds an encrypted TaajFS volume is opened as /mnt's own is (the same `open`, with keyd's keys and its wait), at /mnt/disk.N, **read-write**, since nothing else writes it: mkvol refuses a disk with a volume.
  - mnt looks when /mnt is listed, as it does for those disks now, so `ls /mnt` after mkvol shows it.
- **Who may run it:** whoever has keyring.admin and the disks, i.e. an administrator's session.

*3. An administrator's own key (users-4's and 890's Not done).*
- Administrators have no ring of their own today. Their session has keyring.admin, the system's ring, and their home is the volume key's alone.
- **The change:**
  - at an administrator's log-in, the log-in opens (or makes) their own ring through `Session`, as for any user;
  - it gives the file service their files' key (`VolumeKey`, with the session's hold);
  - `useradd` gives an administrator's new home their key, as a user's.
- **Their session's names do not change:** it still has keyring.admin, and "keyring" stays the system's. Their own ring is used only for their files' key.
- **What it gives:** another administrator, or anyone with the disk's passphrase, sees an administrator's file names but not their contents, as for users.
- **What it costs:** an administrator's password reset by another administrator retires their ring (as for users, users-4), and with it what their own key sealed. useradd says so when it makes an administrator.
- **Built after MaK-WSL's yes:** this is login.rs and useradd (MaK-WSL's files), with keyd's side and the tests mine. So it is its own branch, `k184-rest-3`; 1 and 2 do not wait for it.

*Tests.*
- **Host:**
  - keyring: the derived key is the same for the same ring and id, and different for another id, another ring, or the user-key label;
  - protocols: the two requests round-trip;
  - mkvol's argument rules.
- **keycheck:** WrapVolume then UnwrapVolume. keyring.volumes cannot WrapVolume; another id or a changed byte is FORGED; LOCKED after `keyring lock`.
- **A boot test (tfscrypt-test's fourth boot):**
  - `mkvol install.disk.2 --encrypt --recovery --erase-target`, then `ls /mnt`: the new volume is mounted with keyd's key, and a file is written and read;
  - a second boot, the ring locked: mnt waits, and mounts after the unlock;
  - the host opens the volume with the printed recovery key (`tfstool --key-file`), and finds the file;
  - mkvol refuses the disk at a second run, since it now holds a volume.

## Interactions

- **Scrub without the key (user):** the structure is sealed, so without the key there is nothing to walk. The superblock's plaintext fields are the only things checked. **Default: no scrub without the key;** `fsck` and scrub ask for it. ZFS keeps its pointers in the clear so that scrubs and resilvers run locked. The price here is that a locked volume cannot be scrubbed, which on TheTaaJ, where the file service mounts it, costs little.
- **TRIM (J117) (user):** telling the disk which blocks are free tells anyone reading the disk which blocks are free, as dm-crypt's `allow_discards` does. **Default: off on encrypted volumes,** a mount option to turn it on (an SSD's wear and speed against a leak of the free map's shape).
- **Snapshots (J114) and copies (J116):**
  - **Snapshots:** a snapshot shares its blocks with the live tree. A block is never rewritten in place, so a shared block keeps one seal until both stop reaching it and it is freed. Snapshots need nothing new, and stay readable across a key rotation, because the master key does not change.
  - **Copies:** a metadata block's copy is written at its own address, so it is sealed separately (its own nonce and seal in its own leaf). Version 16's fallback works unchanged.
- **Compression (J117):** compress, then seal; ciphertext does not compress. A compressed cluster's size shows how compressible its bytes were, the leak behind CRIME. ZFS has the same trade-off. **Default: allowed, as J117 asks per file,** and said in the attribute's documentation.
- **Inline files (J115), quotas, indexes, names trees, the inode table:** all are blocks, so all are sealed, with nothing to do.
- **Hard links, owners, attributes:** inside sealed blocks.
- **Growing a volume (J118):** the seal region would have to grow. Refused on an encrypted volume in the first slice.
- **The page cache and MAP (J79):** they hold opened blocks, as they hold checked ones today. Sealing happens at the device's edge, in the file service's process.

## How it differs from ZFS and fscrypt

| | ZFS native encryption | fscrypt (ext4, f2fs) | TaajFS (this design) |
|---|---|---|---|
| Unit | dataset | directory tree (a policy) | volume (K108: then directory) |
| Cipher | AES-256-GCM (or CCM) | AES-256-XTS (contents), AES-256-CTS-CBC or HCTR2 (names) | ChaCha20-Poly1305, a key per block |
| Nonce | 96-bit random IV, with a 64-bit salt changed every 400 million blocks | per file: a 16-byte nonce, keys from HKDF-SHA512 | 128-bit random (hedged), a key per block |
| Integrity | MAC in the block pointer; indirect blocks a hash of MACs | none (fs-verity or dm-verity apart) | Poly1305 tag in the seal tree, up to a MAC'd superblock |
| Structure | readable: pointers, dnodes partly, sizes, names of datasets | readable: everything but names and contents | sealed: all but the superblock |
| Scrub without key | yes | yes (no integrity to check) | no |
| Key change | rewrap (`change-key`) | add a new policy and copy | rewrap (two slots) |

## The first slice (`tfs-crypt-1`)

**What it builds:**
- version 21, FEATURE_ENCRYPTED;
- mkfs with a key (`tfstool mkfs --encrypt --key-file`), and the file service's mkfs through keyd;
- the seal tree, the hedged nonces and the wrapped master key;
- mounting with the key (keyd, or the key file on the host), and refusing a wrong key cleanly;
- every block of a new volume sealed, tampering detected as a checksum error;
- TRIM off and scrub refused without the key, as the defaults above;
- rotation, growing and converting a volume refused, saying so.

**Its tests:**
- **Host:**
  - round trips through every kind of block;
  - a wrong key;
  - a flipped bit in every block of every kind, including the seal tree's leaves and nodes and the superblock's fields, each found (and mended from a copy where there is one);
  - a cut at every write of each kind of change;
  - nonce uniqueness: every nonce of a long run (hundreds of thousands of writes, remounts and cuts among them) distinct, a stuck random source still giving distinct nonces, and a cloned image mounted twice giving distinct nonces.
- **Boot, under the lock:** a volume made encrypted on TheTaaJ, mounted, read, written, remounted, read again.

## Not decided here

- **(user)** Scrub without the key: none, by default (Interactions).
- **(user)** TRIM on encrypted volumes: off, by default.
- **(user)** Compression with encryption: allowed, by default.
- **(user)** Rollback protection: keyd remembering each volume's newest generation, so a whole-volume rollback is caught when keyd is reachable. Not in the first slice.
- **The version number:** 21, the next after `volid-1`'s 20; no pushed branch claims 21 (checked 2026-12-12). The code is built on `block-arena-1`, the tip of the TaajFS chain (`tfs-crypt-2`; `tfs-crypt-1`, on `ext4-5`, held the design alone and is superseded).
