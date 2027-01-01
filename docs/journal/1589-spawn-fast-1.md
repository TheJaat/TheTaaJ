# spawn-fast-1: getpid, the clock and program starts made fast - a kept pid, a time page, one look on the way back, checked images kept by digest

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2; TheKernel 6ac05e4d). TheKernel: abi (lib.rs: call::TIME_PAGE 117, call::LAST; the new timepage.rs), kernel64 (clock.rs, main.rs, mm.rs, process.rs, slew.rs, syscall.rs, threads.rs, the new timepage.rs; scripts/suspend-test.sh). TheTaaJ: pkg (the new verified.rs), user (lib.rs, images.rs, signed.rs, bin/fuzz.rs's comment), libc (spawn.rs), bench (taajbench.c, report.py, README.md). No IDL protocol changed: system calls are abi's, not idl/'s, so idl/abi.lock is as it was.*

## Why

bench-1 (TheTaaJ e14112dca) measured TheTaaJ against Linux on one QEMU machine. Two rows stood out among the small ones: `getpid` 3.2 times Linux's (129 against 40 ns) and `posix_spawnp` + `waitpid` 4.6 times (1782 against 386 us). The user's order: faster than the other systems, taking the best of what they do. Every number below is from bench-1's own harness (`bench/run.py`, the same QEMU line), under the perf lock, with no other QEMU running during a counted step.

## Where the time went (measured before anything changed)

### getpid

`getpid()` in libc called `taaj::process_id()`, which made the PROCESS_ID system call every time (musl does the same; glibc kept the pid from 2.3 to 2.24, then stopped because of fork and clone in threads). A system call there, timed with RDTSC around each step of the kernel's path (a temporary patch, not kept; 524288 calls; counts in cycles at 3.072 GHz, the RDTSC pair itself about 20):

| step | cycles |
|---|---|
| `syscall` to the handler: SWAPGS, the K94 split tables' check (off on this CPU: no CR3 switch), 18 pushes | not timed apart; the floor |
| `debug::call_begins` (K262: the frame for a debugger) | 45-50 |
| interrupts on, then `set_signal_entry(false)` (its own interrupts off and on) | 62-92 |
| `tracing::point` (off: one load) | 21 |
| the Spectre v1 index mask and `allocates` | 21 |
| PROCESS_ID itself: `process::current()` clones the process's `Arc` (a locked add on a line all its threads share) and drops it | 73-93 |
| `trim_heap` + `reclaim::run` (nothing to do) | about 23 |
| `preempt_if_asked` | 69-113 |
| `throttle_if_spent` | 47-68 |
| `stop_if_killed` | 48-67 |
| interrupts off, `tracing::point` | 40-48 |
| `call_ends` | 41-49 |
| `signals::deliver_pending` (`takes_signals`, then the pending bits: each its own interrupts off and on) | 56-76 |
| `debug::after_syscall`, `steps_from` (one load each) | 23 |
| back: 18 pops, VERW only with TAAJ_CLEAR_BUFFERS (this CPU says MDS_NO: off), SYSRETQ | the floor |

So the C path was a chain of small checks, most of them taking interrupts off and on again (PUSHF, CLI, POPF) to read one flag of the running thread, and nearly all of them finding nothing to do.

The deliberate mitigations, and what they cost here: eIBRS is set once at boot (no per-call MSR write); IBPB is written at every switch between programs (`threads::switch`), never on a system call that does not switch - so not in getpid, and in a spawn only at the switches to and from the child; no retpolines (eIBRS); VERW only where the CPU needs it (K110: TAAJ_CLEAR_BUFFERS, off on an MDS_NO CPU); the split tables (K94) only where the CPU is open to Meltdown (off here). None of them was dropped or changed.

### clock_gettime

The same system call path (CLOCK), about the same cost as getpid's system call - bench-1 had no row for it; added here.

### A program's start

`taajbench spawn` starts /system/bin/taajbench ("exit") 200 times. With TAAJ_SPAWN_TIMES (libc's own timings, k212) and a temporary patch timing images.rs's parts, medians of one start, microseconds:

| part | us |
|---|---|
| the search: stats of /, /bin, /system/bin | 35 |
| `image_with`: STAT 15, the local cache (only for a TaajFS volume) and the file service's shared image (MAP: refused for the packages store, remembered) 1, **READ of the whole 472 KB file into a new object, then SEAL**: 845-1400 | 1096 |
| `signed::package`: GRANTS read from /system, **SHA-256 of the whole image** (SHA-NI) and the compare, the manifest's names | 200-260 |
| `services().list()` and `prepared()` (the header) | 33 + 12 |
| `package_registry`: **the registry's List asked again** (the same answer `start` had just had), a Narrow, its audit and log line | 80-600 |
| init's answer (init's own work: the request 4, `spawn_image` 43 - the kernel's mapping, which already shares a sealed image's pages copy-on-write (J58, K87) - the reply 2, its log line 2) | 140-320 |
| the child's run, exit and the wait | about 240 |

Two things were done again at every start that need not be: the file was read in full and hashed in full, though neither the file nor the package's word for it had changed - the packages store is no TaajFS volume, so images.rs's cache never kept it, and the file service will not hand out its pages for it; and the registry was asked for the same list twice.

## What changed

### 1. getpid kept in the library (glibc before 2.25; Windows' TEB; FreeBSD's libc)

`taaj::process_id()` asks the kernel once and keeps the answer in a static (0: not asked; a pid is never 0). glibc stopped doing this because `fork` and `clone` without `CLONE_VM` made the cache wrong in the child; TheTaaJ has neither: a new process is always a new image started by `posix_spawn` (or exec, which starts fresh memory), so its static starts at 0. `getpid` is 1.5 ns, against Linux's 39.5 (a system call there).

### 2. The time page (Linux's vDSO data page, Windows' KUSER_SHARED_DATA)

`abi::timepage`: one page of nine words - a sequence number, the layout's version, how the counter is read (X86_TSC on x86-64; NONE elsewhere for now), the clock's line (counter `at`, nanoseconds `ns` there, rate `hz`) and the time of day's three (EPOCH, the slew's total and start). The kernel makes it at boot (`kernel64::timepage::init`, before the first program), keeps it for ever, and writes it (`publish`) after every change of the line: the clock's start, the rate refined (tsc-2), a resume from hibernation, the time of day set or slewed (`change_time`). A writer makes the sequence odd, writes, makes it even again (Release); a reader (`abi::timepage::read`) reads the sequence (Acquire), the words, the counter, and the sequence again, and starts over if it changed or was odd - Linux's vDSO rule. After 64 tries it gives up and the program asks CLOCK.

