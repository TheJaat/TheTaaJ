# An event being written was counted lost by `trace`; the kill test's kills landed in logd's writes (trace-read)

*Journal entry #345 · MaK-WSL/sched, 2026-12-04. Bug 1 found by `whole-paths`' test64, bug 2 by this branch's own.*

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

### 2. `kill64-test`: the kill meant for killcheck landed in logd's write

#### Evidence

This branch's `make test64`, 2026-12-04 08:25, the NVMe machine of `kill64-test`:

```
[shell] ran "disk crash at 0"
[shell] line: "with files killcheck write a 12" (process 61)
[nvme] dying mid-write, as asked: 4 of 8 sectors from sector 0 written
[process] 49 "nvme" killed: page fault
[init] nvme ended with code -1000 - restarting it
[fs] cannot write the disk: the disk failed, or the file system on it is damaged; 2 requests answered with that, and ending
run: killcheck the disk failed, or the file system on it is damaged
...
FAIL: nvme: set a: the files read back are not all as written
```

The driver died *before* `killcheck` was started. On the three other disks of the same run, `[init] started killcheck` came first, and the kill landed in its writes. Nothing was written wrongly: set a was never written at all.

#### Cause

`disk crash at 0` kills the driver in the next write to sector 0, the superblock's first slot, which every commit of TaajFS writes in turn with the other. The test meant that write to be `killcheck`'s. But `logd` appends `/var/log/system.log` whenever the log has been quiet for a moment (entry 163), and each command typed logs lines - so its commit may come first. The test's own notes say this about `disk crash 17` (K?-kill-points, entry 174), and changed the superblock's kills to "at a place" for it; but a place is anyone's too.

On this boot the NVMe machine was slow (the twelve crash reports from the boot's self-tests were written until just before), and `logd`'s commit came first. `fs` ends when the disk fails a write, as it should, and init restarts it. But `killcheck` was being started at that moment, from a file on the disk: init's read of it was answered "the disk failed", and the start failed.

The run also shows that the kills seldom landed in `killcheck`'s writes even when the test passed. "1 tried again" or "0 tried again" was the usual count: the other kills went into `logd`'s writes.

#### Fix (`kernel/kernel64/scripts/kill-test.sh`)

Before the disk sets, the test types `service stop auditd`, then `service stop logd`. These are the services that write on their own. auditd goes first: init sends auditd a record of each stop, and auditd writes it when it gets to it. With auditd gone, logd's stop writes nothing. After that, `killcheck` is the only one writing.

Not changed: a program started at the moment `fs` restarts still fails to start ("the disk failed"). That is a true answer - the disk did fail that request - and the shell says so.

#### Proof

`kill64-test` with the change: passed. All four disks: `killed mid-write 3 times and restarted; 36 writes acked, 3 tried again; all on the disk as written`. Every kill now lands in `killcheck`'s writes (3 tried again, where it was 0 or 1). The test checks what it was written to check.

### 3. `audio64-test`: the second beep started after the first had ended (found by the night test, 2026-12-06)

#### Evidence

The night test of 2026-12-06 failed `audio64-test` on trace-read's first try and again on its retry: `the driver played 88200 52920 44096 529200 52920 88200 bytes, not 88200 52920 44096 529200 88200`. In the log, the 3-second beep's stream started, then `[audio] played 529200 bytes`, and only after that `[mixer] stream 6: 44100 Hz, 2 channel(s)` for `beep 1000 300`, without "with others playing". The two beeps were never mixed. sched-6's run an hour earlier had passed the same test.

#### Cause

The test, not this branch: trace-read changes only `abi::trace` and the kill test. The test typed `beep 440 3000 &`, waited for the line to run, then typed `beep 1000 300` and Enter. Each of those 14 keys goes through QEMU's monitor, with a wait after each. That took most of the 3 seconds whenever it ran, and on a slower night (the machine had just restarted, and test64's other boots were running) it took all of them. The second beep then started after the first had finished and played alone.

#### Fix (`kernel/kernel64/scripts/audio-test.sh`)

Both beeps are typed as one line: `beep 440 3000 & beep 1000 300`. The shell starts the second a few milliseconds after the first, whatever the typing speed. The expected bytes, the mixing check and the recording's tones are unchanged.

#### Proof

`make audio64-test` with the change: passed (01:45). The log shows `ran "beep 440 3000 & beep 1000 300"`, `stream 6: 44100 Hz, 2 channel(s), with others playing`, and the bytes 88200 52920 44096 529200 88200. The night test's next try.

## Testing note

- `abi::trace`'s host test `an_event_being_written_is_read_next_time_not_lost`; `trace64-test` and `profile64-test` read the rings this way.
- `kill64-test` stops `auditd` and `logd` before its disk sets: each disk's summary should say "3 tried again".
