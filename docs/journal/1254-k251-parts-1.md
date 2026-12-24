# k251-parts-1 (K251): the round trip to a server answering with channel_reply_receive, taken apart

*Journal entry · TheJat-WSL, 2026-12-23 (M6). On k228-rx-1 (dffb3f385), TheKernel k251-parts-1 on k228-rx-1's 31e45fc. TheKernel: `abi/src/trace.rs` (`round_trip::Way`, `round_trip::take_apart_as`), `kernel64/scripts/ipcparts-test.sh`. TheTaaJ: `user/src/bin/ipcbench.rs` (`calls replying`), `user/src/bin/trace.rs`. The "Not done" item of MaK-WSL's k251-switch-1 entry: "The server's half in `ipcparts`".*

## Why

k251-switch-1 (MaK-WSL, not yet merged) makes both switches of a round trip go straight from one thread to the other - but only when the caller uses `channel_call` and the server `channel_reply_receive`. `ipcparts`, the test that takes a round trip apart step by step, makes its calls to a server that answers with a plain send and a receive (`ipcbench calls`), so it can measure only the first of the two switches. Its entry says so and names what is missing: a mode of `ipcbench calls` whose server uses `channel_reply_receive`, and `round_trip` knowing that server's events. This branch adds both. Nothing in the kernel changes: it is the measure, for this branch's and k251-switch-1's boots.

## Design

