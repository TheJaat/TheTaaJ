# Merge plan: the `sched` lane's `sched-N` branches

*MaK-WSL/sched (Track A), 2026-12-11. One file per lane in `docs/merge-plans/`, so the other tracks can follow the same shape: what each branch needs from other lanes first, the order, the conflicts found by trial merges and how to resolve each, then each branch's night boot tests.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10) and the branches as they were on origin on 2026-12-11. If any of them moves, the trial is to be run again (see "How it was tried").

## What other lanes' branches come first

| sched branch | Needs first | Whose | Why |
|---|---|---|---|
| `sched-11`, `-12`, `-13` (and `-8`, `-9`, `-10` with them) | `ipc-fast-1` (e63379a19), which contains `lanes-1` (e04af67dd) | TheJat-WSL | `sched-11` is built on `ipc-fast-1`, whose `ipcparts64-test` measures it. Merging `sched-13` brings both in if their owners have not merged them yet |
| `sched-12` | nothing, but meets `portwait-1` (05faa93af) | TheJat-WSL | `kernel64/src/waits.rs` and its `lib.rs` line are byte for byte `portwait-1`'s, so the two merge cleanly in either order |
| `sched-j90` | `lanes-1` | TheJat-WSL | it is one row on top of `lanes-1` |
| `sched-14` | `idle-loop-1` (af550a789, ours), on `idle-states-1` (025d83b58) and Track C's power stack (`cst-1`, `power-1..5`, `suspend-1..3`, `battery-1..2`, `devpower-1..2`, `lid-*`, `ec-1`, `gpe-1`, `thermal-1`, `acpi-aml-1`, `power-events-1`, `power-setting-2`) | Track C (devices); `idle-loop-1` ours | it changes the idle loop `idle-loop-1` made. Merging it brings 112 commits |
| `sched-24`, `-25`, `-26` | `k79-a64-its-1` (97247f859), on `k79-a64-spread-1` (9618305e9) | Track C | they call its GIC hooks (`gic::cpu_leaving` and `cpu_back`) |
| `sched-26` | (optional) `idle-states-1` | Track C | until it is merged, no handle holds `rights::POWER`, so no program can take a CPU offline. The gate is written as `idle-states-1` has it: no conflict (tried) |
| `sched-23` | (after it) `j57-5` (d03902af2) | Track B | the exec half of robust lists is two lines in `j57-5`'s exec paths, asked of Track B |
| `sched-20` (and `sched-18` under it) | none, but meets `j57-5`/`-6` (Track B) and `debug-init-stopped` (Track D) in `abi::init::Run` | Tracks B, D | see "The init request's bits" below: `GROUP` is no longer a `kind` bit, so nothing clashes with `STOPPED` (0x08) |
| `sched-8`, `sched-22` | none; reviews only | TheJat-WSL (libc) | `libc/src/sched.rs` is the libc lane's file; their yes is in their journals |

## The order

Each line is one merge in the night runner's order. A branch whose base is in the list (the "on" column) merges after it.

