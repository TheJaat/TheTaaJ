# The serial port gets half a tick, not all of it (serial-share-1)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `serial-tick-1`, whose limit it takes away.*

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

## Limits

- **More of a flood is dropped from the serial line**: 19 to 46 MB of the 64, where `serial-tick-1` dropped up to 11 in the time it had. The log says how much. The system log on the disk is not fed from this queue.
- The line that says a flood is over can be dropped too, with the queue full: in 4 of the 16 boots it was. `logspace64-test` waits for such a line; its flood has pauses, and there it was never lost.
- CPU 0 was without a tick for 0.26 to 0.30 s in 4 of the 16 boots. Not looked into. One way to it is known from the code: a kernel line that finds the queue full writes all 64 KiB of it out, polled, with interrupts off.
- The time is measured inside the handler; taking the interrupt itself is not counted.

## Testing note

- No test of its own in `make test64`. By hand: `logcheck flood 65536` typed on a machine with two CPUs; `[init] ... has not answered` must not come.
- Not yet run: a full `make test64`.
