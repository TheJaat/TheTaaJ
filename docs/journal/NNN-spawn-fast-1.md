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

## Testing note

A speed change with a new system call (TIME_PAGE, 117), a new shared page and a new cache in every spawner. What to look at:

- `make bench64 PERF_LOCK=...` on a quiet host: the rows `getpid`, `getpid_syscall`, `clock_gettime` and `spawn`, against this entry's table. A second run of each boot (the first pays the VM's first touch).
- The clock: `date` and `uptime` after `suspend`, after a hibernation's resume, and after the network time steps and slews it (tcp64's lines): the same as before. A program's time never goes back - `taajbench clock_gettime` on 2 CPUs, and anything that sorts by time.
- Programs from packages: `pkg add` of a newer package, then the program run again - the new bytes run, checked (`[shell] X: ... signed by its package`); a program whose package was removed is refused as before.
- suspend-test's first boot now waits for the terminal after the wake, as its other boots did.
