# round2-fixes-1: five causes of stack-night-2's full test64 fixed - debug64 (D), pages64 (K), rustc64 (N), the coverage floors (O), ab64 (Q)

*Journal entry · TheJat-WSL, 2026-12-27. On `stack-night-2` (TheTaaJ ac9c354c8, TheKernel 6e6690ec), for round 3. MaK-WSL's mail 626 named the causes, with their evidence in docs/stack/stack-night-2.md ("The failures, by cause"): D, K, N and O were TheJat-WSL's; Q's ab64 (efi stopped by init's watchdog) was asked "yours or mine?" and is taken here. TheKernel: abi (job_terminal::APART), kernel64's ipc.rs, process.rs and sched.rs, scripts/pages.c. TheTaaJ: user/src/bin/debug.rs, user/src/lib.rs, fileserver/src/fat.rs, tools/build-rustc.sh, tools/build-rustc-dynamic.sh, ports/rustc/bootstrap.toml, ports/rustc/taaj-ld.in (new), the Makefile (rustc64's and rustc-aarch64's prerequisites), and tests in keyring, ring and devices.*

## What was there (step 0)

- The branches behind each cause - k45-tty-1 (D), j79-shared-1 (K), k261-macros-2 (N), tpm-forget-2, ecdsa-keyd-1, keyd-lock-1, k251-rings-1 and platform-dev-1 (O) - are all in stack-night-2 whole: `git log origin/stack-night-2..origin/<branch>` is empty for each. No branch named for any of these fixes exists (`git branch -r` for round2, efi, ab64, debug, pages, rustc): nothing to build on but the stack.
- The rows: K45 (job control), J79 (shared mappings), K261 (proc-macros) say these parts are done; the failures are from the combination of round 2, so no row changes here.

## D. debug64: the Ctrl+C that ended debug ended its debuggee

**Evidence** (stack-night-2.md, D): forever (pid 86), started by `debug forever for 500`, stopped, then "ended by signal 2 (SIGINT)" when the test's Ctrl+C ended debug; the test wants it detached by debug's end and run to its end (exit code 0).

**Cause.** k45-tty-1 sends the terminal's signal keys to the foreground job's kernel group (JOB_TERMINAL's SIGNAL), and SIGNAL reaches every process in the group and in every group inside it (k45-2). `taaj::start` starts each program in a group beside its starter, inside the starter's job: the debuggee was in debug's job. A Unix debugger starts its inferior in a process group of its own (gdb: `startup_inferior`'s setpgid), so the terminal's Ctrl+C at the debugger's prompt goes to the debugger alone. Here groups nest, and a program could not leave its job: no way to make a group outside it.

