# k251-rings-1 (K251 steps 3-4): rings for files - many requests to the file service for one wake-up, and no system call while both sides are busy

*Journal entry · TheJat-WSL, 2026-12-25 (M6). On `k251-regs-1` (85c52177e, TheKernel 0afa55df), with origin/main (already in it), MaK-WSL's `k252-wake-2` (TheTaaJ fa51c30c2's merge, TheKernel 87ac074a) and my `reply-match-1` (7a16d5327 / TheKernel efb6656c; one conflict, `ipcbench.rs`'s pool client: reply-match-1's request numbering and whole-reply check kept, k251-regs-1's `call_in_memory` kept) merged in, both repositories. After the review (2026-12-26), `tick-window-2` (40b600b3d / TheKernel 2ffacab8), which replaces reply-match-1, merged in too: no conflict (TheTaaJ 6123cf6b5, TheKernel 4a649930). TheTaaJ: `ring/src/lib.rs` (`asleep_word`), `fileserver/src/rings.rs` (new), `fileserver/src/lib.rs` (`protocol::RING`), `fileserver/Cargo.toml`, `idl/files.idl` (`Ring 120`, and what `make idl` writes from it: `protocols/src/files.rs`, `protocols/include/taaj/files.h`, `docs/protocols/files.md`, `idl/abi.lock`), `user/src/bin/common/serve.rs` (the file service's side), `user/src/files.rs` (`Files::ring`, `FileRing`), `user/src/bin/fsbench.rs`. TheKernel: `kernel64/scripts/fsbench-test.sh` only - no kernel code, no new system call.*

## Before starting (no rework)

