# s3-perf-1: after an S3 wake each CPU's speed is written again - the governor forgets the P-state its wake reset (K18); the screen after a wake on QEMU's VGA, found dark, proposed for init

## Why

s3-msrs-1's journal left one register to this step: IA32_PERF_CTL, the P-state the kernel's governor writes (K157's P-states, `kernel64::perf::governor`). An S3 wake resets it on every CPU, as it resets HWP's request (which s3-msrs-1 put back). K18's plan step 4, the display after a wake, was asked for in the same item.

## What changed (TheKernel)

- `perf::Governor::forget(cpu)`: the entry the governor last wrote for `cpu` is taken as not written (NONE). The window and the table are kept, so the next window's end writes the governor's choice whatever it is. Returns whether an entry had been written.
- `arch/x86_64/suspend.rs`'s `mend_msrs` (s3-msrs-1's after-the-wake step, each CPU, interrupts off, before it runs a thread): after `energies::apply_again`, `GOVERNOR.forget(cpu)`; if something had been written, the CPU's residency counts no entry until the next write - as when a table is taken away (`Change::Stop`).
- Base: `s3-msrs-1`, not `s3-steps-1` as the item first said: the fix is the kernel's alone (power hands the table to the kernel once, `taaj::perf_states`; the kernel's governor writes the register at the CPU's tick), and it belongs beside s3-msrs-1's HWP line.

## Bugs

**1. After every S3 wake a CPU stayed at the speed the wake left it.**
- *Evidence:* by reading. `threads::choose_speed` writes IA32_PERF_CTL only for `Change::To`, and `Governor::decide` returns that only when the chosen index differs from `written` (`if index == written { return None; }`). Nothing touched `written` across a suspend. The wake resets IA32_PERF_CTL to the firmware's value, often the slowest or the fastest ratio.
- *Cause:* the governor's record of the register outlived the register. On a quiet machine the choice stays the slowest entry, which `written` already holds, so it is never written again: the CPU runs at whatever speed the reset left. If that is the fastest, the saver profile on battery stops saving. If it is the slowest, the machine is slow until the load moves the choice.
- *Fix:* `forget` at the wake, in s3-msrs-1's per-CPU step: the next window writes the choice again.
- *Proof:* host test `a_speed_reset_behind_its_back_is_written_again`. An idle CPU is set to the slowest entry and not written again. After `forget` the same entry is written once at the next window's end, and then only changes again. Replacing the `forget` with nothing fails it ("left: None, right: Some(To { index: 4 ...})"). The real register can be seen only on the real PC: QEMU has no EIST, and under KVM a hypervisor means no table (perf.rs).

**2. Found, not fixed here: on QEMU's standard VGA (bochs) the screen stays dark after an S3 wake.**
- *Evidence:* by reading. After S3, init restarts every driver with a device (`restart_after_resume(.., true)`), and what uses them. A restarted `gpu` (virtio-gpu) sets its resources and scanout again at its start, so the screen comes back. A restarted `bochs` reads `dispi.current()`, finds no mode (QEMU's wake is a reset, and the DISPI registers are cleared by it; SeaBIOS does not run the VGA ROM again on a resume), says "no mode set by the firmware" and sets none. Meanwhile init restarts the display on `screen_now`, the old description, and it draws into video memory that nothing shows.
- *Cause:* the mode the machine had is known only to init (`screen_now`). bochs is given its device, its request channel and the way to init, but nothing that says what the screen was. Its registers forget it at the reset.
- *Proposal (init's, TheJat-WSL's file):* after the S3 restart, when the screen is bochs's, init asks bochs on its request channel for `screen_now`'s `WIDTHxHEIGHT`, as `mode` does, before it starts the display again. bochs sets it and tells init the framebuffer as for any mode. Init's renewing step then starts the display and the terminal once, on it. Nothing in bochs needs to change.
- On a real PC the firmware's framebuffer after S3 needs the graphics card brought up again (its video BIOS or GOP): that is K217's.

## Tests

- 663 kernel host tests pass (one new); `cargo check` clean for x86_64-unknown-none and aarch64-unknown-none.
- The x86_64 check really compiles suspend.rs: a deliberate type error in the new line failed it with 2 errors, restored.
- The mutation above fails the new test.

## What is still missing

- Init asking bochs for the screen after an S3 wake (bug 2's proposal).
- A suspend64 boot with this branch: no line changes in QEMU (no EIST: `forget` returns false on every CPU there, and nothing is said).
- The real PC: seeing the P-state written again after a wake (K3).

## The goals

A suspend must leave the machine as it was: its guards (s3-msrs-1), and now its speed policy too. The saver profile must keep saving after the lid is opened. Anything the kernel keeps a record of must be forgotten when the hardware forgets it.

## Testing note

suspend64-test (1 and 4 CPUs: unchanged lines; s3-msrs-1's "every CPU's MSRs as before the sleep" still required), smp64-test, power64-test, gui64-test (no display change here), boot64-test. The P-state rewrite itself only on the real PC.
