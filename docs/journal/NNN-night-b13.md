# The night's batch 13, built (night-b13)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b12` (89c5d5b7, TheKernel 9841b18, TheBootloader 290d15a), which holds batches 1 to 12. This is `docs/merge-plans/order.md`'s batch 13 (branch `night-order`, 70a45efe): the second half of Track C's power stack, by `docs/merge-plans/devices.md` (branch `devices-merge-plan`, 857205bd), its lines 14 to 21, then TheJat-WSL's `fs-suspend-1`.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`.

1. **`cst-1`** (line 14), 2. **`idle-states-1`** (15), 3. **`pss-1`** (16), 4. **`cpu-notify-1`** (17), 5. **`pss-2`** (18):
   - rows;
   - `init.rs`: the system handle in three ("system", "system.debug", "system.power"; drivers.md's R), and `named` 140.
6. **`devices-ops-renumber-power`** (18a): `POWER` 9, as night-b12 already had it, with this branch's comment.
7. **`keyd-hibernate-1`** (19, df543f166): `named` 141.
8. **`hibernate-key-1`** (20, ded2971ab): rows.
9. **`power-usb-1`** (21):
   - **P:** `let deadline = settings.retry.wake(deadline);` (power-setting-2's `Retry`), then `power-usb-1`'s `next_usb_policy` line.
   - `usb.service`'s `grant usb.power.rx receive` is in already, with usb-suspend-1 (batch 11; TheJat-WSL's yes, mailbox 123).
   - **drivers.md's K:** `devices/src/lib.rs` had `pub mod usb_power;` twice after the merge, as usb-suspend-1 and power-usb-1 each add it with no textual conflict. One kept, in its own commit.
10. **`fs-suspend-1`** (TheJat-WSL's):
    - **`user/src/bin/common/serve.rs`'s port keys:** fs-suspend-1's `POWER` was `5 << 32`, and locks-2's `WAITER` (batch 7) is also `5 << 32`. Each was written on its own base, so the text did not conflict, only the comment block. **`POWER` is 6** here, with a comment.
    - **The wait:** ours waits for the soonest of a scrub's or trim's next step and the held files' commit (smallfiles-3, night-b5). fs-suspend-1 adds its look for power again. Now it is the soonest of the three.
    - **The held files' commit on a timeout:** it happens when their time came (fs-suspend-1's test, as a power retry also ends the wait), or when a scrub's or trim's step ends the wait (night-b5's rule: a step runs on a committed volume).
    - **`EXPECT_NAMES`:** `fs may ask for: disk power.watch` (order.md), merged character by character with our lines. This agrees with `fs.service` (`uses disk`, `uses power.watch`) and with suspend-3's new tip, whose `suspend-test.sh` checks count holders tolerantly ("any count ... fs-suspend-1 adds the file service").
    - `era-27.md`: our K159 row (theirs is an older form).

**Rows:** `power-events-1`'s row is one row that the power stack's branches each extend. At each step the longer form was taken. At power-usb-1 both sides had added to it, so both additions are kept (`keyd-hibernate-1`; `usb-suspend-1`, `power-usb-1`).

**Not merged:** `lid-setting-2` (superseded), and TheJat-WSL's `block-arena-1` (left out, as in batch 11).

**night-b12's hibernation save** (the coordinator's question): its restore needs no change.
- The restore runs `xrstor64` with EDX:EAX all ones whenever `XSAVE` is not 0, so for 1 and 2 alike. It reads the compacted form by XCOMP_BV's bit 63.
- `fxrstor64` is only for `XSAVE` 0.
- The block is `AREA` bytes below the saved stack pointer, as `switch_context` makes it. Under XSAVEC, `AREA` is `kernel64::xstate::area`'s compacted size, plus the 64-byte alignment. The image holds that stack whole, so nothing assumes the standard size.

**The startup handles** (night-b1's rule): audited, no change needed.
- `power` reads 0 to 4 through `taaj::startup_handle(n)`, in `power.service`'s order (power.asked, power.info.rx, system.power, names, usb.power.tx).
- `keyd` reads 0 to 3 (`keyring.hibernate.in` last). `fs` reads 0 to 2. `hibernate` reads 1 to 4, by its named constants.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **Two port keys of `5 << 32` in the file service.** *Evidence:* after step 10, `serve.rs` had `WAITER` (locks-2) and `POWER` (fs-suspend-1) both `5 << 32`. *Cause:* each branch took the next free key on its own base. *Fix:* `POWER` is `6 << 32`. *What it would have done:* `port_wait`'s key cannot say which of the two fired, so a lock waiter's channel closing would have been taken as a power event, or the other way round.
2. **`devices` would not have compiled:** `usb_power` was declared twice. Step 9.
3. **RISC-V's and LoongArch's kernels would not have compiled again.** *Evidence:* "cannot find function `set_hwp` in module `arch::energy`" (`energies.rs`). *Cause:* pss-2 renamed the per-CPU hook `set_epp(epp)` to `set_hwp(epp, max)`, in x86-64's and AArch64's `energy.rs`. The RISC-V and LoongArch stubs were written in night-b12's merge, from AArch64's file as it was before pss-2. *Fix:* both stubs renamed to `set_hwp(_epp, _max)`, in their own kernel commit. *Proof:* the kernel checks clean for all four CPUs.

## Risks

- **fs-suspend-1's held files with the scrub's wait** (step 10) is new logic written in the merge. `fs-suspend64-test`, `suspend64-test`, `smallfiles64-test` and the scrub tests test it.
- **The power stack's tests** are the night's: `thermal64-test` under KVM and TCG, `hibernate64-test` (`--keyring`), `usb64-test` (selective suspend once power starts), `fs-suspend64-test`, `suspend64-test`.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings (after bug 3's fix). The host tests: 549 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` 141; `fs` with `POWER` 6).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **IDL:** `make idl-check` passes.
- **Host tests:** `devices` 64, `servicefile` 15, `protocols` 44 (with `tests_keyring.rs`'s `Hibernate` arm), `fileserver` 169, `keyring` 15.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `thermal64-test` under KVM and TCG; `hibernate64-test` (`--keyring`); `usb64-test`;
  - `fs-suspend64-test`, `suspend64-test`, `smallfiles64-test`, `scrub64-test` (step 10's wait);
  - the RISC-V and LoongArch boots (bug 3).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b12`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
