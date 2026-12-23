# A call's switch made straight to the thread it wakes: `wake_and_wait` (k251-switch-1, K251)

*Journal entry · MaK-WSL/sched, 2026-12-23. On m5-all-1 (TheTaaJ 766c72f96, TheKernel 3cbdf68), for M6 "as fast as Linux". TheKernel: `kernel64/src/sched.rs` (`hold_by`, `hand_over`, `release_held`, `lend_more_by`, `suspend_current_waker`), `kernel64/src/threads.rs` (`wake_and_wait`, `schedule_as`), `kernel64/src/ipc.rs` (`Deferred`, `send_direct`/`send_carrying`'s `defer`, `receive_serving`). K251's "Not done" item 1 of entry 1120 (TheJat-WSL's proposal), entry 685's "next step".*

## Why

Entry 379 took a `channel_call` round trip apart: about 5 us under KVM, 29% of it the two switches between caller and server. Entry 685 took each switch apart: about 245 ns of the waiting thread's bookkeeping, about 250 ns of choosing, about 300 ns of the address space, and the arrival. It found that skipping only the run queue would gain tens of ns, and named the step that could gain more: the wake-up, the wait and the choice as one step. Entry 1120 then gave both halves of a round trip the same shape (a wake-up followed at once by a wait, in one system call: `channel_call`, and the new `channel_reply_receive`) and proposed the scheduler's function and the `ipc.rs` changes. This entry builds both halves.

## Design

### The scheduler's half (`sched.rs`, `threads.rs`)

`threads::wake_and_wait(wake, lend, answering, wait, between, still_empty) -> bool`: wakes whoever waits in `wake` as `wake_all_lending` (a call's request, `lend`) or `wake_all_answering` (an answer, `answering`) would, then waits in `wait` while `still_empty`, as `wait_while`. Interrupts are off from the wake-up to the switch.

1. **The wake-up holds its thread** (`Scheduler::hold_by`). The first waiter is lent `lend` first (K65), by its waker (`lend_more_by`, below). Then, if it has left its CPU, may run on this one (affinity) and this CPU is online, it is made runnable as `make_runnable` makes it (out of the sleepers' set, its group's count, `place` for the fair class), but **put in no queue**. Anything else (a waiter that may not run here, or that has not left its CPU yet) is woken exactly as `wake_by_sync` wakes it, with the same release.
2. **`between`**, still with interrupts off: what the waker does between its wake-up and its wait. For ipc.rs: the trace points, and a server's loan given back (below).
3. **The wait, rule 2 with one look at the policy.** `suspend_current_waker` marks the thread blocked and returns its waker under one lock of this CPU, where `current()`, `current_waker()` and `announce` took it three times. The waker goes into `wait`, then the look: the condition, then `interrupted()`.
4. **The switch** (`Scheduler::hand_over`, called by `schedule_as` in place of `pick_next_charging`). Under the held thread's settings and this CPU's lock, this CPU switches straight to it only if that is the choice `pick_next` would make:
   - nothing in this CPU's queue that may run here, nor at the head of another CPU's queue, has a key at or before the held thread's (as `choose` compares them; a queued equal joined first and goes first);
   - the leaving thread still waits (no wake-up came since it said so);
   - the held thread may still run here, and this CPU is online.

   Then the held thread gets **the rest of the leaving thread's slice**, not a fresh one, as L4's and seL4's IPC donate it: a client and its server share one turn. The leaving thread's time is charged as before (`ran`, under this same lock).
5. **Anything else is the old way.** The held thread is queued as its sync wake-up would have queued it (`release_held`: on this CPU, offered to nobody, or as any woken thread if it may not run here), with the same release of the sync hold (K192, K199, sched-30's RELEASE_HELD). The choice is then made as ever. This covers a waker woken or interrupted before its switch, a condition already over, something more important ready, and a CPU going offline.

A held thread is in no queue, so no other CPU can take it, and no other waker wakes it: it is runnable already. A priority given to it meanwhile goes into its settings, as for any thread in no queue (`change`), and `hand_over` reads them under the lock. It is held for a few microseconds at most, never across a switch of the waker's: interrupts are off from `hold_by` to `hand_over` or `release_held`, and every path out of `wake_and_wait` goes through one of the two.

**Lending by waker** (`lend_more_by`). `wake_all_lending` lent to each waiter by number: two look-ups in the scheduler's directory per call's request, under the lock every CPU's look-ups share. K194 took those look-ups out of the wake-ups themselves but not out of the loan. Both `wake_all_lending` and the new wake-up now lend by the waiter's record (`lend_rec`, `change_rec`). A waker kept after its thread exited lends nothing, as the look-up found nothing.

### The IPC half (`ipc.rs`)

- **`send_direct` and `send_carrying` take `defer`.** With it, a message that went straight into a waiting receiver (K62, and K251's step 2) does not wake it. The ports are told at once, as ever. `send_lending` returns a `Deferred` (the channel, the end, the priority to lend, whether it is an answer), only when its caller looked the end up (`known`). A queued message is never deferred: it is woken at once, as before.
- **`channel_call` and `channel_reply_receive` defer;** `send`, `channel_call_reply` and every other sender do not.
- **`receive_serving` takes the deferred wake-up** and makes it with its first wait (`Deferred::wake_and_wait`). A wait with a deadline wakes first and then waits as before (`wait_until` has no direct switch).
- **No lost wake-up:** `Deferred` wakes on `Drop` if nothing took it. So an error on the way to the wait (a receive end refused in `channel_reply_receive`) and a deadline both still wake.
- **A server's loan is given back after the deferred wake-up**, inside `between`, with interrupts off. Before this change the answer's wake-up came in the send, before the receive gave the loan back. Given back first, with its caller still asleep, the server could lose its CPU to any thread between its own priority and the loan, and keep its (more important) caller waiting with it: a priority inversion this change must not make. So `served()` and the join of the queue stay where they were, and only the give-back and the WAITING trace point move into `between`.
- **The trace points keep entry 379's order**: WOKEN where the wake-up is made, then WAITING. With a deferred wake-up the step "caller: -> the server woken" now includes the receive's preparation (its `Waiting` registered), and "-> waiting for the answer" is the two trace points alone. `round_trip` needed no change.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the woken thread waits until the switch | Nowhere: held, runnable, by the waker with its interrupts off | Queued on this CPU as `wake_by_sync` does, and taken from the queue directly at the switch: entry 685 measured that the queue part is tens of ns, and the queueing (`joined`'s shared counter, the published head, the `queued` set) is paid twice |
| When to hand over | Only when `pick_next` would choose the same thread (the same key comparison) | Always: a server lent a call's priority could jump a more important thread already queued |
| The slice | The rest of the leaving thread's, at least one tick | A fresh slice at every message: a client and server pair would take a new turn at every round trip while other threads of their priority wait |
| `wake_and_wait`'s signature | The proposal's, plus `between` (what the waker does, interrupts off, after the wake-up) | The proposal's alone: the server's loan would be given back before the deferred wake-up (the inversion above), or the IPC trace points written by the scheduler |
| "I am waiting" and the waker | One look at the policy (`suspend_current_waker`), the mark before the queue | Rule 2's order as `wait_any` has it (queue, mark, look): any order of the two is safe as long as the look comes after both. A wake-up between them finds the thread marked and unmarks it, and the look then sees what it was for |
| Which sends defer | `channel_call`'s request and `channel_reply_receive`'s answer, straight to a waiting receiver | Every send (entry 1120's rule: a plain send may be followed by anything); the queued path (its end is looked up again in the table, and may not be the one `known` holds) |
| A wait with a deadline | The wake-up first, then `wait_until` as before | A direct switch there too: no measured caller uses a deadline on its call's hot path, and a sleeper's timer would have to be set inside the hand-over |

## The numbers

All on MaK-WSL, the PC under KVM, AArch64 emulated, with other sessions' builds and boots sharing the machine. The kernel before (m5-all-1 as it is, saved as `build/base-k251`) and after (`build/after-k251`, the same user programs) were booted with `ipcparts-test.sh` and `ipcbench-test.sh` directly, alternately: base, after, base, after... The host's load changed a lot from run to run (an empty system call measured 474 to 940 ns), so each run's caller's switch is also given **as a share of the server's own kernel steps in the same run**: its send (entered, copied, caller woken, returned), its receive's bookkeeping and its entry into the scheduler. Those steps are in code this change does not touch (the server in `ipcbench calls` answers with a plain send and a receive), so they measure the host's load at that moment.

**`ipcparts`: the caller's switch to the server** - from the request copied into the waiting server to the server's thread chosen (the steps "-> the server woken" and "the server woken -> its thread chosen" added: the trace point WOKEN moved, the two ends did not). PC, ns:

| Run (in the order run) | 1 CPU: the switch | the server's own steps | share | 2 CPUs: the switch | steps | share |
|---|---|---|---|---|---|---|
| before 1 | 1194 | 1679 | 0.711 | 1280 | 1792 | 0.714 |
| after 1 | 1242 | 2191 | 0.567 | 1212 | 2093 | 0.579 |
| before 2 | 1550 | 2134 | 0.726 | 1502 | 2113 | 0.711 |
| after 2 | 1500 | 2608 | 0.575 | 1463 | 2491 | 0.587 |
| before 3 | 1764 | 2445 | 0.721 | 1773 | 2441 | 0.726 |
| after 3 | 1528 | 2630 | 0.581 | 1883 | 3244 | 0.580 |
| after 4 (`make ipcparts64-test`, a quieter hour) | 1015 | 1786 | 0.568 | 1037 | 1765 | 0.588 |

The share fell from 0.711-0.726 to 0.567-0.588 in every run, on 1 CPU and on 2. The last run, at about the load of the first, has it raw too: 1194 ns before, 1015 after. At the quietest run's load (before 1: 1679 ns of server steps) that is **1194 -> about 970 ns: about 225 ns (19%) off the call's switch.** That is close to entry 685's estimate: most of the ~245 ns of bookkeeping is not paid twice, and the queueing of the wake-up is gone; the choosing itself (`hand_over` in place of `pick_next`) costs about what it did.

The whole round trip, as a share of the same steps: 4.31, 4.46, 4.40 before; 4.14, 4.20, 4.24, 4.12 after (1 CPU), so **about 4% of a round trip**, the one switch of the two that this measurement's server lets go straight. The server's switch back to the caller (a plain send, then a receive: not deferred) kept its share: "the caller woken -> its thread chosen" was 1.09 of the steps before and 1.08 after. AArch64 (emulated) moved the same way: 0.70-0.75 before, 0.56-0.68 after (0.576 and 0.562 in the last run).

Raw (not shared out), the same runs, PC 1 CPU, ns:

| Step | before 1, 2, 3 | after 1, 2, 3 |
|---|---|---|
| caller: -> the server woken (now with the receive's preparation) | 382, 510, 565 | 406, 496, 499 |
| caller: -> waiting for the answer (now only the trace points) | 88, 113, 132 | 79, 94, 95 |
| caller: -> the scheduler entered | 365, 459, 539 | 336, 404, 412 |
| the server woken -> its thread chosen | 812, 1040, 1199 | 836, 1004, 1029 |
| the whole round trip, kernel and both programs | 7237, 9507, 10756 | 9080, 10947, 11141 |
| the round trip from the program, not traced | 7276, 9937, 8339 | 7220, 8342, 9574 |
| an empty system call, not traced (the load) | 474, 767, 645 | 565, 754, 817 |

**`ipcbench`** (medians, ns, PC; the server answering with `channel_reply_receive` is the one round trip where **both** switches go straight):

| Round trip | before 1 | after 1 | before 2 | after 2 |
|---|---|---|---|---|
| `channel_call`, the server answering with `channel_reply_receive`, 1 CPU | 6461 | 6312 | 9111 | 8953 |
| the same, 2 CPUs | 6933 | 6781 | 9976 | 9662 |
| two programs, 16 bytes (`channel_call`, the server a send and a receive), 1 CPU | 7848 | 7698 | 9526 | 11867 |
| two threads, 16 bytes, 1 CPU | 7501 | 8371 | 10417 | 10528 |
| init's shape, receiving at once (`channel_call_reply`: not deferred), 1 CPU | 11968 | 13907 | 16649 | 15174 |

The official `make ipcbench64-test` after, in the quieter hour of the last `ipcparts` run: 6206 and 5958 ns with `channel_reply_receive` (1 and 2 CPUs), 6914 two programs, 6584 two threads, 11154 init's shape (1 CPU).

The reply-and-receive round trip was faster after in both pairs, on 1 and 2 CPUs (-1.7% to -3.1%), but ipcbench gives medians only and has no measure of the load within a run: the other rows, which this change touches less or not at all, moved by up to 25% either way between runs. So ipcbench alone cannot say more than "no slower". `ipcparts`' shares above are the measurement.

**A hand-over is the common case.** An instrumented build (not kept: a counter printed every 8192 waits) ran `ipcbench all`: on 1 CPU, 8192 of the first 8192 `wake_and_wait`s switched straight; on 2 CPUs 8191, and one was queued and chosen as before.

**Linux:** neither test prints Linux figures for pipes or Unix sockets on this machine (entry 379's "Not done" 7 says so too), so none are given here.

## Bugs

1. **A test of mine was wrong, not the code.** `a_held_thread_waits_behind_an_equal_that_came_first` expected thread 3 to run twice in a row after a direct switch was refused. Evidence: "left: 2, right: 3". Cause: with priorities strict and FIFO within one, a `pick_next` called outside a slice's end hands a real-time thread's CPU to its equal already queued: that is the policy, as `round_robin_in_order_and_idle_never_queued` shows. Fix: the test checks what it is for, that 3 (ready first) runs before the held 2, and that 2 is then queued. Proof: the sched tests, 105 passed.
2. **A priority inversion the first design had** (found reading it, before it ran). The first `receive_serving` made the deferred wake-up as its wait began, after `served()` and `give_back()`. A server answering with `channel_reply_receive` would have given back its caller's priority with the caller still asleep. Preempted at that moment by a thread between the two priorities, it would have kept its caller waiting for as long as that thread ran. Before this change the answer's wake-up came first. Fix: the give-back happens after the wake-up, with interrupts off (`between`), and the held thread cannot be left in no queue across a preemption. Proof: by reading; the boots below (`thread64-test`'s call and reply checks, `ipcbench`'s reply-and-receive).

## Tests

- **Host:** `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu sched::`: **105 passed** (96 before, and 9 new):
  - `a_held_thread_is_switched_to_straight_with_the_rest_of_the_slice`;
  - `a_sleeper_held_leaves_its_sleepers_set`;
  - `a_held_thread_waits_behind_a_more_important_one`;
  - `a_held_thread_waits_behind_an_equal_that_came_first`;
  - `a_waker_woken_before_its_switch_keeps_its_cpu_and_hands_nothing_over`;
  - `a_thread_held_on_two_cpus_is_offered_to_nobody_and_run_here`;
  - `a_thread_that_may_not_run_here_is_woken_not_held`;
  - `a_thread_not_yet_off_its_cpu_is_woken_not_held`;
  - `lending_by_waker_needs_no_directory`.

  And CPUs at once (K193's `cpus_at_once`) now make direct switches too: a thread held for the running one, which then waits and hands its CPU over or releases it, among the ticks, waits, wake-ups and new priorities and affinities of 2, 4 and 8 CPUs, with `check_consistent` every 2000 steps and every thread run at the end. The whole library: `cargo test --lib --target x86_64-unknown-linux-gnu`, **738 passed**, 3 ignored.
- **Mutations** (each made in a copy of the source, run, and undone):
  - `hold_by` holding a thread still on its CPU, and `hand_over`/`release_held` not asking whether it is in a queue: **caught** by `a_thread_not_yet_off_its_cpu_is_woken_not_held` and by all four CPUs-at-once tests (a thread two CPUs took);
  - `hand_over` switching away from a waker that was woken meanwhile: **caught** by `a_waker_woken_before_its_switch_keeps_its_cpu_and_hands_nothing_over`. The CPUs-at-once tests did not catch it: there the wake-up and the hand-over are made by one host thread, one after the other, so another CPU's wake-up rarely lands between them.
- **Builds:** `cargo check --release` of the kernel for x86_64 and for AArch64, and `cargo clippy --release`: no warnings from this change (clippy's `too_many_arguments` allowed on `send_lending`, `send_carrying` and `receive_serving`, which gained one argument each; clippy's other warnings were there before).
- **Boots** (under `flock /tmp/taaj-test64.lock`, KVM): each run once, on the after build (iso byte-identical to the one measured), 2026-12-23:
  - `ipcparts64-test`: **passed** (its numbers are the "after 4" row above);
  - `ipcbench64-test`: **passed** (the numbers above);
  - `thread64-test`: **passed** ("thread64-test passed": 64 pthread checks on 4 CPUs);
  - `race64-test`: **passed**;
  - `kill64-test`: **passed**;
  - `smp64-test`: **passed**;
  - `aarch64-thread-test`: **passed** (TCG);
  - `boot64-test`: **failed** (10:56-11:13), on one check only: `FAIL: running programs left processes, threads or channels behind`. The two `ps` tables: 29 processes, 37 threads each, 169 then 172 channels; handles changed in auditd 4 -> 5, packages 9 -> 10, init 347 -> 348 (and the shell, which the check leaves out), after `service restart init`. **Not this change:** the same tree with the three kernel files put back as they were (its iso byte-identical to the "before" one measured) failed `boot64-test` the same way, on the same check, with the same three +1s (auditd 4 -> 5, packages 9 -> 10, init 347 -> 348; fs and keeper had fewer). Every other check of both runs passed (crypto 111, ptytest 22, disk check 10). The coordinator says this is the M5 leak fixed after this tree's base (m5-all-1's 82384d19c, m5-boot-1: lazily opened private roots, init's pressure handle, a take-back bug in serve.rs), which this tree (766c72f96) does not have; `boot64-test` is to be run again once this branch is on top of it.

## Not done

- **`channel_call_reply`** (init's shape: the request on a shared channel, the answer on a channel of its own) does not defer: entry 1120 proposed `channel_call` and `channel_reply_receive` only, and init's requests are mostly queued (under 4 KiB, with an answer end: entry 1120), and a queued message is never deferred. Worth a look once the servers use `channel_reply_receive` (entry 1120's "Not done" 4, their owners').
- **The server's half in `ipcparts`.** `ipcbench calls`' server answers with a plain send and a receive, so `ipcparts` measures one direct switch of the two. A mode of `ipcbench calls` whose server uses `channel_reply_receive` would measure both (TheJat-WSL's `ipc` lane: `ipcbench` and `round_trip`, which would need CHANNEL_REPLY_RECEIVE among the server's events).
- **The choosing itself.** `hand_over` costs about what `pick_next` did; what is left of entry 685's ~250 ns of choosing is `schedule`'s work around it (the leaving thread's time charged, the switch's bookkeeping published). A finer look at those, part by part, is entry 685's "Not done" still.
- **A wait with a deadline** makes no direct switch (above).
- **Real hardware:** a PC and an ARM board, not measured.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | About 225 ns (19%) off a call's switch to its server under KVM, about 4% of a round trip; both switches go straight with `channel_reply_receive` |
| Every handle's rights checked | Nothing of the checks moved: the wake-up is deferred only after the message went, with every check made (K62, K251 step 2) |
| Every message charged to its maker | Unchanged: the queued path is untouched, a direct message with handles is charged as before |
| Priorities lent (K65, entry 308) | The held thread is lent before it is held and runs at the loan; a server's loan is given back only after its answer's wake-up (Bugs, 2); a hand-over happens only when `pick_next` would choose the same |
| The client's budget (K98) | The leaving thread's time charged as before (`ran`, under the switch's lock); the server takes the client's context as it takes the message, as before |
| The sync hold's release (K199, sched-30) | A held thread not switched to is queued with the release its wake-up would have had (RELEASE_NOW, RELEASE_HELD) |
| Affinity | Held only if it may run on this CPU, and checked again under the lock at the switch |
| Cycles refused (K66) | Untouched: the cycle checks come before the message goes |
| Signals and kills | The look after "I am waiting" asks `interrupted()`; a kill after it wakes the waker, so no hand-over is made and the wait goes on as `wait_while`'s, which returns false |
| No lost wake-ups | Rule 2 kept; a held thread is handed over or queued on every path; a deferred wake-up is made on drop if nothing took it |
| Microkernel | The policy stays in `sched.rs`, tested on the host; the mechanism only carries it out |
| Portable | Shared code: x86_64 and AArch64 both measured |

## Testing note

Start: `make run64`, log in, and run `ipcbench calls`, then `ipcbench all`.

| Type | You should see |
|---|---|
| `ipcbench calls` | `ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals`, and the round trips' median |
| `ipcbench all` | every line, among them `round trip, two programs, one channel, the server answering with channel_reply_receive: channel_call median ...` |
| `trace -c &` then `with programs ipcbench calls` | the round trip taken apart, 20 steps, as before |

Automated: `make ipcparts64-test` and `make ipcbench64-test` (the numbers), `make thread64-test`, `make smp64-test`, `make race64-test`, `make kill64-test`, `make boot64-test`, `make aarch64-thread-test`, and `make kernel64-test` (the scheduler's host tests).
