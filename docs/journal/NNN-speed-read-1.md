# speed-read-1: a client's close of a file opened only to read no longer runs fs at once - the kernel's QUIET_END port binding

*Journal entry · MaK-WSL, 2026-12-31. On fs-big-1 (381b4ce7f) with main merged (a local merge, 49257a1f0, not pushed): TheKernel's main, dfa23ac3, which has ipc-direct-1.*

## Why

small_read - open, read 4 KiB, close, a different file each time - was 30.9 us on TheTaaJ against Linux's 1.2 us in the same KVM guest (TheJat-WSL's mail 691). It was the file row furthest from Linux. fs-small-1 and fs-cache-1 made the OPEN one request carrying the whole file, and a file opened again taken back with no message; neither moved a read of a new file.

## Where a small read's time goes

Measured under the perf lock (both locks held, nothing else booting or building), the bench's machine (KVM, 2 CPUs, 2 GiB), the quick boot, second runs.

Two bases:
- **fs-big-1** as given (TheKernel 8b88b7f9);
- **fs-big-1 with main merged** (a throwaway local branch, not pushed): main brings ipc-direct-1's kernel (dfa23ac3), whose sync wake-up keeps fs on its caller's CPU. Main will have it when fs-big-1 is merged, so this is the base that counts.

| | fs-big-1 | fs-big-1 + main |
|---|---|---|
| small_read (`taajbench files`) | 35.8-36.2 us | 30.4-31.6 us |
| `loop smallreadsplit`: open / read / close | 33.6 / 1.64 / 0.60 us | 28.0 / 1.44 / 0.45 us |
| fs's own time (etc/fs-times): OPEN | 9.5 us | 8.8 us |
| fs's own time: CLOSE | 4.0 us | 2.4 us |

(The close is 0.5 us in the program because fs-cache-1 parks the closed file; its channel is closed by `before_wait`, just before the next OPEN, so its cost lands in the next open.)

`trace -s 1 -e 400` during `loop smallread`, fs-big-1 + main, one iteration (trace on; the loop takes 30 us without it):

| step | us |
|---|---|
| the program: CHANNEL_CREATE for the new file, the private root's poll, clock reads, the read from FIRST's bytes and its poll | about 5 |
| the parked file's HANDLE_CLOSE: fs is more important (-3), so it runs at once on this CPU; it serves the CLOSE (port_wait, receive, PORT_BIND, MEMORY_WRITE, HANDLE_CLOSE, clock reads) and waits again; back to the program | about 7 |
| the OPEN's CHANNEL_CALL_REPLY to fs running on the same CPU (the kernel's send, the switch, IBPB) | about 3 |
| fs serves the OPEN: receive, `stat_first`, the node, PORT_BIND of the new channel, the answer's 4 KiB | about 10-11 |
| fs's port wait, the switch back, the program's receive | about 1.5 |

So after ipc-direct-1 no wake crosses CPUs: both are sync, on the program's CPU. What is left is two trips into fs per file - the OPEN's and the close's - and, in each, what a channel costs: made by the program, bound and later unbound and closed by fs.

The close's trip is 7 us of the 30. That is the part this branch removes: one technique, below. The OPEN's own trip (about 15 us) stays; see Not done.

## The technique: a close fs is told of at its next wake, not at once

Borrowed from Linux, which does not run a file's last close where it is asked when it can be left: `fput` leaves the final `__fput` to the task's return to user space (task_work) or to a worker (`delayed_fput`). And from io_uring's `IORING_SETUP_DEFER_TASKRUN`, which queues completion work for the ring's owner and runs it when the owner next waits, never interrupting it.

Today a client's close of an open file is the last handle to the channel's end going. The kernel posts the channel's key at fs's port and wakes fs. fs is more important than ordinary programs (-3), and since ipc-direct-1 it waits on the closing program's CPU, so it preempts the program at once. It runs only to let go of a node that nobody else is waiting on, then switches back: two switches (and, on x86, two IBPBs, the user's choice) for work that could wait for fs's next wake.

**The kernel: port_bind's QUIET_END (abi::wait, 4).** A channel bound QUIET_END is a READY binding in every way:
- its key is queued for a message or for its peer's close;
- a key handed out is checked as READY's is (a message there, or the peer closed);
- port_reply_receive takes through it;
- it needs RECEIVE.

