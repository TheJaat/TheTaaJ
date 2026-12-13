# The TaajFS chain and ext4-3/4/5 on main (taajfs-chain-c1)

*Journal entry #NNN · taajfs-chain-c1, written on TheJat-WSL, 2026-12-13. Based on main (TheTaaJ 40d2da76, TheKernel e6ff514), at the coordinator's request, so that the TaajFS chain and the ext4 writing branches are merged once, on main, with their conflicts resolved. TheKernel: taajfs-chain-b19's 551b88d merged into e6ff514, with no change of content (14924d6).*

## What is in it

Four merges, in order, each its own merge commit:

1. **taajfs-chain-b19** (block-arena-1, tfs-crypt-2/3/4, snap-2, snap-3, and Mounts passing whole-volume requests to /mnt's own volume). It was built on the old night-b19, which is now on main, so most of what it carried was already here; it was merged, not picked. Not the shrink work: shrink-1, shrink-2 and taajfs-tests-1 are only on `taajfs-chain-b19-shrink`, which was not used.
2. **ext4-3**: ext4 written through the journal (files, names, extent trees), the file service and mnt writing ext4.
3. **ext4-4**: symbolic links, mode, owner and times, the orphan list, hashed directories' index splits.
4. **ext4-5**: the orphan file and extended attributes.

Each brings its own journal entry; this one says only what the merging changed, and what was tested.

## What the merging changed

- **Mounts** (`fileserver/src/mounts.rs`): main had night-b19-fix-7 (space, scrub, TRIM, quotas, set_quota, growth to /mnt's own volume) and night-b19-fix-11 (`sync` tries every volume and the first that could not answers for all). The chain had the same list with snapshots, clones and a roll back, and a `sync` that answered only for /mnt's own volume. Kept: the chain's longer list (snapshot_take, snapshot_names, snapshot_delete, clone_make, clone_names, clone_delete, roll_back) and main's `sync`. The comment names both.
- **The book** (`documentation/10-storage-and-file-systems.md`): the paragraph on the deferred commit is the chain's (the deferral on by default since block-arena-1, `etc/fs-no-defer` to turn it off), which replaces main's (off by default), with main's entry number 494 for smallfiles-2 and -3 in place of NNN.
- **ext4's test volumes** (`fileserver/src/ext4.rs`): main's night-b19-fix-5 returns None under Miri, where the host's tools cannot run; ext4-3 split `volume()` into `volume_written(write)`, and ext4-4 added `not_clean` and `empty_volume`. The Miri guard is now in `volume_written` and `empty_volume`, the two that start mkfs.ext4.
- **The kernel**: taajfs-chain-b19's TheKernel branch (551b88d) merged into TheKernel's main; its content was already there. ext4-3/4/5's kernel (fcac0dc) and every branch's bootloader are already in main's.

## The test disks

32 MiB, as night-c1 has them, with the same variables and values (TEST_DISK_BLOCKS, BOOT_TEST_DISK_BLOCKS, BOOT_PUT_DISK_BLOCKS, and the HTTP, languages, gui and SD card disks: 8192 blocks), so that the two branches agree when both are merged.

- With the chain's programs (snap, snapcheck, tfscrypt, the key ring's import), a new 16 MiB test disk had 186 blocks free on the PC and 363 on AArch64: over TEST_DISK_MIN_FREE (160), under what the boot test's long session writes.
- Tried first at 18 MiB (4608 blocks) for the boot test's disk alone: it started with 698 blocks free and ended with 436, but stopped after `echo screen` ("the last line typed did not run", then stale cells on the screen), the stall entries 316 and 525 describe; it was not tried again at 18 MiB once night-c1's sizes were known.
- At 32 MiB, boot64-test's disk started with 4281 of 8192 blocks free and ended with 4021 (read on the host): the session wrote 260 blocks. TaajFS needs no more than night-c1's size.

## Tested

On TheJat-WSL, 2026-12-13, each boot alone under the test lock (`flock /tmp/taaj-test64.lock`), shared with another worker.

- **Host tests:** taajfs 315, fileserver 177, ext4 33 (e2fsprogs 1.47.2), keyring 16, protocols 45, tfstool-rs 14: all pass.
- **`make idl-check`** and **`make unsafe-check`:** pass.
- **Boots, passed:** boot64-test (with smp64-test), mnt64-test (TaajFS, exFAT, ext4 written and attributes, NTFS), aarch64-mnt-test, discard64-test, trimdisk64-test, tfscrypt64-test, aarch64-tfscrypt-test, snapshot64-test, aarch64-snapshot-test, keyring64-test, aarch64-keyring-test, scrub64-test, fstools64-test, smallfiles64-test, aarch64-test.
- **aarch64-test** failed once: its `smp20` boot (20 CPUs, the kernel alone) did not finish in 20 seconds while another tree's C++ build held the machine at a load of 21. Run again at a load under 8, it passed. The chain changes no kernel code.

## A trial merge with night-c1

`git merge-tree` of this branch with `origin/night-c1` (8c0622bd): two conflicts, neither left in this branch.

- `idl/abi.lock`: both add at its end - this branch keyring 3 (Import, WaitUnlocked, Hibernate) and file requests 109-111, night-c1 net 1's routes. Both are kept; `make idl` writes them.
- `kernel`: this branch's TheKernel (14924d6) and night-c1's; TheKernel's own trial merge of the two is clean.

## Not done

- `df /mnt/usb` still says "cannot say" (taajfs-chain-b19's Not done): Mounts asks /mnt's own volume, never a stick.

## On night-c1 (taajfs-chain-c1-on-c1)

At the coordinator's request this branch was merged into night-c1 (TheTaaJ 87dabe37, TheKernel 2f64ec3) as `taajfs-chain-c1-on-c1`; TheKernel's merge of 14924d6 into 2f64ec3 changed no file (b8157af). night-c1 brought crypto-chain-c1, whose keyring protocol was version 2 (main's requests and SignBlock 22, keyring-pq-1); this branch's was version 3 (main's and Import 23, WaitUnlocked 24, tfs-crypt-4). Neither was released, so they are one version, **2**, with all three: `idl/keyring.idl` says so, and `make idl` wrote the protocols crate, the C header, the page and abi.lock's keyring 2 again from it (keyring 2's old lines taken out of abi.lock first, as they were never released). The tests check VERSION 2 with SignBlock 22, Import 23 and WaitUnlocked 24. keyd answers Version with the crate's VERSION, and no client checks it. Where tfs-crypt-4's journal says "keyring protocol 3", it is now version 2.

- `keyring/src/lib.rs`: night-c1's secrets are as long as their kind (32 bytes, or a sign-hybrid key's 64); this branch had split `make_kept` into `check_new` and `keep` for `import_kept`. `make_kept` now makes its secret with night-c1's `make_for(kind)`, `keep` seals `secret.bytes()`, and `import_kept` refuses (LENGTH) a secret not as long as its kind's - a sign-hybrid key cannot be imported from 32 bytes.
- `user/src/bin/keyring.rs`: the usage line has both sides' commands (sign-hybrid, `public NAME raw`, `sign`, and `import`).
- `documentation/16-security.md`: the line reference night-c1's (the same lines in the merged file), and a paragraph on version 2's Import and WaitUnlocked beside SignBlock.

## Testing note

- `cargo test` in `taajfs`, `fileserver`, `ext4` and `keyring`.
- The boots of taajfs-chain-b19's note, and `make mnt64-test aarch64-mnt-test trimdisk64-test keyring64-test aarch64-keyring-test boot64-test`.