**Fix.**
- The kernel: JOB_TERMINAL's new op APART (4), on a group handle with KILL - only its maker holds one - marks the group a process group of its own (`sched::Group::set_apart`). A SIGNAL to a group around it does not reach the processes inside it (`Group::reached_by`, `process::signal_job`) - except SIGCONT: the kernel's own job-wide sends (SIGTTOU, an orphaned job's SIGHUP and SIGCONT) still reach apart groups, so the terminal word cannot be escaped, and the shell's `fg` must be able to continue what such a stop stopped. A signal to the apart group itself reaches all of it (libc's killpg of its own group).
- debug makes its debuggee's group itself (`sched_group_create(None)`, beside it, as start would), marks it apart, starts the program in it, and closes its own handle. On a kernel without APART it carries on as before.
- As POSIX: a program that makes its own process group (setpgid) is out of reach of its job's terminal signals too. The capability is the group's KILL right, which only the group's maker has.

**Proof.** debug64-test passed (see the Testing note): "the debugger: stop, registers, memory, a breakpoint caught and gone past; ... detached", and "the second forever, detached, ... exit code 0". Host test `sched::tests::a_group_made_apart_is_not_reached_by_the_jobs_signal`.

**The review's find, fixed.** The kernel stops a whole job with SIGTTOU (`signal_group`), apart groups included, but the first version let only SIGCONT through to apart groups. The shell's `kill_job` sends SIGKILL to the job's group for exactly a program stopped so (k45-2). So `debug prog &` under `stty tostop`, then `kill %1`, ended debug and left its debuggee stopped for ever: detached, and nobody left to continue or end it.
- The fix: `sched::Group::job_signal_reaches_apart`. SIGCONT and SIGKILL reach apart groups; every other signal, and signal 0's count, stop there, as POSIX's killpg stops at another process group.
- Host test `a_jobs_continue_and_kill_reach_its_apart_groups_and_nothing_else_does`.
- debug-test.sh gains the case: `stty tostop`, `debug yes &`, then `"yes": stopped by SIGTTOU`, `kill %1`, then `"yes" ended by signal 9 (SIGKILL)`.
- The job accounting, checked as asked: the shell counts a job done by its own processes' ends (`wait_any` on `job.processes`), never by signal 0. So an apart debuggee still stopped cannot make a job look finished early. If debug ends first, the job is reported done while the debuggee lives on, as a gdb inferior outlives a killed gdb. That can only happen in the running state: a debuggee stopped with the job is now ended by `kill %1`.
- Signal 0 is used by libc's `prune` (spawn.rs) only, for a process group it made with POSIX_SPAWN_SETPGROUP. There not counting an apart group inside is right: that group is a process group of its own.

## K. pages64 and aarch64-pages: "not in the file before msync"

**Evidence** (stack-night-2.md, K): `pages: failed: not in the file before msync (errno 22)`; the read had returned 'X', the mapping's byte, and errno 22 was the negative-offset check's, earlier.

**Cause.** j79-shared-1's file service writes a shared mapping's dirty pages back before it serves any request on the file (`shared_before`), as Linux shows a MAP_SHARED write to read() at once through the page cache. That is the behaviour meant (agreed with MaK-WSL); pages.c still expected the old byte. And `check()` printed whatever errno was left.

**Fix** (pages.c, test side): the check now expects the mapping's bytes before msync; msync's own promise is checked after munmap too - with no mapping left, the file opened again (`byte_at` opens it each time), X and Y are the file's. `check()` clears errno after every check, so a failure prints only what calls since the last check left.

**Proof.** In pages64-test the three msync checks pass. pages64 still fails, on another cause found here - see Bugs, 2.

## N. rustc64: "lld: error: cannot open library_note.o"

**Evidence** (stack-night-2.md, N): step d of build-rustc.sh failed linking the proc-macro zerovec-derive for x86_64-unknown-taaj.

**Cause.** k261-macros-2 gave the taaj targets dynamic linking, with library_note.o as a dynamic library's post-link object. x.py's stage 2 build of the compiler builds its proc-macros for the target too (bootstrap's dual proc-macros), so the static rustc's build now links dynamic libraries. rustc looks for post-link objects in its own -L directories; build-rustc.sh gave only linker -L (`-Clink-arg=-L`), and its taaj-lib held only the static program's libraries. So rustc passed the bare name `library_note.o`, which lld could not open. Reproduced with the narrowest real step: the patched tree's stage 1 rustc linking a proc-macro for x86_64-unknown-taaj with step d's flags and taaj-lib's files: the same error.

A second fault behind the first: step d's rustflags give every taaj link `-T cxx.ld`, the static program's layout (fixed address, PHDRS without PT_DYNAMIC). With library_note.o found, the proc-macro linked, but as a library at 0x400000 with no PT_DYNAMIC - one nothing could load.

**Fix.**
- Step c puts libc.so, libunwind.so, libc_nonshared.a and library_note.o beside libc.a, libc++.a and libunwind.a. rustc itself links `-static`, so lld takes the .a's as before; a library links `-Bdynamic` and takes the .so's.
- bootstrap.toml: `-Lnative=` taaj-lib for each taaj target, where rustc finds the post-link objects.
- The targets' linker is `taaj-ld/lld` (ports/rustc/taaj-ld.in, made with the tree): lld, with the linker script left out of a `-shared` link. It is named lld, so rustc gives it the same flavor and `-flavor gnu` as lld itself.
- build-rustc-dynamic.sh keeps lld itself as its linker (it has no linker script). Its configuration is byte for byte what it was (checked: the old and new bootstrap.toml through both versions of its Python give the same bootstrap-dynamic.toml).
- rustc64 and rustc-aarch64 now need the shared C and C++ builds (cxx-shared64, cxx-shared-aarch64), and build-rustc.sh says so if they are missing.

**Proof, by the narrowest real link steps** (a full rustc64 rebuild is hours and 15 GB, with five other lanes building on this machine). The patched tree's stage 1 rustc (k261-macros-2's dynamic build, read-only), the files and flags of step d:
- old taaj-lib, as stack-night-2: `lld: error: cannot open library_note.o`;
- new taaj-lib, `-Lnative`, through taaj-ld/lld: the proc-macro is `DYN`, with PT_DYNAMIC, NEEDED libunwind.so and libc.so, and TheTaaJ's note - as build-rustc-dynamic.sh's own check wants;
- a static program with `-T cxx.ld`: through taaj-ld/lld with the new taaj-lib, byte for byte the program lld makes directly with the old taaj-lib (`cmp`): rustc's own link is unchanged.

Any change to build-rustc.sh or bootstrap.toml makes the tree again (its stamp). So round 3's rustc64 and rustc-dynamic64 rebuild from the start, as round 2's did.

## O. Coverage floors: keyring 99.4%, devices 99.8%, ring 96.3%

**Evidence.** `python3 tools/coverage.py keyring ring devices` on the stack. The uncovered lines, from the same run's llvm-cov export, with test items left out as coverage.py counts them:
- keyring/src/lib.rs 1275, 1397, 1568, 1643, 2230, 2321;
- ring/src/lib.rs 257-259 and 352-354: both `asleep_word`s, k251-rings-1's (not keyd-lock-1's, as first thought);
- devices/src/acpi_pins.rs 137, 210, 307, 329 and power.rs 197-203.

**Fix.** Tests that check what the code must do there. No floor lowered.
- keyring:
  - `a_version_2_ring_is_checked_at_the_next_unlock_that_has_random_bytes`: no random bytes, so the check cannot be sealed. The ring opens and its file stays version 2 untouched; the next unlock makes it version 3.
  - `a_planted_copy_does_not_open_a_version_2_rings_kept_key`: their master key gives DAMAGED on the ring's kept key, so the copy is FORGED.
  - `a_users_ring_stages_no_copies`: WRONG_KIND, and the system ring's staged copies are left. The first version of this test missed a mutant: without the check, the user's call removed the system's staged next copy. Fixed in the test.
  - in `the_kernels_that_came_up...`: a locked ring's rebind_kernels is LOCKED, the record kept.
  - in `passwd_keeps...`: NO_SUCH with the list written is `Changed(None)`, and not written is `NothingChanged(NoRing)`.
  - in `an_image_key...`: a K of 31, 33 or 0 bytes is LENGTH, the output untouched.
- ring: `both_sides_name_the_one_sleep_word_a_futex_waits_on`.
- devices:
  - power's asker names;
  - a pin named on an I2C controller;
  - `a_touchpad_with_no_interrupt_pin_is_not_watched` (only a GpioIo, a GpioInt with no pin);
  - `each_polarity_is_told_and_a_controller_no_driver_drives_is_not`: the encoded polarity bytes 0, 1, 2; PSP and unknown Intel controllers told as kind 0, which decode refuses.

**Proof.** `coverage.py keyring ring devices`: keyring 100.0% of 1014 lines, ring 100.0% of 161, devices 100.0% of 5636, "every crate at or above its floor".

## Q (ab64). efi stopped by init's watchdog during `kernels try`'s copy

**Evidence** (stack-night-2.md, Q; TheJat-WSL's mail 533 flake): init's 4 s watchdog (efi.service's `watch efi.look.out files-access 400`) stopped efi during the 17.6 MB copy at load about 11.

**Cause.** `Files::write` of a big file sends WRITE_FROM requests of 1 MiB, 8 in flight (`write_through_memory`). The request loop's group commit (J71) gathers every request already waiting into one group while the store holds changes, and sends all the group's answers after the commit. The FAT store keeps the default `holds_changes` (true), though it holds nothing: its `hold` and `commit_held` are the defaults and every write is on the device when it returns. So each batch became a group of 8 MiB. init's ping (an ACCESS on efi.look) came in the middle, was served in the group, and was answered only after all 8 MiB were written; at load 11 that took over 4 s.

**Fix.** FatStore says `holds_changes` false - which is true for it. Each request is answered as soon as it is served. The port hands its ready keys out in order, and a channel served is bound again behind the others, so the ping waits for one 1 MiB request at most. No disk write changes: there was never a commit to share. /mnt's FAT sticks (through `Mounts`) get the same.

**Proof.** Host test `fat::tests::a_change_is_on_the_device_when_its_write_returns`: a 70 000-byte write, under a hold and with no commit, read back from a volume mounted again from the device, for FAT12, 16 and 32. ab64-test: see the Testing note.

## Bugs

1. **(D) debug's debuggee ended by the terminal's Ctrl+C.** Evidence, cause, fix and proof above.
2. **(found here, not fixed) pages64's two service-copy checks fail on stack-night-2 already.** Evidence: pages64 with stack-night-2's own pages.c, on this tree: `pages: 3 of 118 checks failed`:
   - "not in the file before msync" (K);
   - "the file service's copy: not counted against this program";
   - "another program mapping the same bytes is given the same copy".

   With the fixed pages.c only the last two remain: "the first mapping cost 256 KiB" for a 64-page private mapping of p.copy.

   Traced with temporary prints in the file service (not committed). The cwd is the root's TaajFS (`[fs] ready: TaajFS on the disk`), which shares maps. Every MAP of p.copy is answered **Busy (13)** by `Maps::room_for`:
   - fs's count is 47.3 MB, its block cache only 1.7 MB, and the ceiling 44.0 MB.
   - The map cache is empty, so the `clear()` retry frees nothing.
   - The ceiling is MAP_BUDGET (32 MiB) over fs's count when `Maps::new` ran, at mount: 10.5 MB. The limit (483 MB) is far away.

   The growth is fs's own memory, not copies. Tracing each request that grew it:
   - two MKDIRs at boot on the root channel (+15.1 MB, +6.3 MB);
   - WRITE_WHOLEs (+2.1 MB each);
   - after "with programs pages", the pages image's MAP (+2.8 MB) and pages' writes (+2.1 MB each).

   So about 30 MB of fs's non-cache memory, counted by `room_for`, is gone before any copy is asked for. The client is not at fault: the spawned child, a fresh process with no `maps_refused` memo, is refused the same way, and the refusal is Busy, not NotPermitted, so the memo is never set.

   Left for MaK-WSL, because the fix is a choice of what room_for counts:
   - which structure takes 15 MB at fs's first change, its commit's or the cache's index (not found);
   - and either that it be counted with `cache_bytes`, or that the budget be measured from fs's count after its first commit rather than at mount.

   pages64 passed on j79-shared-1's own tip, so something merged since makes fs's first changes cost more. fs-cache-2 and j115-commit-2 are the first to look at.
3. **(K) a test expecting the old, non-coherent behaviour, and a stale errno.** Fixed in pages.c (above).
4. **(N) the static rustc's build could not link the compiler's proc-macros for the target,** and would have made them unloadable once it could. Fixed above.
5. **(Q) the FAT store said it held changes it never held,** so a long copy made one group whose answers - init's ping among them - waited for all of it. Fixed above.
6. **(O) coverage under the floors.** Tests added above.

Found by mutants while testing: `a_users_ring_stages_no_copies` first passed with stage_tpm_copies' system check removed. The check's absence is real harm: the user's call removed the system ring's staged next copy before keep_tpm_in refused it. The test now stages the system's copies first, and catches that mutant.

## Not done

- **Bug 2** (pages64's service copy): found and described, not fixed.
- **No full rustc64 boot.** N is proven by the link steps above. The real step d runs in round 3's rustc64; aarch64's step d is the same change with aarch64's files, not linked here (the stage 1 rustc at hand has no aarch64 std).
- **debugserver** (K262) starts its programs as before, in its job: gdb on the host is the one that interrupts there, through the remote protocol, not the terminal.
- **libc's posix_spawn with SETPGROUP 0** could mark its new group apart too, for POSIX's own meaning (a new process group is not the terminal's foreground group's). Not changed: it would change what a job's Ctrl+C reaches for every program that uses it, and k45-tty-1's ctty checks expect today's behaviour.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu
cd kernel/abi && cargo test
cd keyring && cargo test
cd ring && cargo test
cd devices && cargo test
cd fileserver && cargo test
python3 tools/coverage.py keyring ring devices
make debug64-test
make pages64-test
make ab64-test        (three times, KVM)
make quickboot64-test
make boot64-test
```

Results:
- kernel64's host tests: 1318 passed after the review's fix, with the new `a_group_made_apart_is_not_reached_by_the_jobs_signal` and `a_jobs_continue_and_kill_reach_its_apart_groups_and_nothing_else_does`. kernel/abi passed.
- keyring 78 passed, ring 12, devices 335, fileserver 351.
- coverage: `keyring 100.0%`, `ring 100.0%`, `devices 100.0%`, "every crate at or above its floor".
- debug64-test passed three times: after D; on the tree before the review; and after the review's fix, with the new step ("... detached; a background debuggee stopped with its job, ended by kill %1").
- ab64-test passed three times in a row under KVM, on the final tree, at a host load of about 7 (five other lanes building).
- pages64-test: K's checks pass; it ends `pages: 2 of 119 checks failed` on Bugs 2, which was there before this branch (3 of 118 with stack-night-2's pages.c).
- quickboot64-test passed (the shell in 1.741 s).
- boot64-test passed (ptytest 22 checks, the disk check 10, all passed).
- N, by the link steps in N above (no full rustc64 build).

Mutants, each run alone with its crate's tests:
- D: 4 of reached_by and set_apart, and 2 of job_signal_reaches_apart (SIGKILL left out; SIGTERM let in), all caught by the kernel64 host tests.
- O and Q: 12, all caught, though the first round missed one (see Bugs):
  - keyring: stage_tpm_copies' system check removed (caught once the test was fixed); hibernate_image_key's length check removed; rebind's errors swallowed; FORGED turned into DAMAGED; passwd's NoRing outcome changed; the version 2 check written with no random bytes;
  - ring: asleep_word naming WAITING;
  - devices: power's asker names swapped; polarity High encoded as 2; PSP told as an AMD I2C kind; a pin named on an I2C controller told as having no controller;
  - fileserver: FAT's holds_changes back to true (caught by the new device test).

Reviewed: each commit's whole diff, read before committing.
- D: reached_by stops at the target before looking at its apart flag, so a signal to the apart group itself reaches it. It walks only parents, so it ends. SIGNAL's count matches what it sends. APART needs KILL (handed copies have none) and value 0. Kernel sends (`signal_group`) are unchanged.
- debug: the group handle is closed after start whether start succeeds or not. A failed APART leaves the old behaviour.
- K: errno cleared after every check, the pass and the fail alike.
- N: the wrapper leaves out only `-T`/`--script` and only with `-shared`. build-rustc-dynamic.sh's output is byte-identical. The need-check names every new file.
- Q: no FAT path used `hold` or `commit_held` for durability; Mounts asks each store.
- No host path or worktree name in any commit or this entry.
