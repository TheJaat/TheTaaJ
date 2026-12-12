# The night's batch 18, built (night-b18)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b17` (9f6140ac, TheKernel dc3d082), which holds batches 1 to 17. This is `docs/merge-plans/order.md`'s batch 18 (branch `night-order`, 70a45efe): CPUs offline, and the spawn stack's first half. The plans: `sched.md` (branch `sched-merge-plan`, 1149809a) lines 14 to 16, with its E, F and "Optional"; `spawn-shlib.md` (the same branch) lines 2 to 8, with its C, D, E and G; `boot-arch.md` (branch `boot-arch-merge-plan`, 0a54b75e) W.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

Each line was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step: `tools/marker-check.py` and `tools/lanes-check.py`. Each line's own tip was merged, as spawn-shlib.md asks, not only the top of its stack.

**Authors.** No line in this batch has a `TheJat` commit, in TheTaaJ or TheKernel, so nothing was re-authored.

**The lines:**

1. **`sched-24`** (sched.md line 14; E).
   - **`sched.rs`:**
     - `Cpu` has both sets of fields: `core` and `node` (ours), and `offline`.
     - `IdleCpu` and `OwnLine` are beside `enum Offline`.
     - `set_affinity` calls `set_affinity_set` (sched-22's shape), which applies sched-24's rule: `settings.affinity = self.keep_runnable(affinity)`.
   - **`threads.rs`:** sched-22's `set_affinity_set` and `affinity_set`, then sched-24's `online_cpus`, `cpu_offline` and `cpu_online`.
   - **`arch/mod.rs`:** the x86-64 and AArch64 lists are the union of both sides.
   - **AArch64's `mod.rs`:** crash-rec's `STOPPING` and `STOPPER`, then `cpu_leaving` and `cpu_back`.
   - **RISC-V and LoongArch (boot-arch.md W):** `cpu_leaving` and `cpu_back` were needed already at this step, because `threads.rs` calls them. Each is the PC's empty version: nothing to move.
   - **Chapter 5:** our K45 section stays 16; sched-24's "CPUs offline and back" is section 17.
2. **`sched-25`** (line 15; F, and boot-arch.md W).
   - **The idle loop:** `if HOTPLUG.off_wanted(arch::cpu()) { power_off_here(); continue; }`, then `idle_round`. `IdleHere`, its statics and `idle_states_on` come next, then `HOTPLUG`, `to_ask` and `power_off_here`.
   - **`lib.rs`:** `hwdebug` and `hotplug`.
   - **The arch lists:** their union again, with the trailing comma kept.
   - **RISC-V and LoongArch** get the rest of W's eight hooks, as the PC has them: `can_power_off()` false, `cpu_quiet`/`cpu_unquiet` empty, and `power_off`, `power_on` and `wait_until_off` answering `psci::Refusal::NotSupported`. Their `pub use` lists name all eight. An offline hart idles and answers interrupts, as on the PC.
3. **`sched-26`** (line 16; "Optional").
   - **`ipc.rs`:** `kernel_dump`, then `cpu_state`.
   - **The optional fold:** `cpu_state` uses idle-states-1's `require_system_power`. sched-26's `require_system_with_power` was the same check and is gone.
   - **Makefile:** `cpus` beside our programs.
4. **`shlib-1`** (spawn-shlib.md line 2): `idl/abi.lock`, both sides.
5. **`spawn-2`** (line 3). It met J57 and `debug-init-stopped` earlier than the plan's trial did, so D's and E's lines came here.
   - **`libc/src/spawn.rs`:** spawn-2's times around `ask_init(..., exec)`.
   - **init's start:** `timed` and `before_kernel` first, then J57's `match (ticket.0, image)`, with `debug-init-stopped`'s `spawn_from(..., run.stopped())`.
   - **init's log line:** ours, then spawn-2's times.
6. **`spawn-3`** (line 4; D, E).
   - **`spawn.rs`:** spawn-3's `prepared(...)`, then `ask_init(&file, &directory, image, ..., root.as_ref(), exec)`. An exec of a program linked against libraries starts from imaged's image, as a spawn does.
   - **init (E):** the reply first: `debug-init-stopped`'s `send`, with the process closed if the asker is gone. Then the line, with J57's `what` and `", stopped at its entry"`. Then the times.
7. **`imaged-1`** (line 5; G).
   - **Makefile:** the test lists, both sides. `EXPECT_NAMES` lists the shell's names from both sides, `imaged` after `power.watch`.
   - **`shell.service`:** `... packages screen.mode bluetooth power.watch imaged`.
   - **init's `named`:** 148, counted.
8. **`shlib-2`** (line 6): the kernel pointer only. Its commit's subject wrongly says "lines 6-8".
9. **`spawn-4`** (line 7; D): `if !prepaid && !process.charge_own(1)` in both places, and each give-back is `if !prepaid { process.uncharge_own(1); }`.
   - `pages_shared` is still used on this side (the image's `shared`), so it stays.
   - **Not done here:** D's "stub's teardown drops the record's images" needs a `Process::images` field, which is not in this batch. It is batch 19's step.
10. **`spawn-5`** (line 8; C).
    - **`memory_object.rs`:** `on_free` and `parts` in all six places.
    - **`drop`:** `drop(self.on_free.take())` first, then spawn-5's early return for a composed object.
    - **The two initialisers C named:** `pieces` gets `parts: Vec::new()` and `composed` gets `on_free: None`. As C says, they merged without a conflict but did not compile.

**`docs/protocols/imaged.md`:** `make idl` now writes the text16 sentence into it. The generated file is committed (a441e401).

**Rows:** every row both sides changed was merged by its words. `rowaudit.py` found none left to remake.

**The startup handles** (night-b1's rule):
- **`imaged`:** `imaged.in` as 0 and `names` as 1, in its service file's order. init names `imaged.in` and `imaged.out`.
- No other program's reads changed.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **RISC-V's and LoongArch's kernels would not have compiled after sched-24 and sched-25** (boot-arch.md W, which foresaw it).
   - *Cause:* `threads.rs` calls `arch::cpu_leaving`, `cpu_back`, `can_power_off`, `cpu_quiet`, `cpu_unquiet`, `power_off`, `power_on` and `wait_until_off`. The two newer ports have none of them.
   - *Fix:* the PC's versions, in both ports' `mod.rs`, with their `pub use` lists. sched-24 needed two of them, which W listed under sched-25.
   - *Proof:* the kernel checks clean for all four CPUs; host tests pass (605).
2. **spawn-5's two initialisers** (spawn-shlib.md C, foreseen).
   - *Evidence:* "missing field `parts` in initializer of `MemoryObject`" in `pieces`.
   - *Fix:* as in C.
   - *Proof:* the kernel checks clean.

- **No C program could start a Rust program: `imaged` refused it.**
  - *Evidence:* TheJat-WSL booted `night-b19` (2026-12-12): 2 of `pipe64-test`'s 119 checks failed, "a program of TheTaaJ's own (cat) in a pipe (errno 36)" and "sh: <<- and a quoted delimiter (errno 2)", with the log line `[imaged] refused /cat: it has no note of its float ABI`.
  - *Cause:* `dynamic` (`libc/src/imaged.rs`) took any PT_DYNAMIC with something in it for a program that needs shared libraries. Every Rust program here is a static PIE (K25): its PT_DYNAMIC holds its own relocations, which the kernel writes as it loads it, and names no library (`readelf -d` of `cat`: RELA, RELASZ, FLAGS_1 and the like, no NEEDED). So `posix_spawn` asked `imaged`, which wants libc's note before it links, and a Rust program has no libc. `imaged-1`'s rule was written from the C programs, whose PT_DYNAMIC is empty.
  - *Fix:* a program needs `imaged` if it has a PT_INTERP, or if its PT_DYNAMIC names a library (DT_NEEDED). PT_INTERP alone would not do: the programs linked with `libc.so` have none. A dynamic section that is not wholly in the file still counts as dynamic, so that `imaged` says what is wrong. A note in every Rust program was the other choice: it would have had `imaged` link, at every start, programs that need no linking.
  - *Proof:* `libc/src/imaged.rs`'s new test, `a_static_pie_never_asks_and_one_naming_a_library_does`; its 8 tests and `plan.rs`'s 13 pass on the host. The boots to see: `pipe64-test`, `aarch64-pipe-test`, `imaged64-test`, `aarch64-imaged-test`.

## Risks

- **D's stub teardown (the images dropped)** waits for batch 19, where the field comes in. Until then a replaced process's stub keeps nothing more than before.
- **sched.md's "Optional" fold was done:** one check, `require_system_power`, for IDLE_STATES, PERF_STATES and CPU_STATE.
- **One commit subject names the wrong lines:** shlib-2's says "lines 6-8".
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Host tests: 605 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:** `protocols` 45, `devices` 71, `usb` 121.
- **The rest:** `make idl`, `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `smp64-test`; `aarch64-test` with 2 and 4 CPUs; `aarch64-its-test`;
  - `cpus` at a shell;
  - `imaged64-test`, `aarch64-imaged-test`, `libc-test`, `kernel64-test`, `boot64-test`;
  - the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b17`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
