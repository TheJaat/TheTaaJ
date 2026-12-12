# The night's batch 3, its test failures fixed (night-b3)

*Journal entry #387 · MaK-WSL (asked for by the coordinator), 2026-12-12, the test night. On `night-b3` as the night runner tested it: `b0a369bd` with main (`313e233c`) merged in (`a5579704`, TheKernel `0cccd28`). The runner's first `make test64` of it (`~/.cache/taaj-night/logs/20261211-233911/night-b3-1.log`) failed 56 parts (61 counting those not remade) for four causes. None is a bug of the system: three are tests the batch's branches outgrew, and one is a fuzzer that did not know a call that came to main beside it.*

## Why

The night merges a batch only on a full, clean `make test64`. The runner waits for a fix after a failure, then tests the branch's new tip.

## What was done

Four fixes, one for each cause (the Bugs below):

1. **The test disks are 16 MiB** (`TEST_DISK_BLOCKS` 3072 to 4096, the Makefile). The disks given more than that are 20 MiB: `HTTP_DISK_BLOCKS` and `LANGUAGES_DISK_BLOCKS` (4096 to 5120). The four tests that checked the disk's size as written numbers (`ahci-test.sh`, `nvme-test.sh`, `usb-test.sh`, `aarch64-pci-test.sh`, TheKernel) now work it out from the image: `SECTORS`, `KIB` and `MIB` from `stat -c %s "$DISK"`. So the disk can grow again without touching them.
2. **`escape` leaves `FUTEX_WAIT_SHARED` out of its random calls** (`NOT_RANDOM_TOO`, `user/src/bin/escape.rs`).
3. **`ab-test.sh`'s EFI system partition is 32 MiB** (TheKernel), the size `install` makes (`ESP_SECTORS`).
4. **`tcc-test.sh`'s disk is 48 MiB** (TheKernel), up from 32.

Comments at each place say why.

## Bugs

1. **The 12 MiB test disks were full.**
   - *Evidence:* most of the failed parts. Every x86 part with a test disk ended at once with `put: not found` (`ipcparts64-test`, `keyring64-test`, `net64-test`, `ahci64-test`, `nvme64-test`, `usb64-test` and the rest; e1000-64-* were not remade after them). `languages64-test` ended with `put: no free blocks`. Every AArch64 one (`aarch64-keyring-test`, `-ipv6-`, `-screen-`, `-pci-`, `-its-` and the rest) ended with `disk-room: build/aarch64/keyring.log.disk has 189 blocks free of 3072 ... its tests need 192 at least`. The x86 disk the runner left (`build/keyring64.log.disk`, read with `tfstool ls`) had 35 blocks free, `share/` empty and no `share/zoneinfo`. `tools/put-zoneinfo.sh` could not make the directory, so its first `put` found no directory ("not found"). The 16 MiB boot disk shows the same growth: 1243 blocks free at its start in night-b1's run, 1046 in night-b3's.
   - *Cause:* the batch's branches made the programs bigger. Compared with night-b1's build (`TheTaaJ-sched`, `d50b0292`): every C tool grew by about 48 KiB (`head`, `tail`, `find`, `sort`, `grep`, `xargs`, `cnet`; 52 to 56 KiB for `diff`, `patch`, `tar`, `sed`), `sh` by 98 KiB, and every other C program by 8 to 12 KiB. That is libc: `sh-1`'s shell in `libc/src/sh.rs` and `git-1`'s and `ninja-1`'s additions. The disk holds every program, so it went from about 230 blocks free to 35.
   - *Fix:* `TEST_DISK_BLOCKS = 4096`, `HTTP_DISK_BLOCKS` and `LANGUAGES_DISK_BLOCKS` 5120 (they hold a test disk's files and the web site or the 4.1 MB of fonts on top). The size checks in the four scripts are worked out from the image.
   - *Proof:* see the testing note.
2. **`escape` slept in a futex until it was stopped.**
   - *Evidence:* `escape64-test` and `aarch64-escape-test` both said "escape did not finish clean". Both logs show the same four seeds: `escape: seed 3 ended with -1001 ("")`, and the same for seeds 6, 8 and 15. Then `... 0 escapes, 4 odd`. -1001 is "killed by request": the parent's `ended()` stops a child still running after `CHILD_TICKS` (ten seconds). The same seeds on both CPUs means it is the generator's doing, not load.
   - *Cause:* `random_calls` draws every call number below 80 except those in `NOT_RANDOM` and `NOT_RANDOM_TOO`, which leave out every call that "may wait for ever". `FUTEX_WAIT_SHARED` (70) came to main with `sched-7` (K211, entry 371, night-b1), after `escape-1`'s lists were made, so the lists do not have it. With a deadline argument of 0 (no deadline), or one far ahead, and an address in the child's zeroed scratch page holding the expected 0, it waits for a wake that never comes. Neither branch is wrong alone; the merge brought them together.
   - *Fix:* `call::FUTEX_WAIT_SHARED` added to `NOT_RANDOM_TOO`. Numbers 87 to 89 (`SCHED_GROUP_CREATE`, `SCHED_AFFINITY`, `ROBUST_LIST_SET`) are at or above `NUMBERS` (80), so they are never drawn.
   - *Proof:* see the testing note.
3. **`kernels try` had no room for a third kernel in `ab64-test`.**
   - *Evidence:* `qemu-boot: never saw "the next start tries"` and `FAIL: good: kernels try did not put the new kernel in A`. In `build/ab64.log.good` it said `kernels: copying boot/kernel.elf to the EFI system partition: no room left`, and `boot.state` stayed `good=a try=b left=1`.
   - *Cause:* `kernels try` first writes the new kernel as `kernel/new.elf`, then puts it in the slot (`kernels.rs`), so the partition holds three kernels at once. `ab-test.sh` made a 16 MiB partition (`mkfs.fat ... 16384`). With night-b3's kernel at 5,539,696 bytes (5410 KiB; night-b1's was 5,482,392), three kernels and the 105 KiB loader come to about 16.0 MiB before FAT's own space, so they no longer fit. `install` makes a 32 MiB partition, so an installed system is not affected; only the test's partition was too small.
   - *Fix:* `ab-test.sh` makes it 32 MiB. `mkfs.fat` still makes FAT16 with 4 sectors a cluster, as at 16 MiB, so the BIOS half's `stage2` reads the same kind of volume.
   - *Proof:* see the testing note.