| # | Branch | On | Item | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|---|
| 1 | `sched-15` | main | K254: xsavec64 at a switch | none |
| 2 | `sched-16` | `sched-15` | K254: kernel threads' vector registers not saved | none |
| 3 | `sched-17` | main | K100: groups of processes in the scheduler | TheTaaJ: `who-does-what.md` rows (as every branch below: keep both) |
| 4 | `sched-18` | `sched-17` | K100: SCHED_GROUP_CREATE (87), startup's GROUP | rows only |
| 5 | `sched-20` | `sched-18` | K100: init's and the shell's groups; the run request's group in a two-byte `flags` (2026-12-11) | rows only |
| 6 | `sched-19` | main | K277: overflow checks in the release kernel | rows only |
| 7 | `sched-21` | main | K278: Spectre v1 gadgets masked | rows only |
| 8 | `sched-22` | main | K258: SCHED_AFFINITY (88) with a buffer | kernel: `abi/src/lib.rs`, `syscall.rs` (the call lists: keep both) |
| 9 | `sched-7` | main (old base) | K211: futexes in shared memory | none (kernel pointer only) |
| 10 | `sched-23` | `sched-7` | K211: robust lists, ROBUST_LIST_SET (89) | TheTaaJ: `user/src/lib.rs` (see A) |
| 11 | `sched-13` | `sched-12`, `-11`, `-10`, `-9`, `-8`, `ipc-fast-1`, `lanes-1` | K?-cpu2-idle; with it `sched-8` to `-12`: K252/K253 measured, K254 traced, K256's first step, topology and NUMA | kernel: `threads.rs` (see B), `lib.rs` (modules: keep both) |
| 12 | `sched-j90` | `lanes-1` | J90 in sched's table | none |
| 13 | `sched-14` | `idle-loop-1` (Track C's stack) | K252: the x2APIC when asked for | kernel: `arch/x86_64/context.rs` (see C), `devices.rs` (see D), `abi/src/lib.rs` (call lists: keep both) |
| 14 | `sched-24` | `k79-a64-its-1` | K256: CPUs offline and back | kernel: `sched.rs`, `smp.rs`, `threads.rs` (see E) |
| 15 | `sched-25` | `sched-24` | K256: switched off by PSCI and started again | with `sched-24`'s (E, F) |
| 16 | `sched-26` | `sched-25` | K256: CPU_STATE (90) and `cpus` | with `sched-24`'s (E) |

**Why `sched-13` and not `sched-8` to `sched-12` one by one.** `sched-8`, `-9` and `-10` merged after `sched-j90` conflict in `schedbench-test.sh`. `sched-11` after `sched-10` conflicts there too. `sched-12` merged `sched-10` and `sched-11` and resolved it, so taking the stack's top avoids both. If the runner must merge one item at a time, the order that works is `8, 9, 10, 12, 13`, with `sched-11` coming in with `sched-12`, and then `sched-j90`.

**Why `sched-14` late.** It brings Track C's whole power stack. Merge it in Track C's plan, right after `idle-loop-1`, if theirs comes first. Its conflicts with lines 1 to 8 are the same either way.

## The conflicts, and how to resolve them

Everything not named here merged by itself.

- **`docs/who-does-what.md` (every branch):** rows added before `### Now: TheJat-WSL`. Keep both (`tools/merge-rows.py`).
- **`abi/src/lib.rs`, `syscall.rs`, `kernel64/src/lib.rs` (lines 8, 11, 13):** lists of calls, dispatch arms and modules, each side adding its own. Keep both. Numbers checked in the merged `abi`: no call number is used twice (70, 71, 87 to 90 the lane's; 72, 75 to 78 and 80 Track C's).
- **A. `user/src/lib.rs`, `sched-23` after `sched-22`:** both add a function at the same place. Keep both, but `sched_affinity_get`'s closing `}` is shared by the two sides and must be written again between them: a plain keep-both leaves an unclosed function (the trial's `cargo check` caught it).
- **B. `threads.rs`, `sched-13` after `sched-16`:** at the switch, `sched-16`'s `skip` (`SKIP_SAVE`/`SKIP_LOAD`) and `sched-13`'s `tracing::point(CHOSEN, ...)`. Keep both: the trace point first, then `skip`.
- **C. `arch/x86_64/context.rs`, `sched-14` after `sched-15`:** `sched-15` made `XSAVE` an `AtomicU8` (0 fxsave64, 1 xsave64, 2 xsavec64). Track C's stack, inside `sched-14`, made the old `AtomicBool` `pub(super)` for `hibernate.rs`, whose assembly reads it as `cmp byte ptr [rip + {xsave}], 0`. Keep `sched-15`'s `AtomicU8` and make it `pub(super)`. The byte test still means "an XSAVE form": hibernate's own xsave64 is right for both 1 and 2.
- **D. `devices.rs`, `sched-14` after `sched-21`:** `bar()`. Keep Track C's `wake_if_asleep(address);` line, then `sched-21`'s line with `kernel64::nospec::get(bars, n as usize)`.
- **E. `sched-24` to `-26` after `sched-22` and `sched-13`:**
  - `sched.rs`, `Cpu`'s fields and their initialisers: keep both (`core` and `node`; `offline`).
  - `sched.rs`, after `TRIES`: `IdleCpu` and `OwnLine` (`sched-13`, `idle-loop-1`) beside `enum Offline`. Keep both; the `}` between them is shared.
  - `sched.rs`, `set_affinity`: take `sched-22`'s shape (`set_affinity` calls `set_affinity_set`), and give `set_affinity_set` `sched-24`'s rule: `settings.affinity = self.keep_runnable(affinity)`. `add_on` keeps `sched-24`'s `settings.affinity = self.keep_runnable(settings.affinity)`: it came through the merge by itself (checked in the trial).
  - `smp.rs` tests: keep both; the `}` between them is shared.
  - `threads.rs`, beside `set_affinity`: `sched-22`'s `set_affinity_set` and `affinity_set`, and `sched-24`'s `online_cpus`, `cpu_offline` and the rest. Keep both; the `}` between them is shared.
