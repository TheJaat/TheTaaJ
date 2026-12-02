# K191's last part: `poll` and `select` wait to the nanosecond

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. A group of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged). Stacked on `devices-audio-2`.*

## Why

**What K24 and K191 did already:**
- K24 (entry 128) gave the kernel a one-shot timer.
- K191's earlier steps used it for sleeps (SLEEP_UNTIL), futexes (FUTEX_WAIT_NS), and so condition variables and semaphores (entry 253), and POSIX timers (entry NNN of `sched-2`).

**What was left:** a wait on handles - OBJECT_WAIT_UNTIL and OBJECT_WAIT_FOR - still ended on a tick. `poll` and `select` wait that way, so a 2 ms timeout was the next tick: 10 ms, or up to 20.

## What changed

- **A new call, `OBJECT_WAIT_FOR_NS` (60):** OBJECT_WAIT_FOR with its deadline in nanoseconds of the monotonic clock (0: none), as FUTEX_WAIT_NS has.
- **One body for every wait (`ipc::wait_for`):** it now takes its deadline in nanoseconds. The tick-based calls turn their tick into its nanosecond (`threads::tick_ns`, now public) and behave exactly as before.
- **`taaj::object_wait_for_or_signal_ns`.**
- **libc's `poll` and `select`:** they wait on the clock to the nanosecond - OBJECT_WAIT_FOR_NS, or SLEEP_UNTIL when there is nothing to wait on. `wake_tick` is gone. A descriptor another thread is reading is still looked at again a tick later, now one tick's nanoseconds later.

## How I checked it

- **`clib` (in `boot64-test`, and the AArch64 boots that run it):** `poll` with a 2 ms timeout on an empty pipe, ten times.
  - It returns nothing, and never takes under 2 ms.
  - The least of the ten takes under 6 ms (it was a tick: 10 ms or more). `boot64-test`: `clib: poll(2 ms) took 2059 us at least, of ten`; `library: 240 checks, all passed`.
- The old waits are untouched in what they do: every test that waits on handles with a tick deadline (the drivers, the shell, the network) runs through the same body.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

None found.

## What is still missing

K191 is done. `channel_call`'s deadline (K61) is still a tick; nothing that needs it finer has asked.

## Testing note

`clib: poll(2 ms) took N us at least, of ten` in the boot logs: a 2 ms `poll` waited to the nanosecond (K191), not to the tick.
