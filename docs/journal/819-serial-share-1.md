# The serial port gets half a tick, not all of it (serial-share-1)

*Journal entry #819 · MaK-WSL, 2026-12-14. On `serial-tick-1`, whose limit it takes away.*

## Why

`serial-tick-1` gave CPU 0 its ticks back in a flood of output, but not its time: COM1's transmit interrupt came again as soon as its handler ended, so threads on CPU 0 hardly ran, and init stopped services that "had not answered".

## What changed

- `console::transmit_ready` adds up the time it takes. At 5 ms since the last tick (a tick is 10) with bytes still queued, it turns the port's interrupt off.
- CPU 0's tick, which never stops, makes the share whole and turns the interrupt on again if anything waits.
- If CPU 0 has nothing else to do, the idle loop does so at once: an idle machine's output is as fast as before.
- A real port at 115200 baud asks every 1.4 ms for some microseconds, and never reaches the share.

## Bugs

1. **A flood of output starved the services on CPU 0.**
   - Evidence: `logcheck flood 65536` (64 MiB, no pauses), two CPUs, KVM, eight boots at once. On `serial-tick-1` init stopped services in all 16 boots, 3 to 30 times each.
   - Cause: above.
   - Fix: the share.
   - Proof: the same 16 boots: no service stopped, none reset. `logcheck` ended in all 16; on `serial-tick-1` the flood's end was seen in 2 of 16 in the 240 s given. `logspace64-test`'s own boot, 16 at once: all passed, nothing dropped.

2. **The last words before a hibernated image is restored were lost** (found by TheJat-WSL's full run, N2, of this branch's first version).
   - Evidence: `hibernate64-test`, boot 3: no `[hibernate] restoring N pages: this boot ends here`, though the restore had worked. Run alone it passed. Here, the test 16 times, 8 at once: 4 failed, each with the resumed kernel's first line beginning in the middle of a line of this boot's (`[hibernate] restoring 11132 pa[hibernate] resumed: ...`).
   - Cause: the kernel's lines are queued for the port's interrupt (console-fast-1), and the restore goes on with interrupts off, over the memory the queue is in. Nothing wrote the queue out first. Before the share an emulated port emptied the queue faster than the next line came, so it was never seen; a real port would have lost the end at any time.
   - Fix: `console::drain()` before interrupts go off, as before a halt and a firmware's power-off. The other ends were looked at and have it, or write polled (a panic, the watchdog); a PC's power program waits 0.2 s after its last line.
   - Proof: the same 16 runs after the fix: none failed, and the line was whole in all.

3. **The boots' keys were typed on while `clib` still ran** (an old fault of the test, met by N2 in `intremap64-test`'s boot behind a bridge).
   - Evidence: `clib was stopped`, and no `cat was stopped`. The `wc`, the `cat` and its Ctrl+C had all been typed to `clib`, which was still making its checks.
   - Cause: nothing after `with programs clib` waited for it, and the next wait was 10 s at most. A busy host took longer.
   - Fix: `~~` (90 s at most) after `clib`, and before the copies of `cprimes`.
   - Proof: `intremap64-test` twice, passed. That shows the new keys work, not that the fault is gone: it needs a busy host, and was not brought about here.

## Limits

- **More of a flood is dropped from the serial line**: 19 to 46 MB of the 64, where `serial-tick-1` dropped up to 11 in the time it had. The log says how much. The system log on the disk is not fed from this queue.
- The line that says a flood is over can be dropped too, with the queue full: in 4 of the 16 boots it was. `logspace64-test` waits for such a line; its flood has pauses, and there it was never lost.
- CPU 0 was without a tick for 0.26 to 0.30 s in 4 of the 16 boots. Not looked into. One way to it is known from the code: a kernel line that finds the queue full writes all 64 KiB of it out, polled, with interrupts off.
- The time is measured inside the handler; taking the interrupt itself is not counted.

## Full test

On TheJat-WSL, 2026-12-14, 17:34 to 19:31Z, of exactly this version (TheTaaJ ad319bf9ec, TheKernel acb461d4b6, TheBootloader 886e433d5d), entry 820 with it: `make test64` passed, none failed. `cargo64-test`, `aarch64-rustc-test`, `aarch64-cargo-test`, `riscv64-disk-test`, `riscv64-pci-test` and `loongarch64-test` passed after it, each asked for by name. Nothing was tried twice.

## Testing note

- No test of its own in `make test64`. By hand: `logcheck flood 65536` typed on a machine with two CPUs; `[init] ... has not answered` must not come.
- `hibernate64-test`: a first line of the resumed kernel's that begins inside another line is bug 2.
- `clib was stopped` in a boot's log is bug 3: the keys ran ahead.