- **F. `threads.rs`, the idle loop (`sched-25` after `sched-13` and `idle-loop-1`):** `sched-13` turned the loop into `policy().idle_round(arch::cpu(), &mut IdleHere::default())`. Keep that, and put `sched-25`'s check before it in the loop:

  ```rust
  if HOTPLUG.off_wanted(arch::cpu()) { power_off_here(); continue; }
  policy().idle_round(arch::cpu(), &mut IdleHere::default());
  ```

  Then keep `IdleHere`, its statics and `idle_states_on`, and after them `HOTPLUG`, `to_ask` and `power_off_here`.
- **Optional, after `sched-26` and `idle-states-1`:** both are merged in the trial, and `ipc.rs` then has `require_system_power` (Track C) and `require_system_with_power` (`sched-26`), the same check. Fold one into the other.

## The init request's bits (`sched-20`, 2026-12-11)

`sched-18` made the run request's group `abi::init::GROUP`, the `kind` bit 0x08. Track D's `debug-init-stopped` took the same bit for `STOPPED`, and took it first. Found by Track B's plan (`terminal-shell.md`, "The init request's flag bits").

**Fixed on `sched-20`** (TheTaaJ 384215b61, TheKernel d26d1a6), as Track B proposed:
- `Run.flags` is a `u16`, sent little-endian, so the header is `kind` and then two bytes of flags.
- A group is `startup::GROUP` (1 << 10) in `flags`. `init::GROUP` is gone, and `kind` keeps `EXEC` 0x04 and `STOPPED` 0x08 for their owners.
- `init` lets the bit through. `taaj::start`, the shell and libc write a `u16`.
- The `init` protocol is version 2 (`idl/init.idl`).

When merging with `j57-5`/`-6` and `debug-init-stopped`:
- `abi`, `init`: keep `EXEC` and `STOPPED` both. The new comment above them, which says where the group went, comes first.
- `Run::what()`: `self.kind & !(REPLY | ENVIRONMENT | DESCRIPTORS | LOG | EXEC | STOPPED)`. `decode`'s `matches!` takes the same bits off. `GROUP` is in neither, now.
- Keep `is_exec()`, `stopped()` and `has_group()` as three functions. `has_group()` reads `flags`.
- **The host test `a_group_and_every_request_bit_decode_together`:**
  - put `EXEC` and `STOPPED` in its list: `const BITS: [u8; 6] = [REPLY, ENVIRONMENT, DESCRIPTORS, LOG, EXEC, STOPPED];`;
  - add `assert_eq!(back.is_exec(), bits & EXEC != 0);` and `assert_eq!(back.stopped(), bits & STOPPED != 0);`;
  - make its `kind` check `assert_eq!(message[0] & (EXEC | STOPPED), bits & (EXEC | STOPPED), ...)`.
  
  Tried: TheKernel at d26d1a6, with `j57-5`'s kernel (548aeb4) and `debug-init-stopped`'s (f558c18) merged and `decode` as above. `abi`'s tests: 67 passed. That is every set of the six bits, with and without a group, for both kinds, 768 requests.
- `init.rs`, the handle count: `+ usize::from(run.is_exec())`, `+ usize::from(run.has_group())` (and `stopped` adds no handle). The check of `flags` keeps `abi::startup::GROUP`.
- Any branch that writes a `Run` with `flags: ... as u8`: make it `u16`. The compiler finds each.

`sched-23` to `-26` do not carry `sched-18` or `sched-20`: nothing to merge up there.

## What the merged whole was checked with