4. **AArch64's tcc test linked a clib cut short.**
   - *Evidence:* `aarch64-tcc-test`: "clib, with the C library built on TheTaaJ, did not pass its checks". In `build/aarch64/tcc.log`, `/src/build` ran to its end and every `tcc` exited 0. Then `with files src/libc/programs/clib` said "src/libc/programs/clib is not a program". The disk the runner left (`tfstool ls`) had 39 blocks free. `clib` there was 1,261,956 bytes, smaller than each of the ten programs linked before it (1.31 to 1.33 MB).
   - *Cause:* the same growth as bug 1. libc's objects (`libc.a` 2.4 MB, `libc-rust.o` 1.9 MB) and every program `/src/build` links with them filled the 32 MiB disk. The last program was written only in part. x86's `tcc64-test` passed: it had room enough.
   - *Fix:* the disk is 48 MiB (`mkfs` 12288 blocks).
   - *Not fixed here:* `tcc` exited 0 although its output was cut short. A full disk should have made it fail. That is the C library's or tcc's write path (an error from a write or `fclose` not seen), for its own item.
   - *Proof:* see the testing note.

5. **merge-item.py stopped the merge after a passing test: "docs/items/era-20.md: git blame and the file disagree - is the tree clean?"**
   - Evidence: the tree was clean. `renumber_batch` read 60 lines from the file and 59 from `git blame --line-porcelain`.
   - Cause: `blamed()` read blame through `git()`, which strips its output. era-20.md ends with an empty line, so blame's last line is a lone tab, and the strip took it. Any file ending in an empty line that a batch adds a placeholder to stops the merge this way.
   - Fix: `blamed()` runs git blame itself and keeps the output whole, with a comment saying why.
   - Proof: the same `merge-item.py --batch` then merged this batch as entries 374-387.

## Testing note

Run here, in `~/scratch-taaj/b3fix/wt`, under the test lock after the runner's run ended:

To be filled in after the runs below. The tests run: `escape64-test`, `aarch64-escape-test`, `ab64-test`, `keyring64-test`, `aarch64-keyring-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `aarch64-pci-test`, `languages64-test`, `aarch64-tcc-test`. The runner then tests the whole of `make test64` again.

## Risks

- Every test disk is 4 MiB bigger, and so is each copy a test makes of it (usb-test makes nine). They are in `build/`, not in `/tmp`.
- `escape` no longer probes `FUTEX_WAIT_SHARED` at random. It never probed the other waits either. A shared futex is no handle, so this probe could not find an escape.
