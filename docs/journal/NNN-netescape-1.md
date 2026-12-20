# netescape's late datagrams: a child's socket settled before the next child (netescape-1)

*TheJat-WSL, 2026-12-19. On `mak-1222` (d6dec55d2, TheKernel 5273f33). K248's network step (escape-net-1, entry 884) is this side's: `user/src/bin/netescape.rs` and `scripts/netescape-test.sh` are The-Jat's files from that branch. No change to the network service, the kernel or anything of MaK-WSL's.*

## Why

A sibling lane found `make netescape64-test` failing on `mak-1222` (4ff06cb1b, TheKernel 7172015), 3 runs out of 3:

```
netescape: ESCAPE seed 6: a datagram from 127.0.0.1 port 49158, neither the parent's nor the child's
```

`mak-1222` was about to go into full-1222, so the failure had to be understood first: a real escape (the service sending for the wrong socket) or the test.

## What it was

The port is the previous child's. The parent binds two sockets (49152 sender, 49153 watched); each child's socket is bound next (seed 1 49154, ... seed 5 49158, seed 6 49159). The bytes start with `from-the-child`, the tag in everything a child sends. So seed 5's datagrams arrived during seed 6.

How:
- A child sends datagrams on its socket's channel faster than the service sends them on. The kernel keeps up to 32 messages (`CHANNEL_QUEUE_MAX`) at the service's end.
- The service takes one message per wake of its port (`net.rs`'s main loop). After the child has ended, the messages still queued are read and sent one at a time, and the socket is let go only when the read finds the channel closed, after the last one.
- After a child ended, the parent read the watched socket once more without waiting (`receive_until(now)`) and went on to the next child. Whatever the service sent after that arrived in the next child's time, from a port that was neither the parent's nor the new child's.

Measured with a temporary line in the parent (not committed): **32 datagrams from each child were read after it had ended**, a full queue's worth. In one run the service's counters for one child: 143 undelivered (its own loopback queue full), 164 not taken (a socket's queue full), 192 to no such port. Nothing was wrong in the service: datagrams sent before a close are sent, and a loaded network drops some.

Not new in `mak-1222`. **origin/main (1ac81beae, TheKernel 0f0042c) fails the same way**, unchanged: see the Testing note's counts. The kernel's scheduler changes in `mak-1222` (sched.rs, threads.rs) may make it more frequent on a loaded machine; I did not bisect them, because the race is in the test on both sides and a 1-in-3 flake needs many runs a step.

## Design

The parent must not start the next child before the service has finished with the last one's socket. The service says when: the socket's port is free again. So after each child:

1. **`settle`:** bind the child's port (`UDP_BIND` with that port) until it is not `IN_USE` (at most 10 s, then odd). Each refusal: read the watched socket (2 ticks) and the far end of the child's connection.
2. Why that is enough: the service closes the socket only after reading every queued message (the kernel gives PeerClosed only once the inbox is empty), and what each datagram sent to this machine goes into the service's loopback queue, which it empties at the top of every turn, before it takes the next request. So when the bind answers OK, everything the child's socket sent is in the watched socket's channel, or was dropped. None can come later.
3. Then the watched and parting sockets are read to the end, then the bystander's usual round.
4. After that a datagram from the old port is a real escape: the service sending for a socket it no longer has. The check stays as strict as it was.

The far end is read during `settle` because of a deadlock found by the first try (Bug 2).

**A test for it.** The fuzz traffic hits this only when timing lines up. So each child now ends on purpose with the case: after its rounds it sends a whole queue's worth (32, `CHANNEL_QUEUE_MAX`) of datagrams `from-the-child parting`, waiting out a full queue a tick at a time, and exits at once, leaving them in its socket's channel. They go to a **parting socket** of the parent's, where nothing else is sent:
- one from the child's port with those bytes counts as a parting datagram;
- anything else there from a port that isn't the current child's is an escape.

Without `settle` they come in the next child's time, and they are escapes. The done line now says `N of the M sent as they ended`, and the script needs N to be at least 1. N may be less than M: under the flood the service's loopback queue (256 frames) fills and drops some, as a network does (measured above; one run with 8 a child saw 40 of 48). So the count is not required to be equal.

## What changed

- `user/src/bin/netescape.rs`:
  - `Parent::settle` (the port bound again, the watched socket and the child's far end read meanwhile);
  - the watched socket's reading split out as `datagram`;
  - `parted` for the parting socket;
  - `far_end` for the child's connection's far end (before, a loop after the last bystand);
  - each child's parting datagrams, counted in its report (`parted N`);
  - the done line's new count.
- `kernel64/scripts/netescape-test.sh`: the done line's regex needs at least one parting datagram seen; the header says why.

## Bugs

1. **netescape counted a child's late datagrams as an escape in the next child's time** (evidence: the failure above; here 1 of 5 runs on `mak-1222` failed, `ESCAPE seed 2: a datagram from ... port 49154`, seed 1's port; on origin/main 3 of 5 failed the same way). Cause: the parent read the watched socket once, without waiting, after the child ended, while up to a queue's worth of the child's datagrams were still to be sent by the service. Fix: `settle`. Proof: every run after the fix passed (see the Testing note), with every parting datagram that wasn't dropped seen in its own child's time; mutations 1 and 3 fail.
2. **The first `settle` waited 10 s and gave up on seeds 1 and 3** ("the service still had its socket 1000 ticks after it ended"). Cause: the parent read the child's connection's far end only after `settle`. Until it did, the connection's window was full, and the service stopped watching the connection's channel (`watched`: a stream's channel only while it has room). A message waiting there carried a copy of the child's own socket's channel, which the child attaches at random, so the socket's channel never closed. Fix: the far end is read inside `settle`'s loop. Proof: no such odd in the runs after; mutation 2 brings it back.
3. **The parting datagrams sent to the watched socket were all lost** (first try: "0 of the 48 sent as they ended"). Cause: the watched socket's queue is full by a child's end (32 read after each child, above), so the service drops what comes next (`not_taken`). Fix: a parting socket of their own. Proof: 48 of 48, 40 of 40 seen in the runs after.
4. **8 parting datagrams a child did not make the race sure**: with `settle` taken out (mutation 1) one run still passed, all 48 seen in time - the parent's own bystander round and the next child's start gave the service time to send 8. Fix: a whole queue's worth, 32, waiting out a full queue. Proof: mutation 1 then failed 3 runs of 3, and the fixed parent saw 192 of 192 in each of its runs.

## What is still missing

- **The service takes one message per socket per wake**, so a socket's backlog drains slowly while other channels are busy. It isn't wrong, but a few at a time (as `FRAMES_AT_ONCE` does for frames) would empty a dead program's socket sooner. Not changed: it is the service's fairness and nothing failed because of it.
- **A program can keep its socket (and port) bound after it ends** by parking a copy of the socket's channel in a message on its own connection's channel while that connection's window is full (Bug 2's mechanism). It holds the port only while the connection lives, and the parent's reading frees it. It is a resource hold, not an escape: no other program's bytes are reached. Noted for the service's lane, not changed.
- `aarch64-netescape-test`: see the Testing note.

## The goals

Secure: an escape report means an escape again, so a flaky fuzzer doesn't teach people to rerun it. Reliable: the next child starts only when the service has finished with the last.

## Testing note

All on `netescape-1` = `mak-1222` (d6dec55d2) + this change; TheKernel 5273f33 (unchanged); TheJat-WSL, KVM; boots under `flock /tmp/taaj-test64.lock`.

**Before the fix**, `make netescape64-test` unchanged (6 programs, 20 rounds, seed 1):
- on `mak-1222` (d6dec55d2): 1 failed of 5 (`ESCAPE seed 2: a datagram from ... port 49154`, seed 1's port, the bytes `from-the-child...`);
- on origin/main (1ac81beae, TheKernel 0f0042c): 3 failed of 5 (seed 4 getting port 49156's, seed 2 getting 49154's twice). So it is not from `mak-1222`.

**After**, the final code (32 parting datagrams a child), each passed:
- `netescape64-test` 5 times, each 0 escapes and 0 odd, and 192 of the 192 parting datagrams seen every time. One done line: 24,415 probes, 3,261 passed on, 186 datagrams from the children seen, 6 channels given up. Earlier tries of the fix with 8 a child also passed 5 of 5 (48 of 48, 40 of 40, 40 of 48, 40 of 40, 48 of 48 seen).
- `aarch64-netescape-test`: 24,458 probes, 861 datagrams from the children, 192 of 192 parting datagrams seen, 0 escapes, 0 odd.
- `net64-test`, `tcp64-test`, `boot64-test` (with `smp64-test`), `aarch64-net-test`.

**Mutations** (each built and booted with `netescape64-test`, then restored):
1. `settle`'s call taken out: with 8 parting datagrams it passed once (Bug 4); with 32 it failed 3 runs of 3, e.g. `ESCAPE seed 3: a datagram on the parting socket from 127.0.0.1 port 49156, not the child's` (seed 2's port), and in another run 4 escapes with 154 of 192 seen.
2. The far end of the child's connection not read inside `settle`: failed, `seed 1: the service still had its socket 1000 ticks after it ended`, and the same for seed 3 (Bug 2).
3. `settle` taking IN_USE as done (it no longer waits): failed, `ESCAPE seed 4: a datagram from 127.0.0.1 port 49157, neither the parent's nor the child's`.

Not run: the whole `make test64`; nothing outside netescape changed.
