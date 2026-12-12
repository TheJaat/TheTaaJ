# Kernel lines no longer wait for the serial port (console-fast-1)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) 98d4cab, 71087c2 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10. From `main`; stands alone. The cost was found by Track A (MaK-WSL/sched): a kernel console line cost its caller ~0.1 ms under KVM, ~3 ms with lines queued.*


> **Author name, to fix at merge (2026-12-10):** this branch's TheKernel commit(s) 98d4cab and 71087c2 carry the author `TheJat`, not `The-Jat` (rule 3). The worktree's fresh submodule clone had no local `user.name`, so it used the global one. The email is the usual one. Not force-pushed: whether to re-author them at merge or to rewrite the branch is the user's decision. All six such commits: 98d4cab, 71087c2 (console-fast-1), a9f8649 (tsc-2), 29709f0 (tsc-3), 42bc319 (k14-prt-1), eef0ad7 (k80-nvme-1).

## Why

Every `kprintln!` wrote its line to COM1 by polling, with interrupts off: a status read and an `out` per byte. Under KVM each one is an exit to QEMU. Before writing, it also wrote out all queued program output, polled. A kernel line therefore cost its caller its own length in exits, plus everything queued ahead of it.

## What changed

- **Kernel lines are queued once COM1's transmit interrupt is routed** (`console::print`, a new `Queued` writer). They join the same queue as programs' output (K22), in order with it. The interrupt writes them, a FIFO at a time. Before that point, and on AArch64 (no transmit interrupt for the kernel), lines are still written at once.
- **Nothing is lost**:
  - **At a panic or any stop:** `break_lock` sets STOPPING, and from then on `print` writes out the whole queue polled, then its own words polled. This is the same synchronous, polled path as before.
  - **When the queue is full:** a kernel line writes the queue out polled first, so it is never dropped the way programs' output can be in a flood.
  - **Before a deliberate halt or reset:** the kernel drains the queue (`console::drain`), because no interrupt will come to write it. These are "no programs can run - halting" and the `fault-panic` test's reset.
- **The transmit interrupt is not re-armed for every line:** `kick` writes the interrupt-enable register only when the interrupt is off. The new `TRANSMIT_ON` flag remembers its state. Before, every line cost one more exit here.
- **Polled writing uses the FIFO** (`serial::write_bytes`): one status read per 16 bytes, not one per byte.
- **A selftest times it** (`selftest::console_cost`, every boot). It times eight kernel lines, then one behind 2 KiB of queued program output, both with interrupts off so that the port's own interrupts are not counted. It also times one polled line (the panic path, `console::write_polled`). Its log line is `[selftest] console: a kernel line took N us on its own (of 8), N us behind 2 KiB queued; N us polled`.

## How I checked it

KVM, this PC, three boots each, `tools/boot-timeline.py build/image64.iso --accel kvm`, under the test lock. The "before" numbers come from the same selftest with the fix set aside.

| | a kernel line, on its own | behind 2 KiB queued | polled (72 bytes) | boot to `[shell] ready` |
|---|---|---|---|---|
| before | 917, 886, 897 µs | 847, 880, 871 µs | 1024, 1021, 1061 µs | 6.25, 6.17, 6.26 s |
| after | 0, 21, 44 µs | 0, 0, 0 µs | 710, 963, 1273 µs | 6.22, 6.23, 6.25 s |

Notes on the numbers:

- **The caller's cost** fell from ~0.9 ms to under 50 µs. The remaining tens of µs are waits for the console lock while the interrupt, on another CPU, fills the FIFO (up to 16 `out`s).
- **Behind a queue**, a line costs its caller nothing. The first measurement, with interrupts left on, saw 24 ms once: the polled flush of the queue.
- **Boot time is unchanged.** The bytes still cost the same once written; they are written by the interrupt instead of the caller.
- **The polled path** is noisy and about as before: one status read per FIFO instead of per byte did not show.
- Regression tests: see "Tests" below.

## Tests

- KVM, under the test lock: `make boot64-test smp64-test fault64-test crash64-test log64-test` passed. `crash64-test` is the panic's last words, found in the next boot's log. `fault64-test` is every fault's report on the serial port and the screen.
- TCG, as The-Jat runs: `make boot64-test TAAJ_ACCEL=tcg` passed.

## Bugs

1. **A kernel line cost its caller ~1 ms under KVM, with interrupts off** (found by Track A).
   - *Evidence:* the selftest above, 886-917 µs a line before.
   - *Cause:* each byte was polled out, as a status read and an `out`, each a VM exit (~7 µs each here). Everything queued before the line was written out first, the same way.
   - *Fix:* the line is queued, and the transmit interrupt writes it.
   - *Proof:* 0-44 µs after, with the panic path unchanged.

## Tried, and not kept

- **`rep outsb`, one string `out` per FIFO.** It was meant to be one exit per 16 bytes. Under this KVM it is not: the polled line took 949-1300 µs, no better than one `out` per byte. KVM emulates the string instruction a byte at a time, each byte one trip to QEMU. Plain `out`s are kept: simpler, and the same on real hardware.

## What is still missing

- **A cheaper device.** Under QEMU every byte to a 16550 costs one exit, whoever writes it. Only a device that takes a buffer at once would cut the total:
  - **virtio-console** (one notification per buffer) needs a kernel-side virtio driver early in boot. That is a branch of its own.
  - **The debugcon port (0xE9)** costs one exit per byte too, so it was not added: it would only save the status reads.
- **Lock contention with the interrupt:** the interrupt holds the console lock while it fills the FIFO, so a line on another CPU can wait up to ~100 µs. Taking the bytes under the lock and writing them after would remove that wait. But then a polled writer could slip in between, and the order could be lost.
- **"Lost" interrupts asked again:** after this change the selftest's serial line reports 5-6 "lost ones asked again" (0 before). These are mostly not lost: the idle loop sees bytes waiting and the FIFO empty in the moment before a pending interrupt arrives, and asks again (two register writes). This is harmless, and the line still went out whole.

## Testing note

Copied from this entry's "How I checked it" and "Tests" above, so that `docs/testing-notes.md` has it:

KVM, this PC, three boots each, `tools/boot-timeline.py build/image64.iso --accel kvm`, under the test lock. The "before" numbers come from the same selftest with the fix set aside.

| | a kernel line, on its own | behind 2 KiB queued | polled (72 bytes) | boot to `[shell] ready` |
|---|---|---|---|---|
| before | 917, 886, 897 µs | 847, 880, 871 µs | 1024, 1021, 1061 µs | 6.25, 6.17, 6.26 s |
| after | 0, 21, 44 µs | 0, 0, 0 µs | 710, 963, 1273 µs | 6.22, 6.23, 6.25 s |

Notes on the numbers:

- **The caller's cost** fell from ~0.9 ms to under 50 µs. The remaining tens of µs are waits for the console lock while the interrupt, on another CPU, fills the FIFO (up to 16 `out`s).
- **Behind a queue**, a line costs its caller nothing. The first measurement, with interrupts left on, saw 24 ms once: the polled flush of the queue.
- **Boot time is unchanged.** The bytes still cost the same once written; they are written by the interrupt instead of the caller.
- **The polled path** is noisy and about as before: one status read per FIFO instead of per byte did not show.
- Regression tests: see "Tests" below.

- KVM, under the test lock: `make boot64-test smp64-test fault64-test crash64-test log64-test` passed. `crash64-test` is the panic's last words, found in the next boot's log. `fault64-test` is every fault's report on the serial port and the screen.
- TCG, as The-Jat runs: `make boot64-test TAAJ_ACCEL=tcg` passed.
