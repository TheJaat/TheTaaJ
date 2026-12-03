# K65: a server lent its client's priority for a call

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. A group of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged): MaK-WSL/sched's K98, its first half, which is K65. Stacked on `boot-2`.*

## Why

**The problem: priority inversion.**
- Priorities are strict (entry 124): a thread runs only when nobody more important wants that CPU.
- A program at nice 0 that asks a service at nice 19 for something waits for the service, so it in effect runs at nice 19.
- Anything at nice 1 to 18 that keeps the CPUs busy holds it up, forever.

**K65 says:** a server works at the priority of the client it answers.

**K98 says more:** the server runs on the client's scheduling context, its budget charged. That needs K97's contexts, not yet merged (branch `sched-contexts`). The priority half stands on its own, so it is built now.

## What changed

**In the scheduler (`sched.rs`), a thread has two priorities:**
- its own, which SCHED_SET sets and SCHED_GET reads;
- a loan, if any.

It runs at the more important of the two.
- `lend` sets or clears the loan.
- `lend_more` only ever makes it more important.
- A thread moved by a loan is queued again, or gives way, exactly as for a new priority.

**In the IPC (`ipc.rs`), the loans follow `channel_call`'s requests:**
- **A call's request carries the priority its caller runs at.**
  - Only a call's: its caller waits for the answer, so the server is working for it.
  - A plain send lends nothing: a driver's news to a program that then computes for an hour must not make it important.
- **The waking server is lent it as the request wakes it** (`WaitQueue::wake_all_lending`). This is needed: with strict priorities, a server less important than whatever keeps the CPUs busy would never run to take the request, so a loan given when it takes the request would never come.
- **Lent again when it takes the request.** That covers a server that was not waiting in a receive, for example one that waited with OBJECT_WAIT first.
- **A loan only grows while requests wait.** A plain message taken in between does not take it away: a call's request may be queued behind it.
- **Given back when the server asks for its next message and there is none.** A thread of a pool that finds the message taken by another gives it back the same way.
- **A server that calls another keeps its loan while it waits for that answer,** and passes it on: its own call carries the priority it runs at.

## How I checked it

- **The scheduler's host tests (52, one new):**
  - a lent priority is run at: ahead of busy threads of the server's own level, and it takes the CPU from a running one;
  - the same loan again changes nothing;
  - the loan is given back, after which the server gives way;
  - a less important sender lends nothing;
  - a new own priority and a loan together: the more important wins;
  - `lend_more` only grows;
  - SCHED_GET's priority is the thread's own throughout.
  - The randomized test with priorities and CPUs now lends and gives back among its other steps. Its check that a CPU never runs a thread while a more important one waits now compares the priorities they run at.
- **`threadcheck` (in `thread64-test` and `aarch64-thread-test`), new part:**
  - A server thread at nice 19, waiting for requests. Four threads at nice 5 keep the 4 CPUs busy. The client is at nice 0.
  - **A plain request is not answered in 200 ms:** the inversion, as it was.
  - **Then a call.** The server, lent nice 0, answers the waiting request and then the call's. After that, each call is answered at once.
  - The server's own priority, read while it serves, stays 19.
  - **PC (KVM):** both answers in 76 us, then calls 31 us (median).
  - **AArch64 (emulated):** 1300 us, then 104 us.
- **`ipcbench64-test`, this branch against main's kernel** (one run each, KVM). The same within the noise (emulated AArch64 varies most: its two-thread round trip on 2 CPUs was 84 and 137 us in two runs of different kernels, and its other numbers move with it). The receive path looks at its loan once per message, and a call reads its thread's priority once.