But the peer's close queues the key **without waking** the port's waiters (`Port::post_quiet`). The key waits in the port's queue, in order, for the waiter's next wait: one that wakes for any other key, one that finds keys queued already (`has_pending`, before it sleeps), or one that reaches its deadline. The rule is in a pure module, `kernel64::portwhat` (which bindings an event tells, and whether the telling wakes), tested on the host. object_wait refuses QUIET_END (InvalidArgument), so it is for ports only. A kernel from before refuses it to port_bind (InvalidArgument).

**fs: which nodes are bound so (`bind_open`, `quiet_node`).** A node is bound QUIET_END when nothing but fs's own requests can tell whether it is closed yet:
- a file or directory opened only to read (`Access::ReadOnly`): nothing is written through it, nothing waits for a commit at its close;
- that has never asked a lock (FLOCK, LOCK: its close lets other clients' waits have their locks), a mapping (MAP, SHM_*: its close writes and lets go of shared pages) or a ring (RING) - `Service::loud`, marked when such a request is received, so the bind after it is READY;
- not one that came back from the hold (what the service before let it ask is not known here).

Every other node is bound READY, as before. The kernel's refusal (InvalidArgument) is remembered (`QUIET_TAKEN`), and every node is then bound READY.

The two rules are pure functions in fileserver/src/nodes.rs, tested on the host: `Node::ends_quietly` and `nodes::asks_loud`.

**fs: closes taken together.** fs's port wait takes one key at a time. A close it serves no longer ends the group: the next queued key is taken in the same group (`Service::closed_last`), so one wake takes every close that waited. Otherwise each would cost a turn of the loop, and the loop's top keeps aged young nodes in the hold: one KEEP and then one FORGET per close waiting, sent to init for nothing (the design review's SHOULD-1).

Nothing else changes: no protocol, no client, no disk format, no message. The client's close is the same HANDLE_CLOSE; fs-cache-1's parked files are closed by `before_wait` as before.

### Why it stays safe

- **Order.** The port's queue is first in, first out (`portkeys::Keys::queued`). Rings take turns with the port's keys as before: while fs sleeps no ring is ready, so a ring's request comes with its doorbell, a message queued after the close; while fs is busy, a close was only queued, as today. A close made before any request is queued before that request's key. fs takes keys in queue order and serves each group in that order. So any request that could see the node, from any client, finds it closed, exactly as now: REMOVE_WIPED's "open, Busy", an unlink's choice between removing a file and setting it aside, OPEN_MAX, the space of a removed file freed (statfs), a rename-over, and the program's own next request. A close is already asynchronous today. HANDLE_CLOSE never waited for fs, and on a kernel without ipc-direct-1 fs ran later on another CPU. What fs sees in its queue, and in what order, is unchanged.
- **What waits for a close.** Only what fs does at a close that others wait on without asking fs: lock waits woken (the node is loud), shared mappings' pages written (loud), a ring's requests ended (loud). None of these is ever deferred.
- **The hold.** Its one cost that is not zero. A node whose close is queued but not yet taken is still in `opened`. It may age and be kept in the hold (one more KEEP, then its FORGET when the close is taken), and a stop hands it to the next fs. The next fs binds its channel, whose far end is closed: its key is ready at once, and the node is closed at the first wait. This is the same as a close that arrives while fs is stopping today.
- **Memory and handles.** A closed node holds its slot, its channel's end and the node's few bytes until fs next wakes, and the channel stays charged to its client's account (Object::Channels) until then. It is counted in OPEN_MAX, and an OPEN that finds the table full comes after the closes in the queue, so they free slots first. fs wakes at its own deadlines too: young nodes age (`YOUNG_TICKS`), held writes commit, the block cache's look.
- **A crash.** Unchanged: the kernel closes fs's ends, and the client's next request on a closed file was always an error.
- **Mixed versions.** An old fs on a new kernel never asks QUIET_END: unchanged. A new fs on an old kernel is refused once (InvalidArgument), then binds READY. An old client needs nothing: the client is not changed.

What does not change: every request, the answers, the disk, commits, durability, authorisation.

## Expected

The close's trip: about 7 us of the 30. fs still lets go of the node, at its next wake, in the same pass as the next OPEN (about 2 us of fs's work, without the two switches). small_read from about 30 us to about 24. It came out at 21.4 (The gain): the close's work in fs is smaller in the same wake than on its own (no wait, no switch, warm caches).

## The gain

`bench/run.py taaj|linux --what files --boots 1 --runs 2`, the second run of each. Base (fs-big-1 with main, 49257a1f0), new (this branch, 4e6e2ab3a) and Linux (Alpine 3.25.1) were alternated, two rounds of each, under the perf lock (both locks held; QEMU's of other work waited out by run.py). Host load 0.9-1.7. KVM, 2 CPUs, 2 GiB, the quick boot. In us:

| row | base | new | Linux |
|---|---|---|---|
| **small_read** | **32.0, 31.2** | **21.4, 21.4** | 1.49, 1.33 |
| small_stat | 2.29, 2.22 | 2.20, 2.26 | 0.51, 0.50 |
| small_reopen | 3.28, 3.07 | 3.04, 3.10 | 0.60, 0.55 |
| small_unlink | 27.9, 27.0 | 26.3, 26.9 | 4.34, 4.18 |
| small_create_nosync | 150.5, 150.4 | 149.0, 157.4 | 8.8, 11.1 |
| append_4k | 31.7, 31.8 | 31.7, 31.0 | 0.91, 1.13 |
| big_read | 587, 602 | 610, 628 | 12782, 14500 |
| big_write | 672, 635 | 654, 650 | 1820, 2027 |

small_read takes 32% less time (31.6 to 21.4 us, the means of the two rounds). The other rows are within their noise: nothing else closes a read-only file in its loop. The profile runs agreed (`taajbench loop smallreadsplit`, two each): open 28.3-28.5 us to 20.4, read 1.45 to 1.22; fs's CLOSE steps now run in the same wake as the next OPEN.

## Not done

- **The OPEN's own round trip (about 15 us of the 23 now).** Each new file is still one call into fs and back: two switches, two IBPBs, and fs's work for the open (about 4 us of serve, 1.4 us of send). The next technique would be the page cache mapped read-only into clients, or a read lease. Both were weighed here, and the lease was designed through two review rounds before being dropped:
  - The first version left the channel unbound and converted it on use (a LeaseOpen op). It was blocked on a restored twin's answer layout and on a client hanging on an old fs.
  - The second version kept the closed lease's channel as a spare and named it in the next open. It was blocked on security: a program could hand a copy of the channel to another, then re-point it to another file by naming it in an OPEN. Every channel today names one file for its life, and the kernel cannot tell fs whether a copy was handed out.
  - What it would have saved beyond this branch (a channel made, bound and closed per file, 1-2 us) did not justify that risk. A kernel "this end was never duplicated or transferred" query would make it safe; that is a future item.
- **small_stat (2.2 us against Linux's 0.6)** is not touched: it is answered from the client's kept answers and the changes table, with no trip to fs.
- **The idle clock and a quiet close (code review, round 2, NIT).** A close taken first at fs's deadline resets `quiet_since`, as any key does, so the idle discards wait one more `DISCARD_IDLE_TICKS`. They are delayed, never lost; left as it is.
- **Linux's 1.2 us** comes from no switch at all (the page cache is in the same address space as the caller). A microkernel's file service pays at least one call per open; this branch takes the second one off.

## Bugs

1. **The design's first two versions (found by the design review, before any code):** see Not done. Neither was built past host code; the lease page code was dropped unmerged.
2. **Closed nodes would have been kept in the hold (design review, round 3, SHOULD-1).** fs's port wait takes one key at a time, and a group ended after a close. With several quiet closes queued, each later one cost a turn of the loop, whose top keeps aged young nodes in the hold: one KEEP and one FORGET sent to init for each. Fixed by `closed_last`: a quiet close served lets the group take the next queued key.
3. **A loud close paid an extra look at the port (code review, round 1).** The first `closed_last` continued the group after any close, so a close that had woken fs itself cost one more `port_wait` system call (about 17 us under KVM, smallfiles-2). Now it is set only when the closed node was bound QUIET_END.
4. **portrace's QUIET_END check could fail on a busy host (code review, round 1).** If the test thread was held back past the other thread's 50 ms sleep, the close came before the wait began, and the wait returned at once: "the close woke the waiter". Now the other thread waits a fifth of a second and records when it closed. A run where the close came first tells nothing, and is tried again, up to three times.
5. **portrace's retry covered half the window (code review, round 2).** A run was tried again only when the close came before the wait began; a thread held back after that, before the kernel looked at the port, saw the close queued and returned at once, which looks the same from user space as a wake-up. Now any run that goes otherwise than expected is tried again, up to three times (`waited_until`), and a real fault, which goes so every time, still fails. A new case, `in_order_asleep`, checks the order with the waiter asleep: another thread closes the quiet end and then sends on the READY one.
6. **A merge fix, not this branch's own:** main's test `a_client_keeps_nothing_until_asked_and_keeps_payloads_only_for_ok` asks `Answers::slot`, which fs-big-1 replaced with sets (`Answers::set`, WAYS 4). On fs-big-1 merged with main, fileserver's tests did not compile. The test now fills the set with newer answers so the oldest gives way (c001b0418). Whoever merges fs-big-1 with main needs the same.

## Tests

- **Kernel host tests** (`cargo test --lib`, kernel64): 1405 pass, 4 of them new in `portwhat`:
  - READY and WRITABLE are told as before;
  - QUIET_END wakes for a message and only queues for a close;
  - only channels' kinds are bound;
  - the kinds are distinct from UNBIND.
  abi's 165 tests pass.
- **fileserver** (`cargo test --release`): 461 lib tests and the integration tests pass. New: `only_what_is_opened_to_read_ends_quietly` covers `Node::ends_quietly` for read, read with FIRST and NOFOLLOW, a directory, write, read-write, truncate, a directory to change, and the root; and `asks_loud` for FLOCK, LOCK, MAP, RING, SHM_* against READ, STAT, LIST, WRITE, TOUCH.
- **portrace** (portrace64-test, aarch64-portrace-test): `portrace: quiet ok` is checked first.
  - A READY close wakes the waiter.
  - A message wakes a QUIET_END waiter.
  - A QUIET_END close does not wake it: the wait ends at its 1 s deadline with the key.
  - A quiet close queued before a message is handed out first, and the message's wake-up is not used up (waits of one key and of two).
  - object_wait refuses QUIET_END.
- **Boots** (KVM for x86_64, emulated AArch64), on 3c34a2ff0 with round 1's fixes (ab6abcc8f):
  - Passed: boot64-test, fstools64-test, crashrec64-test, faults64 (20 of 20 runs recovered), fsbench64-test, pages64-test, watch64-test, kill64-test, diskfail64-test, portrace64-test and aarch64-portrace-test (both again on the last commit, 4e6e2ab3a, with round 3's test: `portrace: quiet ok`).
  - aarch64-test: see below.
- **Design review:** three rounds by an independent reviewer. Round 1 (the unbound lease) had blockers. Round 2 (spares) had blocker B2, the re-pointed channel. Round 3 (QUIET_END) had no blocker, 2 SHOULD and 6 NIT, all taken.
- **Code review:**
  - Round 1: no blocker, 3 SHOULD and 5 NIT, all fixed (ab6abcc8f, TheKernel 9ea0de84).
  - Round 2: no blocker, one SHOULD (Bugs 5) and 3 NIT. The SHOULD is fixed. Of the NITs, QUIET_END's doc now says that a close made while the key is handed out is queued by the next bind, at once; `in_order_asleep` was added; the idle clock is left as it is (Not done).
  - Round 3 (on round 2's fixes): no blocker, one SHOULD: `in_order_asleep` closed and sent back to back, so a quiet close that wrongly woke the waiter could pass unseen. The thread now waits a fifth of a second between the two, and the waiter must wake at the message (380-900 ms). Its NITs are taken too: the comment, `waited` joining its thread on every path, and the doc's wrap. Clean apart from that.
- **aarch64-test** fails its fault boots fault-rodata, fault-nx and fault-stack. **The base fails them the same way** (fs-big-1 with main, 49257a1f0, without this branch: the same three, the same Image size, 16514240 bytes). The AArch64 Image, which carries the user programs, has passed 16 MiB, and the boots' address patterns expect less. aarch64-test's fault boots need stack-batch-2's TheKernel 380971ba on this base; it comes with that batch and is not taken here.

## Testing note

- **Boots, all passed on this branch:**
  - boot64-test;
  - fstools64-test;
  - crashrec64-test;
  - faults64;
  - fsbench64-test;
  - pages64-test;
  - watch64-test;
  - kill64-test;
  - diskfail64-test;
  - portrace64-test and aarch64-portrace-test, which also look for `portrace: quiet ok`, the QUIET_END checks.
- **aarch64-test's fault boots** need stack-batch-2's TheKernel 380971ba on this base (fs-big-1 with main): the AArch64 Image passed 16 MiB. Without it, fault-rodata, fault-nx and fault-stack fail on the base as well.
- **What to look at:**
  - a service that stops answering after a program closes files: nothing in the port's queue is ever dropped, but a key that waited for a wake would show as a service asleep with keys queued (`ps`'s fs rows, the debug dump's port);
  - small_read in `taajbench files` near 23 us under KVM, against about 31 without.
- **Mixed versions:**
  - a kernel without QUIET_END refuses it once (InvalidArgument), and fs binds READY from then on;
  - an fs without it never asks;
  - no client changes.

