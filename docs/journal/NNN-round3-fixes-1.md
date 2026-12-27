# round3-fixes-1: four of stack-night-3's failures - AArch64's clib alarm (S), the coverage floors (V), netdebug64's cut log (E3) - and rustc's libunwind.a looked at (N)

*Journal entry · TheJat-WSL, 2026-12-27. On `stack-night-3` (TheTaaJ 6dfaf9910, TheKernel bff5e53d), for round 4. MaK-WSL's full test64 of stack-night-3 passed 318 of 333 parts; docs/stack/stack-night-3.md gives each failure's evidence. S, V and E3 are fixed here; N is a reading of MaK's fix, with no change. TheKernel: kernel64's ipc.rs and channel.rs (S), arch/x86_64/gdb.rs and arch/aarch64/gdb.rs (E3). TheTaaJ: libc/programs/clib.c (S); tests in taajfs, devices and ring (V).*

## S. aarch64-keys, aarch64-imaged and aarch64-tcc's second clib: killed by clib's own alarm

**Evidence** (stack-night-3.md, S): clib ended by SIGALRM; `ps` after it showed two children left, one with 0.06 s of CPU and one with 37.3 s. The lead given: the "eintr-stdin" child spins in libc's `waits::receive` instead of returning EINTR, while the parent waits in `interrupted_calls`. Not proven: there was no dump of the child.

**Reproduced.** An AArch64 boot that runs the full clib from a small disk (`with programs clib`), with QEMU pinned to 4 host CPUs and 4 busy loops on the same CPUs, as a loaded test64 host is:
- with `-smp 4`, 2 of 2 rounds were killed by the alarm, then about half of the rounds in further runs;
- with 1 CPU, clib's eintr checks alone passed every time (15 of 15 contended), as eintr-test does.

All three failing tests run SMP machines: keys `-smp 4`, imaged and tcc `-smp 2`.

**The lead is not the cause.** A clib with prints in the eintr-stdin child and parent (not committed) showed, in every round, killed ones too:
- the child: `handler 1`, then `read -1 errno 4 caught 1`;
- the parent: `1 kills ok, ended 1`.

The standard input's EINTR works at the first SIGUSR1, and that check passes. QEMU's registers, taken while the log was still (`info registers` on each CPU), found the clib process running in `pipes::Reader::read` and `big_records`, not in `interrupted_calls`.

**Where the alarm comes from.** Counters in a debug clib's `big_records` and its two record writers (each with a thread that prints only after 10 s without progress) gave:
- `W1 still: phase 12, written 1048661, writes 3` - one writer in its one write() of a 1 MB record;
- `W0 still: phase 1` - the other waiting for the record lock (the named semaphore), as it should.

The parent kept reading all the while: its counter never stopped for 10 s. These are MaK's two children: the writer waiting for the lock (0.06 s) and the writer whose record was being read (37.3 s). They were taken for interrupted_calls' children, which had ended.

The record being read was the second, which `big_records` reads in steps of 1 byte (`steps[] = {0, 1, 4095, ...}`): a million read() calls, each a CHANNEL_RECEIVE that takes 1 byte of a 16 KiB stream message (pipe-capacity-1). Timed with `clock_gettime` in the debug clib, AArch64 under TCG, 2 CPUs, the host loaded:

| kernel | record 1 (1-byte steps) | each of the other five |
|---|---|---|
| stack-night-3 | 115.3 s, 116.8 s | 18-79 ms |
| with the kernel fix below | 86.0 s, 86.2 s | 13-88 ms |

`big_records`' alarm is 120 s for all six records: on stack-night-3 a round passed by 3 s or was killed.

**Two causes.**
1. *The kernel woke every writer on every receive.* `channel_receive` called `writable_now` after each message taken, and after each part of one: a part taken leaves the rest of the message in the inbox, and the stream has room for a writer again only once a message's worth (DATA_MAX bytes) is gone (`Channel::can_send`). So the writer, waiting for WRITABLE in `write_stream`, was woken by each byte read. It never got back to its program: its wait (`wait_any_until_ns`) looked at `Waitable::ready` again in the kernel, found no room, and slept again. That is a million wake-ups and trips through the scheduler on another CPU, each look taking the channel's lock the reader needs. That is the 37.3 s of CPU in MaK's `ps`, and on a 2-CPU machine it took CPU time from the reader.
2. *The test asks for a million reads.* Even with no writer woken, 1 MB read a byte at a time is 86 s of the 120 under TCG. A busier host or a third boot would take it over.

