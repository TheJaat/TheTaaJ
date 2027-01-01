# speed-conn-1: a listener's count in the hold kept as an upper bound - no hold traffic per accepted connection

*Journal entry · MaK-WSL, 2027-01-01 (M6, speed). On net-fast-5 (39b02679e; TheKernel c9b0db2f).*

**Status: on hold (2027-01-01, the user paused the speed work).** The profile and the design are here; the design had two independent review rounds (below); the code is written but not committed, not measured and not booted. See "Where it stopped".

## Why

New TCP connections a second, netbench -e (TheJat-WSL's mail 691, item 3): TheTaaJ took about 3,700 short exchanges a second on one CPU against Linux's 10,500 in the same VM, and made about 3,500 against 7,000.

## Where a connection's time goes

A kernel trace (`trace -s 2 -e 1500`) of `netbench -e` on one CPU, during the taken exchanges on one thread (a connection made to this machine, its 64-byte request handed over with it, a 256-byte answer, this side closing), shows five processes per connection: netbench, net, nic - and **init and keeper**.

Each accepted connection changes its listener's count of connections wanted twice: the program asks for one (LISTENER_ACCEPT: 0 to 1), and the shard's thread hands one over (1 to 0). `keep_listener` writes the listener's record into the hold (K59) at each change. A write is:
- in net: `Hold::keep`, which copies the listener's channel (`rights_of`: eight HANDLE_DUPLICATE and HANDLE_CLOSE pairs, to find its rights, then three more), and a KEEP message to init;
- in init: the KEEP taken, the handle copied again, passed on to keeper;
- in keeper: the entry replaced, the old handle closed.

So per accepted connection: two of these, about 40 of net's 96 system calls, init's 21 and keeper's 12, and four more switches (each with IBPB). And init could not keep up: its queue filled, and net printed `[hold] listen.PORT could not be kept: init's queue is full` to the serial console - 1,700 times in a run of 4,000 taken connections, about one per connection with four threads. Each print is a serial write of 60 bytes. And the hold's record was then wrong: a count left lower than the program's.

The connections made from here have no hold traffic: a connection is not kept (K59 keeps sockets and listeners only).

## The technique: the count in the hold is an upper bound, written only when passed

Borrowed from PostgreSQL's sequences: `nextval` logs to the WAL a value SEQ_LOG_VALS (32) ahead of the one it hands out, and writes nothing more until that is passed. After a crash the sequence starts from the logged value: numbers may be skipped, never handed out twice. The record is an upper bound, safe in the one direction that matters, and most steps write nothing.

Here the direction that matters is **never less than the program's count**. After a restart (K59), the new service hands a taken-back listener as many connections as its record says are wanted. A record lower than what the program asked for leaves a program waiting in accept for a connection that is never handed over (entry 323's reason for keeping the count at all). A record higher hands over a connection before the program asks for it: it waits in the listener's channel, as a connection waits in an accept queue, and the next accept takes it without asking.

So, for each listener, net keeps (`net::held::HeldCount`, a field of the `Listener` itself, so a slot used again starts afresh):
- `kept`: the count the hold's record says;
- `owed`: the record is not in the hold as it should be (being made, changed, to come down, or a keep refused).

And:
- **A count that rises past `kept`** (the program's LISTENER_ACCEPT): the record is kept with the new count, and `kept` becomes it.
- **A count that falls** (a connection handed over, on a shard's thread): nothing is written. The record stays at the higher count. One exception: a record above one (only a restart leaves one: see Teardown) is owed at the count once it is back to 0, so restarts do not add up.
- **A record that changes otherwise** (a new listener, one shared, LISTENER_DEFER): kept, with the higher of `kept` and the count.
- **A keep refused** (init's queue full; `Hold::try_keep`, which says why, in place of `Hold::keep`, which only prints): `owed` is set, and the control thread keeps it again at its next turn (`keep_owed`), its wait's deadline a tick away while any is owed. Said once per run of refusals, and again after a keep goes through.
- **Who writes:** the control thread alone, with the listeners' lock held from reading the count to noting the keep. A KEEP replaces the record, so two in flight could leave the older, lower one last. The shards' threads only lower the count (and mark a record to come down).
- **Taken back after a restart:** the count is the record's, and `kept` is it.

A program that asks for one at a time (`taaj::net`, so libc too: ACCEPT_AHEAD is 1) makes its listener's record once with 0 and once more with 1. After that, no accepted connection writes to the hold.

### What changes on the wire, in the protocol, in the hold

Nothing. No message is added, changed or removed; the hold's record has the same bytes, in the same layout (a count of four bytes). Only how often net writes it, and that the count it writes may be higher than the program's at that moment.

### Mixed versions

- **An older service after this one** (a downgrade across a restart) takes the record back as it always did: a count perhaps higher than the program's, which it hands over early. The same for this service after an older one: that one's record is exact.
- **Programs and libc** are not changed; an older program is served as before. A program that uses messages, not rings (before net-fast-4), asks with `[LISTENER_ACCEPT]`, one at a time, uncapped: each new highest count is still written, as every rise was before.

### Security

- No new request, no new right, nothing a program can name.
- A program makes net write to the hold by making, sharing or deferring a listener (as before), and by raising its listener's count past the highest it has been: at most ACCEPT_AHEAD_MAX (16) times for a ringed listener, or after the count came down from a restart's surplus. Before, every ask and every connection handed over wrote.
- The hold is init's and keeper's, unchanged; what is in a record is as trusted as before (net checks its shape at take-back).

### Teardown and crash

- **Listener closed:** its record forgotten, as before.
- **net crashes or is restarted:** the new one takes each listener back with the record's count, never below what its program had asked for - unless a keep was refused and not yet kept again (below). A program waiting in accept gets its connection; one not waiting finds up to (record - asked) connections handed over before it asks. With `taaj::net`, that is one at most, and it may stay one ahead for a while (the program asks, then takes the one already there; the count may then rise to 2 and be kept). A second restart in that state would take back 2; so a record above one is brought down to the count when it reaches 0, and restarts never add up past one ahead plus one. A ringed listener is capped at ACCEPT_AHEAD_MAX (16) anyway. Of a port's shared listeners (LISTENER_SHARE), each member's record is its own: early connections go to those with a surplus, the others keep their turns. Such a connection counts in no backlog (net-fast-4's Not done: connections handed over early); if the program closes its listener first, they end with a FIN, as connections handed over but never accepted do today.
- **A keep refused and the service dying before it is kept again:** the record is the last one kept, which may be below the count. That is today's behaviour after any refused keep, now much rarer (two writes a listener, not two a connection), and retried within a tick rather than never.

### What else changes

- `keep_listener`'s comment and documentation/14-networking.md's "Sockets that outlive the network service" (its quoted code and the "count of connections wanted" row).
- The `changed` array in `ShardThread::pump`, which only fed the keeps at hand-over, goes.

## The profile

On the tap (`tools/nettap/tap-bench.sh`, `EXCHANGES=only`, vhost off, KVM, TAAJ_CPU=host, one CPU), under the perf lock (both locks held), MaK-WSL, 2027-01-01 04:50Z, host load 1.1-1.4. This tree has no `bench/run.py --what`; tap-bench.sh is net-fast-5's measurement. The Linux guest is tap-bench.sh's (Alpine 3.23's virt kernel, netbench-peer as init). 1000 exchanges a line; connections a second, median exchange:

| | base r1 | base r2 | Linux r1 | Linux r2 |
|---|---|---|---|---|
| made, 1 thread | 3371, 270 us | 3622, 251 us | 7123, 126 us | 7017, 127 us |
| made, 4 threads | 4982, 653 us | 5132, 705 us | 20417, 171 us | 22329, 155 us |
| taken, 1 thread | 3671, 259 us | 3864, 255 us | 10491, 86 us | 10726, 85 us |
| taken, 4 threads | 4712, 790 us | 4620, 781 us | 21497, 175 us | 19230, 187 us |

(Lower than net-fast-5's table on TheJat-WSL's machine for TheTaaJ; Linux about the same.)

Each base run printed `[hold] listen.PORT could not be kept: init's queue is full` 1736 and 1678 times, almost all in the taken lines with four threads.

`trace` during the exchanges (traced, so every step is slower than untraced; the shares are what counts):

| per connection | taken, 1 thread | made, 1 thread |
|---|---|---|
| time, traced | 269 us | 319 us |
| net | 128 us, 96 system calls | 127 us, 51 |
| nic | 84 us, 17 | 115 us, 20 |
| init | 26 us, 22 | - |
| keeper | 7 us, 12 | - |
| netbench | 25 us, 10 | 73 us, 16 |
| switches | 18.5 | 20 |

- **Taken:** the hold's two writes per connection (net's copies of the listener's channel, init's and keeper's turns, four switches) are about a fifth of the time, and their refusals' serial prints come on top with four threads.
- **Made:** no hold traffic. Each frame sent wakes nic (a doorbell, then the card's notify): four per connection (SYN, ACK with the request, the ACK of the answer and its FIN, this side's FIN), about 20 us each traced. Linux sends the same four frames, but in line. The next levers there: the ACK of the peer's FIN held back until the program closes, so it rides on this side's FIN (Linux's delayed ACK in CLOSE_WAIT); net's turns of 30-40 us on a bare ACK.

## Expected

About a fifth of a taken exchange's time on one CPU (init's and keeper's turns, net's copies, four switches), more with four threads, where the failed keeps' prints were about one per connection. Nothing for connections made from here.

## Reviews of the design

- **Round 1** (independent reviewer, the note and the code): no blocker. SHOULD: (1) restarts could add up the surplus, one more per restart - fixed in the design: a record above one is brought down to the count once it is 0; (2) only the control thread may write, under the listeners' lock, and the count is a field of `Listener` - written in; (3) refusals through `Hold::try_keep`, the control loop's deadline a tick away while any is owed - written in; (4) the docs that go stale - listed. NITs: a pre-existing lost ask (below), shared listeners' surplus, wording - taken.
- **Round 2** (on the uncommitted code): the rule holds (no program left waiting while nothing is owed; no two KEEPs racing; pump's lock dropped early is safe). SHOULD, open:
  1. documentation/14-networking.md, docs/testing-notes.md and docs/who-does-what.md not yet updated;
  2. after a restart, with the program one connection behind under varying load, the lowering can write about once per connection again - needs hysteresis (lower once per take-back, say) and a host test over 1,000 connections;
  3. a keep failing for another reason than a full queue (a handle not copied, init gone) is retried every tick for ever under the wrong message - match on the error, back off.
  NITs, open: `keep_owed` locks and scans every control-loop turn (an atomic "some owed" first); a lowering marked on a shard's thread waits for the control thread's next wake; `Listener.held`'s comment says the control thread alone writes it.

## Where it stopped

- **Committed:** this entry only.
- **Uncommitted in the tree:** `net/src/held.rs` (`HeldCount`, 7 host tests, passing), `net/src/lib.rs` (the module), `user/src/bin/net.rs` (keep_listener through it, `keep_owed`, the count lowered at hand-over, pump's `changed` gone). `make user64` built it without warnings.
- **Left:** round 2's SHOULDs and NITs; the docs; coverage (`tools/coverage.py net`); a third design/code review round; the before/new/Linux measurement (base r1-r2 and Linux r1-r2 above are the base); the 21 net boots with netescape64 and netstress64, boot64 and aarch64's net boot; the journal's remaining sections.

## Not done

- **Pre-existing, seen by the review:** `pump` lowers the count before the hand-over; if the channel or the send fails for another reason than a full queue, the ask is lost and a program that asks only when it has none outstanding waits in accept.
- **Connections made from here:** see the profile (the ACK of the peer's FIN carried on this side's FIN; net's turn per bare ACK).
- **Accepting several at once** (net-fast-4's accept queue) and **QUIET_END for closes** (speed-read-1): not tried. A quiet close holds this side's FIN back until net's next wake, which a peer reading to the end (a half-close) would wait for: it needs a bound on that wait first.

## Bugs

- The hold's record of a listener's count was left below the program's count whenever init's queue was full (1,700 refusals a run above): after a restart then, a program waiting in accept would never be handed its connection. Found by the profile; the design above makes refusals rare and retries them.

## Tests

None yet on this entry's code beyond `cd net && cargo test --release --lib held` (7 pass).

## Testing note

Not ready: the branch is on hold. On TheTaaJ, `netbench -e 10.0.2.2 EXCHANGE PULL` against netbench-peer on the tap (`EXCHANGES=only tools/nettap/tap-bench.sh`) shows the taken lines; `grep -c "could not be kept"` on the serial log counts the hold's refusals (about 1,700 a run on the base).
