# K264, pipe-pickle-1: test_manager's corrupt 1 MB pickle - a failed Mutex::try_lock freed its holder's lock (trylock-fix-1, merged in); eight review findings in k203-threads-2 fixed

*Journal entry · TheJat-WSL, 2026-12-25. Branch `pipe-pickle-1` in both repositories, from origin/k203-threads-2 (TheTaaJ 3718ae141, TheKernel 7457a7d9) with origin/unix-named-1 merged in (TheTaaJ c310c2a3e, TheKernel 5376423d; it holds pipe-capacity-1 and k264-6). TheTaaJ: libc/programs (clib.c, cnet.c), libc/src/sockets.rs, net/src/stack.rs, user/src/bin/net.rs, user/src/net.rs. TheKernel: the merge only. trylock-fix-1 (TheTaaJ 281cc78de, from origin/main) merged in.*

## Step 0: what was there before

- **The symptom** (k203-threads-2's suite run): test_multiprocessing_spawn.test_manager hung at `WithManagerTestPool.test_map_no_failfast`; a ~1 MB pickle read from a Pool pipe would not load (`UnicodeDecodeError`, byte 0x95 at position 1032626). That build had pipes as they were before pipe-capacity-1: a plain channel, and `Reader::ready` (poll's look) taking a whole message into the reader's `Held`.
- **pipe-capacity-1** (in unix-named-1): stream channels (a pipe holds 64 KiB, small writes joined, a read asks for no more than it wants) and a one-byte `ready` that leaves the bytes in the channel. Its journal's bug 1: joined writes lost multiprocessing's tasks to one reader, when `ready` took a message in.
- **k203-threads-2's review** (the coordinator's eight findings, below): the network stack's split and libc's non-blocking connect.
- No pipe-pickle-1 anywhere before this.

## The merge

origin/unix-named-1 into pipe-pickle-1. TheKernel: no conflict (5a57f892). TheTaaJ (e5a86a39c): libc/src/sockets.rs - both new fields kept (`error`, k203-threads-2's; `unix`, unix-named-1's), connect takes the shared socket's lock for unix_connect, the `Connecting => EALREADY` arms beside the UnixBound ones, getpeername's ENOTCONN list with Connecting; docs/items/era-25.md - unix-named-1's text, k203-threads-2's segment ("Its two network items") after it.

## The pipe: what was found

### Reproduced