| Kernel | Machine | CPUs | Round trip, two programs (median, 99%) | Round trip, two threads | Messages, 1 KiB | Shared memory | 4 clients: a server of 1 thread, of 4 (requests/s) |
|---|---|---|---|---|---|---|---|
| main | PC (kvm) | 1 | 5674 ns, 9870 ns | 5021 ns, 7996 ns | 461 MB/s | 13386 MB/s | 16741, 16804 |
| main | PC (kvm) | 2 | 32153 ns, 61511 ns | 30919 ns, 51926 ns | 512 MB/s | 10180 MB/s | 14437, 30640 |
| main | AArch64 (emulated) | 1 | 80368 ns, 215328 ns | 28912 ns, 88336 ns | 68 MB/s | 812 MB/s | 8462, 7954 |
| main | AArch64 (emulated) | 2 | 143136 ns, 232880 ns | 84048 ns, 207536 ns | 122 MB/s | 819 MB/s | 9872, 11645 |
| K65 | PC (kvm) | 1 | 5784 ns, 8639 ns | 5207 ns, 7554 ns | 409 MB/s | 14210 MB/s | 16680, 16897 |
| K65 | PC (kvm) | 2 | 31520 ns, 67793 ns | 30298 ns, 53624 ns | 564 MB/s | 9192 MB/s | 14488, 32576 |
| K65 | AArch64 (emulated) | 1 | 83408 ns, 200864 ns | 30704 ns, 89520 ns | 70 MB/s | 769 MB/s | 8262, 7300 |
| K65 | AArch64 (emulated) | 2 | 150992 ns, 237072 ns | 136720 ns, 218192 ns | 120 MB/s | 842 MB/s | 9848, 11755 |

- `make boot64-test` passed.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

**1. My first design lent too late.**
- **Evidence:** the first `threadcheck` run with the new part never finished: the boot's steps ran out with threadcheck still waiting.
- **Cause:** I had lent the priority only when the server took the request. With strict priorities, a nice-19 server queued behind nice-5 busy threads never runs to take it.
- **Fix:** the loan is also given when the request wakes the server, and it only grows while requests wait.

**2. My check started the server too late.**
- **Evidence:** the second run still hung. A trace in the kernel showed that the call's wake-up found no waiter to lend to.
- **Cause:** the server had lowered itself to nice 19 after the busy threads started. It gave way at once, before it ever reached its receive.
- **Fix:** the server is started, and waits, before the busy threads.
- **This is a real limit, not only the test's:** a server that is neither waiting nor taking requests when a call comes (busy at a low priority with something else) is not found. It is written below.

Neither was in a merged system; both were found by the new check before anything was committed.

