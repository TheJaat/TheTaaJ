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

**Finding 2 of sigqueue-1, fixed by TheJat-WSL's sigqueue-2** (tcc64, aarch64-tcc, imaged64; mails 512, 394):
- About one run in two of clib2/dclib, one SIGRTMIN record is delivered after the kill: `filled 64, delivered 65, ... the first out of order: K (value K+1)`, with K 20, 32 or 48.
- Our first suspect (a retake keeping a fresh delivery) was wrong: TheJat-WSL's trace showed no retake at all, and records 1-4 taken *inside* record 0's entry.
- The cause is the kernel's: it blocks nothing as it delivers, and an interrupt before libc's entry tells it the mask delivered the next signal on top. Now a thread in a signal's entry gets no other signal on an interrupt's way back until its next system call (sigqueue-2's journal has the rest, and a second, libc-side order bug).
- Merged here (TheKernel abf7bc2). My review: kill, stop, the debugger and the budget's throttle are all checked before the new gate, so an entry cannot make a program unkillable.
- **Proof:** tcc64, aarch64-tcc and imaged64 three times each, all passed with no clib failure (before: one run in two failed). Both mutants fail on TheJat-WSL's machine.

**Outside test64 (the same night): the tests that had never been booted.**

18. **sshkeys64, sshusers64: init's sshd never found the registry.** sshd-4 and sshd-k7 looked up `login.remote`, `keyring.host` and `net.ssh` through `taaj::services()`, which wants a startup handle flagged SERVICES. init gives a service its `grant names send` as plain handle 0 (logind and volumed read it so). So the machine's sshd took itself for a user's and ended "sshd: no files for this program" five times; init gave up on it.
    - Fix (`sshd.rs`): the registry is the flagged handle, or else handle 0; the three lookups use it.
    - Also `tools/sshkeys-test.sh`: `2>/dev/null` before the `<` of a file not yet there (it printed "cannot open").
19. **imaged-restart (both): `dchello` right after `pkg add` used the old libc.so.** pkg says "in use" once the list is written; the packages service takes the new tree on its next look (a watch event, then 0.2 s for the rest). The test ran dchello in that gap.
    - Fix (the test): after `pkg add` the script does `read go`, typed only once `[packages] in use at /system: libc NEXT` is seen.
    - AArch64's "no line": a typed key's echo was first on the `[packages] in use` line. The greps are no longer anchored, and the first key waits for that line.
    - Left (K-item, not tonight): `pkg add` could wait until packages serves the new version, so its "in use" is true when said.
20. **lldb64-native (both): `lldb-tblgen` was never built on this machine.** Not M4: the build step said "no LLVM 23.1.5 source". Built once into the shared LLVM prefix with `tools/build-host-lldb-tblgen.sh`.
21. **repro64: the copies had no LLVM 23.** image-strip-1 strips the kernels with `$(HOST_LLVM)/bin/llvm-objcopy`; `host-tools/` is not tracked, so repro-test's copies had none (Error 127). `repro-test.sh` now passes make's `HOST_LLVM` to both builds and fails at once without it.
22. **libc-build: libc.a 424 bytes longer on TheTaaJ.** 53 crypto C objects carry the compiler's name in `.comment`; TheTaaJ's clang says "TheTaaJ clang version", 8 bytes more (53 × 8 = 424). `tools/crypto-c.sh` built them without selfbuild-2's `-fno-ident`; now with it.
23. **loaders-build: two UEFI objects kept their build's time.** monocypher's two `.obj` were built before repro-1's `-mno-incremental-linker-compatible`, and nothing made them again: offset 4 (the COFF time) was 2026-12-22 09:07:55. TheBootloader: every UEFI object now depends on its Makefile and config.mk, as stage 2's do since 4afff46.
24. **user-build: the screen went off during a 660 s build, and ate a key.** K244's screen-off (10 minutes) is by design: the first key only wakes the screen. The shell got `cho == end ==`. sshusers64 lost a key the same way.
    - Fix (`qemu-boot.sh`): before each key, if the log's last screen line says "off", a lone Shift wakes it, and the key waits for "the screen is on again". From the display's own state, not a time.

**The second run of those ten** (the fixes above in): imaged-restart64, libc-build and lldb64-native passed; the others got further and showed the next fault.

25. **loaders-build: every UEFI object 8 bytes apart, once they were made again.** The same compiler's name as item 22, in the bootloader's COFF objects. TheBootloader's uefi Makefile: `-fno-ident` in REPRO_CFLAGS.
26. **repro64: crypto-c's records differ between the two places.** `build/crypto-c/*/crypto-c.sh` and `.log` list the commands run, with the tree's place in them, as a `.d` file does. The objects they made were the same. repro-test leaves the two records out, as it does `.d` files.
27. **sshkeys64: `echo $USER` empty in an SSH log-in's shell.** logind gives the shell HOME, USER and LOGNAME; the shell kept only TERM of its environment (winch-1). It now keeps those three too. The console's shell is given none, so it is unchanged (`cd` alone still goes to the root).
28. **sshusers64: `cat /system/share/probe` over SSH: no such file.** A program `sh -c` starts gets its names from sh's, and sh's manifest had no `uses packages`, so cat had no /system. The keyboard's shell had it, so users64 passed. `sh.manifest` now uses packages.
28a. **The real cause of 28: logind had no `packages` to give.** The third run still failed. The registry's own line showed the session's names: `ssh-1001-1: files=... init imaged net dev settings` - no packages. users-system-1 put "packages" in logind's REMOTE_NAMES, but a session gets only what logind itself has, and logind.service did not use it; the registry left it out without a word. `logind.service` now uses packages. (sh's `uses packages` stays: it is needed for what `sh -c` starts.)
29. **aarch64-imaged-restart and aarch64-lldb-native: a log line not at the start of its line.** The third `[imaged] ready` came after typed keys, and a background program's line (`debugserver: ...`, `memuser: holding ...`) after the prompt `taaj:/> `.
    - imaged-restart-test: the `[imaged]`/`[packages]` greps are not anchored, and `has` drops a leading prompt before its anchored checks.
    - tools/lldb-native-test.sh: the log's text has a leading prompt dropped before every check.
    - kernel's lldb-test.sh (lldb64, which passed): the same lines unanchored, before the same failure hits it.
