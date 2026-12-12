# The night's batch 17, built (night-b17)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b16` (7a41c3ad, TheKernel bb22085), which holds batches 1 to 16. This is `docs/merge-plans/order.md`'s batch 17 (branch `night-order`, 70a45efe): the devices lane's rest. The plans: `devices.md` (branch `devices-merge-plan`, 857205bd) lines 38 to 45 and 47, with its I to M; `drivers.md`'s U for the USB numbers (`ISO` 17, `DUMP` 18, `SPEAKER` 9).*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

Each line was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step: `tools/marker-check.py` and `tools/lanes-check.py`.

**Authors.** No line in this batch has a `TheJat` commit, in TheTaaJ or TheKernel, so nothing was re-authored.

**The lines:**

1. **`vsound-2`** (line 38; I), which brings the sound stack (`sound-2` to `-8`, `vsound-1`, `virtio-used-1`).
   - **`audio-test.sh`** (TheKernel):
     - both header paragraphs;
     - the keys typed: the idle step's prefix, vsound-2's list, then our `player tone.wav &` at the end;
     - the checks: vsound-2's 48000 Hz 16-bit line, then our D3hot block;
     - eleven played sizes (vsound-2's ten and our 47996), "All eleven said", and a ninth tone (`eighth` now `>= 8`);
     - the boot's limit raised from 60 s to 90 s, for the longer list.
   - **`programs.rs`:** every program kept: `usbaudio` beside usbserial, usbnet, usbbt and btd; `edu` and `vsound`. See bug 1.
   - **`usb/src/class.rs`:** both sets of variants and both encode/decode arms. `ISO` is **17** and `SPEAKER` **9** from this step on (U), not from `usb-numbers-1`, so that a speaker is never read as an FTDI adapter (4) and `ISO` never shares 10 with `SERIAL_OUT`.
   - **`usb/src/device.rs`:** `Attached` has both sets of fields; the speaker is looked for before our other-configuration requests.
   - **`usb/src/tests/sim.rs`:** both sets of device fields. Our general SET_INTERFACE arm now also records the alternate setting; vsound-2's own SET_INTERFACE arm came after it, so it could never be reached, and was dropped. Its SET_CUR arm stays.
   - **`usb.rs` and `init.rs`: usb's handles.** vsound-2 gave usb the channel to usbaudio as startup handle 6, and the sound buffer as a second handle in the description message. Ours already had 6 (usbserial) and 7 (power's policy) as startup handles, and usbnet's and usbbt's channels after the sticks' buffer in the description message. Merged:
     - **The description message:** the description, then the sticks' buffer's physical address, then the sound buffer's (only when there are both), 8 bytes each. Its handles: the buffers first, in the same order, then usbnet's and usbbt's channels. usb counts the buffers from the message's length, so the channels are found after them. Anything else it is given is closed.
     - **The channel to usbaudio:** startup handle **8**, `usb.service`'s ninth grant. `abi::SPAWN_HANDLES_MAX` is 16 since K204, so the grant fits (`servicefile::GRANTS_MAX`).
     - **usb's wait:** it watches every class driver's channel, usbaudio's too (`waiting` is 10 long, `kinds` 6).
     - **`InUse`:** both `batches` (vsound-2) and `reports` (ours) in every place one is made. `hand_over` takes the `InUse`, as ours does.
     - **`refused`:** our `who` with vsound-2's `refused_to`.
     - **`welcome`:** the sound buffer to usbaudio, the sticks' to usbstorage, nothing to the others. See bug 3.
   - **init's `named`:** 146 entries, counted.
   - **`audio.rs`** (I): our `asleep`, `can_sleep` and `last_used`, with vsound-2's interrupt and `wait_card`. The wait uses `busy` and the idle deadline, on `[requests, line]`. The line is left out while the card is in D3hot. After the card comes back to D0, `player.controller.interrupts()` is called again, because D0 reset the controller.
   - **`gpu.rs`:** our counting loop, with `virtio-used-1`'s `check_queue` in it.
   - **`play.rs`:** both. Our `use taaj::wav::header` went: the `wav` crate's is used.
   - **`usbhid.rs`:** a speaker is not usbhid's; `Iso` is usbaudio's.
   - **Makefile:** both sides' `DISK_PROGRAMS`, host tests and test lists.
   - **`docs/items/era-19.md`:** K127's row, both sides' words.
   - **The `Cargo.lock` files:** both sides' packages, in order.
