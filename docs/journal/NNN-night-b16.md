# The night's batch 16, built (night-b16)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b15` (8c4dd792, TheKernel 93f911c), which holds batches 1 to 15. This is `docs/merge-plans/order.md`'s batch 16 (branch `night-order`, 70a45efe): K14, the pins and the renumbering. The plans: `devices.md` (branch `devices-merge-plan`, 857205bd) lines 30 to 35c, 46 and 46a, with its B to F, L and N; `drivers.md`'s J to M for `usb-pin-1`.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

Each line was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step: `tools/marker-check.py` and `tools/lanes-check.py`.

**One kernel commit re-authored.** `k14-prt-1`'s TheKernel commit 42bc319 is authored and committed as `TheJat`, not `The-Jat`. Every later line in this batch except `k79-nic-msix-1` is built on it.

How it was handled, as the user decided (re-author at merge, never force-push their branches):
- In a scratch bare clone, the lines' kernel commits after night-b15's kernel were written again with `git filter-branch --env-filter`. It changed only the name `TheJat` to `The-Jat`. The email and the tree are unchanged; each tip's tree was compared with the old one.
- Each step then merged the rewritten commit in place of the old one. The old 42bc319 is not in night-b16's TheKernel.
- The rewritten commits reach origin as part of `night-b16`'s TheKernel branch. Nothing else was pushed.

| Line | Old kernel tip | Re-authored |
|---|---|---|
| `k14-prt-1`, `k14-prt-2` | 42bc319 | cbb609a |
| `k14-prt-3` | 9778b86 | 001683d |
| `blk-pin-1`, `gpu-pin-1` | 4a5f37f | f7e6d95 |
| `gpu-pin-2` | a418c5d | 5953b58 |
| `devices-ops-renumber`, `k14-route-first` | 187919e | 8edc2cd |
| `k14-power-route-12` | 99b0955 | 5c2b57f |
| `usb-pin-1` | 3b5efc6 | 9bde547 |
| `nic-pin-1` | fe17f78 | 482e0c5 |
| `k79-nic-msix-1` | 42fbd05 | unchanged (no such commit) |

**The lines:**

1. **`k14-prt-1`** (line 30; B, C, N).
   - **`device.rs`:** `Device` has both fields (`driver`, `route`), both initialisers, and both dispatch arms (`POWER`, then `ROUTE`). The `Mmio` arm's `cfg` covers AArch64 and RISC-V, as `POWER`'s does.
   - **The number:** `abi::device::ROUTE` is **10** from this step on, not from `devices-ops-renumber`. If it waited, `ROUTE` would share 8 with `DMA_PIECES` for four steps. The compiler shows that as an unreachable arm: K14's `ROUTE` would never be reached.
   - **`abi::power::ROUTE`:** 12.
   - **`platform.rs`:** `remap_interrupts`, then `wire_gsi` (drivers.md J).
   - **`arch/mod.rs`:** x86's list keeps `hibernate, suspend` and adds `wire_pci`.
   - **`power.rs`, by C:**
     - both sets of `Firmware` fields;
     - K14's `_PRT` loop before `Some(Firmware {`, with `routing,` in the literal;
     - `on_sci` closed before `fn route`;
     - the `ROUTE` arm after `WATCH`, `lid`, `BATTERY` and `suspend`.
   - **The protocol:** `idl/power.idl` has `Route 12`; `idl/abi.lock` gets `power 2 Route 12` and `Routed`. Then `make idl`.
2. **`k14-prt-2`** (line 31; D).
   - **`user/src/device.rs`:** `power()`, then `route()` and `wired_only_pin()`.
   - **`init.rs`:** `start_target(..., line, machine)` both where a target is held and in `release`.
   - **Power's answers:** the power stack's checks on `got`, then `let n = match got ...` and the button.
3. **`k14-prt-3`** (line 32; E, N).
   - `PIN_AT_ROOT` is **11** at this step, for the same reason as `ROUTE`: 9 is `POWER`.
   - `Held { ..., root: None }` with D's `line, machine`.
4. **`blk-pin-1`:** `start_modern` keeps our feature list (`DISCARD`, `ACCESS_PLATFORM`) and takes blk-pin-1's vector, only with MSI-X.
5. **`gpu-pin-1`:** our monitor count (`outputs`), then the pin's ISR. `Gpu` gets `isr` beside our fields.
6. **`gpu-pin-2`** (F).
   - **`devices`:** all three modules.
   - **`release`:** the target arm with `line, machine`, then `RouteOnly(_) => {}`.
   - **init:** our `gpu_driver` and `monitors`, with `gpu_pin`.
   - **`gpu.rs`:** both sets of constants; our `outputs`, then `isr_place`. The flush keeps our batch form (K232), with `let shown = gpu.flush(&batch, stride)` for gpu-pin-2's "a flush on its pin shown".
   - **Two adaptations, bug 2.**
7. **`devices-ops-renumber`:** its comments on 10 and 11. The numbers were already the same.
8. **`k14-route-first`:** rows only, but see bug 3.
9. **`k14-power-route-12`:**
   - `abi` takes its comment;
   - `abi.lock` was already 12;
   - `make idl` changed nothing;
   - its build-time check that `abi::power::ROUTE` equals `protocols::power::OP_ROUTE` merged and holds.
