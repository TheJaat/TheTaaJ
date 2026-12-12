# Encrypted TaajFS: seal-tree copies, /mnt, rotation (tfs-crypt-3, K184)

*Journal entry #NNN · tfs-crypt-3, written on TheJat-WSL, 2026-12-12. The coordinator's four items after tfs-crypt-2, in their order of importance: seal-tree redundancy, mounting through the file service, keyd import, rotation. The first, second and fourth are done; keyd import is in Not done. Based on `tfs-crypt-2`; TheKernel unchanged.*

## Why

tfs-crypt-2 left the seal tree with one copy. A damaged leaf then made the 128 blocks under it unreadable, copies or not. That is worse than an unencrypted volume, where version 16's copies limit a fault to one block. The volume could also only be used by a test program, not mounted where the ordinary tools reach it. And the second key slot was in the format but never used.

## What it is

**1. Two copies of the seal tree (`taajfs/src/seal.rs`, crypto version 2).**
- **The region holds the tree twice**, half the region apart. At every commit each changed leaf and node is written to both copies: the same sealed bytes, in the place the committed tree doesn't use.
- **Reading a piece:** a copy whose seal doesn't hold (or that the disk can't read) is passed over for the next. The copies before the good one are written again from it, with the same bytes. That is the committed tree's content, so a cut there leaves either what was there or what should be.
- **`Sealed::scrub_seals`** reads every piece of the committed tree in every copy, mends what doesn't hold, and counts pieces, mended and lost. It walks from the superblock's root seal down, through what the disk holds rather than what memory has.
- **The volume's scrub (J116) ends with it.** A new `BlockDevice::scrub_own` (default: nothing) is forwarded by the cache and by tfstool's `Disk`. Its counts join the scrub's: pieces as pairs, mended, lost.
- **The cost:** 3.1% of the device instead of 1.6%. An 8192-block disk gives 7932 blocks to the volume, against 8062 before.
- **Older volumes:** a volume of crypto version 1 (tfs-crypt-2's, one copy) still opens, and is written as it was. The header keeps version 1, and the region has room for one copy.

**2. /mnt (`user/src/bin/mnt.rs`).** When mnt finds no FAT volume on a disk, it looks for an encrypted TaajFS one, on the whole disk or a TaajFS partition. Its superblock says so in the clear.
- **The key:** read from `/etc/mnt/key` (32 bytes, the key file `tfstool --key-file` takes). The volume is mounted as a `DiskStore` on a cache of 2 MiB over `Sealed<Region>`.
- **TRIM:** `trim` in `/etc/mnt/options` lets the blocks it frees be told to a disk that takes discards, and `fstrim /mnt` work. Otherwise TRIM is off (the default from tfs-crypt-2's "For the user").
- **Refusals:** without the key, or with one that opens no slot, mnt says which and mounts nothing.
- **The file service:** `mnt.service` grants mnt the file service, as its sixth handle, after `hold`.
- **Shared code:** the cryptography and the unwrapping moved to `taaj::sealed` (user/src/sealed.rs), shared with tfscrypt.

**3. Rotation (`seal::rekey`, `tfstool rekey`).**
- `Sealed::add_key` fills the empty slot. `remove_key` empties one, never the last.
- `Volume::commit_superblock` commits the superblock alone, over the tree as it is.
- `rekey` puts the master key, wrapped under the new key, in the empty slot and commits. It then empties the old key's slot and commits twice, so that neither superblock slot keeps it.
- Opening tries every key slot of both superblocks. So before the first commit the old key opens the volume; from the first to the third, both; after, the new key alone.
- The data isn't touched: the master key is the same.
- `tfstool --key-file OLD rekey IMAGE NEWKEYFILE [name]` does it on the host.
- **The volume id:** `set_volume_id` is now refused on an encrypted volume, because the id binds every seal and every key slot's wrapping. It would have made the whole volume unreadable.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Copies of the seal tree | Always two, whatever the volume's copies policy | Following version 16's flag: a volume without copies would keep the 128-block blast radius the coordinator named; the tree is the encryption's own, and 1.6% more |
| What a copy holds | The same sealed bytes as the other (one seal in the parent) | A seal per copy: the parent would need two seals per child, a new node layout, and 51 children a node |
| Where the copies are | The two copies of the whole region, half the region apart | Each piece's copies side by side: one bad stretch of disk would take both |
| When a bad copy is mended | As it is read, and by the scrub | Only by the scrub: a piece read from its second copy would stay damaged until a scrub, with one copy left |
| The volume's scrub and the seal tree | The device's own scrub (`scrub_own`), called as the volume's ends | A scrub of its own the file service would have to call: the seal tree would be scrubbed only where someone remembered to |
| Older volumes (crypto version 1) | Opened and written as they are, one copy | Refused, or converted: tfs-crypt-2 is queued, and a volume it makes must keep working |
| The key for /mnt | A key file in /etc/mnt (32 bytes), mnt given the file service | keyd: not yet (Not done) |
| Retiring the old key | Its slot emptied in two commits | One commit: the other superblock slot would still hold the old key's wrapping, and open the volume |
| Changing an encrypted volume's id | Refused | Allowed, as on any volume: every seal is bound to it |

## Bugs

- **The volume's scrub seemed to mend too few pieces.** With three pieces damaged, the scrub said it mended two. The third had been read, and mended, by the volume's own reads during the scrub's walk. The count of read-time mends (`seal_copies`) included the scrub's too, so the test's sum was over. The scrub's own mends are now no longer added to the read-time count.
- **A first boot of the new test failed in the build, not the test.** I added `Cache::device_mut` while `make tfscrypt64-test` was compiling, and the build caught taajfs half-edited. I ran it again once the code compiled.
- **`device_mut` twice in volume.rs.** A `#[cfg(test)]` one already existed for the unit tests; the public one replaces it.

## How I checked it

**Host, `cd taajfs && cargo test`:**
- 290 unit tests passed.
- `tests/sealed.rs`: 12 passed, four of them new:
  - **each copy of every piece damaged alone** (a bit flipped): the volume reads exactly as before, the scrub mends that copy to what it was, and a second scrub finds nothing. With both copies damaged, reading fails or reads only blocks nobody asked for (never data), and the scrub says lost.
  - **the volume's scrub, then a cut:** with one copy of every other piece damaged, the volume's scrub ends with the seal tree's and everything is mended (by the scrub, or as it was read). A seal-tree scrub cut at every write leaves the volume reading as before, and the scrub after the cut mends the rest.
  - **a one-copy volume** (crypto version 1, as tfs-crypt-2 made it) opens, is written and read across mounts, and stays one copy.
  - **rekey, cut at every write:** 18 writes, three commits. After every cut the old key or the new one opens the volume, and whichever opens it reads it as before. Done whole: the new key opens it, the old one doesn't, and one slot is left. Also refused: the same name, emptying the last slot, a third slot, an unknown name, and a new volume id.
  - The tamper, cut and nonce tests of tfs-crypt-2 passed again, now with two copies (more writes per commit).
- **tfstool:** 13 tests pass. The encrypted test now rekeys twice, and a rekey to the same key is refused.

**Coverage** (`tools/coverage.py`): taajfs 95.1% (floor 95), fileserver 88.9% (floor 88).

**Boots, one at a time under the lock:**
- `make tfscrypt64-test` passed, both boots.
  - The first: tfscrypt as before, and mnt says `install.disk holds an encrypted TaajFS volume: no key in /etc/mnt/key, not mounted`.
  - The second:
    ```
    [mnt] ready: install.disk's encrypted TaajFS at sectors 0 to 65535, 7932 blocks, TRIM on, at /mnt
    /mnt/copy.txt: 28 bytes
         31728        348      31380    2% /mnt
    fstrim: /mnt: 898 blocks discarded
    ```
    The host then reads copy.txt, viamnt.txt and newdir/moved.txt as TheTaaJ wrote them, finds again.txt removed and fsck clean, and finds nothing in the clear.
- `make aarch64-tfscrypt-test` passed, both boots: mnt mounted the volume with TRIM on, and `fstrim /mnt` discarded 1077 blocks.
- `make mnt64-test`, `aarch64-mnt-test`, `boot64-test` (with `-o smp64-test`) and `aarch64-test`: all passed (FAT at /mnt is unchanged). Logs in ~/.cache/tfs-crypt-3.

## Not done

- **keyd import (item 3).** It is bigger than its line:
  - a new request in idl/keyring.idl (`Import`: kind, name, 32 bytes, keyring.admin's), so the protocol's version moves to 2 and abi.lock is regenerated;
  - `Ring::import_kept` (sealed as `make_kept` seals);
  - keyd, the `taaj::keyring` client and the `keyring` program (`keyring import NAME FILE`).
  
  Then mnt would take the key from keyd by name. It wouldn't read the key at all, but ask keyd to `Unseal` the slot's wrapped master key: the wrapping is keyd's own seal form, made for that. The catch is that keyd's ring is locked at boot until someone unlocks it with the passphrase, after mnt has started. So mnt needs a way to be asked to mount later (a request on mnt.admin, or a retry when the ring is unlocked). That is a design question for the file-service side, and I stopped here as the coordinator allowed.
- **The key in /etc/mnt/key is in the clear** on the system disk. That is fine for the test and for a machine whose system disk is trusted, but it is the reason keyd matters.
- **fs at boot** (an encrypted root): not started, as asked.
- **Copies of the seal tree follow no policy:** always two. A volume that wanted one (to save 1.6%) can't ask for it, except as the tests make one.
- **Mends as read aren't reported** by the file service: they are counted (`Sealed::seal_copies`), and the scrub reports its own.
- **A rekey through mnt or keyd on TheTaaJ:** host only (`tfstool rekey`).
- From tfs-crypt-2, still: converting or resizing a volume, check::repair's fallback tested encrypted, the leaf cache unbounded, per-user keys (K108).

## Testing note

- **`make tfscrypt64-test`** and `aarch64-tfscrypt-test` now boot twice: tfscrypt, then mnt. The second boot puts `/etc/mnt/key` and `/etc/mnt/options` on the system disk with tfstool, and gives the volume's drive `discard=unmap` so that `fstrim /mnt` has a disk that takes discards.
- **To mount an encrypted volume at /mnt by hand:** `tfstool --key-file key mkfs vol.img 8192 --encrypt`, put the key on the system disk as `etc/mnt/key`, and give vol.img to QEMU as a second disk.
