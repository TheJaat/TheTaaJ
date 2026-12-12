# The night's batch 12, built (night-b12)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b11a` (bb333186, TheKernel e7ebafa, TheBootloader 290d15a), which holds batches 1 to 11. This is `docs/merge-plans/order.md`'s batch 12 (branch `night-order`, 70a45efe): the first half of Track C's power stack, by `docs/merge-plans/devices.md` (branch `devices-merge-plan`, 857205bd), its lines 1 to 13, each its own tip.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

`devices.md` was tried against main at c0a3b1f37. This batch sits on eleven batches more, so most of its conflicts are new ones, against lines merged since: K232's several monitors, sched-15's XSAVEC, the RISC-V and SBI power, desktop-8's GPU driver, usb-disk-1's names and the shell's newer commands.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` and `make idl-check`.

1. **`power-2`** (TheKernel 6757738):
   - **Kernel:**
     - `abi`'s `call`: ours, then `THERMAL_INFO` 72 and `ENERGY_INFO` 75, then the `energy` and `thermal` modules, sharing the `}` that closes `thermal`. 72 and 75 are used by nothing else.
     - The display's message numbers: `CRASH` 19, `THEME` 21 to `CHOSEN` 27 (ours), and `BLANK` 20.
     - `ipc.rs`: `machine_info` and the two new calls. `lib.rs`: `tscrate`, `energy`, `thermal`.
   - **TheTaaJ:**
     - `idl/display.idl`: `Blank 20` before `Theme 21`.
     - `devices`: `usb_power` and `power`. `gui`: `launcher` and `idle`.
     - `display.rs`: both `use` lines; `power()` then `report()`; the blanker's key check before the Super-alone menu, so that a key that wakes the screen goes no further.
     - The shell's commands: ours, with `profile`.
   - **`gpu.rs`, adapted** (power-2 was written for the one-screen driver):
     - power-2 turned scanout 0 off and on, with its old loop's `full` rectangle and `joined` flush.
     - Since K232 (batch 8) the desktop may span several scanouts, and the flushes are batches. So the driver now keeps `Gpu::shown`, each scanout and its rectangle, recorded at the three places a scanout is set. The new `screen_power` sets each one to no resource (off) or back to its rectangle (on).
     - The one-byte message gets its own arm, before the rectangles' arm; on, the whole desktop is flushed again.
2. **`power-3`**:
   - The Makefile's `EXPECT_*` lines merged character by character: `system.debug` goes into our `EXPECT_NAMES`, and our newer jobs and pipe texts are kept.
   - `devices` gains `hibernate`.
   - `init.rs`: "system" without DEBUG and "system.debug" with it; `named` 138. Only `HIBERNATE_SNAPSHOT` asks for DEBUG on the system handle (`ipc.rs`), so no program merged before loses a call it makes.
3. **`power-4`** (TheKernel, `arch/x86_64`):
   - `context.rs`'s `XSAVE` is ours, sched-15's `AtomicU8` (0 fxsave64, 1 xsave64, 2 xsavec64), made `pub(super)` as power-4 needs.
   - **`hibernate.rs`'s save, adapted:** power-4 saves with xsave64 whenever `XSAVE` is not 0. Under XSAVEC, `AREA` is the compacted size, which xsave64's standard form could overrun. So the save now takes the same form `switch_context` does: `cmp 2` → `xsavec64`, else `xsave64`. Its restore (`xrstor64`) loads either form.
4. **`power-5`**: `init.rs`'s requests, the GPU driver's restart (desktop-8), then power-5's `resumed` restart.
5. **`suspend-1`** (with `thermal-1` to `lid-1`; TheKernel a85e700):
   - `qemu-boot.sh`'s help: `next:` and `asleep`.
   - Makefile: `sysinfo64-test` and `thermal64-test`, `suspend64-test`, with both sides' test parts.
   - `devices`: one `extern crate alloc`. The shell: `lid`, `suspend`.
   - **`power.rs`'s `start`:** suspend-1 returns `(Way, Option<Firmware>, Option<(u8, u8)>)`. Ours has `Way::Firmware(handle, "PSCI")` and RISC-V's `"SBI"` (batch 7). Both are returned in the new tuple, as `(Way::Firmware(...), None, None)`.
   - `idl/abi.lock`: both; the Cargo locks: ours, then `cargo`.
6. **`suspend-2`**: no conflicts.
7. **`devpower-1`** (TheKernel 9b06ed4):
   - **Device op `POWER` is 9 here**, not 8: `DMA_PIECES` (desktop-6) is 8, already merged. Two ops of 8 would meet in `device.rs`'s match for this whole batch. `devices.md`'s N gives `POWER` 9; its branch `devices-ops-renumber-power` comes in batch 13 and says the same.
   - `audio-test.sh`: devpower-1's comment, and our typed keys with its `see~~:[audio],idle ` first.
   - `devices.rs`: `wake_if_asleep`, then our `nospec::get` read of the BAR.