**Fix.**
- TheKernel's ipc.rs: after taking a message or a part, the receive wakes the peer's writers only if the channel now has room for a send, as `Waitable::Writable` itself asks (`!matches!(can_send, Err(QueueFull))`), computed under the same channel lock. Readiness to send changes only when a message or part is taken, or when this end closes (`ChannelEnd::drop` still wakes everyone). So a wake-up is skipped only where every writer would have found no room and waited again. The direct delivery path (K62) is unchanged.
- channel.rs: host test `a_full_stream_read_a_byte_at_a_time_has_room_only_once_a_messages_worth_is_read`. A full stream stays QueueFull for each of the first DATA_MAX - left bytes taken one at a time, and is writable after.
- clib.c: a step under 64 bytes reads only the first `RECORD_STEPPED` bytes (4 × 16384 + 77) of the record, and the rest in one read. The 1-byte reads still cross from one stream message into the next several times, which is what pipe-capacity-1 and pipe-pickle-1 are about; every byte of the record is still checked. The alarm stays 120 s.

**Proof.**
- The repro with the fixed kernel and stack-night-3's clib: 5 of 5 rounds passed, `-smp 4`, loaded.
- With both changes, the timed debug clib: see the Testing note.
- The three failing tests themselves: see the Testing note.

**signal-safe-1 and this code.** signal-safe-1 (TheTaaJ ca5c85c17, TheKernel d524d052) changes libc's interrupt.rs (`write_stream`, the message room), pipes.rs, descriptors.rs, sockets.rs and threads.rs, but not `waits::receive`, `Unless::wait`, read_input's loop, clib.c or the kernel's receive path. It does not touch S's cause, and S's fix touches none of its files (see Scratch merges).

## V. Coverage floors: taajfs 94.9%, devices 99.9%, ring 98.4%

**How the job measures.** `make coverage` runs tools/coverage.py: each crate's tests under `-C instrument-coverage`, `llvm-cov export` as lcov, then lines over the crate's sources, with test items and `#[cfg(test)] mod` files left out. Each crate must reach its whole percent in tools/coverage-floor (`int(percent) >= floor`). Reproduced on the stack:
- taajfs 94.87% of 12016 lines;
- devices 99.95%;
- ring 98.42%.