2. **`usb-iso-1`** (line 39): merged without a conflict; its kernel commit was already in.
3. **`usb-numbers-1`** (line 39a; J): the numbers were already 17 and 9 (line 1). Its comments replaced ours.
4. **`watchdog-1`** (line 40; J).
   - **`abi`:** `KERNEL_DUMP` 73 is in `call`, after `ENERGY_INFO`. The merge had put it inside `pub mod thermal`.
   - **TheKernel:** both sides in every list (`Cargo.toml`'s features, `lib.rs`, x86-64's `mod.rs`, `syscall.rs`'s arms). Both `pub use` lists gain `watchdog`.
   - **`main.rs`:** `watchdog::start()` before our `spawn_system` of the keeper. Our `fault-ud` test, then watchdog-1's `fault-hang`.
   - **`port.rs`:** the second `outw`/`inw` pair deleted (suspend-1 and watchdog-1 both added one).
   - **`usb`:** `DUMP` is **18** (U). In `usbhid.rs`, `Dump` joins our list of messages that are not usbhid's.
   - **`user/src/lib.rs`:** `kernel_dump` after our `hibernate_restore`.
   - **Makefile:** `sysrq64-test` beside our debugger tests.
   - See bug 4.
5. **`usb-numbers-2`** (line 40a; J): `DUMP` was already 18. Its comment replaced ours.
6. **`i219-1`** (line 41; K): rows only. See bug 5.
7. **`rtl8168-1`** (line 42; K).
   - **`programs.rs`:** `i219` and `rtl8168` both, in both lists.
   - **`devices`:** both drivers in the table and in the tests.
   - **`init.rs`:** `driver_of` has all three arms (e1000, i219, rtl8168), with one comment naming the three.
   - **`libc/Cargo.lock`:** gains `rtl8168`, which `devices` now needs. It is in its own commit.
8. **`security-1`** (line 43): a journal only. The commit's subject says line 43.
9. **`devices-install`** (order.md's batch 17; not a line of devices.md): a journal, and K12's row in `docs/items/mak-wsl.md`. The row is kept as `boot-install` (entry 257) left it, because K12 was built after devices-install's note ("not built, waits for K134"). A sentence says so. The commit's subject wrongly calls it line 44.
10. **`k79-a64-spread-1`** (line 44).
    - **`aarch64-pci-test.sh`:** the machine has our SMMU (`$GIC_MACHINE$SMMU_MACHINE`) and the line's `-smp` and `SLOTS`.
    - **`smp.rs`:** both sets of tests.
    - **K79's row in `era-15.md`:** merged a letter at a time against the base.
11. **`k79-a64-its-1`** (line 45): K79's row again, the same way.
12. **`k82-hunt-1`** (line 47; M), which brings `k22-a64-tx-1` and `k82-kill-2`.
    - **`arch/mod.rs`:** `console_room` in the x86-64 and AArch64 lists, beside `wire_pci`.
    - **`console.rs`:** `transmit_ready` asks `console_room()`, through our `transmit()`, which keeps `TRANSMIT_ON` right.
    - **`aarch64-test.sh`:** K22's two serial checks, then our `timer_selftests`.
    - **`serial.rs`:** ours split the driver into a `pl011` and an `ns16550` module (RISC-V). K22's change went into the `pl011` module: `Port::start` no longer writes the interrupt mask, which is the kernel's on AArch64.
    - See bug 6.

**Rows:** every row both sides changed was merged by its words. `rowaudit.py` found none left to remake after any step.

**The startup handles** (night-b1's rule):
- **usb:** handles 0 to 7 as before; 8 is `usb.audio.link`, `usb.service`'s ninth grant, in the order usb reads them. The channels to usbnet and usbbt are in the description message, after the buffers (above).
- **usbaudio:** `usbaudio.link`, `usbaudio.card` and `usbaudio.ping.rx`, as 0, 1 and 2, in `usbaudio.service`'s order.
- No other program's reads changed.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **RISC-V and LoongArch would have had no `vsound`.**
   - *Evidence:* vsound-2 put `VSOUND` under `cfg(target_arch = "aarch64")`, but the non-PC `PROGRAMS` list is shared by AArch64, RISC-V and LoongArch. Those two kernels would not have compiled.
   - *Cause:* vsound-2 was written before those two ports.
   - *Fix:* `VSOUND` is built for every CPU but x86-64 (`cfg(not(target_arch = "x86_64"))`), with a comment saying why.
   - *Proof:* the kernel checks clean for all four CPUs.
2. **The `usb` crate did not compile after vsound-2.**
   - *Evidence:* `configure_isoch_out` wrote two endpoint places, `[Some((dci, ring)), None]`, into an array of three.
   - *Cause:* bt-3 made a slot's endpoints three (a radio's event, ACL IN and ACL OUT); `sound-3` was written before that.
   - *Fix:* `[Some((dci, ring)), None, None]`, in its own commit (602d71a6).
   - *Proof:* `usb`'s 121 host tests pass.
3. **usb's `welcome` did not cover every class.**
   - *Evidence:* "non-exhaustive patterns: `ClassOf::Serial`, `ClassOf::Net` and `ClassOf::Bluetooth`".
   - *Cause:* vsound-2's `match` named only the classes it knew.
   - *Fix:* those three get no buffer, as before.
   - *Proof:* `user` checks clean on three CPUs.
4. **watchdog-1's kernel would not compile for RISC-V and LoongArch, and would have called their idle CPUs hung.**
   - *Evidence:* "cannot find `watchdog` in `arch`", then "cannot find function `nmi_others_for_dump` in module `arch::smp`".
   - *Cause:* watchdog-1 came before those ports.
   - *Fix:* both use AArch64's watchdog stubs, by `#[path]`, and get an `nmi_others_for_dump` that answers false. Their `timer_stop_ticks` and `timer_resume_ticks` now call `watchdog::quiet()` and `ticking()`, as x86-64's and AArch64's do. Without these, a CPU idling with its ticks stopped would be found "hung" after 10 s.
   - Also in the same commit: AArch64's `smp.rs` had `stop_others`' first doc line above `nmi_others_for_dump`, a slip in watchdog-1 itself. It is put back.
   - *Proof:* the kernel checks clean for all four CPUs; 586 host tests pass. The boots are `hang64-test` and the RISC-V and LoongArch boots.
5. **The `e1000` crate did not compile after i219-1.**
   - *Evidence:* "missing field `msix_mask` in initializer of `Card<_>`" in `e1000/src/pch.rs`.
   - *Cause:* i219-1 was written before `k79-nic-msix-1`'s field (devices.md K expected this).
   - *Fix:* the I219's `Card` gets `msix_mask: 0`: no MSI-X vectors, the one line, as at its start. In its own commit (bc509972).
   - *Proof:* `e1000`'s 38 host tests pass.
6. **k82-hunt-1's kernel would not compile for RISC-V and LoongArch.**
   - *Cause:* `console.rs`, shared by every CPU, now asks `arch::console_room()`, which only x86-64 and AArch64 had.
   - *Fix:* both get a `console_room` that is `console_empty`: they have no transmit interrupt, as on the PC. Their `pub use` lists name it.
   - Also: x86-64's `mod.rs` had `console_transmit_interrupt`'s doc line above `console_room`, a slip in the line itself. It is put back.
   - *Proof:* the kernel checks clean for all four CPUs.

## Risks

- **`audio-test.sh`'s limit went from 60 s to 90 s**, because the merged test plays and checks more. A slow night could still need more.
- **usb's handles changed.** The order of the description message's handles is new: the buffers, then the channels. init and usb were changed together. An init from before this merge and a usb from after it (or the other way) would not agree. They ship together, so this only matters across a restart from an old disk.
- **The audio driver's wait leaves out its interrupt while the card is in D3hot.** A request wakes it, as before.
- **`rtl8168` has no `Cargo.lock` of its own**, unlike `e1000` and `hda`. Its branch did not add one, and none was added here.
- **Two commit subjects name the wrong devices.md line:** `devices-install`'s says 44, and it has no line there.
- **Not new here:** `usb`'s two test warnings and `aml`'s one are on night-b16 too. The x86-64 `set_energy_saving` warning is the one sched.md expects.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Host tests: 586 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:**

  | Crate | Tests |
  |---|---|
  | `usb` | 121 |
  | `devices` | 71 |
  | `e1000` | 38 |
  | `rtl8168` | 9 |
  | `hda` | 37 |
  | `wav` | 8 |
  | `flac` | 7 |
  | `virtio` | 40 |
  | `protocols` | 44 |
  | `aml` | 16 |

- **The rest:** `make idl` (no change), `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `audio64-test`, `usbaudio64-test`, `aarch64-sound-test`;
  - `sysrq64-test`, `hang64-test`, `crash64-test`;
  - `aarch64-pci-test`, `aarch64-its-test`;
  - `kill64-test`, and the serial-heavy AArch64 boots (`aarch64-test`, `-edit-`, `-keys-`, `-log-`, `-menu-`, `-stall-`, `-trace-`, `-uefi-test`);
  - the RISC-V and LoongArch boots (bugs 1, 4 and 6).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b16`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