A program asks for the page once (call::TIME_PAGE, new, 117): a handle with READ and DUPLICATE only, which it maps read-only and closes. The handle can never be mapped writable, and the page holds only what CLOCK tells anyone - no address, no handle, nothing of another process - so handing it to every program leaks nothing. NotFound if the kernel made none; `taaj::monotonic_ns` and `realtime_ns` then ask CLOCK, as before, and so do programs on an older kernel (UnknownCall).

The sums are the kernel's own, moved into abi so both use one copy: `Line::monotonic` is clock.rs's `monotonic` (u128, never behind `at`), `abi::timepage::day` is clock.rs's `day`, `slew_taken` is slew.rs's `taken` (slew.rs now calls it). The reader puts LFENCE before RDTSC, as Linux's `rdtsc_ordered`, so a reading made after another thread's is never behind it.

`clock_gettime(CLOCK_MONOTONIC)` is 19.7 ns, from 146; Linux's is 16.3.

### 3. One look on a system call's way back (Linux's `exit_to_user_mode` work flags)

`dispatch_inner` now takes interrupts off once after the call and looks at everything the way back might have to do: the heap's tail to trim (`mm::trim_wanted`), paged objects to reclaim (`reclaim::any_paged`), and `threads::way_back_work` - this CPU's wake-up and choose-again hints (`preempt_if_asked`'s two), a scheduling context (`throttle_if_spent`), the process asked to stop (`stop_if_killed`: a kill, or an exec stopping its other threads). If any is set, the five steps run as before; if none (nearly every call), interrupts stay off to user mode. Anything asked after the look comes with an interrupt, and is taken on that interrupt's own way back (`signals::on_return`, the timer's `preempt_if_needed`) - as anything asked after each step's own look was before. `set_signal_entry(false)` moved before interrupts are let in (no disable/enable of its own), PROCESS_ID looks at the process without cloning its `Arc`, and `take_signal`'s two first looks are one (`threads::signal_waiting`).

The system call itself (the new row `getpid_syscall`, the instruction with nothing of libc's around it) went from 156 to 122 ns; Linux's is 41. What is left is SYSCALL/SYSRET in a nested guest, the frame, and the steps every call must take (the debugger's frame, the signal check, the trace points).

### 4. Checked programs kept by their digest (a content-addressed cache, as Windows' image section objects and Linux's page cache keep a binary's pages between starts)

`pkg::verified::Verified`: a spawner's table of programs from /system it has read, sealed and found to hash to the SHA-256 their package signs for them, keyed by the path, that SHA-256 and the priority the object was made at. libc's `start` now asks /system's word first (`taaj::signed::grants_of`: the GRANTS attribute, read fresh at every start, as before), then the table: a kept object for that path under the same SHA-256 and priority is handed to the child as it is (a new GIVEN handle) and only the manifest's names are read (`package_names`); neither the read nor the hash is done again. Otherwise the file is read and checked as before (`package_with`: seal, hash, compare, names), and kept if the check passed.

Why a kept image can never run a changed file unchecked:
- the object is sealed (J58): no writable mapping, no MEMORY_WRITE, from the moment it was hashed - its bytes are the bytes that were hashed for as long as it lives;
- it is handed out only under the SHA-256 /system gives *at this start*; a file changed, replaced or renamed over has another SHA-256 in its package, and its old object is let go at that look (`Lookup::Miss { stale }`); a package removed gives no SHA-256, and nothing is looked up;
- only an image read here is kept, never the file service's composition (a mapping of its pages, which the file service could change);
- a priority not known is never kept, and another priority is a miss (the object carries its maker's priority, K-sched).

Bounds: at most 16 objects, 8 MiB each, and with the images kept by path (images.rs) together at most 16 MiB and an eighth of what the spawner has left under its memory limit - the oldest started goes first.

The registry's List is asked once a start: `package_registry` is given the list `start` just had (k261-cargo-2's rule - never an earlier start's - holds: it is this start's), and asks again only in a tree of its own.

`posix_spawnp` + `waitpid` went from 1850 us to 357 us; Linux's is 371.

## Measured

TheJat-WSL: Intel Core Ultra 9 275HX, KVM inside WSL2 (both systems nested guests), QEMU 10.2.1, `-accel kvm -cpu host -smp 2 -m 2G`, bench-1's `run.py` and QEMU line; Linux is Alpine 3.25.1 virt, as in bench-1. The base is this branch's start (stack-night-4) with only the new benchmark rows; base and new (with the review's fixes) were run alternately, three rounds of five runs each (n=15), Linux once (n=5), each a second run of its own boot, under the perf lock; `run.py` waited out another lane's QEMU and did a step again when one ran during it, and called no run noisy. Medians (lowest-highest):

| row | unit | base | new | Linux | factor before | factor after |
|---|---|---|---|---|---|---|
| getpid (the library's) | ns | 154 (125-826) | 1.49 (0.68-2.03) | 39.5 (38.4-40.0) | 3.89 | 0.04 |
| getpid as the system call itself | ns | 156 (124-959) | 122 (115-235) | 41.2 (38.9-41.5) | 3.79 | 2.95 |
| clock_gettime(CLOCK_MONOTONIC) | ns | 146 (125-518) | 19.7 (18.3-24.2) | 16.3 (15.9-16.7) | 8.95 | 1.21 |
| posix_spawnp + waitpid | us | 1850 (1588-14150) | 357 (260-436) | 371 (344-373) | 4.99 | 0.96 |
| pipe round trip, two processes | us | 14.7 | 14.5 | 9.40 | 1.56 | 1.55 |
| sched_yield, one thread | ns | 255 | 232 | 107 | 2.38 | 2.17 |

An earlier round (two rounds, before the review's fixes and before the LFENCE, on a busier host) gave clock_gettime 12.7 ns: the LFENCE costs about 7 ns a reading, and is kept - a time read after another thread's must not be behind it. What is left of the reading is the u128 division of the kernel's own sum (`Line::monotonic`); Linux's vDSO multiplies and shifts by a factor the kernel works out, which would need the kernel's CLOCK to use the same factor, to agree to the nanosecond.

## Techniques looked at, measured, and not done here

- **The registry's per-start log line and audit** (`[registry] X gave ...`): one line a start, through the log ring; init logs one more and the process's end one more. Small (a few us); a log level would be a change of what the logs say, not of speed.
- **The search's three stats** (35 us): a negative cache of the path would change what a program put in /bin a moment ago finds; left.
- **The way back's `reclaim::any_paged`** is true once any paged object has been made, until the next MEMORY_PAGED prunes the count (reclaim.rs's `paged_made`): with swap or a pager about, every system call takes the slow way back (the old code, so nothing is lost but the gain). A count lowered when a paged object goes, or a lock-free "anything to reclaim" flag, would fix it; not measured on the desktop yet (the review's finding 3).
- **IBPB at every switch between programs**: a deliberate mitigation (Spectre v2 across processes), kept; its cost is in the pipe round trip and the spawn's switches, not measured apart.
- **AArch64's and RISC-V's counters in the time page**: need the kernel to open CNTVCT_EL0 (CNTKCTL_EL1.EL0VCTEN) and `time` (scounteren.TM) to programs and a reading in abi; those programs ask CLOCK for now.
- **A vfork-like start** and **pre-zeroed page pools**: the start is now dominated by init's answer and the child's own run; neither was measured to matter yet.

## Bugs

None found in the code that was there. In this branch's own work:

- The time page's first reader in the kernel took EPOCH and the slew after 10 000 tries even while they were changing, as `realtime` does (which must, for an NMI's log line); a torn reading published to the page would reach every program. `clock::page_line` never gives up: it is called only from threads and the resume, never from an interrupt that may have stopped a change on its own CPU. Found reading it back before the first boot.
- The independent review (round 1) found four more, all fixed:
  - `change_time` published the page after letting interrupts in: preempted between the two, programs read the old line for as long as the thread waited, and a slew replaced by one the other way (the lines meet only at the change) would have put their time of day back by the rates' difference over that wait - 10 us for a 10 ms wait at +500 to -500 ppm. It publishes before now.
  - `abi::timepage::read` refused only a page saying NONE, so a counter kind added later would have been read by today's programs as the TSC. The reader now names its kind, and a page naming another is not read (a test for it).
  - `taaj`'s `time_page` remembered "no page" after any failure, a full handle table too: such a program would have asked CLOCK for the rest of its life. Only NotFound and UnknownCall are remembered now.
  - An image both caches keep is counted in each bound: safe (tighter), now said where it is done.
- suspend-test's first boot typed `uptime` right after the wake, before the terminal had started again on the screen: "ptime" twice in three runs here, on a busy host (keyd-lock-1's sixth review had made boots 2-4 wait for the terminal; boot 1 had not). It waits as they do now (SCREEN_BACK); the next run passed.
- The user's RDTSC had no LFENCE: the counter could be read before the page's sequence number, so a thread's reading could be behind another's it had seen. Linux's vDSO uses `rdtsc_ordered` for this. Found reading it back before the first boot.

## Tests (only what ran)

- Host: `pkg` 136 passed (7 new: `verified`'s hit only under digest and priority, a file changed, replaced or renamed over letting its old object go, an unknown priority never kept, the bounds, the least recently started going first, clear); `kernel/abi` 160 passed (7 new: `timepage`'s words where the table says, a steady page read back, nothing to read meaning ask the kernel, a reading that meets a write starting over, a page that stays odd given up on, monotonic as the kernel's sum, the time of day taking a slew in at its rate).
- Hand mutants: 18 (11 in verified.rs - the digest and the priority compares, the stale handle handed back, each bound, the evictions, the LRU stamp, clear's byte count; 7 in timepage.rs - the odd check, the second sequence check, the layout and counter checks, the writer's odd, the saturating subtraction, the clock not started): all 18 killed.
- Coverage (tools/coverage.py): pkg 99.9% (floor 99), kernel/abi 91.4% (floor 87), kernel/kernel64 93.7% (floor 91).
- `make idl-check` passes (no protocol changed); `tools/ready-check.py` ready.
- AArch64 and RISC-V kernels: `cargo check` clean for both targets (no error or warning), the programs they embed stood in by empty files; their boots were not run (no build of their user programs here: the host's C: drive was under its 25 GB floor). The page is made there too, saying NONE, and `taaj` reads it only on x86-64.
- Boots, x86-64 (KVM), after the review's fixes unless said: quickboot64, suspend64 (the first boot's wait added, below; the clock went on across the sleep on 1 CPU and 4), hibernate64 (the clock across a resume), hibernate-user64, tcp64 (the network time stepped, then slewed: the page republished by `change_time`); before the fixes, which touched only the page's publish point and its reader: boot64 with smp64, thread64, imaged64, signcheck64 (a tampered program refused), quickboot64.
- imaged-restart64 (not in test64) failed before booting: `put: no free blocks` putting libc-next.pkg on its 32 MiB test disk. Not run in any other tree to compare; libc grew by a few KB here.
- Not run: procmacro64 and rustc64 (each needs the dynamic rustc and libc++ builds, many GB, with C: under its floor).

## Second round: the system call, the clock's sum, reclaim's count, and what each mitigation costs

The aim: faster than Linux on every row, nothing left untested. Base: this branch's first round (5a5bf8459, TheKernel c2429ce2).

### Where the system call's 122 ns went

The kernel was profiled with two throwaway calls (not kept), on the round-one kernel:

- a bare SYSCALL/SYSRET in the entry stub's assembly: 20 ns, the hardware's floor here (a nested KVM guest);
- the full stub (swapgs, the 18 registers, the C handler's frame) with a call that returns at once: 31 ns.

PROCESS_ID took 122 ns. Most of the 90 ns past the stub went to the C path's steps, each a few dozen cycles with rdtsc around it (TSC cycles, about 20 of each for rdtsc itself):

| step | cycles |
|---|---|
| the debugger's call frame set (K262: interrupts on and off again) | 44 |
| the signal-entry mark, then interrupts on | 46 |
| the trace point at the start | 22 |
| `allocates` (a heap reserve check) | 21 |
| the match on the call's number | 47 |
| the way back's look and interrupts off | 39 |
| the trace point at the end | 22 |
| the call frame cleared (interrupts on and off again) | 39 |
| `deliver_pending` | 41 |
| `after_syscall` (the debugger) | 24 |
| `steps_from` | 26 |

### What changed

#### 5. A quick door for calls that cannot wait (Linux's syscall fast path; seL4's fastpath for its IPC)

`threads::quick_call` answers PROCESS_ID and TICKS in the entry's handler, interrupts still off from SYSCALL, before the usual dispatch. It is used only when:

- no trace is being written;
- no step is under way;
- no heap trim is wanted;
- no reclaim is due (below);
- the way back has nothing to do (`way_back_work`: a stop, a kill, a preemption, a throttle);
- the thread has no signal to take.

Those are exactly the conditions under which the usual path's way back does nothing for these two calls. The tail still runs as before: the canonical-rip check, the flags' cleaning, and `steps_from`. Every other call, and these two in any other state, take the usual path. The debugger's call frame is set and cleared without turning interrupts on and off (x86-64's entry has them off at both points: `call_begins_off`/`call_ends_off`); AArch64 keeps its own.

Linux has no such door for getpid: there, a system call's entry and exit are about as short as this door, and the work flags are looked at once. Here the usual path stays as it was; the door is the short path for the calls worth it.

#### 6. The clock's sum as a multiply and a shift (Linux's clocksource `mult`/`shift`)

Nanoseconds from counter ticks were `counts * 10^9 / hz`, a 128-bit division, in the kernel's CLOCK and in every program's time-page reading. Now both use `(counts * mult) >> shift`:

- `abi::timepage::factor(hz)` works out the finest shift (at most 63) whose `mult = round(10^9 << shift / hz)` fits in 64 bits;
- `scale` applies it;
- `counts_for` inverts it, rounded up, for the kernel's timer deadlines (`clock::counter_at`). A timer never fires before its time: `scale(counts_for(ns)) >= ns`, tested.

The kernel works out the factor as it sets the rate (`clock::start`, `refine_rate`, `resume_at`) and before it publishes the rate. It publishes the factor in the time page, as two new words, MULT and SHIFT. So CLOCK and the page compute the same sum and agree to the nanosecond, as before. The error against the exact sum is under 1 ns over a century of uptime at any rate (tested at 1 Hz to `u64::MAX` Hz).

The page's layout is version 2 now. A program built with version 1's reader asks CLOCK on this kernel's page. A program built now asks CLOCK on an older kernel's page, whose MULT would read as 0 and stop its clock; a MULT of 0 is refused whatever the version says (the review's finding, tested).

LFENCE is kept before RDTSC. RDTSCP was tried in its place (it also waits for earlier instructions): clock_gettime 18.1-22.5 ns against LFENCE's 19.9-21.2 ns in the same conditions, no measurable gain, so LFENCE stayed. Two of the reader's functions are now marked inline, so the line stays in registers.

#### 7. Reclaim asked of only while memory is short, and a true count of paged objects

The way back's look ran reclaim whenever `reclaim::any_paged()`. That count was the length of the list of paged objects, dead ones included, pruned only when the next was made. Once a boot had made one paged object (a swapped heap's piece, a file mapped shared), every system call took the slow way back for the rest of the boot.

Two changes:

- `reclaim::due()`: a flag, set from `reclaim_level::short(free, reserve)` (the same level at which reclaim's `wanted()` is above zero) by every `mm::with_frames`. CPU 0's tick refreshes it through the pressure check. The way back asks for reclaim only when it is due and a paged object lives. Frames taken outside `with_frames` (the heap's growth, the per-CPU caches) are seen at the next tick at the latest: 10 ms. First touches and pager answers still ask the allocator themselves (`reclaim::short`, `make_room`), so they never lag.
- `any_paged` is now an exact count: `kernel64::memory::paged::Live`, one more in `paged_made`, one fewer in the object's drop (only for objects that were counted: a flag per object). It is host-tested and never wraps below zero.

#### 8. imaged-restart64's disk: 48 MiB

imaged-restart64 failed before booting with `put: no free blocks`, putting libc-next.pkg (2.7 MB) on its 32 MiB test disk. It fails the same way on this branch's start (stack-night-4, fc4307bb2): today's programs, the base libc package and pkg fill 7800 of its 8192 blocks before the test starts. This branch adds 30 blocks. The disk is 12288 blocks now (`IMAGED_RESTART_BLOCKS`, with the reason in a comment), for AArch64's version too. The test passes.

### Measured

TheJat-WSL, the same machine and method as the first round's table: bench-1's `run.py`, three rounds alternating three builds, three runs each (n=9), each a second run of its own boot, under the perf lock. The builds are the first round (5a5bf8459, TheKernel c2429ce2), this round, and this round with IBPB off (a throwaway build, for its cost below). Linux (Alpine 3.25.1 virt) ran once more after them, 5 runs, alone. Its first run during the rounds was disturbed by another lane's boots (getpid 65 ns, spawn 571 us, against 38-39 ns and 346-371 us otherwise) and is not used. Two QEMUs another lane had left idle (1% CPU each, for two hours) were passed to `run.py --ignore-pid`; every other QEMU was waited out, as `run.py` does. Medians (lowest-highest):

| row | unit | first round | this round | Linux | factor before | factor after |
|---|---|---|---|---|---|---|
| getpid (the library's) | ns | 1.64 (1.39-1.84) | 1.50 (1.39-1.80) | 38.5 (38.3-38.9) | 0.04 | 0.04 |
| getpid as the system call itself | ns | 115.5 (113.5-180) | 32.8 (32.4-33.3) | 39.4 (38.7-42.2) | 2.93 | 0.83 |
| clock_gettime(CLOCK_MONOTONIC) | ns | 18.5 (18.0-21.3) | 16.95 (16.85-17.54) | 15.9 (15.7-16.2) | 1.16 | 1.06 |
| posix_spawnp + waitpid | us | 278 (263-345) | 267 (258-275) | 346 (343-379) | 0.80 | 0.77 |
| sched_yield, one thread | ns | 223 (217-263) | 154 (152-160) | 102 (102-107) | 2.18 | 1.50 |
| sched_yield, two threads | ns | 291 (281-330) | 185 (178-192) | 103 (102-114) | 2.83 | 1.79 |
| pipe round trip, two processes | us | 14.3 (13.2-14.5) | 13.7 (13.5-14.2) | 8.92 (7.41-10.05) | 1.60 | 1.53 |
| pipe round trip, two threads | us | 13.4 (12.9-14.2) | 13.1 (12.9-13.5) | 8.98 (7.72-9.26) | 1.49 | 1.46 |

Against the branch's start (stack-night-4), with the first round's table: getpid 154 ns to 1.5, the system call 156 to 32.8, clock_gettime 146 to 17.0, spawn 1850 us to 267 (the hosts' load differed between the two days; the first round's own 357 us here was 278).

The yields gained most from change 7: `any_paged` had been true since boot on this image too, so every call, a yield too, ran the reclaim look. The system call is now under Linux's. clock_gettime is within 1 ns of it; the rest of the gap is the LFENCE (Linux's vDSO has it too) and the page's sequence check. Still behind: the yields and the pipe round trip, where the time is the switch itself (the scheduler's pick, the address space change, the FPU state) - next for sched-fair-1's and the IPC's lanes, not touched here. The file rows (another lane's: write-batch-1) were not touched either.

### What each mitigation costs

Each mitigation's cost, with that mitigation changed alone. IBPB was measured in the A/B above. The others were measured in one boot each, against two boots of the same build unchanged, with each row run twice (spawn three times), on a busy host (load about 5): differences under about 20% are within that noise.

| mitigation | how measured | getpid as a system call | yield | pipe, two processes | spawn | the file service's calls |
|---|---|---|---|---|---|---|
| eIBRS (SPEC_CTRL, set once a CPU) | - | none (no write per call) | none | none | none | none |
| IBPB at a switch between programs (same-process switches skip it, spec.rs's `entering`) | the A/B above, n=9 | none (32.8 against 32.8) | none (154 against 155) | none (13.7 against 13.7) | 23 us, 9% (267 against 244) | 8-15%: small_stat 20.8 against 17.7 us, small_read 66.0 against 57.9, small_unlink 247 against 225, small_create 457 against 423 |
| K94's separate tables (off on this CPU: it does not leak kernel memory; `separate-tables` forces them) | one boot, `KERNEL64_FEATURES=separate-tables` | +105 ns, 3.2x (156 against 46-53) | +70 ns (298-313 against 212-268) | within noise | within noise | - |
| VERW on the way out (off here: MDS_NO or no MD_CLEAR) | one boot, forced on | within noise (40-56 against 46-53): this guest's CPU has no MD_CLEAR, so VERW clears nothing here, and its cost on a CPU that needs it is not measured | - | within noise | within noise | - |

IBPB stays on. Its cost is in calls to another process on the same CPU: the file service's calls, whose `call_reply` wakes the server onto the caller's CPU, and spawn's call to init. The pipe round trip shows none because its two processes run on the two CPUs. The kernel's own rule for skipping it (a switch within one process) is the only one: no other is safe to invent here.

### Spawn

`TAAJ_SPAWN_TIMES=1` over 200 starts:

| step | mean |
|---|---|
| search (three stats: /, /bin, /system/bin) | 30 us |
| read into a memory object | 29 us |
| header checks and imaged | 63 us |
| init's answer | 180 us |

Init's own part of its answer is 47 us: the request read 2.4 us, the kernel's spawn_image 42 us, the reply 3.4 us. The rest of what the asker waits is mostly the child running: `taajbench exit` starts, runs and ends on that CPU before the asker is chosen again, as init's comment there says. Linux's figure has the child's run in it too.

What was looked at:

- **Zero-ahead page pools** (the kernel's `zero-ahead` feature, FreeBSD's and Windows' pre-zeroed lists): spawn 358-383 us against 338-435 us without, within noise. Not turned on.
- **The search's stats**: a cache of where a name was found (bash's `hash`) would start an old file after a new one was put earlier in the path. A stat of several names in one request would need a new file-service request (the file service is write-batch-1's area now). Left.
- **The registry's and init's log lines per start**: 1-2 us (init's own count), not worth a change of what the logs say.

### Bugs

- **`reclaim::any_paged` stayed true** after the first paged object, for the rest of the boot (above, change 7). Fixed.
- **imaged-restart64's disk** was too small on stack-night-4 already (above, change 8). Fixed.
- The independent review of this round found:
  - The time page's layout had gained two words without a new version number. A program built now would have read an older kernel's page with a MULT of 0, its clock stopped at the page's line (its sleeps never ending). VERSION is 2, a MULT of 0 is refused, and both cases are tested.
  - `tracing::on` had been put between `point`'s doc comment and its `#[inline]`: `point` lost both. Moved.
  - `debug::stepping`'s doc said more than it reads (only STEPPING). Reworded.
  - On the 32-bit kernels (k175), `counts_for` divides in 128 bits at each timer arm, where the old sum used `muldiv::portable`. It is correct but slower there. Left: x86-64's fast path is this round's aim, and the 32-bit kernels' timers are armed far less often than the clock is read.
  - Its second pass, over the fixes and the live count, found nothing.
- A run of `swaplimit64-test` beside another make in the same tree failed before booting: both remade build/iso64 at once, and mkiso found the other's temporary file. It passed alone. Nothing in the code: two makes in one tree race.

### Tests (only what ran)

- Host: `kernel/abi` 162 passed (new: the factor exact to a nanosecond at every rate from 1 Hz to `u64::MAX`, and the finest shift; `counts_for` the first count due; a shift of 64, a version 1 page and a MULT of 0 refused); `kernel/kernel64`'s library 1362 passed (new: `Live` following each object made and gone, never wrapping).
- Hand mutants: 12 in timepage.rs (the factor's fit, its rounding, its first shift, scale's shift, `counts_for`'s rounding and its check, the read's checks, the writer's words, `monotonic`'s saturating subtraction, VERSION): 11 killed. The one left drops `|| shift == 0` from the factor's loop, which ends at a shift of 0 anyway (10^9 / hz always fits; said in a comment). 4 in `Live`: all killed.
- Coverage (tools/coverage.py): kernel/abi 91.5% (floor 87), kernel/kernel64 93.7% (floor 91). pkg did not change this round.
- `make idl-check` passes; `tools/ready-check.py` ready.
- Boots, x86-64 (KVM), on the code after the review's fixes: quickboot64, boot64, smp64, thread64, imaged64, signcheck64, suspend64, hibernate64, tcp64, swap64, heapswap64, hibernate-user64, imaged-restart64 (13). After the live count, which changes only reclaim's count: boot64, smp64, quickboot64, swap64, heapswap64, swaplimit64, imaged64, hibernate-user64.
- AArch64 and RISC-V: aarch64-test and riscv64-test passed, user programs built for each. The clock's new sum is the kernel's on those CPUs too, and AArch64's timer self-tests held to their bounds. Their programs ask CLOCK: the time page says NONE there, and `taaj` reads it only on x86-64.
- imaged-restart64: failed on stack-night-4 (fc4307bb2, built apart) as on this branch before the fix; passes with the 48 MiB disk.
- Not run: rustc64 and procmacro64. rustc for TheTaaJ was built in this tree, the static one to the end. The dynamic one, which procmacro64 needs, was stopped part way, and the build deleted, when the host's C: drive came within 2 GB of its 25 GB floor. They are left for a run with room.

## Testing note

A speed change with a new system call (TIME_PAGE, 117), a new shared page and a new cache in every spawner. What to look at:

- `make bench64 PERF_LOCK=...` on a quiet host: the rows `getpid`, `getpid_syscall`, `clock_gettime` and `spawn`, against this entry's table. A second run of each boot (the first pays the VM's first touch).
- The clock: `date` and `uptime` after `suspend`, after a hibernation's resume, and after the network time steps and slews it (tcp64's lines): the same as before. A program's time never goes back - `taajbench clock_gettime` on 2 CPUs, and anything that sorts by time.
- Programs from packages: `pkg add` of a newer package, then the program run again - the new bytes run, checked (`[shell] X: ... signed by its package`); a program whose package was removed is refused as before.
- suspend-test's first boot now waits for the terminal after the wake, as its other boots did.

From the second round:

- `taajbench syscall` and `taajbench switch`: getpid as a system call about 33 ns, and the yields about 155 ns and 185 ns, on this table's machine. A boot with swap in use (`swapcheck 160` once, then the rows) should give the same, now that reclaim is asked of only while memory is short.
- The clock against the kernel: `date`, `uptime`, a `sleep 2` timed, across `suspend` and a hibernation's resume, and after tcp64's network time steps it. A program built before this round reads CLOCK on this kernel (the page's version 2), and is right, only slower.
- Memory short: swap64, heapswap64 and swaplimit64 as before (reclaim runs when memory is short, whatever the system calls).