**The lines.**
- ring: `Record::is_empty` (lib.rs 160-162), k228-rest-1's.
- devices: acpi_thermal.rs:425 (a variable fan's line when _FST gave no level), k243-sensors-1's; power_time.rs:68 (a reply with the words but less than the idle part's header) and :191 (no device left out, so no "not counted" line), small-power-1's.
- taajfs: `git blame` against taajfs-fallback-1's five commits gives 17 lines: check.rs 1135, 1158, 1165, 1225-1230, 1269, 1526, 1532 and volume.rs 1678, 1679, 1715, 2738, 5420.

**Tests added** (no floor lowered):
- ring: in `a_record_looked_at_in_place_is_the_one_written`, `is_empty` is true only for a record of no bytes, and past a record's end.
- devices:
  - a variable fan with an RPM and no level: `fan \_SB_.FAN6 on (900 RPM)`;
  - a devices' reply with every device kept: no "not counted" line;
  - every short idle part, 0 to IDLE_HEADER - 1 words after the reply's words: None. The first version tried only IDLE_HEADER - 1 words and missed a mutant that compared with 1; fixed in the test.
- taajfs:
  - `a_record_that_is_not_one_does_not_hold` (`check::record_read`): a record pointer past the volume, a block of junk with a matching check, a CommitRecord listing either superblock or a block past the end (each with its true check, so only the place refuses it), and a sound record are told apart.
  - `a_live_root_that_never_reads_is_not_rolled_back`: a device that fails reads of the newer slot's root. The mount fails. The check names the newer slot as live, with no fallback and a Root problem, and the repair refuses and writes nothing. Its message says the device did not give the live root; the first version said "the other slot's is not sound either", which is untrue when the other slot was never tried (the review's L2), so that case has its own message now. This is check.rs's deliberate choice since fallback-1: an unread root is not a reason to roll back. The first version of the test expected a fallback and failed; the code is right.
  - `a_walk_reaches_what_the_map_marks`: every block the walk reaches is marked in the map, and the counts add up, as tools/tfstool-rs's dump uses them.
  - `a_check_writes_nothing`: the check through a device that refuses every write and fails reads of blocks 1000 and 2000. Nothing is written, and the unread blocks are named.

**After:** taajfs 95.0% (95.02, 12016 lines), ring 100.0%, devices 100.0%; "coverage: every crate at or above its floor".

**What stays uncovered in taajfs, and why** (line numbers on stack-night-3). check.rs 1526 and 1532 are the error paths of the repair's fallen_back branch: `open_for_repair` or `finish_repair` failing, which needs a device that fails part way through a repair; not tested here. check.rs 1553-1591 is the repair's Kind::Root fallback, effectively unreachable since fallback-1, because `check` gives no fallback for an unread root. volume.rs 1679 is unreachable because `damage()` lets only Checksum, Magic and Corrupt through. Left as they are: removing code is not this branch's job.

## E3. netdebug64: the serial log stopped mid-line

**Evidence** (stack-night-3.md, E3): netdebug-test waits for the gdb stub's "waiting" line before it starts gdb; the line stopped part way, and gdb never ran.

**Checked first:** neither stack-night-3's kernel (bff5e53d) nor any branch on TheKernel's origin had the drain.

**Cause** (as MaK found): console-fast-1 sends the kernel's lines by COM1's transmit interrupt (`BY_INTERRUPT`); `gdb::wait_at_boot` prints and then takes an `int3`, and the stub's loop polls only gdb's wire with interrupts off. Nothing writes the rest of the queue out.

**Fix** (TheKernel): `crate::console::drain()` before the `int3` in arch/x86_64/gdb.rs's `wait_at_boot`, and before `stop()` in arch/aarch64/gdb.rs's. `wait_at_boot` is called only at boot (main.rs), before the log service, so drain's hand-back of replayed lines does not apply.

**Proof:** netdebug64-test passed: "...gdb over the same card: registers, the stack, memory, a breakpoint, detached, the boot finished...". aarch64-netdebug-test passed too, its seventh boot through AAVMF included.

## N. rustc's libunwind.a: MaK's obj-pic fix beside round 2's

Read only, with host checks; no rustc rebuild.

- **No conflict.** MaK's 79163f7ec (tools/build-rustc.sh: libunwind.a from obj-pic/unwind) sits on round 2's e3378cfd3, and touches different lines.
- **MaK is right about the proc-macros, and round 2's comment was wrong.** Round 2 said a library "links -Bdynamic and takes the .so's". But std, built crt-static for the taaj targets, links unwind with `kind=static`, so a proc-macro dylib takes libunwind.a whatever -B says. A non-PIC libunwind.a (R_X86_64_32/32S relocations in obj/unwind) cannot go into a shared object; obj-pic's can.
- **But the fix is not complete, and may break the static rustc.**
  - obj/unwind is built with `_LIBUNWIND_IS_BAREMETAL`. It finds the unwind tables through `__eh_frame_hdr_start` / `__eh_frame_start`, symbols that user/cxx.ld defines (nm: undefined in obj's libunwind.a).
  - obj-pic/unwind is built for shared objects. It finds them with `dl_iterate_phdr` and `dladdr`, through PT_GNU_EH_FRAME (AddressSpace.hpp, `findUnwindSectionsByPhdr`).
  - A static program linked with cxx.ld has no PT_GNU_EH_FRAME. cxx.ld's PHDRS lists none: readelf of a static C++ program shows LOAD, LOAD, LOAD, TLS, GNU_STACK only.
  - The static rustc links the same taaj-lib/ARCH/libunwind.a. With obj-pic's, it would find no tables, and every unwind would fail: a panic, or rustc's own FatalError and `resume_unwind`, ends in an abort, not an error message.
  - rustc64-test compiles only good programs, so it may still pass.
- **AArch64:** the same script path, with cxx-shared-aarch64's obj-pic: the same.
- **check-libs:** `libs_hash` still hashes obj/unwind, not the obj-pic archive now installed.
- **The other archives:** libc_nonshared.a goes only into DynamicPicExe links; library_note.o is position-independent; libm.a, librt.a and libpthread.a are empty; a dylib links libc dynamically (the libc crate's `#[link(name = "c")]`). libunwind.a is the only non-PIC archive a shared object takes.
- **Suggested fix, not made here** (MaK's change, MaK's to choose): keep taaj-lib/ARCH/libunwind.a from obj (baremetal) for the static rustc. Put obj-pic's copy in a directory of its own (taaj-lib/ARCH/pic/), which taaj-ld.in puts first with -L for a `-shared` link only. Or give proc-macros libunwind.so. Then hash obj-pic in libs_hash too.

## Scratch merges (round 4)

`git merge --no-commit --no-ff`, then `git merge --abort`, on this branch:
- TheKernel, signal-safe-1's d524d052 and loader-safe-1's fc797470: each "Automatic merge went well".
- TheTaaJ, origin/signal-safe-1 (ca5c85c17) and origin/loader-safe-1 (a31c442dc): the only conflict in each is the kernel pointer, as for any two branches that both move it (resolved by merging the kernel branches, above). No file of TheTaaJ conflicts.

## Bugs

1. **(S, kernel) A channel's receive woke every waiting writer even when it made no room.** A stream read in small parts woke its writer for each part; the writer's wait found no room and slept again, a wake-up and a trip through the scheduler for each part. Fixed in ipc.rs (above).
2. **(S, test) clib's big_records read a 1 MB record a byte at a time, a million system calls within a 120 s alarm.** That is too many for an emulated SMP machine on a loaded host. Bounded in clib.c (above).
3. **(S, analysis) stack-night-3's S named the wrong check.** The two children in `ps` were big_records' writers, not interrupted_calls' eintr children. The eintr-stdin read returns EINTR at the first signal.
4. **(E3) The gdb stub stopped the CPU with the console's queue unsent.** Fixed in both gdb.rs files (above).
5. **(V) Coverage under the floors.** Tests added above.
6. **(taajfs, found by the review) The repair's refusal for a live root the device did not give said the other slot was "not sound either"** - it was never tried. Its own message now (check.rs), asserted by the test.
7. **(N, not fixed here) rustc's taaj-lib/ARCH/libunwind.a from obj-pic** loses the static rustc its unwinding (above).

## Not done

- **N's fix:** described, left to MaK (79163f7ec is MaK's).
- **The full test64:** only the parts named in the Testing note were run. aarch64-tcc's first clib, and every other part, ran in stack-night-3's run.
- **pipes.rs's 16 KiB stack buffer:** `Reader::read` zeroes a MESSAGE_MAX array for each read, even a 1-byte one. That was a visible part of each 1-byte read in the registers taken. It is left alone: signal-safe-1 changes pipes.rs in round 4.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu
cd taajfs && cargo test
cd devices && cargo test
cd ring && cargo test
python3 tools/coverage.py taajfs ring devices
make netdebug64-test
make aarch64-netdebug-test
make aarch64-keys-test
make aarch64-imaged-test
make aarch64-tcc-test
make quickboot64-test
make boot64-test
```

Results:
- kernel64's host tests: 1360 passed, 3 ignored, with the new channel test.
- taajfs, devices and ring: passed.
- Coverage: taajfs 95.0%, ring 100.0%, devices 100.0%, every crate at or above its floor.
- netdebug64-test and aarch64-netdebug-test: passed.
- S's repro, AArch64, the host loaded (4 busy loops on QEMU's 4 host CPUs):
  - stack-night-3's kernel and clib: killed by the alarm in about half of the rounds;
  - the fixed kernel, stack-night-3's clib: 5 of 5 rounds passed;
  - the fixed kernel and the bounded clib, the record timed: 5.1 s and 4.9 s with 2 CPUs, 6.1 s and 4.7 s with 4, every round passed (881 checks).
- aarch64-keys-test, aarch64-imaged-test and aarch64-tcc-test: passed, with no host load added. keys' clib: 928 checks, all passed. imaged's two clibs: 925 checks, all passed, both. tcc's two clibs (clib2, built by tcc on TheTaaJ from the changed clib.c): 870 checks, all passed, both.
- quickboot64-test: passed.
- boot64-test, with smp64-test before it: both passed.

Mutants, by hand, each seen to fail a test and then restored:
- ring: `is_empty` as `length != 0`;
- devices: the idle header's length as 1; `over >= 0` for `over > 0`; a level-less fan line with ", level unknown";
- taajfs: `record_read` taking a block that does not parse as a record; leaving out the SUPER_A check; leaving out the past-the-end check; a write let through to the device; `Map::is_marked` as `!= Some(false)`;
- kernel: `Channel::can_send` asking room for 1 byte, not a message.

The ipc.rs change itself is shown by the before and after timings above, and by the repro.