The trial ended with all 16 lines merged and the resolutions above (TheTaaJ, and TheKernel at the merge of every branch's kernel). It was then checked with:

- `cargo check --release` of the kernel for x86-64 and AArch64 (`aarch64-unknown-none`): clean, apart from one warning, `threads::set_energy_saving` never used. That is `sched-10`'s K257 hook, whose caller is not written yet; it is expected.
- `cargo check --lib --tests` of the kernel library for the host: clean.
- `cargo check --release` of `user` and of `libc`: clean once A was resolved by hand.
- `tools/lanes-check.py` on the merged TheTaaJ: passes.

No build, image or boot: those are the night's.

## Each branch's boot tests for the night

From the journals, shortened: the journal has the exact lines to look for.

| Branch | Boot tests |
|---|---|
| `sched-15` | `vector64-test` (`by FXSAVE` usually; `by XSAVEC` on `-cpu max` under KVM); `smp64-test`, `schedbench64-test` (the switch line against main's) |
| `sched-16` | `boot64-test` and `aarch64-boot-test` (`cfloat`'s four copies, 0 wrong); `vector64-test`, `thread64-test`, `smp64-test`, `aarch64-smp-test`; `schedbench64-test` |
| `sched-17` | `thread64-test` (`share (K100)` unchanged); `smp64-test`, `aarch64-smp-test`, `schedbench64-test` |
| `sched-18` | `thread64-test`; `boot64-test`, `aarch64-boot-test`; a 3-against-1 group test, about 1 : 1 |
| `sched-20` | `boot64-test`, `boot64-uefi-test`, `aarch64-boot-test`, `thread64-test`, `kill64-test`, `screen64-test`, `gui64-test`, `pipe64-test`, `make64-test`; the whole test64 (init changed). Since the three-byte header, any writer missed fails `boot64-test` and `pipe64-test` at once |
| `sched-19` | the whole test64 (any `attempt to ... with overflow` is this item's); `schedbench64-test` for the cost |
| `sched-21` | `ipcbench64-test` (before and after); `basics64-test`, `handles64-test`, `boot64-test`; `aarch64-test` |
| `sched-22` | `libc64-test` (`clib`'s affinity checks: CPU 100 alone EINVAL, 0/100/1023 give 0, a 0-byte get EINVAL) |
| `sched-7`, `sched-23` | `thread64-test`, `aarch64-thread-test` (the robust-list line; the kernel's `ended Loop (1 marked)` and `ended BadPointer (1 marked)`); `libc64-test` |
| `sched-8` to `sched-13` | `schedbench64-test` (realtime, the split, the topology lines); `smp64-test`, `thread64-test`, `aarch64-test` (`smp4`, `smp8`, `smp20`), `aarch64-thread-test`, `boot64-test`, `trace64-test`, `ipcparts64-test`; `smp4-repeat.sh IMAGE OUT 20` before (`sched-12`) and after (`sched-13`): no boot with a CPU that ran no spinner. `sched-8` to `-12` were booted under the lock when written; `sched-13` was not |
| `sched-j90` | none (a table row) |
| `sched-14` | `schedbench64-test` plain and with `KERNEL64_FEATURES=x2apic` under KVM; `smp64-test` (2, 4, 20 CPUs) and `protect64-test` with the feature (`[apic] x2APIC mode: asked for`); the same under TCG (`xAPIC mode: ... this CPU has none`); the plain boots unchanged |
| `sched-24` | `smp64-test` and every x86 boot with several CPUs (`[selftest] CPU n taken offline and back (K256)`); `aarch64-test` 2 and 4 CPUs, `aarch64-its-test` (no `[irq]` line saying a line was lost); under KVM and TCG |
| `sched-25` | `aarch64-test`, `aarch64-its-test`: `... switched off by the firmware (PSCI CPU_OFF) and started again` and `[smp] CPU n awake again (K256)`, and no `ITS: CPU n takes no LPIs` after it; x86: `... idling offline (not switched off here)` |
| `sched-26` | typed at a shell with several CPUs: `cpus` lists all; `cpus off 1`, `cpus off 0`, `cpus on 1`, `cpus off 99` give the power-right refusal and change nothing; the test disks' room (`cpus` is a new file, `tools/disk-room.sh`) |

## Not in this plan

These are the sched lane's (Track A's) other unmerged branches. Each needs a plan of its own in this folder.

- **The spawn and shared-library stack** (K212, U9): `spawn-1` to `spawn-6`, `imaged-1`, `shlib-1` to `shlib-11`. They are on TheJat-WSL's `sh-1` and on each other, with `hardfloat-1` (Track F) in between.
- **K157's scheduler halves** on Track C's stack: `idle-loop-1` (line 13 needs it) and `perf-loop-1`.
- **Small ones:** `sysinfo-1`, `slow-kill`, `smp-selftest`, `k228-step0-note`.

## How it was tried

1. In a throwaway directory, `~/scratch-taaj/trackA/trial` (deleted after), make a detached worktree of TheTaaJ at `origin/main` and one of TheKernel at main's kernel.
2. For each line of the order, merge that branch's kernel commit (its TheTaaJ commit's `kernel` pointer) into the kernel worktree, then the branch into the TheTaaJ worktree. Set the `kernel` pointer to the kernel merge.
3. When a file conflicts:
   - a list file (rows, calls, dispatch arms, modules) is merged keeping both sides (`git merge-file --union`);
   - any other file stops that branch, and the conflict is listed;
   - each pair was then tried alone, `main` + Y + X, to name which earlier branch it was with;
   - the merges that stopped were resolved by hand as above, and the trial went on.
4. `cargo check` as above, with the kernel worktree beside the TheTaaJ one (its `../../heap` and the others) and the user programs' built ELF files borrowed for `include_bytes!`.

No pushes, no builds beyond `cargo check`, no disk images, nothing in the first checkout.
