# The night's batch 4, built (night-b4)

*Journal entry #485 · MaK-WSL/devices (Track E), 2026-12-11, the test night. Asked for by the coordinator. On `night-b2` (74582c9cb, TheKernel 5917f70, TheBootloader d7f804a), which holds batches 1 to 3. This is `docs/merge-plans/order.md`'s batch 4 (branch `night-order`, 70a45efeb): TheJat-WSL's TaajFS chain, first half, with their merge notes from mailbox post 34.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order.md's order. Each was merged in TheKernel first, then in TheTaaJ, with `kernel` pointing at that step's kernel merge. All merges used diff3, so every "keep both" was checked against the base and each line taken once. After each step:
- `tools/marker-check.py`;
- `tools/lanes-check.py`;
- after an IDL change, `make idl` then `make idl-check`. `make idl` regenerated nothing, and the check was clean each time.

1. **`snap-1`** (brings `own-index-1`; TheKernel 3cc671f).
   - `Makefile`: night-b2's programs, then `query index`.
   - `idl/abi.lock`: both, so init's and the window's lines plus files' Query to Live (30-34).
   - `libc/programs/clib.c`: both, so `unlinking_links` and the job control, then `rated`/`queries`; and in `main` both calls.
   - `libc/src/status.rs`: snap-1's `pub(crate)` on `DT_DIR` and `DT_REG`, plus night-b2's `DT_LNK`.
   - The book's quotes: below.
2. **`copies-1`, `names255-1`**: no conflicts.
3. **`trim-1`** (TheKernel 7270a31): no conflicts. The file protocol's status 23, Quota.
4. **`trim-2`** (TheKernel f311b02). It carries `blk-discard-1` (J117), which meets `iommu-2` (K80, inside night-b2) as `drivers.md`'s B and C say:
   - `user/src/bin/blk.rs`: both fields (`translated`, `discard`) at all three places. `wanted` asks for DISCARD and ACCESS_PLATFORM in one expression, never two `let`s (B).
   - `user/src/bin/ahci.rs`: the TRIM line, then `Sata { ..., direct: None }`.
   - `ahci/src/tests.rs`: both tests.
   - `ahci/src/lib.rs`: bug 1 below (C).
5. **`names255-2`** (TheKernel 127c52e): no conflicts. Status 24, OldProtocol.
6. **`files-v2-df`** (in place of `df-1`; TheKernel 8251332).
   - `Makefile`: night-b2's `C_PROGRAMS` line, with `cexec` and its comment, then `C_PROGRAMS += df`.
   - `libc/c/users.c`: night-b2's "no user or group is found"; the statvfs sentence dropped, as files-v2-df drops it.
   - Space is v2's request 99.
7. **`copies-2`**. It is on `trim-2`, not on `files-v2-df`: the two meet in the file protocol, the fileserver, the IDL and the book. TheJat-WSL already joined them, in `fstools-1`'s merge commit bf375d43f ("Space 99 and Scrub 100 side by side"). Each conflicted file was therefore taken as night-b4's file plus that join's change from `files-v2-df` (a three-way merge, base 27bb08ae2, theirs bf375d43f). All seven merged cleanly; the Makefile merged cleanly too (`scrub` after `query index`).
8. **`fstools-1`** (TheKernel a7045ed). Again three-way, with base bf375d43f (the join, which this branch already holds) and theirs `fstools-1`. Clean except one quote. Requests 101-104 (TRIM, QUOTA_GET, QUOTA_SET, RESIZE).
9. **`inline-1`** (TheKernel ee565cd), **`volid-1`**, **`scrub-steps-1`**: no conflicts.
10. **`blk-discard-1`'s own tip** (aa5589aca). `trim-2` carries an older one, without the journal's Testing note: `ready-check` refused the batch for it. Rows only, as order.md says of a lower branch's last commits.

