# The night's batch 10, built (night-b10)

*Journal entry #622 · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b9` (e8e9371f, TheKernel ba7759d, TheBootloader d7f804a), which holds batches 1 to 9. This is `docs/merge-plans/order.md`'s batch 10 (branch `night-order`, 70a45efe): the first half of Track E's drivers, by `docs/merge-plans/drivers.md` (branch `drivers-merge-plan`), its lines 1 to 10.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`.

1. **`gfx-intel-1`** (TheKernel 6c0ad8c). `kernel64/src/devices.rs`:
   - the scan is drivers.md's I: the IOMMU's function skipped (Track D's `rv-iommu-2`, batch 2), then `bars` sized once, `say_display` for a display controller, and one push;
   - `say_display` beside `describe` (sysinfo-1's), both kept (P).
2. **`gfx-bochs-1`** (TheKernel f59f82e):
   - The Makefile: our `EXPECT_*` lines (gfx-bochs-1's are main's older ones), both `DISK_PROGRAMS` lines (`discardcheck`, `mode`), both test rules and both `TEST64_PARTS` lines (`mode64-test` after ours).
   - `user/src/bin/init.rs`:
     - `WATCHED_OWN` is 6: its requests, power, init.services, init.power, the GPU's driver (desktop-8, batch 8) and the display driver's screens (K217); one comment names all of them.
     - `named` counted again: 109 on their base, +2 on ours, +4 on theirs, so 115. `user` compiles with that count.
     - INFO to a display is `desktop-8`'s `Vec`, with the monitors for the display alone, reading the framebuffer from `screen_now.get()`, as `mode` may change it (drivers.md's Q, met here instead).
     - The wait list: the GPU's driver, then the screens' channel.
3. **`wifi-card-1`**: no conflict.
4. **`acpi-aml-1`** (G):
   - `cd aml && cargo test` beside `cd bochs`;
   - `aml` already in `BIGENDIAN_PARTS`;
   - `coverage.py`'s `CRATES` with `"aml"` after `"acpi"`, in our line.
5. **`blk-discard-1`**: already in (batch 4). B and C (blk.rs's one `wanted` with DISCARD and ACCESS_PLATFORM, ahci's one `Ok(Sata {...})`, `discard`'s `send` with the data's address) are already as the plan says on night-b9: they were met in batch 4.
6. **`tsc-3`** (TheKernel 29709f0), then **`tsc-1`**'s and **`tsc-2`**'s own tips (journal-only commits after tsc-3's base): no conflicts.
7. **`console-fast-1`** (TheKernel 98d4cab). drivers.md's O:
   - `selftest::console_cost()` goes inside `if selftest::full() { ... }`, after `serial()`, on x86-64 and on AArch64;
   - `selftest.rs`'s `pub use system::{console_cost, pressure, serial, smp, wakeups};`, with `debugger` and the RISC-V `cfg` kept.

   AArch64's new line was first indented as the x86 one: put right in its own kernel commit.
8. **`vconsole-1`**, 9. **`dbc-1`**: no conflicts.
10. **`devices-sd-2`** (TheKernel 8ed619a), G:
    - `BIGENDIAN_WHOLE` with `sdhci` after `nvme`, and `aml` kept in `_PARTS`;
    - `coverage.py` with `"sdhci"` before `"acpi"`;
    - Track E's eMMC row after the row before it on its side.

**Sections not met in this batch:**
- **S:** Track C's ahci stack and its `ahci-4kn-iommu`, at `devices.md`'s line 29.
- **U:** `usb/src/class.rs`'s numbers. It meets `usb-iso-1` and `watchdog-1` (Track C), which are in neither batch 10 nor 11. When they come: `ISO` 17, `DUMP` 18, `SPEAKER` 9.

**The startup handles** (night-b1's rule): audited, no change needed. The new drivers `bochs` (handles 0 to 2) and `sdhci` (0 to 4) read through `taaj::startup_handle(n)`, which skips a group. `mode` and the rest read none.

## Bugs

None found in this batch's merge. (The indentation in step 7 was this merge's own slip, put right before the push.)

- **`boot64-test` would have failed on the shell's list of names.**
  - *Evidence:* TheJat-WSL booted `night-b19` (2026-12-12): `FAIL: no output matching "^keys display init system ... packages power.watch imaged\s*$"`, where the boot printed `... packages screen.mode bluetooth power.watch imaged`.
  - *Cause:* this batch gives the shell `screen.mode` (`user/services/shell.service`), batch 11 gives it `bluetooth`, and neither put the name in the Makefile's `EXPECT_NAMES`, which names the whole list to its end.
  - *Fix:* the name added here, and batch by batch up to `night-b19` by merging each fixed batch into the next, since each changes the same line.
  - *Proof:* on every batch, `EXPECT_NAMES` and `shell.service` were compared by a script: the same names in the same order. The boot is the batch's own test64.

## Risks

- **Kernel commits authored `TheJat`, re-authored here (night-b10a).** `tsc-2`, `tsc-3` and `console-fast-1` brought 4 TheKernel commits authored and committed as `TheJat` (not `The-Jat`). The user's decision: they are re-authored at the merge, never by force-pushing their own branches. So TheKernel's side of this batch was rebuilt as the new branch `night-b10a`: every commit after night-b9's kernel (ba7759d) written again with `git filter-branch --env-filter`, which changed only the author's and committer's name `TheJat` to `The-Jat` (email, dates, messages and trees as they were). A commit whose name and parents did not change kept its hash; those after a re-authored one got new hashes. The four:
  - `71087c2` -> `5120eca` (console-fast-1, the selftest);
  - `98d4cab` -> `322a06f` (console-fast-1, COM1's transmit interrupt);
  - `a9f8649` -> `ae2f540` (tsc-2);
  - `29709f0` -> `b07eab3` (tsc-3).

  `night-b10`'s TheKernel (87744e6) and `night-b10a`'s (9e77783) have the same tree. TheTaaJ's `night-b10a` is `night-b10` with `kernel` at 9e77783 and this note. `night-b10` itself is left as it was: no force-push.
- **INFO's form (step 2)** is Q's resolution applied to `gfx-bochs-1`: a `mode` change now re-sends INFO with the monitors to the display. `mode64-test` and `screen64-test` test it.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 503 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 115 among them).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:**
  - `aml` 13 pass. One warning, acpi-aml-1's own unused import in its tests.
  - `bochs` 3, `devices` 5, `sdhci` 20, `servicefile` 13.
  - `usb` 43 pass. Its two warnings are in test code from 2026-11-25 and -27, not this batch's.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `boot64-test` (the `[gpu]` line, the TSC's rate), `mode64-test` (new), `screen64-test`, `gui64-test`;
  - `discard64-test`, `smp64-test` (under KVM and TCG for the TSC);
  - `fault64-test`, `crash64-test`, `log64-test` (console-fast-1);
  - `kernel64-test` (`aml`, `dbc`), `usb64-test`, `sdhci64-test`.