10. **`usb-pin-1`** (drivers.md J to M).
    - **`prt-test.sh`:**
      - The header comment has usb-pin-1's words ("each works ... the keyboard behind the xHCI is handed to usbhid"), then our second-boot paragraph.
      - usb-pin-1's check that init did not give usb up goes before the second boot, because it reads the first boot's log.
      - The last line names the xHCI too.
    - `usb`'s pin test goes after `mod disks` (M).
    - `usb.rs`'s handle note in L's words.
    - K needed nothing: `extern crate alloc` is there once.
11. **`k79-nic-msix-1`** (L): `e1000.rs` asks `[MSIX, MSI, WIRED]` for the 82574L and `[MSI, WIRED]` for the rest. The comment is `nic-pin-1`'s own, which merged L the same way.
12. **`nic-pin-1`:** `prt-test.sh`'s last line, both sides' words.

**Rows:**
- Track A's `sched-15` row appeared twice and `sched-17`'s three times; the older copies came back in earlier batches. Each is kept once, in its newest form. The older copies only lacked later words (sched-16's; sched-18's and sched-20's). Done in its own commit, at the coordinator's word as Track A's coordinator.

**The startup handles** (night-b1's rule): no change needed. No program's `startup_handle` reads changed. `usb.rs` changed only its comment. The drivers' interrupts are asked of their device handles (K75); init's held drivers are started with the same handles as before.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push), after the re-authoring above.

## Bugs

1. **RISC-V's and LoongArch's kernels would not have compiled.** *Evidence:* "cannot find function `wire_pci` in module `crate::arch`" from `devices.rs`'s `WIRED` arm. *Cause:* K14 gave x86-64 and AArch64 a `wire_pci`; the two newer ports came later, from other lanes. *Fix:* both get AArch64's `None` stub, with the reason (their boots read the device tree, so no route is ever told), and their `pub use` lists name it. *Proof:* the kernel checks clean for all four CPUs.
2. **`gpu-pin-2`'s retry loop was written for a `gpu.rs` that is gone.** *Evidence:* "cannot find value `joined`" and "cannot find value `device`" in `flushes_loop`.
   - *Cause:* K232 (desktop) turned the joined rectangle into a `Batch`, and moved the loop into `flushes_loop`, which had no device handle.
   - *Fix:* the pin's retry waits while `batch.is_empty()`, the same condition as `joined.is_none()` before. `flushes_loop` takes the device handle, and all three callers pass `main`'s startup handle 0: the first start, a driver started again, and a relayout.
   - *Proof:* `user` checks clean on three CPUs. The boot is `prt64-test`'s second boot ("[gpu] on its pin now", "a flush on its pin shown").
3. **A route answer could still be read as one of power's messages.** devices.md D's bug, brought back by the merge.
   - *Evidence:* after `k14-route-first` merged without a conflict, its `is_route` check sat after the power stack's checks on `got`. A route to GSI 7 is eight bytes with 7 first, so `said[0] == BATTERIES && n > 1` sent it to the shell as a battery answer.
   - *Cause:* `k14-route-first` put its check before the button, the only check on its side. Ours has five before that (`BATTERIES`, `lid`, `suspend`, `WOKE`, `HIBERNATE`).
   - *Fix:* the check moved to right after `receive`, before every check of power's kinds, as D asks. It is in `k14-power-route-12`'s merge commit, because it was found during that merge.
   - *Proof:* `user` checks clean. `devices`' `route_answer` tests pass (71 in all). Boot tests: `prt64-test` and `power64-test`.

## Risks

- **The re-authored kernel commits** have new hashes. The line branches on origin still point at the old ones, so the night's per-branch logs name old kernel hashes. The trees are the same (above).
- **`ROUTE` 10 and `PIN_AT_ROOT` 11 were set two and four steps earlier than the plan says.** The plan's final numbers are unchanged.
- **gpu-pin-2's retry is adapted** (bug 2). The pin is asked again only while no flush is waiting. A display that flushes all the time would delay the ask, but the retry's deadline still ends it ("polled").
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`, which sched.md expects. Host tests: 575 pass; `abi`: 80.
- **`user` and `libc`:** `user` checked for x86-64, AArch64 and RISC-V; `libc` for x86-64, AArch64 and RISC-V. No errors and no warnings.
- **Host tests:**

  | Crate | Tests |
  |---|---|
  | `aml` | 16 (`_PRT`'s routing) |
  | `devices` | 71 |
  | `e1000` | 20 |
  | `usb` | 111 |
  | `virtio` | 35 |
  | `protocols` | 44 |

- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py` and `tools/journal-check.py`.
- **The night's boot tests** (order.md):
  - `prt64-test`: both boots, with the nic on its pin;
  - `thermal64-test`, `power64-test`, `route64-test`;
  - `intremap64-test` together with `prt64-test`;
  - `usb64-test`, `screen64-test`;
  - the RISC-V and LoongArch boots (bug 1).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b15`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
