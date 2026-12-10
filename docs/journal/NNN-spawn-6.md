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

## Off by default (the coordinator, 2026-12-10)

Given a gain under 0.2 %, the cache cost Linux found, and that this changes the memory lane's `mm.rs`, it ships **off**.
- `ahead::AHEAD` is 0 unless the kernel is built with the new `zero-ahead` feature (`kernel64/Cargo.toml`).
- With 0, the fault path does not even take the pool's lock (`if AHEAD > 0`), and `zero_one_ahead` returns at once. The behaviour is exactly as before this branch, and the self-test says `zeroed ahead: off`.
- **The night decides:** `make schedbench64-test KERNEL64_FEATURES=zero-ahead` beside the plain `schedbench64-test`, and the `zeroed ahead` line of that boot's self-test. It is turned on only if spawn times improve measurably. That decision, either way, goes in this entry.
- If TheJat-WSL objects to the `mm.rs` change (mailbox 103), the branch is dropped, not pushed on.

**TheJat-WSL's answer (mailbox 20): yes, merge it as it is (AHEAD 0), but close one gap before AHEAD is ever on.** Under memory pressure, the pools' frames were not handed back:
- `zeroed_program_frame` took only its own CPU's pool, then fell to `program_frame()`, which cannot reach other CPUs' pools.
- Kernel allocations could not use the pools at all.
- `free_frames_anywhere` counted memory the allocator could not have.

The fix:
- **Pools as a last resort** (`ahead::program_frame`). A program's frame comes from this CPU's pool, else from the allocator (zeroed there), else from **any other CPU's pool**. With the allocator down to its reserve, every frame zeroed ahead is still a program's to have.
- **Given back when short** (`ahead::short_of_frames`, `give_back`; mm's `with_frames`). Every frame request first checks whether the allocator has fewer than `reserve + GIVE_BACK` free frames. `GIVE_BACK` is half of `MARGIN`, 1024 frames. If it does, and frames are pooled, every pool's frames go back to the free list. The kernel's allocations then have them too.
  - Pools are filled only above `reserve + MARGIN`. The gap between the two points stops a pool being filled and emptied in turns at one count.
  - With AHEAD at 0, `with_frames` does not even load the count, because `AHEAD > 0` is a constant.
- **No deadlock.** The give-back skips a pool whose lock is held (the new `IrqLock::try_lock`). `zero_one_ahead` asks the allocator with its own pool's lock held, so a give-back started inside it skips that pool. That pool goes at the next look.
- **What is left:** an allocation that takes memory from above `reserve + GIVE_BACK` to below the reserve in one call can fail once, before the next call gives back. One call can drop it that far only by being a contiguous allocation of more than 1024 frames. The next call then finds the frames back.
- **Not this branch's:** K69's per-CPU caches of unzeroed frames (16 per CPU, `CPU_CACHES`) have the same shape, and other CPUs cannot reach them. That was already so before spawn-6 (`program_frame`). It is written down for the memory lane, not changed here.

## Bugs

1. **Frames zeroed ahead were out of reach under memory pressure** (TheJat-WSL's review, mailbox 20).
   - **Evidence:** the code, read. A program fault on a CPU with an empty pool, with the allocator at its reserve, got None while other CPUs' pools held up to 32 frames each. Kernel allocations never saw them.
   - **Cause:** the pools were reached only by their own CPU's faults.
   - **Fix:** the last-resort take from any pool, and the give-back below `reserve + GIVE_BACK` (above).
   - **Proof:** the host tests `every_pooled_frame_is_handed_out_when_memory_runs_out` and `short_of_frames_every_pool_goes_back`.

   With AHEAD at 0 this never happened, since the pools hold none.

One race was avoided in review: the heap self-test's "the frames given back are free" compared the allocator's own count twice. With this change, an idle CPU could take 16 frames into its cache between the two counts and fail it. It now counts free frames wherever they are.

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
- `cargo test --lib` (kernel64, the host's triple), built both ways (plain, and `--features zero-ahead`): 379 passed each, 4 of them new. After the give-back fix: 381, with 2 more new (`every_pooled_frame_is_handed_out_when_memory_runs_out`: three CPUs' full pools and an allocator at its reserve, all 12 frames handed out to one CPU, none twice, and a fresh frame taken before another CPU's pool; `short_of_frames_every_pool_goes_back`: the threshold, a busy pool skipped then given back). `cargo check --release` x86_64 and AArch64, both ways: clean, apart from the base's own `set_energy_saving` warning. `memory::ahead::off_by_default` checks that the plain build's pool holds none and never zeroes.
  - `memory::ahead::a_pool_gives_back_what_it_was_given`.
  - `memory::ahead::zeroing_ahead_stops_when_memory_is_short`: at the margin, below the reserve, with no overflow, and when the pool is full.
  - `sched::work_ahead_yields_to_a_woken_thread_at_once`: work ahead runs with interrupts on. A request that comes during step 3 is taken right after it, and the rest is done after.
- `cargo check` of the kernel, x86_64 and AArch64, both ways: clean, apart from sched-13's own `set_energy_saving` warning.
- The cost of zeroing (above): a `memset` timing on the host, a scratch program, not kept.

**Boot tests for the night:**
- `boot64-test` and `aarch64-test`: the self-tests' leak checks (`processes leaked frames`, `IPC leaked frames`) with the pools counted, and the heap test. Their logs carry the new `zeroed ahead` line: the numbers to read.
- `schedbench64-test`, plain and with `KERNEL64_FEATURES=zero-ahead`: spawn times both ways. This decides whether it is turned on.
- `smp64-test`, `aarch64-smp-test`, `protect64-test`: wake-ups with work ahead in the idle loop.
- `swap64-test` and `aarch64-swap-test` (memory short, reclaim and swap): the pools stop filling below the margin.