**3. Merged with K62's one copy, a call's request could reach a server and lend nothing.**
- **Evidence:** in the night test, main moved under this branch six times (TheJat-WSL's entries 295-302). The sixth was `ipc-4` (entry 302, K62): a message with no handles, sent to a receiver already waiting, is copied straight into its buffer, not queued. TheKernel's `sched-4` no longer merged: both changed `receive`.
- **Cause:** the conflict was only text. But the new direct path did neither of K65's steps:
  - it woke the waiting server with no loan;
  - the server took the copy without being lent the sender's priority.
  A server at nice 19, waiting when the call comes and behind busier threads, would then not run to answer. One traced run without the wake-up's loan hung exactly so. The untraced runs mostly passed: of 25 calls in `threadcheck`, 23 were queued (the client calls again before the server waits) and only 2 went the direct way.
- **Fix:**
  - The copy now carries the priority, `Waiting.priority`.
  - The wake-up lends it, `readable_lending`.
  - The receiver takes the loan with the copy, as with a queued message.
  - `threadcheck` now also makes five calls with the server already waiting, each with a 500 ms deadline, so that they go the direct way and a missing loan fails rather than hangs.
- **Proof:** with the merge:
  - the kernel's 291 host tests pass;
  - `thread64-test` passed three times (the call answered in 47-120 us, then 31-40 us);
  - `aarch64-thread-test` passed (1096 us, then 122 us).

**4. (A test's, not K65's.) The timer self-test failed two AArch64 boots of the night test, which started in the same second.**
- **Evidence:** in try 12 of this branch's night test (main at entry 307), the retry of `aarch64-basics-test` and `aarch64-power-test` panicked at boot, both at 04:47: `the clock counted 8 ticks in ten interrupts` (`selftest.rs`). `aarch64-uefi-test`'s level-2 boot, a minute later, gave no output. Every earlier try, and every kept night log, had none of it.
- **Not the code:**
  - The night tree's kernel had the same tree hash as mine.
  - In my tree the three parts passed, with main alone and with this branch.
  - 112 boots of that kernel went to the timer self-test without failing: 48 at 16 at once, and 64 at 32 at once with every host CPU kept busy. Each counted 10 or 11 ticks.
- **Cause:** the check is stricter than the one above it.
  - The ticks are the counter's, so across ten interrupts they are as many as the time those took.
  - The line above allows ten interrupts in half their time (a VM's timer is late, then delivers what it owes close together, when the host stalls QEMU).
  - "At least 9" then fails a boot whose ten interrupts were simply bunched. Both failed boots stalled together: a host event, not the kernel.
- **Fix:** the ticks are checked against the time measured: at least `ms * HZ / 1000`, less one for rounding. The rate is still checked by the line above, and the message now says the time.
- **Proof:** `aarch64-basics-test`, `aarch64-power-test` and `smp64-test` pass with it (`10 interrupts in 98 ms ... 10 ticks`).

## What is still missing

- **K98's other half:** the server charged to the client's budget (K97's scheduling contexts, branch `sched-contexts`).
- **A server busy when a call comes** gets no loan until it next waits or takes a request. A loan to whoever holds the channel's receiving end (seL4's and Fuchsia's answer, through the context) is K98's.
- **Futexes and mutexes:** a thread waiting on a lock held by a less important thread lends nothing (K20's priority inheritance for locks).

## The rest of the evening's list

This is the last of the evening's branches. Built and night-tested:
- K9 (`k9-ahci-ncq`)
- K?-night-keep-logs (`night-tools`)
- K76 and K12 (`devices-disks`)
- K195 closed and K191's timers (`sched-2`)
- K47 and K48 (`devices-audio-2`)
- K191 done (`sched-3`)
- K133 on AArch64 (`boot-2`)
- K65 (this one)

Marked done here, already built and merged before:
- K70 (entry 253)
- K74 and K102 (entry 251)
- K15 (entry 264)

**Not built tonight.** The user's word was "make sure no bugs", and these could not be built and tested to that standard in an evening:
- **K97, K99, K100, K98's other half:** scheduling contexts, classes and process fairness. The bookkeeping is tested on branch `sched-contexts`; putting it under every thread is the era's core change, and wants its own day and measurements.
- **K199:** a call switching straight to the server, which means placing a woken thread on its waker's CPU. Done wrongly, it leaves a woken thread waiting a slice behind a waker that keeps running. It goes with K192's sync-wake hint, measured, not guessed at.
- **K135, then K25's kernel half:** a relocatable kernel, which changes three loaders. The BIOS one cannot be tested end to end until J23's nasm port.
- **K132 and K134 on AArch64, and BIOS:** after K133's AArch64 menu (`boot-2`), which they build on.
- **K13, K14, K17, K18, K83, K158, K159 (ACPI and power):** need an AML interpreter (K13) first; QEMU's tables test only its own path.
- **K16:** its driver half is done (entry 264); the rest is `services`' K149.
- **K22, K27, K79, K80 (interrupts and DMA):** K22 needs an IOMMU to test (QEMU's `intel-iommu` with interrupt remapping). The others wait for it.
- **K78 and K2's USB 3 hubs:** the xHCI driver made a bus. It is a rewrite of the USB stack, and the keyboard goes through it.
- **K5 and K6:** network cards whose drivers QEMU cannot test (Realtek 8125, Intel I225).
- **K125 and K127's next parts:** the desktop's. TheJat-WSL is changing `shell.rs` and the desktop tonight (night-11), so they wait to avoid conflicts.
- **K107 and K45:** blocked (K176/K177's crypto, and J57/J85), as written in their notes.
- **J59's rest:** robust mutexes, cancellation in a wait, and `pthread_kill`, which needs signals per thread in the kernel.
- **K192, K72, K157:** looked at in `sched-2`.
- **K?-blk-stall:** not seen again in tonight's runs; it stays open until a run shows it.

## Testing note

`[selftest] timer` and its panic `the clock counted N ticks in M ms`: since this entry, the ticks are checked against the time the ten interrupts took, not against the ten. A host that stalls QEMU bunches the interrupts; that fails only if their rate is off by more than 2 or 3 times.


`threadcheck: a server at nice 19, 4 threads busy at nice 5: ...` in `build/thread64.log` and `build/aarch64/thread.log`. A plain request not answered is the expected inversion; the call's times are the loan working. SCHED_GET reads a thread's own priority, never a loan; the scheduler's `running_priority` is what it runs at.
