# An event being written was counted lost by `trace` (trace-read)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Found by `whole-paths`' test64.*

## Bugs

### 1. "1 lost": an event read while it was being written was stepped over

#### Evidence

`trace64-test` failed in `whole-paths`' `make test64` (a branch that does not touch tracing), on 2026-12-04 at 07:49:

```
trace: 1.99 s on 2 CPUs: 4894 events (1 lost)
FAIL: trace did not record two seconds on both CPUs, none lost (log: build/trace64.log)
```

A ring holds 4096 events for each CPU, and `trace` reads every tenth of a second. 4894 events in two seconds on two CPUs is about 120 in a tenth, so the ring could not have come round. Run again (on `whole-paths-check`, at 08:05) it passed: `5727 events (0 lost)`.

#### Cause

`abi::trace`. The kernel takes each event's number from a counter of the CPU's own, then fills the slot, then writes the slot's sequence last and moves `written` up to `number + 1` (`fetch_max`). An interrupt can come between the two steps. Then the interrupt's event, number n + 1, is finished while number n is still being filled, and `written` already says n + 2. The module says so, and `numbers_taken_out_of_order_on_one_cpu_both_arrive` tests it, but only with both events finished before the read.

A read in that moment found slot n not finished (`get` gave `Err(false)`: not written yet). `read` counted it lost and moved `from` past it to n + 2, so event n was never read, though it was whole a microsecond later. The odds are small (an interrupt among thousands of events, and a read in the next few microseconds), so the test passed nearly always.

#### Fix (`kernel/abi/src/trace.rs`, `Trace::read`)

A slot not yet written stops the read of that CPU there: `from` is left at it, and the next read (a tenth of a second later) starts with it. Only a slot that the ring has come round past (`Err(true)`) is lost. A slot the kernel never finishes cannot happen (the kernel fills every number it takes, with nothing between that can stop). Even so, once the ring has come round past it, the next read counts it lost as before, and reading goes on.

#### Proof

New host test `an_event_being_written_is_read_next_time_not_lost`. It writes number 1 without number 0, then reads: nothing comes, 0 lost, `from` is still 0. Then it writes number 0: both come, in order, and nothing is lost. Last, a ring that came round past unread events still counts them.

- With the fix: `abi`'s five trace tests pass.
- With the old `read`: the new test fails, `left: 1, right: 0`. That is the "1 lost" of the failed run.

## Testing note

- `abi::trace`'s host test `an_event_being_written_is_read_next_time_not_lost`; `trace64-test` and `profile64-test` read the rings this way.