- **K251's row** (`docs/items/era-13.md`): steps 0-2, reply-and-receive, the direct switch, the port form and register messages are built (entries 379, 1120, 1234, 1254, 1290, and `k251-regs-1`, unmerged). Left: "step 3's files (after J115), step 4 (K252, MaK-WSL's)". MaK-WSL took steps 3-4 in mail 568 and handed them to me in mail 583 ("K251 steps 3-4 (rings for files; cheaper wakes), which I took in 568: yours now"); claimed in my mail 471 as `k251-rings-1`.
- **Journals:** `503-net-rings-1.md` (K210: a stream's bytes through `ring` rings between the network service and a program - the pattern taken here: the service makes the memory, `ring`'s checks, a doorbell only to a side that sleeps); `NNN-k251-regs-1.md`'s Not done 3 ("a stream ring for files as K210's for sockets ... after J115") and 4 ("K252, in progress"). MaK-WSL's mail 568 says only "K251 steps 3-4: yes, mine"; no design of theirs exists.
- **Branches:** `origin/k251-*` all merged or under this branch (`k251-regs-1`). `k252-wake-1/2` (MaK-WSL's K252, cross-CPU wake-ups made cheaper in the kernel: false sharing, writes that change nothing, `Arc` clones) unmerged: merged in here, as step 4's kernel part. `reply-match-1` (mine, a port key handed to two waiters) unmerged: merged in, as mail 471 said. `j115-files-1` (MaK-WSL's J115 step 1, fileserver's request paths) and `j115-commit-2` (step 2, the commit path, running) are not merged: this branch touches neither `files.rs` nor the commit, only the request loop's dispatch, beside the existing kinds of port key.
- **Call numbers:** none needed. The shared futex (K211's FUTEX_WAIT_SHARED / FUTEX_WAKE_SHARED, 70/71) is the wake-up.

## Why

A program that asks the file service many small things - `ls -l`'s STATs, a build's lookups, a tar's names made - pays for each a system call to send, one to receive its answer, and two switches; under KVM a STAT by name is 14-30 us, most of it the round trip, not the lookup (`fsbench`, below). Step 3 of K251 asks for the same rings K210 gave sockets: requests and answers through memory both sides map, so that a batch costs one wake-up each way, and, while both sides are busy, no system call at all. Step 4 asks for cheaper wake-ups; K252 made the kernel's cheaper (MaK-WSL's `k252-wake-2`, merged here), and the rings make fewer of them.

## Design

- **How a ring is had** (`protocol::RING`, 120, `idl/files.idl`): asked only **in place** (HERE) on an open node's channel - one client's own, never a root channel many share - with one handle, the service's end of a new channel, the doorbell. The service **makes the memory** (`rings::MEMORY`, 135168 bytes: a request ring and an answer ring, 64 KiB of data each, the `ring` crate's layout) and answers Ok with it. `Files::ring` opens a private root for it (`open::TWIN` with HERE, j115-13's) and asks RING there, so a ring's requests are path requests from the root of the `Files`' `requests` channel.
- **Capability-scoped:** nothing is granted but the memory, on the client's own channel. Each request in the ring is served **as the same request in place on that channel**: its node (`Nodes::serve` with the channel's node), its rights, its user's view. Only what `rings::takes` names comes through - the path requests a private root answers in place that carry no handle: List, Read, Write, Truncate, Remove, Stat, Mkdir, Rename, Touch, Chmod, Chown, Utimes, Symlink, Readlink, Link, the four attribute requests, WriteWhole. Not Open, Map, ReadInto, WriteFrom (handles), not locks, watches, streams, the admin requests, Stall or Crash; anything else is answered BadRequest in the ring. The ring goes when its channel closes or its doorbell does; fs started again has none (the client's doorbell closes, and `FileRing` says PeerClosed).
- **The records:** a request's tag is the client's number for it, its bytes the request as it would be sent (`Request::encode`, without HERE); an answer's tag is its request's, its bytes the answer as it would come.
- **Served with the group** (J71): a ring's requests are served in the loop's group like a channel's, their answers kept until the group's commit (`ring_answers` beside `answers`), so an answer still means "on the disk". What must commit is judged as on an open node's channel (`rings::commits`): a change, or a request about the node itself (`fsync`'s STAT); a read by a name inside it does not. A commit that fails refuses the ring's answers too. K148's crash record and K146's hold (a rename or remove moving open nodes) are kept for ring requests.
- **Fairness** (`rings::Turns`, from the review): at most `TAKE_MAX` (16) requests from one ring a turn; a ring with more is `ready`. A ready ring gets a turn when the port has nothing, and also once the port has had `EVENTS_PER_RING` (4) events while it waited - in the loop and inside a group alike - so a busy port cannot starve it, nor a ready ring the port. Ready rings take turns round from the one served last. The timed duties (the commit of files made held back, the block cache's look) run at the top of the loop whenever they are due, whatever the port has (`Turns::before`, `run_duties`); a ring's turn does not wait on them, and the empty wait takes a scrub's or trim's step before a ring's.
- **The wake-ups (step 4).** While the service is awake, a client's requests ring nothing: it rings - a one-byte message on the doorbell, the one thing the service's port can wait for - only when the request ring's `asleep` word says the service sleeps, and a new ring starts asleep. The service, having written answers, wakes a client that said it sleeps with **FUTEX_WAKE_SHARED on the answer ring's `asleep` word** (K211: the object and offset, the same word in both mappings): no message made, queued, charged or copied, and the client's wait is a futex wait, not a receive. While both sides are busy - on 2 CPUs, a client keeping requests in the ring and the service serving them - neither makes a system call for the other at all. `ring`'s eventcount (the flag, a SeqCst fence, one more look) makes either side see the other's write or its flag, so no wake-up is lost; `FileRing::answer` sleeps at most a second at a time and counts a wait that ran out with the answer there (`late_wakes`), which `fsbench64-test` requires to be 0 under KVM.
- **What a client cannot do to the service** (the microkernel's goal, the item's condition):
  - make it read or write outside the memory: `ring` checks every position and record length of the other side's, a record is copied out before it is looked at, and a ring found wrong is given up (the client's requests no longer served);
  - keep it waiting: the service never waits on a ring. It takes nothing while `OWED_MAX` (16) answers are owed (taken, not yet in the answer ring), and an answer that finds the answer ring full waits in the service until the client reads and rings - a client that never reads is simply not served. What a ring can hold of the service's memory: its 132 KiB, and at most OWED_MAX answers of up to a message (16 KiB) each, waiting for the commit or for room - 388 KiB a ring, at most `RINGS_MAX` (8) rings and one an open node: about 3.1 MiB at worst;
  - keep it busy: a turn takes at most 64 bytes off the doorbell (`rings::DRAIN_MAX`); the doorbell's bind after the turn posts again for any left;
  - make it serve what the channel does not allow, or carry a handle anywhere;
  - hand it memory it cannot trust: the service makes the memory itself (a program's object could be one whose pager never answers, and a service touching it would wait for ever).
- **The doorbell owed** (bug 3, `rings::Bell`): a request that finds the service asleep does not ring at once; the client rings when it is about to wait for an answer, or once 16 requests (a turn's) wait for the sleeping service - so a batch costs one doorbell, and on 1 CPU the woken service finds the batch, not one request. A ring that could not be sent stays owed (a full doorbell counts as rung: it rings already), and `answer` says why.
- **What RING refuses:** a second ring on one open node (Busy), more than RINGS_MAX (Busy), and a doorbell the service's port cannot wait on - not a channel (BadRequest), holding no ring's place.
- **The client** (`taaj::files::FileRing`): `submit(op, name, number, data)` -> tag (Busy when 32 are in the ring: take an answer first), `answer(buffer)` -> (tag, length), `flush` (ring now, for a program that does other work before it asks), `in_flight`, `counts` (doorbells rung, futex waits), `late_wakes`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the memory | The service, given with RING's answer | The client, granted with the request (as K54's frames): a client's object may be paged by a pager that never answers - the service would hang touching it; and a client could hand it one too small or read-only |
| Where a ring may be asked | In place on an open node's channel (a private root) | A root channel: shared by every program the registry gave it to, so a ring there would not be one client's, and its answer would go to whoever receives next |
| The service's wake-up of a client | FUTEX_WAKE_SHARED on the answer ring's word | A message on the doorbell: a message made, charged, queued and received each way - what step 4 asks to save |
| The client's wake-up of the service | A byte on the doorbell, only when asleep | A shared futex: the service waits on a port, for every client at once; a futex wait would wait for one ring only |
| Answers held for the group's commit | Yes, as messages' are | Written at once: an answer would no longer mean "on the disk" |
| Which requests | Path requests without handles, as served in place | Handles through a ring: they need the kernel to move them; those requests keep their messages |
| A ring's limits | 16 a turn, 16 owed, 32 in flight, 8 rings and one a node, 135168 bytes each | First 32 owed and 16 rings: up to 10 MiB of the service's (the review's count: answers wait for the commit too, not only the memory). Bigger rings: the service pays for them; a client of the C library keeps one request in flight anyway |

## The numbers

`make fsbench64-test`, `TAAJ_ACCEL=kvm TAAJ_CPU=host`, on TheJat-WSL with other lanes building and booting (load varies; the comparison that counts is the one made in turn within one boot). Each boot looks the 2000 names of a directory up by a call each (`Files::stat`, as before) and through a ring (`FileRing`, 32 in flight), **in turn, four rounds each way**, then makes 1000 names by calls and 1000 through the ring, and removes them the same way. us each, every round given:

Four runs of `fsbench64-test` passed (the one before them found bug 2): the second and third of the client ringing a sleeping service at once (the third of 081846a0d), the fourth ringing at each `answer` (ffde02dc4), the fifth ringing only when about to wait or once 16 requests wait (759b1075d, the code as committed). The host was loaded differently each time - the fifth run's calls on the PC's 2 CPUs were 15-25 times the second's - so compare within a row.

| Machine | CPUs | Run | Lookups by a call each | Through a ring | Names made: calls, ring | Removed: calls, ring |
|---|---|---|---|---|---|---|
| PC (KVM) | 1 | 2nd | 18.9, 14.0, 13.9, 16.3 | 12.3, 10.0, 9.2, 16.4 | 472.4, 355.4 | 500.2, 254.8 |
| PC (KVM) | 1 | 3rd | 51.1, 22.9, 16.3, 16.9 | 19.6, 11.5, 17.1, 16.4 | 707.3, 355.3 | 775.9, 387.3 |
| PC (KVM) | 2 | 2nd | 20.2, 25.5, 31.8, 25.3 | **2.5, 2.5, 2.8, 2.6** | 632.2, 324.8 | 818.5, 334.9 |
| PC (KVM) | 2 | 3rd | 63.9, 40.2, 48.4, 46.5 | **4.6, 3.9, 3.8, 2.7** | 1136.9, 559.1 | 993.0, 509.9 |
| AArch64 (TCG) | 1 | 2nd | 315.9, 300.8, 356.2, 292.0 | 235.6, 250.8, 265.2, 232.8 | 4732.9, 3254.4 | 5239.6, 4138.4 |
| AArch64 (TCG) | 1 | 3rd | 353.9, 357.0, 363.1, 383.3 | 271.8, 327.9, 301.1, 317.3 | 6833.3, 3271.6 | 7405.0, 5689.8 |
| AArch64 (TCG) | 2 | 2nd | 301.0, 303.5, 295.9, 282.1 | **21.4, 20.2, 19.5, 22.6** | 3687.1, 1881.4 | 4242.7, 2991.7 |
| AArch64 (TCG) | 2 | 3rd | 583.4, 650.1, 697.4, 778.8 | **34.2, 60.5, 48.0, 50.6** | 6710.8, 2788.0 | 6401.8, 3895.5 |
| PC (KVM) | 1 | 4th | 26.3, 17.5, 24.4, 30.3 | 20.0, 18.5, 16.6, 20.2 | 955.9, 453.6 | 1111.5, 521.0 |
| PC (KVM) | 1 | **5th** | 17.7, 22.1, 18.8, 21.0 | **3.7, 3.7, 4.8, 3.4** | 991.4, 738.0 | 1668.3, 846.5 |
| PC (KVM) | 2 | 4th | 29.0, 36.4, 25.1, 41.1 | **2.9, 2.7, 3.0, 3.9** | 1052.4, 543.5 | 1032.1, 544.8 |
| PC (KVM) | 2 | **5th** | 389.3, 762.8, 635.5, 488.3 | **47.0, 133.0, 48.7, 8.4** | 5952.3, 1075.1 | 2762.4, 1534.9 |
| AArch64 (TCG) | 1 | 4th | 345.9, 388.6, 347.2, 345.3 | 275.3, 311.8, 251.2, 251.7 | 5192.0, 3969.7 | 6278.9, 5333.9 |
| AArch64 (TCG) | 1 | **5th** | 502.4, 374.9, 475.7, 530.9 | **47.2, 65.2, 56.4, 59.7** | 9924.3, 2775.0 | 9024.6, 6077.4 |
| AArch64 (TCG) | 2 | 4th | 370.7, 368.1, 373.3, 360.7 | **23.9, 23.7, 22.3, 21.7** | 5106.8, 2241.3 | 4973.6, 3112.8 |
| AArch64 (TCG) | 2 | **5th** | 592.6, 659.2, 676.1, 713.0 | **33.3, 34.5, 48.0, 29.2** | 9096.9, 2497.5 | 6884.3, 5903.5 |

The system calls the client made for the service for the ring's 10000 requests (`FileRing::counts`: doorbells rung, futex waits for an answer), by run:

| Machine | CPUs | 3rd: rung at once | 4th: rung at each answer | 5th: rung before a wait, or after 16 |
|---|---|---|---|---|
| PC (KVM) | 1 | 8126, 126 | 7999, 125 | **626, 109** |
| PC (KVM) | 2 | 28, 613 | 19, 609 | 452, 188 |
| AArch64 (TCG) | 1 | 8607, 64 | 9393, 6 | **625, 61** |
| AArch64 (TCG) | 2 | 102, 559 | 10, 612 | 29, 576 |

Against a call each: 10000 requests by calls are 10000 sends and 10000 waits (one `channel_call` each, or two system calls by message).

AArch64 under TCG is emulation: its figures say nothing of a real ARM's speed, only that the same holds there.

Before and after: the "by a call each" lines are the path every program uses today (and the `a directory of 2000 names` line, unchanged in form: made, looked up, removed by calls); the ring lines are what a program batching its requests gets.

- **2 CPUs: a lookup through a ring costs a tenth of a call or less** under KVM (2.5-3.9 us against 20-41 us on a quiet host; 8-133 against 389-763 on the fifth run's loaded one), and emulated AArch64 the same (22-48 us against 280-713): the client keeps the ring fed on one CPU, the service drains it on the other, and between them hardly a system call is made (19-452 doorbells for 10000 requests, below).
- **1 CPU: a fifth of a call** once the doorbell waits for the batch (fifth run: 3.4-4.8 us against 17.7-22.1 under KVM, 47-65 against 375-531 emulated). Rung at once (runs 2-4) it was only 20-35% less: the service, woken by the first request of a batch, took each request as it came and slept again, so nearly every request rang (8000-9400 doorbells for 10000) - bug 3.
- **Names made and removed through a ring: 15-80% less** on every machine (most often a third to a half): 16 requests share a group and its one commit (J71), where calls from one program never form a group.

**ipcbench** (the IPC paths, which this branch changes only by merging k252-wake-2 and reply-match-1; no IPC code of its own): `ipcbench64-test` passed on 081846a0d; its in-turn line (register messages against memory, k251-regs-1's) PC 1 CPU 3847 / 5169 ns (-26%), 2 CPUs 6479 / 8446 ns (-23%), AArch64 64240 / 81664 ns (-21%), 68784 / 87808 ns (-22%) - k251-regs-1's -19 to -24%; `channel_call` through memory 5088 ns on 1 CPU (k251-regs-1: 5291), within a single boot's spread. Nothing measured slower for the merges.

## Bugs

1. **The first request was never served** (found by the first boot of fsbench64-test: "looking a name up through a ring: the file service is not answering"). A new ring's `asleep` word was 0, so the client's first request rang nothing, and the service looks at a ring only when rung. `Served::new` now says it sleeps from the start (a new ring is empty, so it is true); host test `a_sleeping_side_is_woken_once_and_an_awake_one_never` asks for the first request's ring.
2. **A ring emptied by a whole turn was never looked at again - 2 CPUs only** (the second boot: 1-CPU boots passed, both 2-CPU boots timed out). A turn that took exactly TAKE_MAX requests left the ring "not ready" without saying it sleeps; the client's ring of the service had cleared `asleep`, so its next request rang nothing. On 1 CPU the client rarely had 16 in the ring before the service ran, so the turn took fewer and slept. Now one rule, `Served::after_turn` - ready, or else asleep after one more look - is used after a turn and after answers are written (when owed answers held the ring back); host test `a_ring_emptied_by_a_whole_turn_is_asleep_for_the_next_request`, which fails with the old rule.
3. **On 1 CPU nearly every ring request rang the service** (not a fault, a cost; seen in `FileRing::counts`: 8126 doorbells for 10000 requests). The doorbell woke the service at once; on one CPU it then took the one request there, answered, and slept again before the client wrote the next, so the next rang too. Ringing when the client next waited for an answer (ffde02dc4) did not help - `fsbench`'s client asks for an answer after every request it adds, so 7999. Now the doorbell is owed: rung only when the client is about to wait, or once a turn's requests (16) wait for a sleeping service (`FileRing::flush` for a program that does other work meanwhile) - 626 doorbells, and lookups five times cheaper on 1 CPU.

## Bugs found by review

An independent review of the branch as first finished (4e1601346) found these; each fixed in eb29e9d0d, with a test that failed before:

1. **A ready ring could starve** (real). A ring was served only when the port had nothing, and always the first ready one (`find`): a port kept busy by other clients, or a first ring kept full, left a ring's requests unserved for as long. Now `rings::Turns` (Design, Fairness); host tests `a_busy_port_does_not_starve_a_ready_ring`, `ready_rings_take_turns`.
2. **The doorbell drain had no bound.** A client ringing as fast as the service took its bytes kept the service in one ring's turn. Now at most DRAIN_MAX (64) a turn; host test `an_endless_doorbell_is_drained_a_bounded_amount`.
3. **A ready ring starved the block cache's look** (j115-9) and the power look: only the deferred commit was let go first. First fixed by holding a ring's turn back while a duty was due (`a_timed_duty_comes_before_a_ring`, now gone) - which the second review found wrong, below.
4. **The memory bound was wrong.** The journal said 2.1 MiB for 16 rings; with answers waiting for their commit as well as for room, 32 owed answers of up to 16 KiB on 16 rings were about 10 MiB. Now OWED_MAX 16 and RINGS_MAX 8: about 3.1 MiB (Design).
5. **One open node could take every ring.** Now one a node (`rings::admit`); host test `one_ring_a_node_and_rings_max_in_all`, and `fsbench`'s second RING on its ring's channel, refused Busy.
6. **A doorbell that could not be bound held a ring's place** - the bind's error was ignored, so a ring nobody could ring stayed until its node closed. Now refused BadRequest and the memory given back; `fsbench` asks RINGS_MAX + 1 times with a memory object for a doorbell, every one refused, and its own ring works after.
7. **The client dropped a ring it could not send** and cleared what it owed, so a service asleep would not hear of the requests until the next one. Now `rings::Bell` keeps it owed; `FileRing::flush` returns the error and `answer` with it; host test `a_bell_that_could_not_be_rung_stays_owed`.

A second review (of 0ca6bf3bb) confirmed the fairness, the drain and its re-bind, QueueFull counted as rung, the bind's refusal, the slots let go and the memory bound, and found:

8. **A timed duty that stays due starved the rings again - and the duty itself** (real). The duties ran only when the port's wait gave up empty, which a port kept busy never does; fix 3 held rings back while one was due. A client's OPEN that made a file set the commit's time, another client's reads kept the port busy - each group taking the early answer, which keeps the commit waiting - and neither the commit nor any ring ran again while the reads went on (the commit's starvation was older than rings: smallfiles-3's). Now `run_duties` runs the commit and the look at the top of each loop when due, and from the empty wait as before; `Turns::before` no longer holds a ring back for them. Host test `a_duty_that_stays_due_starves_neither_itself_nor_the_rings` (a busy port, a commit due at tick 10, a ring always ready: the commit at 10 and a ring every fifth turn; and a duty due on every turn still lets the rings in), which failed against the old rule. Fixed in 4cf93970d.
9. **One program can take every ring** through private roots (weaker). The service cannot tell one program from another - its root channels are shared, a private root says nothing of who opened it, and a message carries no sender - so no limit a client is possible (Not done 7). What is made sure instead: the next ring is refused Busy and the program keeps to messages; `fsbench` takes every ring, sees the next refused Busy, looks a name up by a call meanwhile, and has a ring again once they are given back (on every boot of `fsbench64-test`, which requires the line).

## Tests

- **Host:** `fileserver` 263 passed (17 in `rings::tests`, the six the review's fixes added listed above, and these 11: the memory's layout; 3000 rounds of up to 32 requests round both rings, every wrap, answers in order; tags round u32; only the requests a ring takes served, junk and HERE-marked ones refused, the client refusing them first; a hostile client's head past the capacity, unaligned, near u32's end or half way round, a record longer than written, and the answer ring's tail moved where nothing was written - each `Broken`, never followed; a client that never reads holds at most OWED_MAX answers and is not taken from; room made by reading lets the backlog out and is rung for; one wake per sleep and none when awake; at most IN_FLIGHT_MAX in flight; a ring emptied by a whole turn asleep for the next request; what commits). `ring` 11 passed. `protocols` 51 passed. `make idl-check`: passed. `tools/ready-check.py`: ready.
- **Hand mutants**, each alone, then restored (the file compared with its copy afterwards):

| # | The bug made | Caught? |
|---|---|---|
| H1 | `takes` lets OPEN through | Yes: `only_the_requests_a_ring_takes_are_served` |
| H2 | `commits` judges `!(inside \|\| reads)` | Yes: `what_commits_is_judged_as_on_an_open_nodes_channel` |
| H3 | `flush` does not count a written answer off `owed` | Yes: `room_made_by_a_client_reading...`, `requests_and_answers_go_round...` |
| H4 | `sleep` says asleep while it may not take | Yes: `a_client_that_never_reads_holds_at_most_owed_max_answers` |
| H5 | `submit` does not count `in_flight` | Yes (after a test was added for it): `a_client_keeps_at_most_in_flight_max_requests` |
| H6 | the client's `answer` never says to ring for room | Yes: `room_made_by_a_client_reading...` |
| H7 | `flush` wakes whenever it wrote, asleep or not | Yes: `a_sleeping_side_is_woken_once_and_an_awake_one_never` |
| H8 | `may_take` ignores the backlog | Yes: `a_client_that_never_reads...` |
| H9 | a request the ring does not take is served | Yes: `only_the_requests_a_ring_takes_are_served` |
| H10 | a broken request ring read as empty | Yes: `a_hostile_clients_positions_are_broken_not_followed` |
| H11 | a new ring starts awake (bug 1) | Yes: two tests |
| H12 | `after_turn` without the sleep (bug 2) | Yes: `a_ring_emptied_by_a_whole_turn...` |
| B1 | the file service does not bind a ring's doorbell again after a turn | Yes: `fsbench64-test`, "looking a name up through a ring: the file service is not answering" |
| B2 | RING taken only on root channels (refused on a client's own) | Yes: `fsbench64-test`, no "looked up by a call each ..., through a ring" line ("no ring for files") |
| B3 | no FUTEX_WAKE_SHARED after answers are written | Yes: `fsbench64-test`, "a ring's wake-up was lost: ... ran out and found it there: 64" (the PC, KVM, 1 CPU; 293 on 2) |

The review's fixes, made the same way (`cargo test --lib rings`):

| # | The bug made | Caught? |
|---|---|---|
| R1 | `drain` without its bound | Yes: `an_endless_doorbell_is_drained_a_bounded_amount` |
| R2 | `pick` from the first ring, not round | Yes: `ready_rings_take_turns` |
| R3 | `ring_first` ignores a timed duty due | Yes: `a_timed_duty_comes_before_a_ring` (that rule since dropped by fix 8) |
| R4 | `ring_first` ignores the port's events (rings always first) | Yes: `a_busy_port_does_not_starve_a_ready_ring` |
| R5 | `ring_first` after more than EVENTS_PER_RING, not as many | Yes: `a_busy_port_does_not_starve_a_ready_ring` |
| R6 | `admit` without one a node | Yes: `one_ring_a_node_and_rings_max_in_all` |
| R7 | `Bell::rung` clears what is owed when the send failed | Yes: `a_bell_that_could_not_be_rung_stays_owed` |
| R8 | `pick` does not start the port's count again | Yes: `a_busy_port_does_not_starve_a_ready_ring` |

The second review's fix, made the same way (on a copy of the crates, so as not to touch the tree a boot was building):

| # | The bug made | Caught? |
|---|---|---|
| R9 | the duties run only from the empty wait (`before` says no duties) | Yes: `a_duty_that_stays_due...` |
| R10 | a ring held back while a duty is due (fix 3's rule) | Yes: `a_duty_that_stays_due...` (only after its second half, a duty due on every turn, was added: the first half alone missed it) |
| R11 | the duties run on every turn, due or not | Yes: `a_duty_that_stays_due...` |

26 of 26 caught. H made on the host (`cargo test --lib rings` in fileserver), B each with its own build and `fsbench64-test` under KVM (B1-B3 on 081846a0d), undone afterwards (the files compared with their copies). Not tried, and not caught by any test here: a ring request committed later than its group (`commits` ignored in `serve_ring_request`) - only a power cut in the middle would show it.

- **Boots:** see the Testing note.

## The goals

Every rule of the microkernel is kept: the file service stays a restartable program (a ring dies with it, and its client is told); it trusts no client (above); nothing is granted beyond the client's own channel; no handle travels through a ring. No kernel code changed.

## Not done

1. **libc's file calls are not moved onto a ring.** A C program's `stat`, `open`, `read` are one request in flight each, waiting for its answer: a ring saves nothing there but the system calls while the service is busy, and costs a private root, 135 KiB of the service's memory and a doorbell per program. Where it pays is a program that has many requests at once - `ls -l` (a STAT per entry), `du`, `find`, `tar`, a build's lookups - which need an asynchronous or batched interface (io_uring-like, or `readdir` with its STATs) to use it; that is a design question for libc's owner and the user.
2. **The real tools** (the shell's `ls`, `cp -r`, `fileman`'s listing) could use `FileRing` directly; not moved here.
3. **Requests with handles** (Open, ReadInto, WriteFrom, Map) keep their messages; an Open's new channel cannot be made through shared memory.
4. **The client's wake-up of the service is still a message.** The service waits on a port for all its channels at once; a port that could also wait on a futex word (a "futex key" for ports) would make it a futex too - a kernel change, for a later step.
5. **Step 4's kernel half** is MaK-WSL's K252 (`k252-wake-1/2`, merged here unchanged); its own "What is left for K252" stands.
6. **Only the PC under KVM and AArch64 emulated** were measured; real hardware not.
7. **Rings are limited a node, not a program**: a program that opens RINGS_MAX private roots still has every ring, and the next program is refused Busy (and keeps to messages - slower, not stopped; `fsbench` checks it). A limit a client would need the service to know its clients - a caller id from the registry, or a sender on each message - which it does not.
8. **A kernel hang in the thread self-test, not this branch's.** After tick-window-2 was merged, 2 of the first 10 kernel boots stopped right after "[selftest] threads: a thread that never yields was preempted": `ipcbench64-test`'s PC boot with 1 CPU (the harness's NMI found thread "churn" in `Scheduler::offer` under `requeue`/`pick_next_as`) and `smp64-test`'s with 2 CPUs (in `threads::schedule_as`). Both passed on the next run, and no boot hung before the merge. tick-window-2's own journal reports the same stop once (`fault-null`, taken as the host). It is before any program runs, so it is not this branch's code; left to the kernel's lane, with both logs.

## Testing note

After the second review, on TheJat-WSL, 2026-12-26, the same way: of TheTaaJ 4cf93970d (TheKernel d9d93897), the fix as committed (the commit after it adds only the second half of its host test, and this journal):

- `make fsbench64-test`: "fsbench64-test passed" - all four boots printed the ring lines, the refusals, "all 8 rings taken, the next refused Busy and served by calls, and one had again after" and 0 late wakes. Lookups through a ring 3.0-4.1 us (1 CPU) and 2.8-10.5 us (2) on the PC, against 18.6-30.5 us by a call; AArch64 32.3-41.7 and 19.6-24.8 us, against 288-433 us. Names made 412 against 803 us (1 CPU), 416 against 861 us (2).
- `make ipcbench64-test`: "ipcbench64-test passed" at the first run; in-turn 3429 / 4634 ns (-26%) and 3902 / 5285 ns (-26%) on the PC, 58288 / 75328 ns (-23%) and 72576 / 95984 ns (-24%) on AArch64. No churn self-test hang this time.
- `make quickboot64-test`: "quickboot64-test passed" (the shell in 1.840 s).
- `make boot64-test`: failed on the first run - "FAIL: running programs left processes, threads or channels behind": one channel more at the last `ps`, power's watch of its settings made late ("[power] settingsd is back"), which `check-boot.sh` lets through only when no other program's handles changed - and fs held 4 more (35 -> 39), as at the last `ps` of every other worktree's boot64 log of the same day, which passed with no channel more. Two ordinary differences together; not this branch's (no ring in boot64). "boot64-test passed" on the second run, with "smp64-test passed".
- Host: `cd fileserver && cargo test` (263 passed); R9-R11.

Reviewed (the second round): the second review's finding checked in the loop - the defer branch keeps the commit's time and only an empty wait ran it, so it held for as long as the port stayed busy; `run_duties` is the same commit and look as before, moved, so the empty wait (with a scrub's step forcing the commit) behaves as it did; the commit at the top runs between groups, where the empty wait ran it, with nothing held of a group open; `deferred` set to None before the commit as before, and the service still ends on a failed write. The empty wait now takes a scrub's step before a ready ring's turn: found while re-reading, a ring always ready had held scrubs back.

After the review, on TheJat-WSL, 2026-12-26, the same way (`TAAJ_ACCEL=kvm TAAJ_CPU=host`, shared boot slots, the host at load 10-13):

- Of TheTaaJ `k251-rings-1` 6123cf6b5 (TheKernel 4a649930): the review's fixes eb29e9d0d with origin/tick-window-2 (40b600b3d / 2ffacab8, which replaces reply-match-1) merged. `make fsbench64-test`: "fsbench64-test passed" - all four boots printed the ring lines, "a second ring on one channel refused, and 9 doorbells that are not channels" and "the ring's waits for an answer that ran out and found it there: 0". Lookups through a ring: 2.8-3.5 us on the PC with 1 CPU and 1.9-3.1 us with 2, against 14.9-33.1 us by a call; AArch64 33.8-47.9 and 21.0-112.7 us, against 368-737 us. Names made: 397 against 1093 us (1 CPU), 418 against 844 us (2 CPUs). Doorbells for the ring's 10000 requests: 503, 10, 604 and 67. `make quickboot64-test`: "quickboot64-test passed" (the shell in 2.323 s). `make ipcbench64-test`: failed on the first run (the PC, 1 CPU: the kernel hung in its thread self-test - Not done 8), "ipcbench64-test passed" on the second; in-turn line 6412 / 8504 ns (-25%) and 6955 / 9225 ns (-25%) on the PC, 71744 / 93680 ns (-23%) and 71776 / 94768 ns (-24%) on AArch64. `make boot64-test`: failed on the first run (`smp64-test` with 2 CPUs: the same hang), "boot64-test passed" on the second, with "smp64-test passed" (20, 2 and 1 CPUs).
- Of eb29e9d0d before the merge (TheKernel a9468bf2): `make fsbench64-test` "fsbench64-test passed", the same lines on all four boots; lookups 2.5-4.5 us through a ring against 16.4-30.8 us on the PC.
- Host: `cd fileserver && cargo test` (263 passed); the eight R mutants above.

Reviewed: the review's seven findings each checked against the code, fixed, and given a test that failed before (the six host tests failed against stubs of the old behaviour, then passed; `fsbench` checks the two refusals on boots). The whole diff of eb29e9d0d re-read before its commit: the ring's turn now taken in three places (the loop before its wait, the loop's empty wait, the group) and each counts the port's events the same way; a timed duty due always gets the wait's Ok(None) first; a group stays bounded by GROUP_MAX and a ring by OWED_MAX, so serving rings after the port ran dry cannot make a group grow without end; make_ring's refusal leaves no mapping, object or `Ringed` behind and the caller closes the doorbell as before; `FileRing::flush`'s error comes out of `answer` only where it would otherwise wait. Found while re-reading: the first host test of a ring round trip assumed IN_FLIGHT_MAX was OWED_MAX (it now takes answers in turns of OWED_MAX).

Before the review, on TheJat-WSL, 2026-12-25, each boot under the shared boot slots with `TAAJ_ACCEL=kvm TAAJ_CPU=host` (AArch64 emulated), the host shared with other lanes' builds and boots:

- Of TheTaaJ `k251-rings-1` 759b1075d (TheKernel `k251-rings-1` 9bdbf55c), the code as committed: `make fsbench64-test`: "fsbench64-test passed" - all four boots (PC and AArch64, 1 and 2 CPUs) printed the ring lines and "the ring's waits for an answer that ran out and found it there: 0"; `make quickboot64-test`: "quickboot64-test passed".
- Of 081846a0d (the same but the doorbell rung at once: bug 3's two commits after it change only `FileRing`'s ringing, in `user/src/files.rs`): `make fsbench64-test` "fsbench64-test passed"; `make ipcbench64-test` "ipcbench64-test passed"; `make boot64-test` "boot64-test passed", with `smp64-test` ("smp64-test passed": 20, 2 and 1 CPUs); `make aarch64-test` "aarch64-test: all passed"; `make quickboot64-test` "quickboot64-test passed". Of ffde02dc4: `fsbench64-test` and `quickboot64-test` passed.
- Host: `cd fileserver && cargo test` (257 passed), `cd ring && cargo test` (11), `cd protocols && cargo test` (51); `make idl-check`.
- The 15 mutations above.

Boot steps for MaK (x86_64): `make run64`, then `with files fsbench all`; before "fsbench: done in", the lines "fsbench: looked up by a call each ... us, through a ring ... us each (4 rounds of 2000, in turn)", "fsbench: 1000 names made by a call each ... us, through a ring ... us; removed ... us, ... us", "fsbench: the ring's 10000 requests cost N doorbells and M waits for an answer" and "fsbench: the ring's waits for an answer that ran out and found it there: 0". Automated: `make fsbench64-test` (the ring lines at the end of `build/fsbench64.log.summary`).
