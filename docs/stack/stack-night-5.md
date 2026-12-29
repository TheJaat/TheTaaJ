# stack-night-5: round 5 of the combined test branch

2026-12-28, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. Round 5 on top of
stack-night-4 (TheTaaJ fc4307bb2, TheKernel 6ac05e4d, TheBootloader
2e78afb; see stack-night-4.md for round 4's merges, its full test64 -
10 of 332 failed - and the fixes since: X1). Not pushed, nothing mailed.
C: had 74 GB free at the start.

How each merge was made, as in rounds 1-4: the branch's kernel commit
merged with `--no-ff` into the submodule's local `stack-night-5` branch
first, then `git merge --no-ff --no-commit origin/BRANCH` in TheTaaJ,
the kernel added at that merge. Generated files are never resolved by
hand: `make idl` writes them from the resolved idl/. rerere is not on,
so every resolution is written here. After each merge kernel64 (which
builds user64 first) was built with no warnings before the next.

The six branches are TheJat-WSL's DONE branches, each reviewed clean.
All but reclaim-recency-1 are on stack-night-4 (power-watch-1 and
desktop-basics-1 on 657ac4f15, the frozen stack before its last three
commits); reclaim-recency-1 is on stack-night-3 (767bf285d; TheKernel
on 6149e92d), so round 4's kernel (loader-safe-1's MEMORY_READ
deadline, round3-fixes-1's channel.rs and ipc.rs) was merged under it
by git - textually clean, and kernel64 built with no warnings.

The duplicate scan (`~/scratch-taaj/night5/dupscan.py TREE`, new this
round) checks: the kernel calls (abi::call, LAST an alias); job_terminal's
ops; abi::stream's byte tags; abi::power's requests and EVENT_* kinds;
every idl file's request numbers and abi.lock's (protocol, version,
number) each one name; the window protocol's events (gui/src/protocol.rs);
libc's window kinds, Rust (libc/src/window.rs) and header
(taaj/window.h, its enum counted) agreeing; init's named table (its
declared length, its names unique). Run after every merge; `make
idl-check` after every merge that touched idl/.

## Merges

### 1. changes-cover-1 (ca7f14ea9; TheKernel unchanged)

Host tests of fileserver's changes.rs (round 4's V2: fileserver under
its coverage floor). Clean merge (3b429a8a8).

### 2. lend-stall-1 (0427f9ea8; TheKernel unchanged)

threadcheck's server waits at its first receive before the first lent
call is timed (round 4's L3). Clean merge (7286c20fe).

### 3. keeper-leak-1 (6c83d4511; TheKernel unchanged)

servicefile's backlog, init's KEEP/FORGET backlog, hold's Owed, fs's
disk key and the registry (round 4's L5). Clean merge (d85f20b04).

### 4. power-watch-1 (defececbc; TheKernel 8d1ff673) -> TheKernel 460b1691

- Kernel: clean merge (abi::power::EVENT_CHARGING 8, suspend-test.sh,
  thermal-test.sh). EVENT_* kinds 1-8 unique.
- idl/power.idl: only Event's comment (kind 8); abi.lock unchanged.
  `make idl` wrote the same; idl-check passed.
- TheTaaJ: clean but for the kernel pointer (825e87a1f).

### 5. desktop-basics-1 (dae464c2c; TheKernel 07812922) -> TheKernel b2ff455b

- Kernel: clean merge. abi::stream's LAUNCH_DESKTOP ('!', inside a
  LAUNCH's name - not a stream tag) and LAUNCH_PATH_MAX; abi::power's
  CAN_SUSPEND 18 (power-watch-1 adds no request; the stack's highest was
  PLATFORM_DEVICES 17), unique.
- idl/abi.lock: `power 2 CanSuspend 18` and `SuspendAbility reply`, from
  desktop-basics-1 alone. `make idl` wrote the same; idl-check passed.
- user/src/bin/display.rs: merged by itself - the expected conflict did
  not come: power-watch-1's hunks (the panel's battery, the lock asked
  by power before a sleep) and desktop-basics-1's (the desk's menu, the
  power group, the wallpaper) are apart. Checked by hand that the two
  meet as meant: the menu's Sleep (`do_power`) asks the terminal's shell
  for `!suspend`, which the shell does as the typed `suspend` - init, then
  power - so power-watch-1's lock before every sleep covers it.