1. **CPython, on the merged branch**: `make python64-suite PYTHON_SUITE=test_multiprocessing_spawn.test_manager PYTHON_SUITE_LIMIT=1200 PYTHON_SUITE_WAITS=16` with k264-6's ignore list - **80 tests ran, 0 failures, 0 errors, 15 skipped: SUCCESS in 30 s**; `test_map_no_failfast` ok. With pipe-capacity-1 in, test_manager finishes.
2. **In C** (clib's new `big_records`, `clib records` alone): two spawned writers take turns under a named semaphore (the queue's write lock), each writing a 4-byte length and then a record of 1 MiB + 77 bytes in a separate write (multiprocessing's Connection does so above 16 KiB), three records each; the parent reads the length, then the record in reads of 0 (what is left), 1, 4095, 16383, 16384, 65536, 100003 and 7 bytes, while a thread polls the same end. Every byte says which writer, record and place it is.

| build | `clib records` runs | result |
|---|---|---|
| merged (stream pipes, one-byte `ready`) | 5 | all pass |
| pipes as before pipe-capacity-1 (plain channel, `ready` takes a whole message) | 4 | **every run fails**: wrong bytes, a length that is not one, or a hang that the alarm ends |
| plain channel, pipe-capacity-1's one-byte `ready` | 4 | all pass |

So **the cause is before pipe-capacity-1, and it is `ready`'s whole-message receive on the polling thread**: with that receive gone, the plain channel passes too; pipe-capacity-1's `ready` is the fix, and it is in.

### How it corrupts: what is known, what is not

Traced on the old form with probes in libc (pipes.rs) and the kernel (ipc.rs), all taken out again:

- `take_in` ran on two threads at once for the one reader - the reading thread and the polling one - which `Held`'s lock should make impossible; a `try_lock` succeeded just before the reading thread's receive, though it had taken the lock and not let it go. With SMP=1 as well.
- The receive buffer changed after its receive had returned, in `read` and in `ready` alike (the other thread receiving into the reader's state meanwhile).
- The kernel's direct copy into a waiting receiver (K62, `Waiting`) was checked for a stale waiter (a copy to a thread no longer waiting) - none seen.
- Filling `read`'s 16 KiB stack buffer with a pattern did not change the reader's words (no stack and heap page mapped to one frame, as far as that shows).

**The cause** (found by the coordinator's reviewer, after this entry's first form; trylock-fix-1, its own entry): `Mutex::try_lock` in user/src/sync.rs was `self.lock.try_lock().then_some(MutexGuard { mutex: self })`. `then_some`'s argument is made before the call, so a try_lock that found the lock held made a guard anyway and dropped it - and the guard's Drop unlocked the lock the other thread held. Here: the polling thread's `ready`, finding the reader's lock held by the reading thread, set it free; its next look took it, and the two threads were in `take_in` together - each taking messages into the one `Held`, the bytes a read returned overwritten under it. pipe-capacity-1's one-byte look only made the window small (one byte taken in, rarely a message), which is why test_manager passed; it was there since 2b581a892 (2026-11-26), for every caller of try_lock (trylock-fix-1 lists them).

**Proof**, on this branch with trylock-fix-1 merged and the pipes put back as they were before pipe-capacity-1 (a plain channel, `ready` taking a whole message): `clib records` 4 of 4 pass; the same clib built with the old try_lock, on the same image, 3 of 4 runs wrong. The kernel half named here before (one `Waiting` place per end) was not it.

The test stays (clib's full run, boot64-test): it fails at once with the old `ready`.

## Bugs found by review (in k203-threads-2)

The coordinator's eight, each its own commit, each with a test.

1. **Every dynamic port held, and the free-port scan looped for ever** (34fece30c).
   - **Cause:** with TAAJ_NET_SHARDS=4, `HELD_PORTS_MAX` (4096) was a shard's: four shards could hold all 16384 ports of 49152..=65535 for TIME-WAITs; net's `free_tcp_port` then looped without end, taking the ports' lock once a port.
   - **Fix:** the cap is the machine's (`Common::held`, every shard's together, still 4096 - a quarter of the range); `Stack::free_tcp_port` scans the range once, both locks taken once, and says None when all are taken: connect and listen on port 0 answer NO_ROOM.
   - **Proof:** host tests `the_ports_held_for_time_waits_are_counted_for_the_machine_not_a_shard` (four shards, to the cap and past it) and `the_free_port_scan_ends_when_every_port_is_taken`; mutants n1-n3.
2. **A connect's answer channel closed under another thread's wait** (a1e21555e).
   - **Cause:** a thread polling a connecting socket (or in a blocking connect or send) waits on the connect's answer channel; another thread's `settle` took the answer (`Connecting::finish`) and closed that handle. The kernel's wait holds the channel end itself (OBJECT_WAIT_UNLESS takes an `Arc` of it; `ChannelEnd`'s drop runs when the last holder goes), so the wait itself went on and ended - but the waiter's next look was at a handle number the next handle made could have taken.
   - **Fix:** `Connecting::finish_keeping_answer` hands the handle back (`taaj::net::Answered`, closed when dropped); the socket keeps it until it goes.
   - **Proof:** cnet self: a third thread polls the socket while a write and a look settle it - writable once made, no POLLNVAL.
3. **A send waited for its connection holding the socket's lock** (283cc311a).
   - **Cause:** `Socket::send` on a connection being made waited for the answer - up to the SYN's 31 s - with the socket locked: no other thread could poll it, ask its name or close it.
   - **Fix:** `send_made` waits with the lock let go, as `connect_wait` does; write, send and sendto go through it (sendto reads `six` and O_NONBLOCK under a short lock first).
   - **Proof:** cnet self: while a write waits on a connection being made, another thread's getpeername is answered at once (ENOTCONN, under 2 s); once made the write goes. Mutant m3 (the wait made with the lock held) survived it twice until trylock-fix-1 was merged in - cnet's poll thread's failed try_lock freed the writer's lock; with it, m3 is caught.
4. **A connect given up held its place for 31 s** (78ce61d71).
   - **Cause:** net's `watched` left out streams being made, so their program's going was not seen until the SYN's tries were over.
   - **Fix:** their channels are watched; nothing is taken from one until it is made (`stream` looks, then receives into no room), and once its program has gone the connection is cut off (`tcp_abort`) and its place given back at once.
   - **Proof:** cnet self: 400 non-blocking connects to a listener whose queue is full, each closed at once - more than the machine's 256 places - and then one more to a listener with room: made, not ENOBUFS. Mutant m1.
5. **Loopback's `pop` order across queues was not what its words said** (18a762dac): numbered from one counter, two threads putting on two queues at once may push in either order. The words now say so, and why it does not matter - a loopback connection's segments all go on its shard's one queue, where the order is exact. Words only.
6. **A FIN asked again after a TIME-WAIT's place was given back was refused** (84a040352).
   - **Cause:** the loopback TIME-WAIT gives its place back at once (`time_wait_apart`); the other end's FIN asked again found no connection: a RST, counted as "no such connection here" (tcp64-test counts on 0 of those).
   - **Fix:** the held port keeps the TIME-WAIT's ends (`HeldPort`); a segment for them while it is held is answered as TIME-WAIT would - an ACK of all of it (`Shard::answer_held`).
   - **Proof:** host test `a_fin_asked_again_after_the_place_was_given_back_is_acknowledged` (an ACK, not counted refused; once the port is let go, refused as any other); mutants n4, n5.
7. **`time_wait_apart` tested the address, not the route** (851d0a636): its rule holds for what `dispatch` loops back, which it decides by `Route::Local`; it now asks the same. The two agree today. Proof: mutant n6 (the rule turned off) fails `a_port_that_is_listened_on_takes_connections`.
8. **A blocking connect asked again after EINTR waited again** (1193acf1f): Linux says EALREADY, as for a non-blocking one. Proof: cnet self, "the interrupted blocking connect asked again: EALREADY".

## Bugs

1. **test_manager's corrupt 1 MB pickle** (k203-threads-2): a failed `Mutex::try_lock` unlocked the reading thread's lock (above); fixed in trylock-fix-1, merged in - pipe-capacity-1's one-byte look had only hidden it. Proof: test_manager 80 run, 0 failures; `clib records` with the old look passes with the fix (4 of 4) and fails without it (3 of 4).
2. **cnet's new checks first broke an old one** (found by the first tcp64-test): the write-and-poll threads, put before the listener's first accept, delayed it ~300 ms - long enough that the interrupted blocking connect's SYN, asked again, reached the room before the older non-blocking connect's (a SYN asked again backs off: 1, 2, 4 s): "the connection being made is made" failed, and the second accept then waited for a connection that had given up. The new checks now run after the first connection is made, when the queue is full again; the 400 connects given up run last.
3. **The first form of the given-up connects' check proved nothing** (found by mutant m1, which it did not catch - tcp64-test failed only on its "no such connection" count, the pinned connects' SYNs refused once the listener closed): a non-blocking connect says EINPROGRESS before the service has answered, so "all 400 started" holds with every place pinned. The check is now the connect after them: made, or ENOBUFS by SO_ERROR - m1 fails it.
4. **The write-and-look check waited on a connect that could run out of tries** (found by a later tcp64-test: "the waiting write went once it was made" failed once): the interrupted blocking connect's SYN had been asked for since long before. The check now uses a third socket, connected without waiting and then made blocking, its tries begun as the check starts; the writer says it has begun before the look.
5. The eight above.