30. **aarch64-lldb-native: interrupted at line 0.** Both interrupts stopped debugloop at the same instruction in `spinning`, which the compiler tied to no line (`debugloop.c:0`, lldb said so); the test wanted the loop's line. It now takes the loop's line or 0; frame #1 still has to be main at its call.

31. **self-build: "cannot make var/tmp/taaj-self-build/tree on the disk".** Its first boot ever. tfstool's mkdir makes one level, and a fresh test disk has no `var/tmp`. self-build-test.sh now makes PLACE's parents first.

32. **self-build: "rustc-remap: rustc: the arguments are too long (os error 7)".** TheTaaJ's own build reached the `user` crate. rustc-remap (selfbuild-7) adds a `--remap-path-prefix` per mapping to cargo's arguments, and the lot did not fit TheTaaJ's start message. rustc-remap now writes them to a file, one a line, and runs `rustc @FILE` - rustc's own way; it reads them in their place, so what it makes is the same (self-build-plan-test compares). The next run: cargo had given rustc-remap a `@/tmp/cargo-argfile...` of its own (cargo writes one when a command line is too long), and rustc reads no `@FILE` named inside another ("couldn't find file `@/tmp/cargo-argfile...`"). rustc-remap now reads cargo's in.

33. **The full test64 (2026-12-23): boot64-uefi-test's ptytest, "the client was not told to bracket pastes"** (1 of 22 checks). The client's last bytes show the shell did switch pastes on: `taaj:/> \x1b[?2004h`, the prompt and then the switch, in two writes. ptytest's first wait (`until`) stopped as soon as the greeting and the prompt had come, and checked for the switch at once; once, it was still on its way. A race in the test, new in M4 (pty-2, winch-1). **Fix:** ptytest waits for the switch too, with the same patience, before it checks (`user/src/bin/ptytest.rs`); host check: `cargo check --release` of ptytest, no warnings. **Still to prove (not yet run when this was written):** boot64-test, boot64-uefi-test and aarch64-keys-test, which run ptytest, with the fix.