- docs/using-taaj.md: one conflict, at the Applications paragraph. Both
  kept: power-watch-1's new "Before the machine sleeps" paragraph, then
  desktop-basics-1's Applications line (fileman's Enter opens a file in
  its program) (68d3fe476).
- No new window events, requests or libc window kinds (29, highest
  request 30 - ChooseKinds - and 20 kinds, as before).

### 6. reclaim-recency-1 (54b0548e5; TheKernel 1b5b306c) -> TheKernel 3981547e

- Kernel: clean merge (channel.rs, ipc.rs and memory_object.rs merged by
  themselves with round 4's changes; the new memory/clock.rs).
- TheTaaJ: clean but for the kernel pointer (bda0c45cc): swapd, swapkeep's
  order.rs, user/src/lib.rs. `NAMES_AT_HEAPS` stays `false`
  (user/src/lib.rs).

The duplicate scan after the six: 115 kernel calls (116 the highest),
none repeated; job_terminal's ops 0-4; abi::stream's 8 tags; abi::power's
18 requests (CAN_SUSPEND 18 new) and 8 event kinds (EVENT_CHARGING 8
new), unique; no idl request number repeated; abi.lock 910 numbered
lines, none with two names; window events 1-29; libc's 20 window kinds,
header and Rust agreeing; init's named table 187, names unique. No
renumbering was needed.

## The i686 and ARMv7 kernels (K175)

`make kernel-i686` and `make kernel-armv7` (Makefile, K175's k175-5a
and k175-armv7-1 on) failed on stack-night-3 and -4, as TheJat-WSL
counted: 17 errors and 10. Neither is in test64, so no round saw it
(stack-night-2.md already listed most of them as "cross-branch gaps").
Each came from a branch merged after the 32-bit port began that changed
a shared file for the 64-bit CPUs only. Fixed on the stack, each fix
commented with its reason (TheKernel's commit "for K175 (32-bit
kernels)", TheTaaJ's the same):

| error | CPU | broken by | fix |
|---|---|---|---|
| x86_64/apic.rs `under_kvm`: `core::arch::x86_64::__cpuid` (1) | i686 | k252-wake-1 (27783939) | the file's own `cpuid_arch` alias |
| x86_64/platform.rs `address_limit`: `core::arch::x86_64` (1) | i686 | platform-dev-1 (8a9934e4) | core::arch::x86 on i686, by cfg |
| aarch64/watchdog.rs by path: `gic`, `pnmi`, `timer` (x2), `u64` in a 32-bit register (x4) (8 on i686, 5 on ARMv7) | both | k223-arm-1 (35ec7d68): made AArch64's watchdog real and moved the stubs to watchdog_none.rs; x86 and arm still pointed at aarch64's | arch/x86 and arch/arm take `../watchdog_none.rs` |
| x86_64/controller.rs by path: `smp::started_cpus`, `smp::message_cpu`, `iommu::retarget` (3) | i686 | k256-offline-1 (d22d6f57) | x86/smp.rs gets both (x86_64's, with no offline CPUs); iommu.rs's i686 stubs get `retarget` (never asked: `remapping` is false) |
| threads.rs `arch::can_power_off(cpu)` (1) | both | k256-offline-1 | x86's and arm's take `_cpu` |
| threads.rs `FpArea::new(bool)` (2) | both | k254-fpu-1 (5264c5be) | x86's and arm's FpArea get `new`, making nothing (the switch's frame keeps the registers) |
| boot_i686.rs `devices::offer(&to_init)` (1) | i686 | k221-rest-2 (276e3a3f): a second argument, the boot screen | `None`: the multiboot-1 kernel asks for no framebuffer |
| main.rs `start_init`: `netcons::kept_place` (1) | ARMv7 | k225-rest-1 (59a39d35): netcons is built for x86_64, AArch64 and RISC-V 64 only, `start_init` for more | `netcons_kept`: netcons's answer on AArch64 and RISC-V 64, false on the others |
| device.rs OPREGION: `Bus::Mmio` not covered (1) | ARMv7 | k217-kms-1 (2b540c1e): its arm's cfg named AArch64 and RISC-V 64, the variant is built for RV32 and ARMv7 too | the variant's own cfg |

Before the kernel, two more on the way to it:

- **ARMv7's cprogs: `ld.lld: undefined symbol: __aeabi_read_tp`** (ctls's
  link; stack-night-2.md saw it too). clang 18 (this host's 18.1.3,
  Ubuntu 24.04's) reads the thread pointer through that call for
  armv7a-none-eabihf; clang 21 and later read TPIDRURO with `mrc` by
  themselves - which the Makefile's comment counts on. Not a branch: the
  compiler's default. Fixed by saying it: `-mtp=cp15` in
  TAAJ_ARMV7_CFLAGS. build/c-armv7 deleted once so libc's C half was
  compiled again with it.
- **stepee (K262, debug-kernel-2) had no `_start` on i686 and ARMv7**:
  its `_start` is assembly per CPU (x86_64, AArch64, RISC-V 64), and the
  32-bit user builds take every program, so the link warned "cannot find
  entry symbol _start" and made a program with no entry. Given RISC-V's
  answer - exit(0) at once - for i686 (`int 0x80`, the zeroed argument
  block's address in ebx) and ARMv7 (`svc #0`, r7 0, r0 the block);
  checked by disassembly that each is the entry.

Not warnings of TheTaaJ's: kernel-i686's build says once that `core`
(Rust's own, built from rust-src for the soft-float
targets/i686-unknown-none.json) has a future-incompatibility lint -
stdarch's `#[target_feature(enable = "sse")]` on a target without SSE.
Rust's library, not this tree's code.

Not done: the other ports that took `../aarch64/watchdog.rs` the same way
(MIPS64, PowerPC64, s390x, SPARC64) still do, so they still fail as
stack-night-2.md said; not in this round's brief.

### The 32-bit boots

`make i686-test` and `make armv7-test` (the Makefile's, k175's; not in
test64), once each under the test lock, then once each after its fix:

- **i686-test, first: the 3G and 8G memory boots panicked**:
  `phys_to_virt(0xbfe6d040): high memory has no direct mapping` in
  `process::copy_message_from_user` (from `ipc::send_lending`). The
  other boots (checks, init, panic, disk, jit) passed. keyd-lock-1's
  second review (TheKernel 04c59766, 2026-12-26) made that copy go
  straight into the message's wiped bytes through `phys_to_virt`; k175-8
  had made every copy from a program go through `mm::with_page` (a
  temporary mapping for high memory, the direct map elsewhere). Fixed:
  `mm::with_page` there too (Bytes' `push` allocates nothing, so nothing
  is allocated with the mapping held). Proof: i686-test passed whole
  (18:18-18:20Z; 3G: 4 hmemcheck of 640 MiB, 8G: 7, all exited 0).
- **armv7-test, first: two failures.** (1) disk and disk-smp4: the test
  wanted `[blkcheck] 390 checks`; blkcheck does 393 since j115-commit-2
  (2b2e5cf28, WRITE_MANY_FUA), which raised aarch64-test.sh's and
  riscv64-test.sh's counts but not armv7-test.sh's or riscv32-test.sh's.
  Both set to 393 (riscv32-test is not booted here). (2) init:
  `[selftest] platform: FAILED: no line to stand in as held` -
  platform-dev-1's self-test of the platform handle's refusals runs in
  `start_init`, which ARMv7 shares, and needs a held, kept and free
  interrupt line; on the CPUs with no line model (the stubs: ARMv7, RV32,
  MIPS64, SPARC64) every line ask is refused, so it can only fail. Made
  it say `not run - no interrupt lines are granted on this CPU` there,
  as it says `not run` when the RAM list was cut. Proof: armv7-test
  passed whole (18:23-18:24Z: checks, checks-smp2, disk, disk-smp4,
  init, memory-3G).

## Checks after the merges and the K175 fixes

On TheTaaJ f0da02b17 (TheKernel 05acf00d, TheBootloader 2e78afb):

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  kernel-aarch64, kernel-riscv64, kernel-i686 (but Rust's own `core`
  note above), kernel-armv7.
- idl-check passes; lanes-check ("every open item is in one lane"),
  journal-check (254 unnumbered entries, each its own, each with its
  testing note) pass; ready-check **--full** passes, "ready (with
  unsafe-check)", under the test64 lock (18:53-19:04Z).
- kernel64-test, libc-test in it: **the first run failed** -
  ring's `a_producer_waiting_for_room_is_never_left_waiting` panicked at
  `room_bell.send(()).unwrap()` (SendError). A race in the test itself
  (net-rings-1's, 2026-12-09; not this round's): `Producer::wait_room`
  sets WAITING, sees TAIL moved, and clears it again - but
  `Consumer::room_needed` may have taken the 1 in between, so the
  consumer rings a doorbell the producer never waits for; when that is
  the last one, the producer has pushed its last record and ended,
  dropping the door, before the send. Fixed in the test (f0da02b17): the
  send to an ended producer ignored; a lost doorbell still fails it (the
  producer's 10 s recv_timeout). ring's tests passed three times after;
  then kernel64-test passed whole: 189 test results, 7219 tests, none
  failed; ld128's 17 functions within bounds. Its test builds' warnings
  are rounds 3 and 4's, from older branches' test code (unused `mut`,
  `pages` never read, sync.rs's futex functions, volume.rs `watched`,
  `truncate` never used), none from round 5's branches.
- Duplicate scan (dupscan.py): as after the merges - nothing repeated.
- `not-in-stack.sh`: empty - every DONE branch is in.

## The freeze

Each branch's tip, and its kernel and bootloader, checked as ancestors of
the stack's TheTaaJ, TheKernel and TheBootloader:

| Branch | TheTaaJ | TheKernel | TheBootloader | In |
|---|---|---|---|---|
| stack-night-4 | fc4307bb2 | 6ac05e4d | 2e78afb | yes |
| changes-cover-1 | ca7f14ea9 | 6ac05e4d | 2e78afb | yes |
| lend-stall-1 | 0427f9ea8 | 6ac05e4d | 2e78afb | yes |
| keeper-leak-1 | 6c83d4511 | 6ac05e4d | 2e78afb | yes |
| power-watch-1 | defececbc | 8d1ff673 | 2e78afb | yes |
| desktop-basics-1 | dae464c2c | 07812922 | 2e78afb | yes |
| reclaim-recency-1 | 54b0548e5 | 1b5b306c | c53ed6e | yes |

Plus the stack's own: the K175 fixes (b7cb87289 / TheKernel 05acf00d)
and ring's test (f0da02b17).

## Smoke boots (2996e22a5 / 05acf00d / 2e78afb)

Under the lock, one at a time, nothing else running, all passed:
boot64-test (759 s), aarch64-test (191 s), gui64-test (218 s),
**aarch64-heapswap-test** (418 s - reclaim-recency-1's: `heapswap
pressure 160` in 20058 ticks, 41183 pages out to /var/swap and back;
it had failed in rounds 2, 3 and 4), suspend64-test (143 s) and
thermal64-test (443 s) (power-watch-1's), intremap64-test (1442 s,
keeper-leak-1's; keeper at 430 handles), aarch64-thread-test (39 s,
lend-stall-1's).

## Full test64 (229006c1b / 05acf00d / 2e78afb)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, from
2026-12-28T20:08:54Z to 22:44:39Z (2 h 36 min), log in
`~/scratch-taaj/night5-test64.log`. 332 parts timed: **325 passed, 7
failed**; skipped as always: aarch64-clang, -llvm, -rustc (not built),
sc64, wordgrinder64, docread64. Round 4 had 10 of 332 failed. C: went
from 74 GB free to 43 GB (the run's build/ and logs); / peaked at 268 GB
used, /tmp at 1%.

| Part | Failed how | Cause | Owner | Fix | Proof |
|---|---|---|---|---|---|
| hibernate64-uefi-test | boot 2b (and in later tries boot 1 or 4): `writing /var/hibernate failed at page N`, right after `memory short` | **A kernel bug the merge exposed**: `user_pages` tried a write again when the page it had brought in for the call was taken back before its look under the locks (j79-shared-1), but failed a read at once with BadAddress. reclaim-recency-1's recency choice takes first a page whose accessed bit is clear - and on the PC a page brought in for a system call has it clear (no CPU touched it). hibernate's MEMORY_WRITE from its 65 KiB buffer on its paged heap failed BadAddress (found by a diagnostic build: call 96, args `[.., 0, 0x23ca78c94000, 0x10180]`; not from `user_pages_once`'s locked walk but from its `Paged` answer). Without reclaim-recency-1's kernel (TheKernel b2ff455b) 2 boots of 2 passed; with it, 0 of 3 (and 1 of 3 with the accessed bit alone set at map). | reclaim-recency-1 (with j79-shared-1's retry, which covered writes only) | TheKernel e627614f: reads tried again as writes are (FILE_PAGE_TRIES); a page `paged_fault` maps starts with its accessed bit set (`mark_accessed`). TheTaaJ bce47952b: hibernate says the file service's answer when a write fails | 3 of 3 with a diagnostic (reads tried again once or twice, never more), then 1 of 1 clean; hibernate64-test passed; kernel64-test 7220 passed |
| kernel64-test | `waitnote::tests::a_reader_never_sees_a_note_whose_objects_are_gone`: "the reader never read: the test proved nothing" | test race under load: the writer's 200,000 rounds ended before the reader thread ran | cmake-hang-1 | TheKernel 47995645: rounds go on (at most a minute more) until the reader has read | kernel64-test twice: 189 results, 7220 passed, 0 failed |
| portrace64-test | "portrace did not finish"; wait notes: main (316) in FUTEX_WAIT (the join), the receiver (318) in a receive on an empty channel, the sender gone | the sender's last message (which wakes a receiver asleep on the empty channel) was dropped with QueueFull | deadlock-1 | TheTaaJ ea1f01d4e: tried again while the channel is full | portrace64-test passed (141 s; 40000 ports closed, 57525 sent and received) |
| watch64-test | x86_64: 257 channels after the first quiet watch, 256 after the second | test-side: the script compared the machine's total; only net (21 -> 20 handles, still answering its router) and e1000 (13 -> 12) changed; fs's 32 and 10 the same | watch-sweep-1 | TheKernel a513a7f6: where the totals differ, the file service's handles decide (checked on the failed log: 32 10 and 32 10) | watch64-test passed (both architectures, 256 and 236 the same) |
| coverage | servicefile 99.2% of lines, floor 100 | keeper-leak-1's new backlog.rs: `settle`'s Failed request, `Owed::default`, `Owed::iter` untested (7 lines) | keeper-leak-1 | TheTaaJ c52050116: one test for the three | `tools/coverage.py servicefile`: 100.0%; fileserver 90.4% (floor 88) |
| aarch64-heapswap-test | steps not all run within 300 s; init up to 148 ticks late, memory short again and again | load (Q1 of rounds 2-4) | - | none | passed quietly in the smoke boots (418 s) |
| aarch64-swap-test | "swap memory was not read back as written across the file service's restart"; fs's ready came after `== end ==` | load (L2 of round 4) | - | none | one quiet-host rerun, as a load test: passed (838 s) |

The two load failures: one quiet run each, said to be a test of the load
hypothesis, both passed; nothing changed for them.

### After the fixes (bce47952b / e627614f / 2e78afb)

kernel64 built with no warnings. Under the lock, one at a time:
kernel64-test (440 s; 189 results, 7220 passed, 0 failed),
hibernate64-uefi-test (203 s), hibernate64-test (189 s),
heapswap64-test (112 s) and aarch64-heapswap-test (397 s) - the last
three for the kernel's change to reclaim's path - all passed. Earlier,
with the other fixes: portrace64-test (141 s), watch64-test.

Not run again: the whole test64. The kernel fix touches every system
call that copies from a paged page (it only adds tries where a read
failed before), so the next full test64 is the proof that matters.

At the end `not-in-stack.sh` lists four branches marked DONE since this
round began (mails 624-627: write-batch-1 7f1481cc3, net-fast-1
a2650bc44, fs-pages-1 6168fb916, spawn-fast-1 55b91641f) - for the next
round, not merged here. The duplicate scan is still clean. C: 43 GB free
at the end.

## Confirmation run (b028d5fce / e627614f / 2e78afb)

The whole test64 again on the fixed stack, no branch added (write-batch-1,
net-fast-1, fs-pages-1 and spawn-fast-1 wait for the next round):
`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, 2026-12-29
00:29:58Z to 03:12:55Z (2 h 43 min), log `~/scratch-taaj/night5b-test64.log`.
**334 parts: 331 passed, 3 failed** (the first run: 7 of 332). C: 43 GB
free at the start, 42-49 GB during, 44 GB at the end; / at most 270 GB
used; /tmp 1%.

Every part the kernel fix (e627614f) touches passed: hibernate64-test
(423 s), hibernate64-uefi-test (399 s), swap64-test, heapswap64-test,
memmanager64-test, pages64-test, imaged64-test, aarch64-heapswap-test
(598 s, a fourth pass of the round), aarch64-swaplimit-test,
swaplimit64-test; and portrace64-test, aarch64-portrace-test,
watch64-test (256 channels before and after), kernel64-test (with
libc-test: 203 results, 7324 tests, 0 failed). Coverage: every crate at
or above its floor but taajfs (below); servicefile 100%, fileserver 90.4%.

| Part | Failed how | Cause | Owner | Fix | Proof |
|---|---|---|---|---|---|
| coverage | taajfs's tests failed: `volume::tests::readers_through_views_beside_a_writer`, `assertion failed: reads > 0` (the Checksum(8) panic printed beside it is `fua_with_writes_not_yet_flushed_is_caught`'s caught one - that test passes) | test race under load, as waitnote's: coverage's 10 writer rounds ended before any of the 4 readers ran. taajfs is unchanged this round | j78-cache-1 | TheTaaJ 53c2c3091: the writer goes on (at most a minute more) until a reader has read | `tools/coverage.py taajfs`: 95.0%, floor 95, tests pass; `cargo test` of it, plain and with TAAJ_COVERAGE, pass |
| aarch64-edit-test | "calc, opened in high contrast, was not told (K127)"; the shell ran `splay contrast on` | test-side: `see:` finds text anywhere in the log, so the second editor's `see:[edit],quit` was met by the first's, and the next command's first two keys went to the closing editor | edit-4 (the second editor run) | TheKernel 542fb823: `~` (the shell's ran line) after each editor's quit | aarch64-edit-test passed (`display contrast on` ran whole, `[app] high contrast on`), edit64-test passed (same script) |
| aarch64-swap-test | "swap memory was not read back as written across the file service's restart (swapd-keep-1)": the second, background swapcheck never said its line before `== end ==` | **open**. The same in all three loaded runs (round 4's L2, round 5's first, this), and a pass on a quiet host (838 s). In both of round 5's failed logs init starts the second swapcheck only after `service kill fs` was typed: the step's `next~~:sent,to,their,pagers` (90 s) ran out with the program not yet started (memory short after the first swapcheck, init "looks 60-170 ticks late"), so fs was killed before any page went to swap - not the order the test means - and its result did not come within the remaining waits. Whether the second swapcheck was only slow or stuck after an fs restart that came before its first swap write is not known: the serial log has no times | swapd-keep-1 (its test) | none here: needs a loaded run with times (or the step waiting for `[init] started swapcheck` and for swap writes before the kill) - not guessed at | - |

So the round's remaining failure is aarch64-swap-test under load; every
other failure of both runs is fixed and proved, or was load and passed
quietly.

## aarch64-swap-test: the cause (after the confirmation run)

Failed in every loaded full test64 since round 4 (round 4's L2, both
runs of round 5), passed on a quiet host. Hunted with times added: the
serial log's size sampled each second (`~/scratch-taaj/night5/swaprep/`,
`times.py` maps each line to seconds since boot), on TheTaaJ 6b5a43ea2.

**1. The test (fixed, TheKernel: swap-test.sh).** The first `swapcheck
160` had 8 x 90 s (720 s) of waits. On this quiet host it took from
236 s to 1089 s (23630 to 74062 ticks) in four boots of the same kernel
and disk - and up to 2074 s under load. Past its waits the next keys
(`swapcheck 160 &`, `service kill fs`) were typed into the shell still
running it; read when it ended, fs was killed before the second
swapcheck had started; and the second's end, waited for as text after
the last key (`next~~`), was met by the first's late line - `echo ==
end ==` came in the same second and the boot ended with the second
still running (exp1: all of it at 1119.4 s). Now: 24 waits (36 min,
only spent on a failure); the second's start (`[init] started
swapcheck`) and its first pages sent to their pagers are waited for
before fs is killed; then its end. (`see~~` was tried for the end and
is wrong: on the PC qemu-boot.sh takes `see~~` text anywhere in the log
- swap64-test ended at once.) Proof, with the final script:
aarch64-swap-test on a quiet host passed (884 s: the first swapcheck
ended at 428 s, fs was killed at 508 s once the second's pages went to
swap, the second ended at 883 s), swap64-test passed (140 s).

Not e627614f: the first swapcheck took 33739 ticks on it, 38289 with
its read retry taken out, 23630 on 05acf00d - within the host's spread.

**2. Open: a restarted file service starved of memory (swapd-keep-1,
swap-restart-1's margin, m5-swap-1's HELD_UP_TICKS).** With the test
fixed, fs is killed as the step means - while the second swapcheck
swaps - and under host load (8 busy loops: L2; 20: L1) the machine runs
out of memory:

- L2: fs killed at 2755 s, ready again at once (mounted, its 8 open
  files taken back), but swapd's 18 unwritten pages were not taken;
  swapd kept 4096 pages (16 MiB) and stopped reading its pager channel;
  then nothing for 800 s (init "looks 50-470 ticks late", CPU 0 without
  a tick for up to 740 ms) until `[memd] no memory left: 78 "swapcheck"
  ended, which had 104 MiB, for 80 "fs" waiting` (3556 s); swapd's
  pages were written 40 s later.
- L1 (heavier): `... "swapcheck" ended, which had 95 MiB, for 65
  "swapd" waiting`, 3 s after fs's restart.
- exp2 (05acf00d, quiet, fs killed before the second swapped):
  `... for 79 "fs" waiting`.

So the file service that comes back, or swapd, waits for memory the
swapping program took: the case process.rs's comment on HELD_UP_TICKS
describes (a pager behind for as long as what it writes through is
slow; 60 s, then reclaim is called stalled and the toucher takes the
frames down to the reserve). On a slow host fs's first writes after its
restart take longer than that. The test reports it truly now (`a
swapcheck was ended for want of memory ...`). Not changed here: the
margin (swap level 3 x reserve + 256, the user's choice for hole B,
2026-12-24) and the held-up time are design choices - for the user and
TheJat-WSL (swapd-keep-1). Ways: a longer held-up time while the pager's
file service is restarting, frames kept for the file service and swapd
past the stall, or memd not ending a program while its pager waits.

The three loaded proof runs asked for were not possible: two loaded
runs (L1, L2) both ended in this; the quiet run and swap64-test pass.

## The merge into main (2026-12-29, the user's yes)

- **TheBootloader's** main was fast-forwarded to 2e78afb.
- **TheKernel's** main was fast-forwarded to 96ce7222 by `tools/merge-item.py --batch` (no `NNN` lines in TheKernel).
- **TheTaaJ's numbering step never finished on the first two tries.** `Owners.of` asked `git merge-base --is-ancestor` twice per entry for every commit. With 1134 commits and 254 entries that is about 576,000 git runs, which is hours (earlier batches were far smaller). Nothing was written or pushed by those tries.
- **The fix:** `Owners` now reads the branch's history once (`git rev-list --parents`) and answers from a bit set of each commit's ancestors. It falls back to git for anything outside the branch.
  - **Checked:** against git on 300 random pairs of the batch's commits, with no mismatch. `tools/merge-item-test.sh SCRATCH` gave every check yes.
- **A mistake while checking, recorded so it isn't repeated:** `tools/merge-item-test.sh` was first run without its SCRATCH argument. Under `set -u` it stopped setting up its scratch tree but went on in the real one:
  - a test commit and an `mt-test` branch in TheTaaJ and the kernel module;
  - `user.email t@example.invalid` in the shared `.git/config` and the kernel module's config;
  - `submodule.kernel.url` set to `/mt/kernel.git`.

  All were undone at once: the configs were restored, the branches deleted, and the bare copies removed. No push left the machine, as ls-remote confirmed. Always give it a SCRATCH directory.
