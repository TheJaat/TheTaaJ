# Frames zeroed ahead by idle CPUs (spawn-6, K212 step 4's rest)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `idle-loop-1` (on idle-states-1 and sched-13), for its idle loop. Merge after it.*

## What was asked

My pick after idle-loop-1 (mailbox 103): the rest of K212's step 4, "pages zeroed while CPUs idle". Earlier work, from searching every branch: none. This builds on K69's per-CPU frame caches and K92's zero page. It changes `memory`'s `mm.rs`, which TheJat-WSL was told of in mailbox 103.

## What was done

- **A pool of zeroed frames per CPU** (`kernel64::memory::ahead`, host-tested): `AHEAD` = 32 frames, 128 KiB with 4 KiB pages.
  - It is filled only while programs could still take `MARGIN` = 2048 frames (8 MiB) beyond the kernel's reserve (`worth_zeroing`). When memory is short, the frames are left to whoever asks.
- **The idle loop fills it** (`IdleCpu::work_ahead`, a new step of `Scheduler::idle_round`, after the log's queue). `mm::zero_one_ahead` zeroes one frame per step, with interrupts on and no lock held while zeroing.
  - Between steps the loop passes the same point the log's writing does. An interrupt that wakes a thread is taken there, and the switch with it.
  - So a woken thread waits for one frame's zeroing at most, about 0.4 µs. The input and display path is never held up (K212's rule).
  - A full pool costs nothing: no lock, no work.
- **Page faults take a zeroed frame** (`mm::zeroed_program_frame`): this CPU's pool first, else `program_frame`'s, zeroed there as before. Both fault paths use it: `fill` (a first write, including spawn-4's `.bss`) and `written_at_last` (the zero page written).
- **Counting:** the pools' frames are free memory.
  - `unused_frames` counts them, so the self-tests' leak checks still balance.
  - `mm::free_frames_anywhere` counts the allocator's frames, the CPUs' caches and the pools. The heap self-test now uses it: an idle CPU may move frames from the allocator to its pool between the test's two counts.
- **The measure:** `[selftest] zeroed ahead: {ready} page faults took a frame an idle CPU had zeroed, {own} zeroed their own` (`selftest/user.rs`), from `mm::zero_ahead_counts`.

## What it is worth: measured, and honestly small for small programs

Zeroing one cold 4 KiB frame on this host (MaK-WSL, `memset` over 256 MiB that no cache holds, three rounds) costs **390-425 ns**, or about 2 µs in a first, cold round.
- dchello's start writes 9 new pages since spawn-4, so zeroing ahead saves it about **4 µs of its 3.5-5.2 ms** start. That is under 0.2 %.
- A program that touches many pages saves at most 32 faults' zeroing per idle period on its CPU, about 13 µs. After that its faults zero their own, as before.
- **The cost:** a frame zeroed ahead is cold in the cache. A frame zeroed at the fault leaves its lines in the cache for the program's next writes. This is why Linux dropped zeroing at idle. For some programs the net effect may be nothing, or slightly negative.

So the step is built as asked, small and bounded, and its effect is to be measured at night: the self-test's counts, and `schedbench`'s spawn before and after. If it measures as no gain, it is switched off by setting `AHEAD` to 0, and this entry says so.

## Bugs

None found. One race was avoided in review: the heap self-test's "the frames given back are free" compared the allocator's own count twice. With this change, an idle CPU could take 16 frames into its cache between the two counts and fail it. It now counts free frames wherever they are.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A fault takes a ready frame when its CPU had time. The zeroing is off the faulting program's path. The gain is measured above, and it is small |
| Safe | Every frame given to a program is still zeroed, ahead or at the fault. Nothing a former owner wrote can be seen. The pools never take what a program or the kernel needs (`MARGIN`, bounded at 32 a CPU) |
| Microkernel | In the kernel's own allocator and idle loop. No new call, no policy for programs |
| Portable | The same on both CPUs |
| Never delay the input and display path (K212) | One frame per step, interrupts on, no lock while zeroing. A woken thread runs after that step |

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 378 passed, 3 of them new.
  - `memory::ahead::a_pool_gives_back_what_it_was_given`.
  - `memory::ahead::zeroing_ahead_stops_when_memory_is_short`: at the margin, below the reserve, with no overflow, and when the pool is full.
  - `sched::work_ahead_yields_to_a_woken_thread_at_once`: work ahead runs with interrupts on. A request that comes during step 3 is taken right after it, and the rest is done after.
- `cargo check` of the kernel, x86_64 and AArch64: clean, apart from sched-13's own `set_energy_saving` warning.
- The cost of zeroing (above): a `memset` timing on the host, a scratch program, not kept.

**Boot tests for the night:**
- `boot64-test` and `aarch64-test`: the self-tests' leak checks (`processes leaked frames`, `IPC leaked frames`) with the pools counted, and the heap test. Their logs carry the new `zeroed ahead` line: the numbers to read.
- `schedbench64-test`: spawn times, compared with idle-loop-1's.
- `smp64-test`, `aarch64-smp-test`, `protect64-test`: wake-ups with work ahead in the idle loop.
- `swap64-test` and `aarch64-swap-test` (memory short, reclaim and swap): the pools stop filling below the margin.