34. **The full test64 (2026-12-23): boot64-test, "running programs left processes, threads or channels behind".** The first `ps` showed 168 channels, the last 164: four *fewer* at the end, the same 29 processes and 37 threads. The old fs held 5 handles more than the restarted one, blk 4 more, logd 1 more; nobody held more at the end. So the first `ps` caught the file service with several disk writes in flight: since J78 it keeps up to four (`IN_FLIGHT`), each a channel whose ends sit in fs and, once taken, in the driver - so several give no one fixed difference, and the check's exception for a write on its way allowed exactly one. In the earlier full run both tables showed 164. **Fix (TheKernel `kernel64/scripts/check-boot.sh`):** a leak is something left behind, more at the end; fewer channels at the end, the same processes and threads, and the only differences fewer handles in logd, fs and a disk driver, is let through and said ("writes in flight at the first ps, done by the last"). More at the end keeps the strict one-write rule. **Proof so far (host):** the rule run on this boot's own log lets it through ("4 channel(s) fewer at the end, in blk fs logd"); the same log edited to a leak (170 channels at the end), to net holding fewer, and to fs holding more, is still refused. **Still to prove (not yet run when this was written):** boot64-test with the fix. *A slip, found when the test tree moved to it:* the TheTaaJ commit with this fix (985d36ccd) and the next (68687991f) named the kernel as 621258450**dd4**65..., a hash typed by hand that no commit has; the fix is 621258450**d34**65... (TheKernel `m4-all-1`). The next commit names it right. Those two commits cannot be checked out with their kernel; nothing else is wrong in them.

**All ten of the outside tests pass now** (sshkeys64, sshusers64, imaged-restart64, aarch64-imaged-restart, lldb64-native, aarch64-lldb-native, repro64, libc-build, loaders-build, user-build).

35. **The full test64 (2026-12-23): aarch64-settingsescape-test, "2 escapes".** Both were `a watch on settings.change was not kept while the child ran: None None`: the parent's own WATCH, asked while a child flooded settingsd with probes, had no answer in ANSWER_TICKS (2 s). Nothing got past: the guarded `ssh.admins` was refused, the marker never changed, and the next set and its watch notice worked. The same test passed in the earlier full run; this time emulated AArch64 shared the host with the whole suite and with builds (mine, at the time not yet niced). The test counted "slow" as "escaped", where every other unanswered request of the parent is counted odd. **Fix (`user/src/bin/settingsescape.rs`):** the parent's own requests while a child runs (its GET, WATCH, SET and the watch's notice) wait PATIENT_TICKS, 10 s, not a probe's 2 s; a watch with no answer even then is odd, said ("settingsd did not answer the parent's watch ... in 10 s"), and still fails the test; a watch *refused* stays an escape - a child must never be able to make settingsd deny others. Host check: `cargo check --release` of settingsescape for x86-64 and AArch64, no warnings. **Proved (2026-12-23, alone under the lock):** aarch64-settingsescape-test (26 s) and settingsescape64-test (23 s) pass.

**The failed parts, rerun alone (2026-12-23 05:55-07:33Z, at 7bda734d5, under the lock):** boot64, boot64-uefi, aarch64-keys, aarch64-settingsescape, settingsescape64, stickinstall64, netdebug64, power64, suspend64, hibernate64-uefi and aarch64-tfscrypt pass; usb64-test failed again, the same way - bug 36. Those eleven failed in the full test only from the load of the whole suite beside builds (each with its own reason above); no fix was made for them.

36. **usb64-test: "at poweroff the services stopped in the order: shell usbhid kbd shell usbhid kbd fs usbstorage usb"** (the full test64 and its rerun alone: twice of two).
    - Evidence: in `build/usb-64.stick.text` the lines from the shell's SIGTERM to "[init] stopped display" come twice, with the same process numbers. Right after the second copy comes "[log] the log service (process 65) ended: the console is the serial line again, from ring place 73738". So this was one power off, written twice on COM1.
    - Cause: logd's console thread (K280) sends the ring's text to vconsole batch after batch in one turn, and says CARRIED (how far it got) only at the turn's end. logd did not catch SIGTERM. init's TERM at the power off could end it between a send and its CARRIED, and the kernel's `holder_ended` then wrote again everything after the last place said: lines vconsole had already written. The power off's stops come within a millisecond of one another, so a whole run of them fell in that gap. It's an old race, not M4's own, but M4's suspend-lines-1 made vconsole finish each batch it took on a TERM, so every batch sent reached COM1.
    - Fix (`user/src/bin/logd.rs`): logd catches SIGTERM (`taaj::stop::catch`). Its console thread, having seen the TERM before a turn, runs that turn (sends what is left, says CARRIED), sets CONSOLE_SETTLED, and sends nothing more. The main thread, at each of its waits, ends logd once that is set, or after a second at most. What comes after logd's last CARRIED (init's "stopped logd" and the rest) is still the kernel's to write, once, as before.
    - Host check: `cargo check --release` of logd for x86-64 and AArch64, no warnings.
    - Proof (2026-12-23, alone under the lock, the fix in the test tree): usb64-test 3 of 3, each log with "[init] stopped shell" once (twice before, 2 of 2); power64-test, suspend64-test, hibernate64-uefi-test and aarch64-keys-test pass. boot64-test is the last of the proof, its result in the merge's commit.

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
