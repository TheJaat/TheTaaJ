# reply-match-1: a port's key handed to one waiter only - two of a pool's threads were handed one client's key at once

*Journal entry · TheJat-WSL, 2026-12-25. On main 831046758, TheKernel e5ffca9b. TheKernel: `kernel64/src/portkeys.rs` (new: a port's keys, host-tested), `kernel64/src/ipc.rs` (`Port` keeps its keys in `portkeys::Keys`; `take` claims), `kernel64/src/lib.rs`, `kernel64/scripts/ipcbench-test.sh` (`ipcbench pool 10` on each boot). TheTaaJ: `user/src/bin/ipcbench.rs` (`ipcbench pool [N]`, each failure said).*

## Step 0

- No item row: a report from one ipcbench run on k264-6's images (TCG, 2 CPUs): the port_reply_receive pool line said "every reply its own request's, no client served by two threads at once: NO". Not seen in 8 KVM runs.
- Journals: k251-port-1 (entry 1290) added the line and `taaj::pool::serve_answering`; K73's pool and the port (ipc-2) are older. No branch named reply-match.
- Unmerged branches near the code: k251-regs-1 (TheKernel 0afa55df) changes `send_direct`, `receive_serving` and adds `put_back`; it touches `port_reply_receive` only in one call's argument list, not `Port`. k252-wake-1/-2 change threads.rs and one line of ipc.rs far from the ports. No origin branch touches `Port`, `PortState` or `port_bind`: this merges with each of them without a conflict.

## Bugs

1. **A port's key could be handed to two waiters at once.**
   - **What "NO" meant.** Each of the line's four pools (plain calls and port_reply_receive, 1 and 4 threads) is good when every client's 400 calls came back with its own request and the server counted no client being served by two threads at once (a `busy` flag per client, swapped true at the start of the work, false before the answer goes). "NO" is any of the four failing either way; the old line did not say which. The check itself cannot be falsely tripped by the bench: the flag is cleared before the answer is sent and the key is armed again only after it (in the same call, or by port_bind after), the clients' calls have no deadline, and no signal or THREAD_INTERRUPT reaches them. A client served twice can only be a key handed out twice.
   - **Evidence** (`ipcbench pool`, below, on main's images, TCG):
     - 2 CPUs: `pool round 3, 4 threads, port_reply_receive, no work: NO - 1 times a client served by two threads at once`;
     - 2 CPUs: `pool round 2, 4 threads, plain calls, 50 us of work: NO - 1 times a client served by two threads at once` - the plain port_bind/port_wait pool too, so not port_reply_receive's own;
     - never a reply carrying another request (the client now checks all 16 bytes, its own number among them).
   - **Cause** (`Port::take`): a key was popped from the queue (no longer queued, still armed), the port's lock let go to ask its channel end whether it is ready, then the key disarmed and handed out. A post in that window - the serving thread arming the key again (`arm_bound` from port_reply_receive's REARM, or port_bind) racing the client's next message, each of which posts when it sees the other - found the key armed and not queued, and queued it again. A second waiter popped it, found the end ready (the message still there), and both disarmed and took it. In port_reply_receive one takes the message and the other gets the key alone and receives on the channel itself; in the plain pool both receive. Rare: it needs the post to land between the pop and the claim, a few instructions apart - more often under TCG, whose CPUs run in slices.
   - **Fix:** the keys' bookkeeping moves to `kernel64::portkeys::Keys` (bind, remove, arm, post, pop, claim), pure and host-tested; `Port` keeps it under its lock as before. The step after the pop is a claim: refused if the key is no longer armed (another waiter claimed it first) or bound otherwise since; one that succeeds disarms and takes back a copy queued meanwhile (the hand-out answers for it, and no waiter is woken for nothing). An end found closed lets its binding go only if it is still that binding.
   - **Proof:** `portkeys::tests` fail before the claim's check (`of_two_waiters_that_popped_one_key_only_one_claims_it`, and `every_order_hands_the_key_out_exactly_once`: "handed out 2 times") and pass after; the boots below.

## Tests

- Host: `cargo test --lib` in kernel64: 774 passed, 3 ignored; `portkeys`: 6, among them every order (30) of two waiters' pop-then-claim and a post.
- Hand mutants of `portkeys` (each alone, then restored), 11: the claim ignoring armed, ignoring its binding, keeping the queued copy, keeping the queued flag, not disarming; pop keeping the queued flag; post ignoring queued, ignoring armed; bind dropping queued; arm ignoring its binding - each killed. Survived: pop ignoring armed - equivalent now, since a claim takes back the queued copy, so no disarmed key stays queued (the claim refuses one anyway).
- In-guest loops, `with programs ipcbench pool 60` typed 4 or 8 times a boot (6 pools a round: the two of `all`'s step 5, the four of step 6), TCG, one boot at a time:

| Kernel | CPUs | Rounds (boots) | Pools | Failed pools |
|---|---|---|---|---|
| main (before) | 2 | 1080 (3) | 6480 | 4 - 3 plain calls, 1 port_reply_receive, all 4 threads, each "1 times a client served by two threads at once" |
| main (before) | 4 | 720 (2) | 4320 | 2 - 1 plain calls, 1 port_reply_receive, 4 threads, the same |
| this branch | 2 | 960 (2) | 5760 | 0 |
| this branch | 4 | 420 (1) | 2520 | 0 |

  Before: 6 in 1800 rounds, one in 300; at that rate 1380 rounds would show about 4.6, and none at all about 1 time in 100. Some boots ran fewer rounds than typed: with the host busy a command took over 90 s and the next was typed into it.

- `make quickboot64-test`: passed.
- ipcbench64-test with its new step: see the testing notes of the round this is merged with.

## Not done

- KVM: 8 runs did not show it, and no KVM loop was run here; the race is the same code.

## The goals

One client, one server thread at a time - what a port's keys promise a pool, now held under a race the emulator found.

## Testing note

Automated: `make ipcbench64-test` (each boot now also runs `ipcbench pool 10` and wants "0 failed"); host: `cargo test --lib` in kernel64 (`portkeys`). By hand, for a long look: `with programs ipcbench pool 200` on a TCG machine with 2 CPUs.