**`documentation/10`**: the sections stand in number order, 10.33 snapshots to 10.39 the volume id. The Summary says "Twenty format versions" (TheJat-WSL's note: version 20).

**The startup handles** (night-b1's fix: the scheduler group is not a numbered handle; `taaj::startup_group()`). Audited: no line this batch adds reads a startup handle by number. The new programs (`query`, `index`, `livecheck`, `discardcheck`, `fstrim`, `growfs`, `quota`, `scrub`, and C's `df`) use the file library, or libc's `_start`, which night-b1 already fixed. `fs`, `fscheck`, `blk` and `nvme` change only in their file-system and discard code.

## Bugs

- **`handles64-test`, `aarch64-handles-test`, `escape64-test` and `aarch64-escape-test` failed in this batch's first full test (2026-12-12): "cat: /proc/uptime: the file service did not understand", "escape: cannot read /escape".**
  - Evidence: the x86_64 `cat` and `escape` those tests read were dated before `hardfloat-1` reached the tree; the ones beside them, in the new directory, were from the day's build.
  - Cause: `hardfloat-1` (night-b2) gave programs targets, and so directories, of their own. `handles-test.sh` and the two escape recipes still named the old directories, where the last programs built before it lay. Old programs speak version 1 of the file protocol, which `names255-2`'s services refuse. **On main since night-b2 these four tests passed with old copies of `cat` and `escape`.** In a new tree they would have failed at once.
  - Fix: the paths come from the Makefile's own variables; `handles-test.sh` is given `CAT`.
- **`coverage` failed: `kernel/abi` at 86.8% (its floor is 87) and `taajfs` just under 95.** abi: tests of DISCARD's request, the block statuses and `FramebufferInfo` (90.8% now). Writing them showed that the status UNSUPPORTED (blk-discard-1) had no text of its own and was told as "the disk service did not understand"; it has one now. taajfs: two lines short (6826 of 7187); a test that a scrub reads the disk past a copy the cache kept, 8 lines more.
- **`aarch64-test`: "pages-16k: the boot did not finish".** Its log stops after "[smp] 4 CPUs run threads", with no error. All 15 earlier logs kept of that boot finish. Not explained: watch the next runs.
- **The x86_64 EFI partitions were nearly full** (TheJat-WSL, on `night-b19`: "Disk full"): the kernel is 7.1 MB here, 8.7 MB there, in 8 MiB. 16 MiB now, as AArch64's.
- **`tools/coverage.py` ran itself when imported.** It has the usual guard now.
- **ready-check stopped this batch: "unsafe block missing a safety comment" (2026-12-12).** The comment in `libc/src/quota.rs` stood above the match arm, not above the block, where clippy does not count it. Moved. `make unsafe-check` passes on this batch with main merged in. The same lint on libc in the last batch found four more, fixed on `night-b7` and `night-b19`.
- **`crashrec64-test` failed on `wake-lost-1`'s first full test (2026-12-12): "boot 3: the kernel's SetVariable did not write the record". The test's fault, fixed here.**
  - Evidence: `boot-3.log` ends in the middle of the line "[efi] runtime services at ... mapped where they are, i". The same boot in `night-b2`'s test goes on, with "[efi] crashrec=write: a crash record of 78 bytes written with SetVariable" as its next line.
  - Cause: on x86 the script ends each boot at "[efi] runtime services", and boot 3's own line comes after it. Under load QEMU was stopped in between.
  - Fix (`crashrec-test.sh`): boot 3 lasts until the write's line, whichever way the write went.
  - Proof: the new wait matches `night-b2`'s complete log and not the cut one. Not booted on its own: this batch's full test runs it.
1. **`ahci`'s `discard` did not compile on night-b2.**
   - Evidence: `cargo test` in `ahci`, E0061: `self.send(0, &fis, SECTOR as u32, true)`. `iommu-2`'s `send` takes the data's address too.
   - Cause: `blk-discard-1` (inside `trim-2`) was written before `iommu-2`. This is `drivers.md`'s C, met here because trim-2 brings blk-discard-1 into the TaajFS batch.
   - Fix: slot 0's data address, `self.dma.physical(layout::data(0))`, as `issue` passes it.
   - Proof: `ahci`'s 29 host tests pass, `a_discard_is_a_trim_of_ranges` among them.
2. **My resolving script lost "theirs" in diff3 conflicts.**
   - Evidence: after the first build of `snap-1`'s step, `DISK_PROGRAMS += query index` was in neither side of the next conflict. `HEAD` had lost it, and so had `clib.c` its `queries()`, `abi.lock` its Query-Live lines, and `ahci`'s tests their TRIM test.
   - Cause: the script (outside the repository) started a throwaway list at `|||||||`, then expected `=======` only after ours, so theirs went into the throwaway too.
   - Fix: the script fixed and tried on a diff3 hunk. The superproject side was rebuilt from night-b2, every step again; the kernel's merges had no conflicts and were kept.
   - Proof: each kept-both line checked by name (`query index`, `queries();`, `files 1 Query 30`, both ahci tests). The host tests: ahci's 29, including the TRIM one.
3. **The book's quotes pointed at the batch's branches' own line numbers.**
   - Evidence: the branches moved the quotes of `init.rs` (chapters 05, 08, 09), `libc/src/lib.rs` (12) and chapter 14's for their base, main of their day. With night-b2's `init.rs` they pointed 39 to 325 lines off.
   - Fix: every quote line this batch changed was checked against the merged file, and the 14 that were off were moved to where their text is.
   - Not fixed, older than this batch:
     - chapter 08's `serve.rs` quote, which elides with `// ...`;
     - chapter 12's `_start` quote, whose text predates J57's exec words; it is pointed at `_start` (238-274).
   - Other quotes that did not match on night-b2 already were left alone.
   - Proof: the quote check (each `` `path:a-b` `` against the block under it) finds no other changed quote off.

## Risks

- **The disk format moves to version 20.** The test disks stay 16 MiB (TEST_DISK_BLOCKS 4096, from sysinfo-1, as trim-1 and names255-2 also set). Each test's `disk-room.sh` stops at once if a disk is too full.
- **Two joins taken from TheJat-WSL's own merge (bf375d43f) rather than by hand:** `copies-2` with `files-v2-df`. The protocol tests (`protocols` 41, `fileserver` 110) and `idl-check` pass.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning.
- **`libc`:** checked for x86-64 and AArch64.
- **Host tests:**
  - `protocols` 41, `taajfs` 285, `fileserver` 110;
  - `ahci` 29 (three warnings in its tests, from older commits: none from this batch);
  - `tfstool-rs` 12, `usb` 37.
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): their journals' (`taajfs`, `snap`, `copies`, `trim`, `fstools`, `inline`, `volid`, `scrub`); `boot64-test`, `aarch64-test`; `kernel64-test` (taajfs's host tests); and `discard64-test` (blk-discard-1).

## Merged forward (2026-12-12)

Batches 1 and 3 went into `main`, and `night-b2` was moved: the FP self-test fix (TheKernel 7a6f2cb), then `main` merged in (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `origin/night-b2` was merged into it, in both repositories (a fast-forward push, nothing forced).

- **`ab-test.sh`:** this batch made the EFI system partition 24 MiB, and `main` 32 MiB, for the same reason: `kernels try` needs room for a third kernel. Main's 32 MiB is kept, as `install` makes it, with a sentence about the 24.
- **`fstools-test.sh`** (fstools-1, this batch) had the test disk's size written in: 4096 blocks, grown to 5120, `df` 16 and 20 MiB. It now works the size out from the image, as `main`'s ahci, nvme, usb and aarch64-pci tests do since night-b3, and grows it by 1024 blocks.
- `TEST_DISK_BLOCKS` 4096, the HTTP and languages disks' 5120, tcc's 48 MiB and escape's `NOT_RANDOM_TOO` are `main`'s. No other test of this batch writes a disk size in.
