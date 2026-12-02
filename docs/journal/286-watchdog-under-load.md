# K?-watchdog-under-load: a memory object was zeroed with interrupts off

*Journal entry #286 · MaK-WSL/sched, 2026-12-02. K?-watchdog-under-load, opened by entry 285. The kernel now says when CPU 0 goes a quarter second without a tick; the first such line found the cause; one fix in TheKernel, measured against the kernel without it.*

## The question

Under load a service missed init's watchdog (2 s; `fs` 4 s): `serial` while `bigobj` ran (entry 285), `fs` while tcc compiled (entry 283's night test). Two possible causes:
- the host did not run the emulated machine for 2 s, so nothing in it could answer (then the watchdog should count the machine's time, not the host's);
- the machine ran, but something inside it kept the service from running.

## The measurement

CPU 0 never stops its 10 ms ticks (K72: it keeps the time for every CPU). So a gap between two of its ticks means it did not run, or ran with interrupts off. `interrupts::timer_tick` now remembers the tick count of the last interrupt, and when the next one comes more than `HZ / 4` ticks later it says so in the log: `[clock] CPU 0 had no tick for N ms`. One line per long gap; nothing on a healthy machine.

## What it found

The first run, alone on a quiet machine:

```
taaj:/> bigobj
[init] started bigobj for the shell, from a file
[clock] CPU 0 had no tick for 1470 ms
bigobj: 1536 MiB made in 1464 ms, mapped in 4142 us, ...
```

Making `bigobj`'s object took as long as CPU 0's gap. `MemoryObject::new` took the object's frames inside `mm::with_frames`, and zeroed each one there too. The frame allocator's lock is an `IrqLock`: interrupts are off while it is held. Zeroing 1.5 GiB took 1.46 s. In that time CPU 0 took no tick, woke no sleeper, wrote no queued output, and every other CPU wanting a frame (any page fault) waited on the lock. On a quiet machine 1.5 s fits inside the 2 s limit. Beside 12 busy loops it took 2-3 s, and a service init pinged then could not answer.

So it is the second cause: the machine ran, but its own kernel held it still. The watchdog's limit stays in the host's seconds; nothing in it was wrong.

## The fix

TheKernel `kernel64/src/memory_object.rs`, `MemoryObject::new`: the frames are taken under the lock (quick: no copying), and zeroed after it, with interrupts on. Nobody else can see the frames yet: the object is not in any handle table until `memory_create` puts it there. If taking frames fails part-way, the object is dropped and gives back what it had, as before.

## What was measured

`aarch64-bigmem-test` and `aarch64-tcc-test`, each run under the test64 lock, timed inside it. A = the "no tick" line only (TheKernel `bbb6d63`); B = that and the fix (`547c431`). Runs alternated A, B. "Load" is 12 busy loops on the host's 12 threads.

| run | kernel | gaps (ms) | `bigobj` made in | silent services | result | took |
|---|---|---|---|---|---|---|
| quiet 1 | A | 760 | 753 ms | 0 | pass | 168 s |
| quiet 1 | B | - | 395 ms | 0 | pass | 149 s |
| quiet 2 | A | 450 | 457 ms | 0 | pass | 153 s |
| quiet 2 | B | 390 (bigmem's end, not `bigobj`) | 535 ms | 0 | pass | 190 s |
| load 1 | A | - | (not reached) | 0 | **fail**: boot self-test panic, see below | 402 s |
| load 1 | B | - | 1989 ms | 0 | pass | 450 s |
| load 2 | A | 1940, 280, 280 | 1946 ms | 0 | pass | 458 s |
| load 2 | B | - | 2344 ms | 0 | pass | 549 s |
| load 3 | A | 560, 390, 370, **2970**, 370 | 2987 ms | **1** | **fail** | 702 s |
| load 3 | B | - | 2226 ms | 0 | pass | 629 s |

- **A:** a gap the length of `bigobj`'s making in every run that reached it (4 of 4), up to 2970 ms, and one service killed by the watchdog.
- **B:** no gap at `bigobj` in 5 runs, though making the object still took up to 2.3 s under load: those seconds now pass with interrupts on, and nothing else notices. No silent service, every run passed.
- The 280 ms gaps on A came as the shell started `tcc3`: starting a program makes memory objects too. None on B.
- One gap was left on B: 390 ms, once, near bigmem's end (after its 60 threads ended), and not under load. Freeing frames is the same pattern (`Drop for MemoryObject` frees every frame under the lock); not fixed here, as one sighting is not a measurement. Watched in the night tests.

## Bugs

**1. A memory object's frames were zeroed with interrupts off** (above). Evidence: `CPU 0 had no tick for 1470 ms` beside `1536 MiB made in 1464 ms`; the table. Cause: the zeroing inside `mm::with_frames`, an `IrqLock`. Fix: zeroed after it. Proof: B's runs above.

**2. Probably K?-blk-stall's cause too.** `blk has not answered` (entries 264, 283) came while bigmem ran, and `bigobj` runs in bigmem. Entry 285 saw no `blk` stall on main in 7 runs, but a `serial` one under load. The same gap would stall whichever service init pinged in it. K?-blk-stall stays watched until 2026-12-09 as planned. With this fix in, a `blk` stall after it would be a new cause.

**3. A boot self-test failed under load:** `yield did not hand over the CPU` (`selftest.rs:280`) on kernel A, load run 1, before bigmem started. It is a timing check on a host with every thread busy: the same family as `aarch64-test`'s 35 ms tick checks (entry 283). Not caused by this branch, and not fixed here. Added to K?-watchdog-under-load's row as still open.

**4. A test stopped only at its top left the test64 lock held for 30 minutes.** I stopped my first experiment with `pkill -f` on its script and `kill` on `make`. `tcc-test.sh`, its boot slots, `serial-type.py` and QEMU went on running, holding the lock's file open. The next experiment waited 30 minutes for it, and nothing said why; `lsof /tmp/taaj-test64.lock` showed the holders. Rule from now on (in `docs/testing-notes.md` by this entry's testing note): stop a test by its process group (`kill -- -PGID`), then check `lsof /tmp/taaj-test64.lock` is empty before starting the next.

## What is still missing

- The 390 ms gap at bigmem's end: if the night tests show it again, free frames in batches, letting the lock go between them.
- K?-watchdog-under-load stays open for the timing self-tests under load (`yield did not hand over the CPU`, the 35 ms tick checks, `aarch64-thread-test`).

## How I checked it

The table above (a scratch script, run under the test64 lock in MaK-WSL/sched's tree, 09:37-10:43). `cargo check` for AArch64. This branch's night test. PROOF

## Testing note

A new kernel log line, `[clock] CPU 0 had no tick for N ms`: CPU 0 went more than 250 ms without a timer interrupt. In a log beside `has not answered`, it says the machine (or CPU 0) stood still, and the lines before it say what was running. To stop a test by hand: kill its process group, not just its script, and check `lsof /tmp/taaj-test64.lock` is empty afterwards: a left-over test script holds the lock, and the next test waits for it without a word.
