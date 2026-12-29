# lend-stall-1: K65's first lent call took 30 s on a busy host - the server had not got to its first wait

*Journal entry · TheJat-WSL, 2026-12-28. On `stack-night-4` (fc4307bb2), TheKernel 6ac05e4d. Found by MaK-WSL's test L3. TheTaaJ only: `user/src/bin/threadcheck.rs`. **No kernel change.***

## Why

Test L3 ran `aarch64-thread-test` (QEMU TCG, 4 CPUs) on a heavily loaded host. `threadcheck`'s K65 line said the first lent call took 30.18 s, and every later call took 110 us. It passed when run again on a quiet host, and no recent branch had touched the scheduler. It looked like a lost wake-up that a 30 s timer or tick rescued.

## Bugs

### 1. The test let a sleep of 20 ms stand for "the server is waiting"

**Cause.** `lent_priority` spawns a server thread. The server sets itself to nice 19 (the background class, K99) and then waits in `receive`. The main thread slept 20 ms, then started four busy threads at nice 5, one for each CPU. The comment said why: "The server waiting for requests first: lowered to nice 19 once the busy threads wait for CPUs, it would never run to wait at all." The 20 ms was only a guess that the server had got there. On a busy host, a TCG vCPU may not run for that long, so the server was still between `nice(19)` and its first wait when the busy threads took every CPU. From then on it was a runnable background thread behind four fair ones.

A call lends its caller's priority only to a thread in the channel end's queue of waiters (`WaitQueue::wake_all_lending`, from `readable_after_send`), or to the one that takes the message (`serve_at`). A thread that has never waited at the end is in neither place: the channel has no way to know it will serve. So the plain request timed out as the test expects, and the call `C` was queued, lent to nobody. The server ran only when something let a background thread have a CPU, and the test then went on. Every later call found the server waiting in its queue, so they took 110 us.

**Evidence: reproduced on demand.** A probe build held the server back 100 ms after `nice(19)` (a sleep), longer than the 20 ms, and changed nothing else. Then:

    threadcheck: a server at nice 19, 4 threads busy at nice 5: a plain request not answered in 200 ms; with a call, both in 281992086 us; then calls 110 us (median)

That is 282 s for the first call, then exactly the report's 110 us. The length of the stall is how long it took for something to let a background thread run: 30 s in L3, 282 s here. Nothing in the kernel waits 30 s.

**Ruled out.**
- *A 30 s timer or tick on the path.* There is none. Nothing in `sched.rs`, `ipc.rs`, `threads.rs` or `channel.rs` has a 30 s period or timeout, and the stall's length changes from run to run.
- *A lost wake-up or IPI (missing SEV/DSB, WFI not checked again).* After the first call, the same path ran 21 calls, 5 calls to a waiting server, and 12,000-19,000 calls in a row, all in microseconds. And the stall is made at will by holding the server back, with the kernel unchanged. A lost wake-up would not come only and always from that.
- *Something specific to aarch64.* The cause is in the test's order, which is the same on x86; L3 just happened to be the loaded aarch64 boot.
- *Lending to a queued thread (`change_rec`).* The first call is the only one that lends to a server that is runnable in a queue rather than blocked. That path was read through. It is not the cause: once the server waits first (the fix), the first call takes 2.5 ms, also with the server held back.

**Fix.** The main thread no longer sleeps. It calls the server with `H` (a hello) and waits for the answer, and the server answers that one request with `reply_receive` (CHANNEL_REPLY_RECEIVE): the answer and the wait for the next request in one call. However late the server runs, it holds the hello's loan (nice 0) until it is in its end's queue of waiters (`receive_serving`: a server with a loan joins before it gives the loan back, lend-race-1). So the busy threads cannot starve it before every later call can find it. That is the stall's fix, whichever way the answer goes. When the answer is copied straight to the waiting caller (the usual way), the kernel also joins the queue before it wakes the caller, and gives the loan back right after with interrupts off (`wake_and_wait`'s `between`). So when the hello's call returns, the server is in the queue and back at nice 19 for the plain request. When the caller was not yet waiting, the answer is queued and wakes it at once. The server, still lent, gets to the queue a moment later, well before the plain request 50 ms on. Only a host stall of the server's vCPU longer than that could make it take the plain request with the loan still held. That would show as a failed check ("answered while every CPU was busy"), not as a stall.

Why not a plain `send` and then `receive` for the hello's answer: between the two, the server is still lent nice 0 but in no queue. Held back there (the probe), it was still lent when the plain request came, took it, and answered: the test failed "a server at nice 19 answered while every CPU was busy at nice 5". With a plain send for the hello as well (no loan at all), the server held back there was never lent again, and the boot ran out with the steps unfinished.

**Not changed: the kernel.** A server that has never waited at an end cannot be found from that end. Lending to "whoever received here last" would also lend to a thread that has gone on to other work, as a plain send must not (the reason K65 lends only for calls). Threads serving real programs wait at their end before anyone calls them; this was the test's own start-up.

## Tests

The probe and mutant runs below are the aarch64 thread test's script (`kernel/kernel64/scripts/thread-test.sh`), booted with the given `threadcheck` build:

| threadcheck | Server held back 100 ms | First call | Later calls | Result |
|---|---|---|---|---|
| before | after `nice(19)`, before its first wait | 281,992,086 us | 110 us | fails the 50 ms limit (it is the report) |
| the fix | after `nice(19)`, before its first wait | 2,495 us | 35 us | passes |
| hand mutant 1: hello answered by `send`, then `receive` | between the two | - | - | fails: the plain request answered (lent still) |
| hand mutant 2: hello as a plain `send` + `receive` | between the hello's answer and the next wait | never | - | fails: the steps did not all run |

**Under load** (16 busy loops at nice 5 on the 24-CPU host, two boots at once, five rounds each of the version before and the fix): the first-call stall did not come back in these runs; it needs the server's vCPU held up for more than 20 ms at exactly that moment. First calls with the fix took 1.9-3.1 ms, and before 2.3-3.0 ms. The fix passed 5 of 5. The version before passed 4 of 5. Its one failure is a different check, written up below under "Seen, not fixed".

There is no host test: the change is the test program's start-up order. The kernel paths it relies on (join before give-back, lend-race-1; `wake_and_wait`'s order, K251) already have their own host tests.

Boots, with the fix (the final build):
- `aarch64-thread-test`, 3 runs, all passed. First call 1,756, 1,500 and 1,496 us; later calls 36-38 us.
- `thread64-test` (x86, KVM): passed. First call 45 us; later calls 4 us.
- `quickboot64-test`: passed.
- `boot64-test` (with `smp64-test`): passed.
- `aarch64-test` (the AArch64 smoke boots): all passed.

## Seen, not fixed

In one loaded run of the version *before* the fix (round 2), a later check failed: "call 9664 of many was not answered in 2 s: its server, between two requests, was lent nothing" (lend-race-1's loop of calls with a 2 s deadline). Nothing in the K65 code was found that explains it. The calls carry a deadline, so the request's wake-up is the plain lending one (`Deferred` dropped, `wake_all_lending`, the server sync-woken onto the caller's CPU). It may be a host stall of 2 s, or a real lending race between two requests. It was seen once in 10 loaded boots (0 of 5 with the fix, which does not touch that loop), and it is left for a lane that can catch it with a stall dump.

## Testing note

    make aarch64-thread-test

The K65 line's first call should be milliseconds (2-3 ms under TCG here), not seconds, also on a busy host. Under artificial load, as here: 16 loops at nice 5 on the host while it runs.
