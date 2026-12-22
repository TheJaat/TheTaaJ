# m4-all-1: every M4 branch in one tree for the night test - and three bugs that only the combination showed

*Journal entry · MaK-WSL/boot, 2026-12-22. On `user-settings-1` (the top of the K185 stack, which holds full-m4b 745ea83a6). TheKernel `m4-all-1` 40be3f0 and TheBootloader `m4-all-1` 4afff46. The user's ask: "yes, build the combined M4 branch". A development day: host checks only, no boots.*

## Why

M4's work was pushed through the day as about 35 branches on six separate tips, none booted together. A night test of 35 branches one by one would spend the night re-merging and re-building, and would find conflicts at 3 in the morning. One combined branch, merged and host-checked in the day, lets the night run `test64` and the long tests once, on exactly what would go into main.

## What is in it

The six tips that hold every unmerged M4 branch of this week (each other branch is inside one of them; found by asking which unmerged branch since 2026-12-15 is in no other):

| Tip | Holds |
|---|---|
| `user-settings-1` (the base) | full-m4b; the K185 stack - logind-2, keyhost-1, sshd-k7, keycheck-host-1 (TheJat-WSL's), users-system-1, sshd-boot-1, settings-guard-1, user-settings-1; audit-long-1 (TheJat-WSL's) |
| `dot-sh-1` (TheJat-WSL's) | `.` in TheTaaJ's sh; sigqueue-check-1 |
| `cxx-paths-1` | shlib-12, libc-dev-1, shlib-13, clang-manifest-1, cxx-paths-1 |
| `k262-3` | the debugger's attach over SSH |
| `selfbuild-a64-1` | repro-2, selfbuild-1 to -7, -7a, buildrs-1, image-strip-1, selfbuild-a64-1 |
| `k264-3` | k264-2, k264-3 (the files protocol's version 3) |

Then `llvm-manifests-1` and `kernel-keyring-1` (TheJat-WSL's, pushed during the day; kernel-keyring-1 is kernel-sign through the keyring, keyd's SignMemory, keyring protocol 9 - its journal says its race check has not yet been seen to catch the race), TheJat-WSL's `check-lines-1` (cmake-cxx-test and init-hang-test find their lines beside the kernel's; its main-based test64, mail 391) and `rows-m5-1` (docs: K201's rest not built, by decision; K285), and two docs-only branches of mine: `spawn-8` (K212's start taken apart) and `cpu2-idle-close` (a K? closed).

Branches from 2026-12-15 to 12-18 that are in no tip (cache-data-1, merge-stop-2, raceescape-1 and the like) are left out: superseded or abandoned, not M4.

- **TheKernel:** c09ccf6 (the K185 stack), 16ed355 (the shlib line), 6d56c0a (buildrs-1), 84b9641 (k264-3), d93b1f7 (llvm-manifests-1) and 913698e (kernel-keyring-1), merged with no conflict, as 40be3f0; then the night test's fixes (a0b3c08) and check-lines-1's dff6e5a (f10901a).
- **TheBootloader:** 4b60302 (selfbuild-7, which holds c02194a), with the stage 2 fix below, as 4afff46.
- **Conflicts:**
  - the Makefile, EXPECT_PTY (pty-2) against EXPECT_GIVE (libc-dev-1): both kept, `packages` in given's;
  - who-does-what's, lanes.md's and era-25's rows: kept both sides. The rows driver left them as conflicts; lanes.md's K212 row holds spawn-8's sentence before spawn-10's, and era-25's K264 row says k264-1 was merged as 1137;
  - `idl/abi.lock`: the union, twice (k264-3's files 3; kernel-keyring-1's keyring 9). `make idl-check` passes and `make idl` changes nothing.

## Bugs

### 1. buildrs-1's written lists did not have files added on the other lines

- **Evidence:** `cargo test --release` in servicefile/ failed: `every_service_file_is_listed` - "user/services/sshd.service is not in user/services/list.rs: add it there". Likewise `every_manifest_is_listed`.
- **Cause:** buildrs-1 took out user/build.rs, which found every `.service` and `.manifest` file at build time, and wrote the lists by hand (`user/services/list.rs`, `user/manifests/list.rs`, checked by servicefile's `user_files` test). The files added on other lines after it - sshd.service (sshd-4), clang, ld.lld and llvm-ar's manifests (clang-manifest-1), then llc, llvm-mc and llvm-tblgen's (llvm-manifests-1) - were in no list. `make user-files-check` runs before every build of user/, so the night's first build would have stopped. Without the check, init and the shell would have been built without them.
- **Fix:** the eight names in the lists, in byte order (32b2296b9, da86e54e7; kernel-keyring-1's ckeys in 89acd3cda).
- **Proof:** servicefile's tests: 52 + 4 passed.

### 2. revision.h's count: the committed one only in a fresh checkout

- **Evidence:** `self-build-plan-test` failed: "bootloader/headers/revision.h: both 372 bytes; the first difference at offset 346", and stage2.bin and image64.iso with it. The tree's revision.h said `REVISION_BUILD 429`, the commit 427.
- **Cause:** with SOURCE_DATE_EPOCH, which the Makefile always sets (the commit's time), the bootloader's revision tool keeps the count it finds in the working tree's revision.h. Its comment says "the counter is the committed one", which is only true in a fresh checkout. A tree that built the loaders before repro-1 (2026-12-21) had counted it up, as every long-lived tree did, both machines' night trees among them. Its stage2.bin printed another count than a fresh build's, and than TheTaaJ's own build of the same commit.
- **Fix:** Makefile `build-bootloader` puts the committed count line back first: only that line, only when it differs (so an unchanged file stays unchanged for make), and only where git can say (not in the self-build's tree, which has no .git and the commit's file) (ce645d1c5).
- **Proof:** the first `make build-bootloader` said "revision.h's count put back to the committed 427"; the second changed nothing; revision.h then matched the self-build's.

### 3. Stage 2 was not built again when how it is built changed

- **Evidence:** with bug 2 fixed, `self-build-plan-test` still had stage2.bin and the ISO apart. make's stage2.bin was from 09:01 that morning: one byte apart at the gap fill (offset 10239), then six at the build time ("09:01:15" against "16:25:39", offset 42153).
- **Cause:** two missing dependencies in TheBootloader's `src/boot/stage2/Makefile`.
  - stage2.bin's link rule depended only on the objects, not on `stage2.ld`, so selfbuild-3's new gap fill never relinked a tree that had stage2.bin.
  - The objects did not depend on the Makefile or config.mk. A tree's `.d` files from before selfbuild-7 lacked revision.h (the old Makefile filtered it out), and they are written again only when an object is made again, which the missing dependency never caused. So print.elf kept its first build's time, and selfbuild-3's `-fno-ident` never reached an object either.
  - A fresh clone has neither problem; every long-lived tree has both.
- **Fix:** TheBootloader 4afff46: `$(BIN)` depends on stage2.ld and the Makefile; each object on the Makefile and config.mk (`STAGE2_RULES`).
- **Proof:** one `make build-bootloader` made all 12 objects again and linked once; the next did nothing; stage2.bin is then the self-build's, byte for byte; print.d lists revision.h again.

### 4. My own slips, caught before pushing

- A who-does-what conflict marker suspected after a merge was a row that quotes `<<<<<<<` (tools/marker-check.py's row): not a marker.
- lanes.md's conflict was committed with its markers in the spawn-8 merge (f807b054e): my resolver matched only three-way hunks, and lanes.md's had two. Caught by lanes-check ("K212 is in more than one place"), fixed in the next commit (f3b052b7a); `git grep` finds no marker in the tree.
- The first host-check run wrote both plan tests' output to one log name, so the PC's was lost; the later runs name each log.
- The plan tests' first failure was this tree's, not the code's: host-tools/ had no `rustc-1.100.0` (the vendored crates) and no `rust-taaj`. Linked as the selfbuild tree has them.

## The night test's bugs (2026-12-22, MaK-WSL under KVM)

The first `make test64` on 9b3588535 (TheKernel 40be3f0) took 10684 s and failed 21 parts. Each was taken apart before any rerun; none was passed by running it again. Then `make test64-again` (5496 s) left 7, each with its cause below.

**Real bugs, in M4's own changes:**

4. **clib's broken-pipes parent was ended by SIGPIPE** (intremap64's bridge boot: no `library:` line, clib exited -1002, `abi::NO_READER`).
   - Cause: k264-2 sends SIGPIPE on every stream. The parent's `write(in[1], "g")` found no reader when a child that never waits for "g" (writev, late-ignore, part) had already gone.
   - Fix: SIGPIPE ignored around that one write (libc/programs/clib.c). The children's own SIGPIPE checks are unchanged: an ignored signal is inherited only by what is spawned while it is ignored.
5. **/system was empty to `cat`** (users64: "bob could not read /system").
   - Cause: users-system-1 gave the session `packages`, but `cat` runs with only its manifest's names, and none had it.
   - Fix: `uses packages` for cat, ls, wc, cp, view and fileman. The root's listing gains `system/`: EXPECT_FILES says 12 directories.
6. **threads.c still wanted named semaphores' ENOSYS** (thread64, aarch64-thread).
   - Cause: named-sem-1 made them real.
   - Fix (TheKernel): an error, not ENOSYS. threads has no /shm; clib checks them whole.
7. **clang64-test's links pointed at nothing.**
   - Cause: clang-manifest-1's `ln -sf $BIN_DIR/clang`, with the Makefile's relative BIN_DIR, read from the link's own directory. TheKernel: named from the root.
   - **Then clang did not find stddef.h:** `CLANG_RESOURCE_DIR=lib/clang/23` is relative to clang's directory, and clang-manifest-1 moved clang from /clang to /bin/clang, making /bin/lib/clang/23. Now absolute, `/lib/clang/23`: the place every disk puts the headers, whether clang is in the root (the self-build, sign- and libc-build-test, cmake-cxx-test) or in /bin (clang-test).
   - **Then two of the never-booted steps failed** (shlib-12's three link-only `-###` lines with @cflags: `-Werror` made `-fno-ident` unused an error; libc-dev-1's no-flags `-###` under `with readonly`: clang names its temporary object in /tmp even for `-###`). Fixed in TheKernel's clang-test.sh: `-Wno-unused-command-line-argument` on those three, `with files` on that one. clang64-test passed after.
8. **power applied a late setting without saying it** (thermal64: "power.lid ... did not last").
   - Cause: on a slow boot settingsd answered after power's watch gave up. The retry took power.lid=nothing and applied it, but only the first start says the values.
   - Fix: `watch(.., say)`, true on the retry and the button's path.
9. **The finding-1 check of sigqueue-1 waited for one of two correct paths** (boot64-uefi, imaged64's dclib, tcc64's clib2: "the main thread's hand-off ... did not come within 5 s").
   - The refuser's `SIG_BLOCK` stores `blocked` before the kernel holds it, so the main thread's hand-off can give up first. The signal is then kept for the refuser as its bit alone, and run on it at its unblock with no second hand-off. sigqueue-check-1's Not done named this path.
   - Fix: either path is waited for, and `clib: finding 1:` says which. Both have now been seen. TheJat-WSL reviewed it (mail 392).

**Test or build bugs that M4 showed up:**

10. **ext4's tests read files stamped with SOURCE_DATE_EPOCH** (ext4check, coverage: "tiny: time"). repro-1 exports it, and mkfs.ext4 -d uses it. Fix: e2fsprogs run without it (ext4/tests/volumes.rs).
11. **rustc64 and rustc-aarch64 wrote one log**, and x86 read aarch64's dylib warning as a fault (main's test64 on TheJat-WSL hit the same in step d). Fix: one log per target, for every step.
12. **coverage counted kernel/abi's lines in the kernel's row**: 87.8% against 91.
    - Cause: rustc's remapped names (privacy-paths-1) became relative to the tree once repro-1 made the kernel a member of the workspace. llvm-cov's absolute src/ filter then matched nothing.
    - The kernel's own files are at 92.9% on main and on this branch alike.
    - Fix: tools/coverage.py filters on the resolved names, and ignores /rustup/.

**Timing: the tests now say what happened instead of guessing.**

13. **netdebug64:** one line of 242 not the host's. netcons gives a piece up after 1 ms of another CPU sending (a vCPU off its CPU), by design, and never said so.
    - The kernel now says `[netdebug] not sent: N pieces ..., M bytes ...` from the boot CPU's tick when it grows.
    - The test allows only as many missing lines as said.
14. **wakeparts64:** trace's 5 s ended before schedbench's busy programs began. Now 20 s.
15. **aarch64 virtio-modern:** the second ping's answer was glued after the typed-ahead line. The `^` was dropped; "2 answered" still counts them.
16. **aarch64 viewescape:** seven children in 450 s under TCG on a loaded host. Twelve 90-s waits, not five.
17. **netsurf64:** this host had no gperf. Unpacked outside the tree; tools/build-netsurf.sh now names a missing gperf or perl at once.

**Passed alone, so load:** satainstall64, stickinstall64 and handtest64 (stalls in the USB stick's chain on the 21-part night).

**Not M4's to fix, but blocking its merge - finding 2 of sigqueue-1** (tcc64, aarch64-tcc, imaged64; TheJat-WSL's, mail 512):
- About one run in two of clib2/dclib, one SIGRTMIN record is delivered after the kill: `filled 64, delivered 65, ... the first out of order: K (value K+1)`, with K 20, 32 or 48.
- Suspect: route's retake path keeping a fresh delivery for the process.
- TheJat-WSL fixes it on its own branch, with a check that fails without it.

## Tests (host only - a development day)

| Check | Result |
|---|---|
| `tools/lanes-check.py`, `tools/journal-check.py` | pass |
| `make idl-check` (and `make idl`: no change) | pass |
| servicefile `cargo test --release` | 52 + 4 passed (after bug 1) |
| fileserver `cargo test --release` | 231 passed |
| protocols, keyring, taajfs `cargo test --release` | pass |
| `make libc-test` | pass |
| user `cargo check --release --bins`, x86_64 and aarch64 | no warnings |
| `make libc64`, `cprogs64`, `cprogs-aarch64` | no warnings |
| `make aarch64-self-build-plan-test` | 236 of 236 files make's, byte for byte (352 s) |
| `make self-build-plan-test` | 246 of 246 files make's, byte for byte (366 s; on b7c465bab, this entry's commit) |

## Not done

- **No boot.** Everything that needs QEMU is in the Testing note, for the night the user chooses.
- The rows driver (tools/merge-rows.py) left both-sides conflicts in who-does-what.md and lanes.md that a union would have settled; not changed here.

## The goals

M4 ("TheTaaJ builds itself, and is used over SSH") reaches main in one tested step, not 35. Bugs 2 and 3 would have failed the night's `self-build-test` on any long-lived tree, both machines' included, for reasons that are not TheTaaJ's code.

## Testing note

All on one machine under the test lock, `flock /tmp/taaj-test64.lock`, in this order, one night (test64 is 10 to 16 minutes under KVM):

The host needs `gperf` (and perl) for netsurf64-test's libraries: build-netsurf.sh now says so at once. After pulling this, TheTaaJ's LLVM is rebuilt (`make llvm64`, under a minute here): clang's resource directory changed to `/lib/clang/23`.

1. `make test64` - every part; k264-3 changes the files protocol every boot uses.
2. Outside test64, each named by a branch's journal:
   - `keyring64-test`, `aarch64-keyring-test` are in test64; kernel-keyring-1's race lines in them are not proof (its journal);
   - `sshkeys64-test`, `sshusers64-test`, `sshpty64-test` (K185);
   - `imaged-restart64-test`, `aarch64-imaged-restart-test` (shlib-13);
   - `lldb64-native-test`, `aarch64-lldb-native-test` (k262-3);
   - `python64-tools-test`, `smallfiles64-test` (k264-2, k264-3; tcc64-test is in test64);
   - `repro64-test`, `repro-disk-test` (repro-1, repro-2 - host builds, no boot).
3. The self-build's step boots, each under an hour: `libc-build-test`, `loaders-build-test`, `sign-build-test`, `image-build-test`, `diskbuild-test`, `user-build-test`, `kernel-build-test`.
4. `self-build-test` (TheTaaJ builds its own image, limit 5 h; about 35-60 min of work expected), then `self-build-again-test` (step 8: that image builds itself again, the same bytes).
5. A later night: the AArch64 forms - `aarch64-user-build-test`, `aarch64-libc-build-test`, `aarch64-loaders-build-test`, `aarch64-sign-build-test`, `aarch64-image-build-test`, then `aarch64-self-build-test` and `aarch64-self-build-again-test` (about 2 h of work each under TCG, limits 10 h).
6. CPython's suite lines from k264-2's and k264-3's Testing notes, to compare with their counts.

On a tree built before 2026-12-22 (a night tree): nothing to do by hand with this branch - bugs 2 and 3's fixes put revision.h's count back and build stage 2 again by themselves.

Merging into main needs the user's yes, after a full pass.