## Tests

On the host:
- `cargo test --release` in net/: 194 passed (3 new).
- clib's records on Linux (gcc, the same code): 2 checks, 0 failed.

On TheTaaJ, through the shared boot slots, on the last build (kernel without the probes, libc, net and cnet as committed):
- `make tcp64-test`: passed - "cnet: self: 86 checks, all passed" (twice on the final cnet) (the new ones among them: EALREADY again, the look while a write waits, the poll beside it, 400 connects given up and the one after them made).
- `make boot64-test` (with smp64-test before it): passed - "library: 854 checks, all passed", `big_records` among them.
- `make eintr64-test`: passed - "EINTR (x86_64): 23 checks passed".
- test_manager (`make python64-suite`, above): **ran 80, failures 0, errors 0, skipped 15; SUCCESS, 41 s**.
- `make python64-test`: passed.
- `make aarch64-test`: all passed.
- `make quickboot64-test`: passed (last, on the final build).

Hand mutants (each alone, restored after):

| # | mutant | caught by |
|---|---|---|
| n1 | held ports capped at 4 x HELD_PORTS_MAX (a shard's again, in effect) | counted_for_the_machine, past_the_ports_a_shard_holds |
| n2 | a held port let go without counting it down | counted_for_the_machine |
| n3 | the free-port scan one port short | the_free_port_scan_ends |
| n4 | answer_held never answers | a_fin_asked_again |
| n5 | its ACK not covering the FIN | a_fin_asked_again |
| n6 | time_wait_apart's loopback rule off | a_port_that_is_listened_on_takes_connections |
| m1 | net: streams being made not watched again (item 4 undone) | tcp64-test: "and a connect after them is made" (errno 115, EINPROGRESS: never made), and the "no such connection" count |

| m2 | libc: a blocking connect asked again waits again (item 8 undone) | tcp64-test: "asked again: EALREADY" (errno 110) and six after it |
| m3 | libc: send_made waits with the socket's lock held (item 3 undone) | survived twice before trylock-fix-1; with it merged, **caught** by tcp64-test: "cnet: self: 3 of 86 checks failed" (the look while a write waits, and the two after it) |

Item 2 has no mutant of its own: its check (the poll beside the write) passes either way unless a handle number is reused at that moment.

## Not done

- `read` and `read_now` still put a 16 KiB buffer on the stack for each message; not changed.
- Item 4's `stream`: a stream being made whose program sent a message before it was made (libc never does) would stay ready, and the shard would look at it each turn until it is made.

## The goals

A Pool's results whole through a pipe however the reads fall; the network stack's split without the ways its review found to run out of ports or places, or to keep a thread waiting behind another's lock.

## Testing note

- `make tcp64-test`: `cnet self` - "cnet: self: N checks, all passed": EALREADY for an interrupted blocking connect asked again, a write waiting on a connection being made while another thread's getpeername is answered and a third polls, 400 connects given up while being made and the one after them made.
- `make boot64-test`: clib's `big_records` ("1 MB records from two writers taking turns ... every byte in place"); `clib records` runs it alone.
- `cargo test --release` in net/: the held-port cap, the bounded scan, the FIN asked again.
- test_manager: `make python64-suite PYTHON_SUITE=test_multiprocessing_spawn.test_manager PYTHON_SUITE_LIMIT=1200 PYTHON_SUITE_WAITS=16` with k264-6's PYTHON_SUITE_IGNORE.
- `make python64-test`, `make eintr64-test`, `make quickboot64-test`, `make aarch64-test`.
