# The network service takes a few messages a socket a turn (net-drain-1)

*Journal entry #1143 · TheJat-WSL, 2026-12-20. On `mak-1222` (d6dec55d2, TheKernel 5273f33). netescape-1's "What is still missing": the service takes one message per socket per wake. Files: `user/src/bin/net.rs` (the network service, this side's), a new program `udpdrain` and its boot step (`kernel64/scripts/udpdrain-test.sh`, new; `udpdrain64-test`, `aarch64-udpdrain-test`).*

## Why

netescape-1 found that the network service takes one message from a socket's channel per wake of its port. A program sending faster than that leaves up to 32 messages (CHANNEL_QUEUE_MAX) queued at the service; they go out one a turn after the program has ended, and the socket (and its port) stays bound until the last is read and the channel is seen closed. It made netescape's escape check flaky (netescape-1 fixed the test); the service's side was left.

## Design

As the card's frames are taken (`FRAMES_AT_ONCE`): a bounded batch per turn.

- `MESSAGES_AT_ONCE = 8`: a socket's turn takes up to 8 messages, the first because the port said one is there, each next only if `taaj::poll` says another (or the channel's closing) waits - `receive` waits, so without that look the service would sit on a quiet socket. A full queue then empties in 4 turns, not 32; a closed socket is let go in the same turn as its last message.
- **Fair**: the port hands its bound channels out in turn (the kernel's `Port::post` queues keys first in, first out), each re-armed only after its turn (`Bindings::update`). With a bound of 8, every busy channel gets 8 before any gets more; 8 sends to this machine are 8 frames in the loopback queue (256), well under it.
- **Flow control kept (TCP)**: a stream's channel is watched only while its connection has room for a whole message (`watched`). The batch asks the same before each further message - `Ringed::No`, not shut, `writable() >= STREAM_DATA_MAX` - so the service never takes more of a program's bytes than the connection can take (`Connection::write` takes what fits; the rest would be lost); the program waits as before. Ringed streams (K210) send doorbells, not bytes: one a turn, as before.
- Code: `socket` and `stream` became the batch loops; the old bodies are `socket_message` and `stream_message`, unchanged. `MESSAGES_AT_ONCE` and `waiting` sit before `may_use`, away from `FRAMES_AT_ONCE` (which k228-1 changes).

**How it combines with k228-1 and k203-1**: neither touches `socket`, `stream` or the lines before `may_use`; k228-1 changes `FRAMES_AT_ONCE`, adds `end_of_batch` and begins/ends a batch around the frame loops in `main`; k203-1 changes the loopback loop in `main`. `git merge-tree` of this branch with origin/k228-1 and with origin/k203-1: both clean, no conflict. A socket's batch may send to this machine; those frames are taken at the top of the next turn, inside k228-1's loopback batch, as one message's were. With origin/netescape-1: its test passed with this change (Testing note); the two change different files, except `docs/who-does-what.md`, where both add a row at the same place (keep both).

**udpdrain** (new): through 127.0.0.1, (1) one program's send rate (4000 datagrams of 64 bytes, a full queue waited out) and delivery rate; (2) two sockets sending in turns of 8 for a second, the receiver read after each round: both delivered, the fewer at least a third of the more (else "a socket starved"); (3) a socket filled (32) and closed at once while another keeps the service busy: time until its port can be bound again. All the while a quiet socket that sent one datagram stays open: a service that waited on it would stop every part.

## Bugs

1. **The service took one message per socket per wake** (evidence: netescape-1's 32 late datagrams a child; the "before" numbers below). Cause: `socket`/`stream` received once a turn. Fix: the batch above. Proof: in three before/after pairs the change sent faster in every pair (1.3x to 1.9x), its queue was full less often, and a closed socket's port came free sooner in each, with fewer binds refused; every network test passed.
2. **udpdrain's first delivery rate counted its own 2-tick wait for stragglers** (86,643 a second against 146,217 sent, the first baseline run). Fix: the time is taken at the last datagram's coming. Proof: delivered and sent rates agree since (e.g. 4,000 sent at 243,649 a second, delivered at 243,273).
3. **udpdrain's fairness part failed on AArch64 - before the change as after** (`2464 and 0 delivered`, "a socket starved"). Cause: the test, not the service: it sent 32 from each socket before reading the receiver, whose own queue holds 32; on AArch64 the service passes each datagram on as it is sent (`the queue full 0 times`), so the first socket's 32 filled the receiver and the second's were dropped there every round. The same image built with mak-1222's net.rs failed the same way (2400 and 0). Fix: rounds of 8 from each (two fit the receiver), read after each. Proof: `aarch64-udpdrain-test` then passed, 2568 and 2568 delivered.
4. **udpdrain did not catch a service that waits on a quiet socket** (mutation 1, below, passed twice). Causes: each part's sockets were closed at its end, and a closed channel ends the wait; and with a quiet socket added, init stops a service whose pings go unanswered for 4 s and starts it again with its sockets from the hold (K59), so udpdrain still passed, late (`[init] net has not answered for 4 s - stopping it`). Fix: the quiet socket kept open throughout, and the script fails if init had to stop net. Proof: mutation 1 then failed; the change passes.

## Not done

- **The stream batch's room check is not reached by any boot test**: every program here takes the rings (K210), so stream bytes come in the rings, not messages; only a program declining them (netescape's odd seeds, which send no checked bytes) or one whose ring mapping fails uses the message path. Mutation 2 (the room check dropped) passed `tcp64-test`, `netbench64-test` and `udpdrain64-test`. A test that declines the rings and checks the bytes is the next step (it needs the stream protocol spoken by hand, as netescape does).
- One `netescape64-test` run of five on this branch without netescape-1's test failed, and its log was overwritten before I read it (my queue kept one log per test name). The other four plain runs and the three with netescape-1's test passed. netescape-1 measured 1 of 5 failing on `mak-1222` from the race this change shortens; I cannot say this one was that race.
- `MESSAGES_AT_ONCE = 8` was chosen, not measured against 4 or 16.
- The resource hold netescape-1 noted (a socket's channel parked in a full connection's message keeps the port) is not changed.

- **From the independent review** (no bugs found; slots read again each pass, re-arming unchanged, the stream rule equal to `watched`'s). Not changed:
  - **Ring frames:** frames already in a card's ring with no doorbell (K54) are taken only when `port_wait` finds nothing ready. With many always-ready sockets, a turn is now up to 8 sends instead of 1, so those frames, and the TCP ACKs among them, may wait longer. This was so before the change. To test: N busy UDP senders plus a TCP transfer on a K54 ring card.
  - **Loopback UDP:** up to 8 datagrams a turn reach a local receiver's queue of 32, so loopback tests that count datagrams may see more `not_taken` drops than before. That is legal for UDP.
  - **Doorbells:** a Ringed::Yes stream still takes one message a turn, by design.
  - **Fairness:** it rests on `port_wait` handing ready keys out in FIFO order, which the kernel was not checked for.

## The goals

Reliable: a program's datagrams leave soon after it sends them, and its port is free soon after it ends. Fast: fewer wakes per message. Fair: bounded, every busy channel in turn.

## Testing note

TheJat-WSL, KVM, every boot under `flock /tmp/taaj-test64.lock` (shared with other lanes: the machine was loaded, so absolute numbers vary run to run; compare within a pair).

**Before and after, alternated** (`udpdrain-test.sh` on two saved ISOs, mak-1222's net.rs and this one's; the udpdrain of before Bugs 3 and 4's fixes, its fairness part then bursts of 32):

| pair | sent a second (before / after) | queue full (times) | fair, delivered in 100 ticks (both sockets) | port free again after a full close |
|---|---|---|---|---|
| 1 | 91,701 / 119,160 | 763 / 410 | 90,249 / 121,802 | 838 us, 3 binds refused / 670 us, 2 |
| 2 | 99,810 / 190,401 | 1803 / 541 | 114,305 / 176,526 | 857 us, 2 / 845 us, 1 |
| 3 | 166,452 / 243,649 | 2550 / 114 | 163,636 / 250,311 | 1250 us, 4 / 494 us, 1 |

Fairness was even before and after (e.g. 125,280 and 125,031 delivered).

**The change, passed:** `udpdrain64-test`, `net64-test`, `tcp64-test`, `ip64-test`, `ipv6-64-test`, `http64-test`, `netbench64-test` (x86_64 virtio and e1000e, and its AArch64 boot; e.g. TCP out 110 MB/s, in 122 MB/s, loopback 581 MB/s), `aarch64-net-test`, `aarch64-tcp-test`, `aarch64-netescape-test` (24,481 probes, 0 escapes, 0 odd), `aarch64-udpdrain-test` (after Bug 3's fix: 2568 and 2568 delivered; a full socket's port free 3.1 ms after its close under TCG). `netescape64-test` as on this branch: 4 of 5 passed (Not done); with origin/netescape-1's netescape.rs and netescape-test.sh put in (not committed): 3 of 3 passed, 192 of the 192 parting datagrams seen each time, 0 escapes, 0 odd.

**Mutations** (each built and booted, then restored):
1. The `waiting` look taken out of the socket batch (the service receives up to 8 whatever is there): passed `udpdrain64-test` first without the quiet socket and then with it (Bug 4); with the script's check for init stopping net it **failed**: `[init] net has not answered for 4 s - stopping it`, `FAIL: the network service stopped answering`.
2. The stream batch's room check taken out: passed `udpdrain64-test`, `tcp64-test`, `netbench64-test` - not caught (Not done).

**Final udpdrain** (the quiet socket, rounds of 8, the init check), the change, passed:
- x86_64: 4,000 sent at 273,307 a second (delivered at 271,685), the queue full 233 times; fair 126,234 and 126,146 delivered; a full socket's port free 267 us after its close;
- AArch64 (TCG): 4,885 a second; fair 2,496 and 2,496; port free after 2,965 us (no `has not answered` in either log).

Not run: the whole `make test64`.
