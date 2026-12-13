# A server between two requests, lent nothing, that never ran again (lend-race-1)

*Journal entry #NNN · lend-race-1, written on MaK-WSL (sched), 2026-12-13. Found by night-b8's first full test: `aarch64-thread-test` hung. On night-b19 (2fb4ba9c2).*

## Why

A `channel_call` lends its caller's priority to the server (K65, entry 308): a server at nice 19 answers an important client even while busy threads hold every CPU. `threadcheck`'s `lent_priority` checks it with four busy threads at nice 5. In night-b8's second try it hung under emulation, and passed when run again.

## Bugs

### 1. The loan given back before the server could be found again

**Evidence.** `thread.log` stops inside `lent_priority`; `thread.log.stall` has the four CPUs in the busy threads' loop, and the client waits for an answer. The hang itself was not caught in the act: the cause below is read in the code, and fits.

**Cause** (read in the code, `receive_serving` in `ipc.rs`). A server that asks for its next request did, in this order:

1. saw that its channel is empty;
2. gave its loan back (`threads::served`): nice 19 again;
3. went into the channel's queue of who waits (`WaitQueue`), in the wait that follows.

A tick between 2 and 3 takes its CPU: four more important threads want it. It is ready, but nice 19, behind them for ever. The next call looks in the queue for whom to lend to (`wake_all_lending`), finds nobody, and waits for an answer that cannot come. The comment there said "if one comes after this look, its wake-up lends again", which is true only once the server is in the queue.

**Fix.** In the queue first, then the loan given back - and only if there is still nothing to serve, looked at under the channel's lock:

| A message is put there | What happens |
|---|---|
| before the look | it is seen, the loan is kept, and the server takes the message with it |
| after the look | the sender finds the server in the queue, and lends to it |

`WaitQueue::join` and `leave` are new; `served` says whether there is a loan, so a server with none takes no lock more. The channel's lock is an `IrqLock`: no tick comes while it is held, so a server back at nice 19 cannot lose its CPU with the lock in its hand.

**Proof.** `threadcheck` makes calls one after the other for 1.5 s to the server at nice 19, each with a deadline of 2 s, so a lost one is said at once and by its number. Booted on night-b8's tree, AArch64 (the CPU emulated), this test with each kernel, three times each (2026-12-13): the kernel before, 3 of 3 failed - calls 3918, 300 and 956 were never answered; with the fix, 3 of 3 passed, 20 696 to 22 157 calls each. On the PC `thread64-test` passed with 194 321. So the race was real, and not rare: `aarch64-thread-test`'s failure in night-b8's full test is put down to it.

## Design decisions

| Decision | Instead of | Why |
|---|---|---|
| Join the queue, then give the loan back | Keep the loan until the thread sleeps | Giving it back inside the scheduler's sleep needs the scheduler to know about channels; the queue is already what a sender looks in. |
| Look again under the channel's lock | Join, then give back at once | A message put there between the first look and the join woke nobody: the server would go on without its loan and could lose its CPU before taking it. |
| A stress of real calls | A host test of the order | The order is between a tick, a queue and a lock in three files: only the real ones have it. `holds_loan` has its host test. |

## Risks

- A server's first wait after a request takes the channel's lock once more, only when it holds a loan.
- A server thread in the queue that then finds a message leaves it itself (`leave`): a wake-up meanwhile is one too many, which every wait here allows (it looks again).

## Testing note

```
make thread64-test aarch64-thread-test
```

The log has `threadcheck: N calls one after the other to a server at nice 19, every one answered`.