8. **`devpower-2`**: no conflicts.
9. **`battery-2`**: the shell's `battery`.
10. **`power-events-1`**:
    - `EXPECT_*` merged as in step 2. `shell.service`: `... screen.mode bluetooth power.watch`.
    - `init.rs`: `WATCHED_OWN` 8, with one comment naming all eight; `named` 139; the wait list's `power.watch` after usbstorage's names, and both index checks.
11. **`suspend-3`**, its new tip (cd7340049, TheKernel 4f52cb7: the S3 wake's GP fix, MSI-X written again, dead watchers, the test's checks): rows only.
12. **`lid-setting-1`**, 13. **`power-setting-2`**: `era-27.md`'s K159 row in each one's longer form, then our K243 to K247 rows.

**Rows:** `power-events-1`'s row came in three times, as power-events-1, lid-setting-1 and power-setting-2 each extend it. Only power-setting-2's form is kept (its own commit).

**Not merged:** `lid-setting-2` (superseded, devices.md).

**The startup handles** (night-b1's rule): audited, no change needed.
- `power` reads 0 to 3 through `taaj::startup_handle(n)`, in `power.service`'s order; its names channel comes last.
- `audio`, `display` and `gpu` read theirs the same way.
- `hibernate`, `powerwatch`, `energy`, `temp` and `top` read none.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **The hibernation image's save would have overrun its block on XSAVEC CPUs.** *Evidence:* after step 3, `hibernate.rs` (power-4) ran `xsave64` when `XSAVE != 0`. With sched-15, `XSAVE` 2 means the block is `AREA` bytes of the compacted form. *Cause:* power-4 was written when `XSAVE` was a bool, and sched-15 came later on another branch. *Fix:* the same three-way choice as `switch_context`. *Proof:* the kernel checks for x86-64, and the save's assembly assembled alone with LLVM 18's `llvm-mc` (`xsavec64` at the new label, both jumps to `2:`). A kernel build was not run: the night runner held the test lock.
2. **`gpu.rs` would not have compiled.** power-2's screen-off arm used `full` and `joined`, which K232's driver no longer has. Adapted as in step 1.
3. **`power.rs` would not have compiled.** `start`'s PSCI arm in suspend-1's tuple form named `Way::Psci`, which RISC-V's change (batch 7) had made `Way::Firmware`. Fixed as in step 5.
4. **Two device ops of 8.** Step 7.
5. **RISC-V's and LoongArch's kernels would not have compiled.** *Evidence:* after the last line, `cargo check` for `riscv64imac` and `loongarch64`: "cannot find `energy` in `arch`" (`energies.rs`), the same for `thermal` (`thermals.rs`), and on RISC-V "`Bus::Mmio` not covered" in `device.rs`'s `op::POWER` match. *Cause:* power-2 (`energies`, `thermals`) and devpower-1 (`POWER`) call these on every CPU the kernel is built for, with AArch64's stubs and an AArch64-only `Mmio` arm. The RISC-V and LoongArch ports (batch 7) came in after both were written. *Fix:* in its own kernel commit, `arch/riscv64` and `arch/loongarch64` each get `energy.rs` and `thermal.rs`, which read nothing, as AArch64's do (QEMU's `virt` has no meter and no sensor). Both are exported in `arch/mod.rs`, and the `Mmio` arm of `POWER` (NotFound) is also built for RISC-V, as `config_read`'s is. *Proof:* the kernel checks clean for all four CPUs.

## Risks

- **`gpu.rs`'s screen off on several monitors** is new code, written in the merge: `screen64-test` (the screen off and on) and the monitor tests test it.
- **The hibernation save with XSAVEC** is tested by `hibernate64-test` only where QEMU's CPU has XSAVEC: under KVM here, `-cpu host`.
- **Device op `POWER` 9** a batch before its own renumbering branch: batch 13's merge keeps it at 9.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings (after bug 5's fix). The host tests: 538 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 139, `WATCHED_OWN` 8).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **IDL:** `make idl`, then `make idl-check` passes.
- **Host tests:** `devices` 50, `gui` 260, `servicefile` 14, `protocols` 44, `fileserver` 166.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md and devices.md's table):
  - `thermal64-test`, `suspend64-test`, `power64-test`, `hibernate64-test`;
  - `screen64-test` (the screen off and on: K232's several scanouts, step 1), `top64-test`, `aarch64-power-test`, `audio64-test` (the card in D3hot);
  - `boot64-test`, `smp64-test`, and the RISC-V and LoongArch boots (bug 5).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b11a`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
