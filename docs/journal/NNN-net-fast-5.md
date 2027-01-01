# net-fast-5: short connections - TIME-WAIT kept small, shared listeners, deferred accepts, the first bytes with the connect

*Journal entry · TheJat-WSL, 2026-12-30 (M6, speed). On net-fast-4 (e676e512b; TheKernel a958aab1).

TheKernel:
- `abi/src/lib.rs`: abi::net's LISTENER_SHARE, LISTENER_DEFER, DEFER_MS, TCP_CONNECT_FIRST, FIRST_MAX. Constants only.

TheTaaJ:
- `idl/net.idl`, `idl/abi.lock` and what `make idl` writes from them;
- `net/src/stack.rs` (TIME-WAITs held apart, `tcp_accept_deferred`, `tcp_deferred_since`), `net/src/tcp.rs` (`time_wait_numbers`);
- `user/src/bin/net.rs` (a port's listeners in turn, LISTENER_SHARE, LISTENER_DEFER, TCP_CONNECT_FIRST, the hold's names);
- `user/src/net.rs` (`TcpListener::share`, `sharer`, `defer`, `Net::tcp_connect_first`);
- `libc/src/sockets.rs`, `libc/include/sys/socket.h`, `libc/include/netinet/tcp.h` (SO_REUSEPORT, TCP_DEFER_ACCEPT), `libc/programs/cnet.c` (their test);
- `user/src/bin/netbench.rs` (`-e`), `tools/nettap/netbench-peer.c`, `tools/nettap/tap-bench.sh` (EXCHANGES);
- `documentation/14-networking.md`.*

## Why

net-fast-4 left connections a second 1.5-1.8 times behind Linux, and measured only connections made from here to a port that closes at once. A server's side was not measured at all: many short connections taken, each with a request and an answer.

This entry adds that measurement, and borrows from Linux what fits:
- SO_REUSEPORT's shared listeners;
- TCP_DEFER_ACCEPT;
- timewait sockets;
- a client's first write with its connect (TCP Fast Open's aim).