- **`round_trip` tells the two servers apart by the call the server came back from with the request** (`take_apart_as`, returning a `Way`): a channel_receive, it answers with a send and then receives (`Way::SendReceive`, the steps as before); a channel_reply_receive, it answers and waits in that one call (`Way::Replying`). Any other call: not taken apart. A server cannot come back from a receive and answer by reply_receive in the same round trip, and such a trace is not taken apart (no send there to find).
- **A replying server's steps are the same twenty, two of them empty.** Back in its program (from `SYSCALL_END` of channel_reply_receive), its program until the answer (to `SYSCALL` channel_reply_receive), the answer copied, the caller woken - then there is no send's return and no receive's entry: steps 12 and 13 take no time, and step 14 ("-> waiting") is timed from the caller woken. The table's rows, `whole` and every other step are unchanged, so the two tables compare row by row.
- **`take_apart` is `take_apart_as` without the way**, so every caller as before; `trace -c` now counts the replying ones too (`trace: of those taken apart, answered by channel_reply_receive: N`, a line of its own: `ipcparts-test.sh`'s patterns for the line before are unchanged).
- **`ipcbench calls replying`**: the same paced calls (ten a tick, two seconds) to the server `ipcbench` already has for reply-and-receive (`serve_replying`, k251-1's), and their median: `ipcbench: calls answered by channel_reply_receive, 10 a tick: N round trips, median M ns, 99% P ns`. Without `replying`, `calls` is as it was.
- **Every answer is now checked, in both modes**: each request carries its number, and its answer must be 16 bytes, no handles, equal to it (`ipcbench: a call failed: its answer was not its request's` otherwise). Before, `calls` checked only that each call succeeded.
- **`ipcparts-test.sh`**: after the untraced run, `== replying ==`, then `trace -s 4 -e 0 -c &` and `ipcbench calls replying`. The checks so far read the log up to that line; the replying part is checked on its own: its calls made, at least 100 round trips seen and half taken apart, **every one taken apart answered by channel_reply_receive**, 21 medians. The first part must count 0 replying (its server sends and receives). The summary table gets the replying run's rows ("..., the server replying and receiving in one call") under the others. The boots' time limits: 150 s (PC) and 240 s (AArch64), for the third run.

## What changed

- `kernel/abi/src/trace.rs`: `round_trip::Way`, `take_apart_as`, `event`, `BACK`, `NOT_REPLYING`; a test.
- `kernel/kernel64/scripts/ipcparts-test.sh`: the third run and its checks; the time limits.
- `user/src/bin/ipcbench.rs`: `paced_calls(replying)`; each answer checked.
- `user/src/bin/trace.rs`: the count of replying round trips.

## Bugs

None found in code that ran. One weakness fixed on the way: `ipcbench calls` took any answer - a late one, or another request's - as its call's (only `is_err()` was looked at). A round trip measured on a wrong answer would have measured nothing; with the server's way new here, the check came first. Proof: by reading; the boot below runs it on every call.

### Bug 1 (MaK-WSL's test round 2): the plain run's trace counted 15 round trips answered by channel_reply_receive

- **Evidence.** `make ipcparts64-test` in MaK-WSL's round 2 failed on AArch64: `trace: of those taken apart, answered by channel_reply_receive: 15 (the server sends and receives)` - the check on the first traced run, `ipcbench calls`, which wants 0.
- **Cause: the check was right and the program was wrong for it.** `paced_calls(false)`, right after its two seconds of paced calls, ran `both_ways_k251(to_it)` (k251-1's comparison), whose part (2) makes 17 `channel_call` round trips to the server answering with channel_reply_receive (`calls_to(REPLY_RECEIVE)`) - still inside `trace -s 4`'s span. So the first trace held round trips of both ways; those to the replying server, taken apart, were counted as replying, rightly. On AArch64 (emulated, the program started late into the span and everything slow) the span still covered them; the plain run's "0" held only by luck of timing. Not a kernel or `trace` fault: `round_trip::take_apart_as` classified each round trip correctly.
- **Fix (ipcparts-fix-1): the comparison out of the traced span, the check kept as it was.** `both_ways_k251` now runs only as `ipcbench ways`, a mode of its own with its own server; `calls` makes no call to any other server before or after its paced calls (its doc comment says so). `ipcparts-test.sh` types `with programs ipcbench ways` after the untraced `calls`, after `wait` (so after the first trace has ended) and before `== replying ==`, and still requires its line (`ipcbench: a request with a handle to a server waiting in its receive ...`) in the log before `== replying ==`, and still requires `answered by channel_reply_receive: 0` of the first trace. Loosening the check (any count, or "at most 17") would have hidden a real mix-up of the two ways.
- **Proof.** By reading: between `trace -s 4 -e 0 -c &` and `wait` the only program run is `ipcbench calls`, whose calls go to `serve_calls` alone (the server answering with a send and a receive; its `both_ways` before the paced calls goes there too), and `deadline_gone` and the port waits after them make no call. `cargo check` and clippy as below; `sh -n`. The boot is MaK-WSL's (the testing note). Not booted.

## Tests

- `cd kernel/abi && cargo test --release`: 101 passed; new `a_round_trip_answered_by_reply_receive_is_taken_apart`: the steps' times exactly (back in its program, to the answer, copied, woken, 12 and 13 zero, woken -> waiting, the switch back), the whole round trip 1000 ns as the plain one, `take_apart` equal to `take_apart_as`, the second round trip found; another program's call ending meanwhile on another CPU is not the server's; back from another call (channel_send): not taken apart; back from a receive but answering by reply_receive: not taken apart; the answer's event lost: not taken from the next round trip. The plain round trip says `Way::SendReceive`.
- **Mutations of `round_trip`**: 5 of 6 caught (the way never Replying; steps 12 and 13 not skipped; the server's call numbers not changed for Replying; another step skipped (12, 14); the server's pid not required of the call it came back from - caught by the test added for it). Not caught: "any other call -> `SendReceive`" instead of "-> not taken apart": an equivalent mutant - the step-8 search then looks for channel_receive's end, which is not there either, so the round trip is not taken apart all the same.
- `user/`: `cargo check --release --bin ipcbench --bin trace` for x86-64 and `--target aarch64-unknown-none`: no warnings; clippy: none in these files. `kernel64`: `cargo check --release --lib`: none. `sh -n ipcparts-test.sh`: OK.
- **Not booted.**

## Not done

- **The real servers on reply-and-receive** (K251's row, their owners'): fs, dev and the other file services (`serve.rs`) and `taaj::pool` wait at a port over many channels (`port_wait`), and `channel_reply_receive` waits at one channel. They would need a port form of it (an answer, then a port wait, in one call) - a design of its own, not a change of the servers; not started here.
- **The numbers**: the boot below; this branch claims none.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The measure for k251-switch-1's second switch; nothing on any path changes |
| Measured, not guessed | Every taken-apart round trip's way is known and counted; a trace in which the two ways mix is not taken apart; each answer checked |
| Old tools | `take_apart` and `ipcbench calls` as before; the summary table's first rows unchanged |
| Portable | Both machines, as `ipcparts` was |

## Testing note

**Not booted.** For MaK-WSL:

1. `make ipcparts64-test` (the PC on 1 and 2 CPUs, AArch64 on 1 and 2): passes; `build/ipcparts64.log.summary` has the rows "..., the server replying and receiving in one call" with "round trips to the server replying ... taken apart, of those seen" at least half, on all four machines. On this branch's base (no k251-switch-1) both switches are the old ones; with k251-switch-1 merged, "the server woken -> its thread chosen" and "the caller woken -> its thread chosen" should both fall in the replying rows, and only the first in the plain ones. That comparison - the same boot, on top of k251-switch-1 - is the measurement this branch is for.
   With ipcparts-fix-1 (bug 1): the first trace's `answered by channel_reply_receive: 0` on all four machines; `ipcbench ways`'s line once in each log, after `== untraced ==`.
2. `make ipcbench64-test` and `make trace64-test`: pass as before (`ipcbench all` and `trace` unchanged but for the extra line).

Start: `make run64`.

| Type | You should see |
|---|---|
| `trace -s 4 -e 0 -c &` then `with programs ipcbench calls replying` | `ipcbench: calls answered by channel_reply_receive, 10 a tick: ... round trips, median ... ns`, then trace's table and `trace: of those taken apart, answered by channel_reply_receive: N` with N the number taken apart |
| `with programs ipcbench calls` | as before, and `... answered by channel_reply_receive: 0` from a trace run with it |
| `with programs ipcbench ways` (ipcparts-fix-1) | `ipcbench: a request with a handle to a server waiting in its receive and to one not yet, and an answer by channel_reply_receive and by a send and a receive, gave the same answers, ...` - the line `calls` printed before |

Automated: `cd kernel/abi && cargo test --release round_trip`; `make ipcparts64-test`.
