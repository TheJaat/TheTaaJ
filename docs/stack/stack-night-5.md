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