The NIC driver stays its own process and IBPB stays on (the user's decisions).

## The measurement

`netbench -e HOST EXCHANGE PULL [COUNT]` measures short exchanges, as a small HTTP/1.0 one: a new connection each, a 64-byte request, a 256-byte answer, the server closing.
- **Made:** COUNT (1000) exchanges from here to netbench-peer's EXCHANGE port, on one thread and on four.
- **Taken:** as many made to this program by netbench-peer, asked through its PULL port. One thread, then four, each accepting on a listener of its own on one port.

`netbench-peer` (the Linux guest's init) measures the same in the same VM. Its taken side uses one SO_REUSEPORT listener a thread, each with TCP_DEFER_ACCEPT: Linux's best, and what TheTaaJ's netbench asks of its own.

`tap-bench.sh` runs either with `EXCHANGES=also` or `EXCHANGES=only`.

## What changed

**TIME-WAIT kept small (Linux's timewait sockets).**
- A TIME-WAIT with another machine used to keep its connection's place (one of the shard's 256) for TIME_WAIT_MS (10 s). Only loopback's were let go early (K203).
- A server that closes first, as an HTTP/1.0 one does, ran out of places after 256 connections. After that, each new connection waited for an old TIME-WAIT to end: net-fast-4 took **29 connections a second**.
- Now its place is given back at once. The TIME-WAIT is kept as its four numbers and the two it answers with (the number after its FIN, and the next expected). These are `held_ends`, ordered by their ends in `held_ports`. A shard keeps at most 61440 of them (TIME_WAITS_MAX, about 100 bytes each: 6 MB at most, enough for 6000 connections a second; one thread made 4600, four 9500, which lets the oldest go). The memory is given back when the burst is over. Beyond that the oldest is let go early, counted (`time_waits_dropped`), and net says so once a minute at most, as Linux does past tcp_max_tw_buckets. No new connection is refused, and no place is kept.
- A connection made from here still holds its port until the TIME-WAIT would have ended, as loopback's did. So no connection from here reuses the four numbers early.
- What the record does with each kind of segment, against what the TIME-WAIT in its place did:
  - **Data, a FIN, or anything out of order:** answered with the TIME-WAIT's ACK, so a FIN sent again ends the other end's LAST-ACK.
  - **The other end's FIN again, or a segment acknowledging the TIME-WAIT's FIN:** starts TIME_WAIT_MS over. That is stricter than Linux, which starts over at any segment with an ACK: both need the connection's numbers, so a stranger who knows only the four ends cannot keep a record, or a port of a connection from here, held. (The TIME-WAIT in its place started over at any segment it did not accept.)
  - **A bare ACK in order:** nothing said, as in its place and in Linux.
  - **RST at the number expected:** ends the record, as it ends a TIME-WAIT (`Connection::segment`) and as Linux does by default (not through loopback, where the port held is all that keeps the four numbers). Any other RST is dropped.
  - **SYN to a port listened on:** makes a new connection only if its number is past all the old connection had from there (RFC 1122 4.2.2.13, as Linux without timestamps). The new connection's numbering then starts past the old one's by 65537 (RFC 6191). Any other SYN gets the TIME-WAIT's ACK.
  - The old in-slot TIME-WAIT took no SYN at all, so reuse is now possible where Linux allows it, and only there.
  - The record lasts the full TIME_WAIT_MS, never less: one released after it entered TIME-WAIT is held until the last pushed ends, if that is later.
- TIME_WAIT_MS is 10 s, as before; Linux's is 60 s. RFC 793's 2MSL is 4 minutes. That is unchanged by this entry.

**Shared listeners (SO_REUSEPORT).**
- On a listener's channel, `[LISTENER_SHARE]` with the end of a new channel adds another listener of the same port, of the same kind (deferred if it is). The answer is the new channel's first message.
- Only a holder of one of the port's listeners can add one, so no program identity is needed.
- A port's new connections are handed to its listeners in turn, one each to every listener that has said it will take one, the turn starting further on each look. That is work-conserving: Linux's hash sends a connection to a listener whose queue may be full.
- The port is listened on until the last of its listeners is closed.
- The hold (K59) keeps the others as "listen.PORT.MEMBER". They are taken back after a restart, joining the port's first.
- `TcpListener::share` gives one, and libc's SO_REUSEPORT uses it: a socket bound to a port another socket of the program listens on, both with SO_REUSEPORT set, shares that one's listener instead of hearing EADDRINUSE.

**Deferred accepts (TCP_DEFER_ACCEPT).**
- `[LISTENER_DEFER]` on a ringed listener means a connection is handed over once its first bytes or its end have come, or DEFER_MS (1 s) after it was made.
- The bytes are in the rings before the program has the connection. So the accept and its first read are one wake of the program, and the read never waits.
- The shard's thread looks again when the oldest connection waiting without its bytes is due (`tcp_deferred_since`, its retry tick).
- libc's TCP_DEFER_ACCEPT turns it on. Linux's seconds are not kept, and it cannot be turned off again.

**The first bytes with the connect.**
- `[TCP_CONNECT_FIRST, a ringed connect's request, the first bytes]` on the connector works as the connect itself. The service writes the bytes into the connection as soon as it is made, before it answers. The program's first write and the service's wake for it are saved.
- Nothing changes on the wire: the bytes go after the handshake, not in the SYN. So no cookie is needed and nothing can be replayed: TCP Fast Open's aim without its risk.
- `Net::tcp_connect_first` uses it. Against a service from before, it remembers the refusal and connects, then writes.
- libc does not use it yet: its connect does not know the first write. Linux's TCP_FASTOPEN_CONNECT would be the way.

## Before and after, against Linux

On the tap (`tap-bench.sh`, vhost off, KVM, TAAJ_CPU=host), with `EXCHANGES=only`, under the perf lock. net-fast-4, this branch and Linux were alternated, two rounds of each, with 1000 exchanges a line. Connections a second:

| | net-fast-4 | net-fast-5 | Linux |
|---|---|---|---|
| 1 CPU, made, 1 thread | 4490 / 4483 | 4460 / 4759 | 7082 / 7073 |
| 1 CPU, made, 4 threads | 6710 / 6743 | 7291 / 7259 | 23394 / 20058 |
| 1 CPU, taken, 1 thread | **29 / 29** | **4601 / 4664** | 10026 / 7618 |
| 1 CPU, taken, 4 threads | (no shared listeners) | 6083 / 5982 | 34837 / 32376 |
| 2 CPUs, made, 1 thread | 4742 / 4118 | 4983 / 4580 | 7306 / 5913 |
| 2 CPUs, made, 4 threads | 10918 / 10082 | 11850 / 10726 | 25132 / 15437 |
| 2 CPUs, taken, 1 thread | 29 / 29 | 4436 / 3810 | 8676 / 6772 |
| 2 CPUs, taken, 4 threads | (no shared listeners) | 8824 / 9467 | 32103 / 27349 |

The median exchange, one thread on 1 CPU: made 211 us before, 201-213 after, Linux 119-129; taken 206-208 us, Linux 91-119.

- **Taken: 160 times as many**, from 29 to about 4600 a second. The TIME-WAITs no longer hold the places. With four threads on two CPUs, about 9000.
- **Made: 5-10% more on one CPU**, from the first bytes with the connect. On two CPUs, within the noise.
- **Against Linux:**
  - One thread at a time, TheTaaJ makes 60-70% of Linux's connections a second, and takes about half.
  - Four at once, Linux makes and takes 3-5 times as many. Its CPU per exchange is about a quarter of TheTaaJ's.
  - What is left per connection is the messages and wakes across the program, net and nic (with IBPB on each switch), not any one step.

## Not done

- **CPU per connection.** Linux spends about a quarter of TheTaaJ's CPU on an exchange. What is left is the switches between the program, net and nic: the connect, its answer, the answer's bytes and end, the close. Each costs a switch with IBPB. The driver stays its own process (the user's decision), so the remaining ways are fewer messages per connection:
  - the end of stream and the close in one;
  - a listener's connections handed over several at once (net-fast-4's accept queue, unused: its bug 4 needs libc's backlog first).
- **libc's first write with the connect** (TCP_FASTOPEN_CONNECT): not done; `tcp_connect_first` is taaj::net's alone.
- **TIME-WAIT's length** stays 10 s (TIME_WAIT_MS), shorter than Linux's 60 s and RFC 793's 4 minutes. This entry does not change it.
- **A TIME-WAIT of a connection made from here**, beyond HELD_PORTS_MAX (4096 on the machine, K203), still keeps its place, so that its four numbers are never used again early; only the program's own connects can fill those places.
- **Timestamps (RFC 7323)** are not in this stack. So a SYN reusing a TIME-WAIT's four numbers is taken only by its number, as Linux takes one without them.
- **An older service** does not take back a shared listener ("listen.PORT.MEMBER") or a deferred one (seven bytes) from the hold after a downgrade; they are closed.
- **Shared listeners with several shards** (TAAJ_NET_SHARDS) were not measured; the default is one shard.

## Bugs

Found by the independent review, fixed before the commit:
1. **libc: the two locks could be taken in opposite orders.** bind and listen held the socket's lock and then took the descriptor table's to find another SO_REUSEPORT socket, while fcntl takes them the other way: two threads could wait for ever. Now the other sockets are gathered before the socket is locked, each is only tried (a few times), and its lock is let go before the share is asked for (`TcpListener::sharer`).
2. **A RST at the number expected no longer ended a held TIME-WAIT**, as it ends one in its place. A peer reusing the four numbers with a lower ISN could not connect for 10 s.
3. **Any SYN past the old numbers ended a held TIME-WAIT**, even to a port nobody listens on. One forged SYN could have let a connection from here's port go early. Now only for a port listened on.
4. **The new connection's numbering was not kept past the old one's** (RFC 6191).
5. **The records' end order** could be broken by a TIME-WAIT released after it began, letting those behind it go late. Now each is held its full time at least, and at most until the one before it ends.
6. **The bench compared deferred accepts here with Linux's undeferred ones.** Linux's listeners now defer too.
7. **A held record did not start its time over at the other end's FIN again**, as a TIME-WAIT in its place does (and Linux): with the last ACK lost, the four numbers were kept up to 10 s less than before. Now any segment but a RST or a bare ACK in order starts it over; the record goes to the back of the line with its new end. A bare ACK in order is no longer answered (an answer could draw a RST that ends it).
8. **At TIME_WAITS_MAX a TIME-WAIT kept its place**, so past 32768 records in 10 s (about 3300 connections a second, under what was measured) the places filled again and new connections waited. Now the oldest record is let go early, counted and said; the cap is 61440. (Asked for by the lane's coordinator.)
9. **Any segment restarted a held record's time** (bug 7's fix, as the TIME-WAIT in its place did): a stranger knowing the four ends could keep it for ever. Now only the FIN again or an ACK of its FIN.
10. **A failed hand-over did not give back the connection asked for** (found reviewing the merge). `pump` took one from a listener's `wanted` before sending the connection. When the send failed with the program still there (its listener's queue full, no room for the handles, or no channel to be had in net), the connection was let go and the count was not given back. The program waited for ever on an ask net counted as served, and the hold kept that count through a restart.
    - Now, on any failure but the program gone (PeerClosed), `wanted` is given back, and the listener is passed over for the rest of the turn, so one refusal does not abort every connection waiting for the port.
    - The shard's thread also looks again next tick. Nothing says when the program's queue has room again, and the connections waiting for the port may bring no frame: a client waiting for the server to speak first.
    - After a full queue (QueueFull), the listener's channel is looked at for room before another connection is taken for it. Until there is room, the connections stay in the port's queue, or go to another listener of the port. They are not taken and let go one a tick while the program is slow. The look is made only then, so it costs nothing on an ordinary hand-over.
    - The connection is still let go: it was already taken from the port's queue.
    - With its program gone, a listener's `wanted` becomes 0, and it takes no more in that turn. Before, it went on taking, and aborting, up to its count of connections that another listener of the port could have had.
    - The listener is kept again only when its count changed (a hand-over, or its program gone), not at every accept.
    - Not host-testable: the branch is in net's `pump`, in the no_std user crate.
    - Checked by net's host tests, `tcp64-test` and `netstress64-test`, and by an independent review in three rounds. Round 1: the look again next tick, and `wanted` 0 for a listener whose program is gone. Round 2: the look for room before taking, since the retry alone took and let go one connection a tick. Round 3: nothing blocking. tcp64 again (netsurvive 29 checks, all passed) and netstress64 pass on this code.

Found by measuring: base's 29 a second (above).

## Tests

- `net` host tests: 231 and 13 pass, among them the new
  - `a_time_wait_with_another_machine_gives_its_place_back_and_a_later_syn_is_taken` (FIN again, old SYN, newer SYN and its numbering, a RST at the number, 300 held beyond the places, let go at their time);
  - `a_deferred_listener_takes_a_connection_with_its_first_bytes`;
  - `more_time_waits_than_a_shard_holds_let_the_oldest_go` (600 records into 512 under test: the oldest 88 let go and counted, a new connection from one of their ends taken, the rest let go at their time);
  - `a_held_time_wait_starts_over_only_with_its_numbers` (blind data, FIN and ACK do not; the FIN again and an ACK of its FIN do);
  - and `a_fin_asked_again_after_the_place_was_given_back_is_acknowledged`, `a_port_that_is_listened_on_takes_connections` brought to the new behaviour.
- `make idl-check` passes.
- cnet's `self` (tcp64-test) has `shared_port`: two SO_REUSEPORT sockets on one port take a connection each, a third socket hears EADDRINUSE, the port stays listened on after the first closes, and a deferred listener's connection comes with its bytes.
- The 21 network boots pass on the final code: tcp64, net64, http64, sshd64, tls64, kill64, netescape64, netstress64, virtio-modern64, prt64, iommu64, e1000-64-tcp, netdebug64, netdebug-cards64, netbench-parallel64, netbench64, quickboot64, boot64, aarch64-net, riscv64-net and netbench-tap64. cnet's `self` says 95 checks, all passed.
- An independent review in rounds: round 1's findings are Bugs 1-6, round 2's is Bug 7, round 3 was clean; bugs 8 and 9 and their fixes were reviewed in rounds 4-6 (round 4: the cap first set at 131072 could have held 70 MB on four shards, never given back; now 61440, and the memory given back after a burst).

## Merged with main; keeps through the owed path

*TheJat-WSL, 2027-01-01. origin/main (fab70a843, stack-batch-1) merged in: the branch was 82 commits behind, forked at ef3fe7d45. TheKernel: main's pointer (dfa23ac) merged into this branch's abi commit (c9b0db2f was not its ancestor). Also changed: `user/src/hold.rs` (`settle_owed`, OWING), `user/src/bin/net.rs`, `user/src/bin/netsurvive.rs` (step 7), `servicefile/src/backlog.rs` (a test).*

**Why.** MaK-WSL's run of `netbench -e` on this branch printed "[hold] listen.PORT could not be kept: init's queue is full" about 1,700 times. net keeps a listener again at every ask for a connection and every hand-over, which is thousands a second under short exchanges. The branch's hold dropped a keep that found init's queue full, so keeper was left with an older count of connections asked for. After a restart, net took that count back, and an accept the program had asked for could wait for ever. Main's keeper-leak-1 owes such keeps, sends them in order and drops none.

**Conflicts.**
- `idl/abi.lock`: both sides appended lines: this branch's net ringed, connector, share and defer lines, and main's power and window lines. Both sets kept, then `make idl`; `make idl-check` passes.
- `kernel`: the merged pointer above.
- Everything else merged cleanly, among it main's owed-list flush in net's control loop and `servicefile/src/crashes.rs` (main's `hash` beside this branch's `guarded`).

**The keeps.**
- Every keep and forget net sends goes through `Hold::keep` or `Hold::forget`, and so through main's owed list (`put`, `flush_owed`, `owed_deadline`). That covers "listen.PORT", LISTENER_SHARE's "listen.PORT.MEMBER" (`held_as`), the deferred byte, "udp.PORT", and the forgets at a listener's close and in `take_back`. Nothing sends a raw KEEP or FORGET.
- Keeps under one name replace each other while owed. So at most one keep a listener is owed, one handle each, far below KEEPS_MAX and HANDLES_OWED_MAX, and no keep is refused.
- TIME-WAIT records are not kept in the hold: they live in the stack's memory.

**What was added.**
1. **The shards' threads flush what is owed at its time.** They keep their listeners as they hand connections over, while the control thread may sleep long. A keep owed by a shard waited for the control thread's next wake, and was lost if net died first. Each shard now flushes at `owed_deadline` and wakes for it. `owed_deadline` reads an atomic, OWING, before it takes the lock, so a turn with nothing owed takes no lock.
2. **At a RESTART's end, net settles what it owes.** The owed list lives in the process and ends with it. `Hold::settle_owed` sends everything owed, waiting for room for up to SETTLE_WAIT (1 s, inside init's patience with a silent service). Before it, the control thread takes the listeners' lock and never lets it go (`mem::forget`). So no shard hands a connection over, or keeps a listener, after the settle, not even while main's locals are dropped. If init's queue stays full, net says so ("[net] ending: ... not sent").
3. **netsurvive's step 7, a restart under load.**
   - One thread makes loopback connections on a port with two shared, deferred listeners, writing a byte on each and taking it on either listener. That is two keeps a take.
   - After 1 s, net is asked to end. The load goes on through the restart for 1 s more.
   - Then each listener in turn must take a connection within two tries. A connection goes only to a listener net thinks has asked for one, so a listener whose kept count was too low never gets one.
   - The load is paced at 10 connections a tick. Unpaced, it made 8700 in two seconds. Each connection made from here holds its port for its TIME-WAIT, so the ports ran out, and the check's connections were refused NO_ROOM (said by the check, found in a run here). That was the test's fault, not the listeners'.
4. **Host test** `a_listeners_keeps_at_every_take_end_with_its_last_count` (servicefile).
   - It models a port's two listeners kept at every ask and hand-over through `Hold::put`'s rule, against a keeper of 32 places that files 1 to 40 at a time. That is 3000 takes, some ended mid-burst.
   - It checks that no keep is refused, that at most one is owed a listener, and that keeper ends with each listener's last count.
   - The old rule (dropped when full) leaves an older count, and the test asserts that too.
   - `settle_owed` and net's loops are in the no_std user crate, which has no host tests. They are covered by step 7 and the boots.

**Review.** An independent reviewer read the merge and these changes, in three rounds.
- Round 1:
  - *Blocking:* the shards went on handing connections over, and keeping their listeners, while and after the control thread settled. A decrement owed then was lost, leaving keeper one count too high, which could make step 7 flaky. Fixed by the listeners' lock (2).
  - The settle's first bound, ANSWER_WAIT (10 s), was past init's watchdog: now 1 s.
  - The OWED lock on every shard turn: now OWING first.
  - Not taken: the host test does not exercise `settle_owed` (the user crate has no host tests). Also `pump`'s `wanted -= 1` is not undone when the hand-over's send fails: this branch's older code. It was then fixed after the reviews, as Bug 10.
- Round 2:
  - *Blocking:* `return 5` dropped the lock's guard before the process ended, so a shard could still keep in that gap. Fixed by forgetting the guard.
  - No deadlock: the order is always listeners, then OWED, and nothing under the listeners' lock waits on the control thread.
  - Every change to the owed list updates OWING.
- Round 3: nothing blocking.
- Round 4: step 7's pacing: nothing blocking.


**Tests (after the merge).**
- Host, `cargo test --release`:
  - `net`: 231 and 13 pass.
  - `servicefile`: 90 and 9 pass, with the new test.
  - `users`: 36 pass.
- `make idl-check` passes.
- Boots, all passed, one at a time:
  - tcp64, net64, http64, sshd64, tls64, kill64, netescape64, netstress64, virtio-modern64, prt64, iommu64, e1000-64-tcp, netdebug64, netdebug-cards64, netbench-parallel64, netbench64, quickboot64, boot64, aarch64-net and riscv64-net;
  - tcp64 again on the final code, after step 7's pacing: netsurvive "29 checks, all passed", "1931 connections made and taken under load, the service restarted among them", and both listeners took a connection after it.
  - No boot log has a "could not be kept" line.
- **`netbench -e`** (`EXCHANGES=only make netbench-tap64`, vhost off and on, KVM, TAAJ_CPU=host, 1 CPU), on the final code:
  - the four exchange lines, **zero "could not be kept" lines and no "[hold]" line at all**, against about 1,700 before the merge;
  - with vhost off: made 4476 and 7023 a second, taken 4350 and 6058, as this entry measured before;
  - a first run while the host was busy with other builds measured 800-3000 a second, with zero such lines too.
- Not shown by a boot: how often init's queue was actually full. An owed keep is silent, and only a refused one is said.

## Testing note

On TheTaaJ, `netbench -e 10.0.2.2 EXCHANGE PULL` against netbench-peer prints the four exchange lines; on the tap, `EXCHANGES=only tools/nettap/tap-bench.sh taaj|linux ...`. A C server sets SO_REUSEPORT before bind on each of its sockets for one port, and TCP_DEFER_ACCEPT on a listener whose clients speak first.

After the merge: `make tcp64-test` runs netsurvive's step 7 (a restart of net under load, then each shared listener takes a connection); `EXCHANGES=only make netbench-tap64` should print no "could not be kept" line.
