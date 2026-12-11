# A stream's bytes through shared rings (net-rings-1)

*Journal entry #NNN · net-rings-1, written on TheJat-WSL, 2026-12-09, in the night the user asked for all of the day's items to be worked. K210, and with it K228's step 1, in the `network` lane; stacked on lanes-1. K228's step 0 (measuring beside a Linux guest) and step 6 (wake-ups) are MaK-WSL/sched's.*

## Why

Entry 312 moved the card's frames into shared rings and doubled what TCP moved through the card. A program's own bytes still went to the network service as messages: 16 KiB at most, each a system call to send and one to receive, each copied by the kernel. Entry 312 left that as K210, "worth it once something shows the messages are what limits a stream". K228 (the user, 2026-12-09: the network faster than Linux) puts it first among its steps: every later one - fewer copies, bigger batches, more CPUs - is about the path between the card and the program, and the messages are on that path.

## What it is

- **The `ring` crate's second doorbell.** A frame ring that fills drops the frame; a stream must not drop a byte, so a writer that finds its ring full waits for room. `Producer::wait_room` says so in a new word, `waiting`, then looks once more; `Consumer::room_needed`, after reading, sees the word and says to ring. The same two `SeqCst` fences as `sleep` and `wake_needed`, so that one side always sees the other. `Producer::fits` says whether a record would go in, for `poll`.
- **`abi::net`'s stream rings.** `STREAM_RINGS` (4): from the service, the first message on a connection's channel, with memory of `STREAM_RING_MEMORY` bytes - two rings of 128 KiB, the bytes that arrived and the bytes to send; from the program, its answer, 1 (taken) or 0 (messages). `STREAM_READY` (5) and `STREAM_ROOM` (6), the doorbells, both ways. Records are tagged `STREAM_RECORD_DATA` (at most 32 KiB) or `STREAM_RECORD_END`. In `idl/net.idl` as four new replies.
- **The service** (`user/src/bin/net.rs`) makes the rings for each connection and sends them before it answers `TCP_CONNECT`, or before it hands an accepted connection's channel to its listener. It passes nothing on until the program has answered. Then `StreamRings::send_in` puts what arrived into the program's ring (waiting for room when it is full), and `send_out` takes the program's records while the connection has room, keeping the part of a record the connection did not take in `carry`. A stream with rings is always watched for its doorbells; a program that goes away leaves its ring to be sent, and the connection is closed once it is.
- **`taaj::net::TcpStream`** takes the rings in `new` (they are already there: no wait), and from then on reads and writes through them. A read into a buffer that holds a whole record takes it straight from the ring. `readable` and `writable` leave the doorbell asked for when they say no, so that `poll`, waiting on the channel next, is woken; `write_wait` says what to wait for (READY with rings, WRITABLE with messages). A ring found wrong cuts the connection off, as a reset.
- **libc**'s `poll` and `select` wait on `write_wait` for a socket that cannot be written to; nothing else in libc changed.
- **`netbench`** says, after each TCP measurement, what its streams went through - `(rings)`, or `(messages)` - and `netbench64-test` checks the rings were used for TCP out and for both ends of loopback.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the memory | The service, sent first on the channel | The program, as for frames: an accepted connection has no program yet; and an offer made after the connection is up could arrive after bytes have gone as messages |
| Switching to the rings | The service passes nothing on until the program answers | Switching while bytes flow: a message in the channel and a record in the ring could be read out of order. The wait is one turn of the service's loop |
| A writer whose ring is full | A second flag and doorbell, `STREAM_ROOM` | Looking again at every tick, as the service does for a full channel: a tick's delay each time, and work while idle |
| Record and ring size | Records of 32 KiB, rings of 128 KiB each way | 16 KiB records: twice as many; 256 KiB rings: 64 connections would take 32 MiB of the service's memory |
| A program that goes away | What its ring holds is still sent, then the connection closed | Closing at once: `httpd` writes a page and closes; the page must still arrive, as it did with messages |
| A program that cannot map the rings | It answers 0, and both sides keep to messages | Failing the connection: a program short of memory would lose its network. (A program built before K210 would not answer at all, and get nothing: every program here is built with `taaj::net`) |

**The microkernel's goals** (K228's condition, the user's):

| Goal | Kept by |
|---|---|
| TCP stays in a restartable service | The rings belong to one connection; a service that dies closes the channel, and the program's mapping keeps the memory until it has read what was there. `tcp64-test`'s `netsurvive` ends the service and starts it again, a connection open; `kill64-test` kills the card's driver in the middle of a download, which still arrives whole |
| Both sides of every ring check the other | The `ring` crate's checks, unchanged; either side that finds a ring wrong cuts the connection off (`STREAM_FAILED`, RESET) |
| A program gets the network only when handed it | The rings come on the connection's own channel, which only its program holds |

## Bugs

- **`TcpStream` stopped being `Send`.** `httpd` hands each connection to a thread; the rings' mapping is a raw pointer. `StreamRings` is `Send` now, with the reason written at it: the mapping is the value's alone.
- **A program that broke the ring of what arrives was never cut off.** My first `send_in` treated a wrong position like a full ring: the stream would have waited for a doorbell that could never mean anything. Found reading the diff; it returns `Err` now, and the connection is reset, as for a wrong ring the other way.
- **Loopback through rings was ten times slower one run in two - a FIN refused (TCP, `net/src/tcp.rs`).** Round 2 of the A/B gave 78 MB/s where round 1 gave 780; eight loopbacks in one boot were 760 or 75, nothing between. Timing each phase showed every byte read by 28 ms, and the end of the stream arriving 200 ms later: the writer's FIN. The reader's ring was full, so the service had stopped taking bytes out of the connection, its window was 0, and the stack refused *any* segment with a length at a window of 0 - a FIN alone has a length of 1. The sender sent it again only when its timer ran out. A FIN needs no room; Linux takes a FIN alone, next in order, at a window of 0 (`tcp_data_queue`), and now so does this stack. Messages never filled the window at exactly the end, which is why it had not shown. A host test (`a_fin_alone_is_taken_when_there_is_no_room`) fails without the change; after it, 16 loopbacks in two boots were all 595-803 MB/s.
- **The connection rate was thought to have fallen 20%.** Round 1 gave 1625 connections a second on messages and 1306 on rings. Each connection now makes, maps and zeroes 256 KiB of rings and exchanges two more messages, so it was plausible, and the fix ready was to offer the rings only after the first 64 KiB. Measured before choosing: twelve runs each way (five in a row in each of two boots, and the usual one), messages 1354-2093, median about 1620; rings 1310-2022, median about 1770. Not slower; the first round's difference was the host. The rings stay set up at once, which keeps the protocol with no switch in the middle of a stream.
- **A write waiting for room took a closed channel for a timeout.** `receive_one` with no deadline fails only when the channel is closed; my first version said `TimedOut`. It says why the connection ended now (`closed`), as a message write does.

## How I checked it

- **Host:** `net`, 123 tests (1 new, the FIN alone), coverage 97.1%. `ring`, 11 tests (2 new): the room doorbell once a wait and only when waited for, `fits`, an impossible position seen by `fits`; and two threads passing 100,000 records through a ring of 1 KiB, the writer waiting for room whenever it is full and the reader sleeping whenever it is empty - either doorbell lost hangs one of them. All 11 under Miri as well. `protocols` 41, `abi` 62; `idl-check`.
- **Boot tests, all passed:** tcp64, http64 (1 MiB fetched through rings), lossy64, kill64 (the card's driver killed mid-download) and crash64, e1000-64-tcp, aarch64-tcp, route64, boot64, netbench64 (TCP out and both ends of loopback checked to be `(rings)`); after the FIN change again: tcp64, lossy64, http64, aarch64-tcp, netbench64. unsafe-check, idl-check, coverage.
- **Measured** (`netbench64-test`, lanes-1 and net-rings-1 alternated, beside other sessions' tests - lower than a quiet machine's, the same for both; MB/s, or connections a second):

| | messages (lanes-1) | rings (net-rings-1) |
|---|---|---|
| virtio, TCP out | 77, 74, 75, 75 | 84, 89, 87, 85, 82 |
| virtio, TCP in | 71, 81, 83, 83 | 131, 130, 124, 122, 127 |
| virtio, loopback | 348, 362, 280, 352 | 780, 78 (the FIN), then with the change 783, 720, 646 and eight more 637-803 |
| virtio, connections | 1625, 1388, 692, 2048, and ten more 1354-2093 | 1306, 1481, 1983, 2010, 1320, and ten more 1310-2022 |
| e1000e, TCP out | 54, 52, 56, 52 | 61, 61, 61, 65, 62 |
| e1000e, TCP in | 49, 33, 49, 47 | 54, 54, 54, 56, 53 |
| e1000e, loopback | 371, 366, 366, 368 | 763, 792, 646, 708, 752 |

Loopback, which is the service and its programs alone, about twice as fast; TCP in through virtio about 60% faster; out a little. The card's path is now limited by something else - see "Not done".

## Not done

- **K228's step 0, measured beside Linux** (MaK-WSL/sched's): a Linux guest in the same QEMU, on a tap with vhost-net. This machine has `/dev/vhost-net`, but making a tap needs root once (`sudo ip tuntap add dev taaj0 mode tap user $USER`), which is the user's to run.
- **One copy fewer.** The service copies what arrived from the connection into a buffer, then into the ring; it could write straight into the ring. The same the other way. Step 2 of K228.
- **e1000e's connections a second swing from 7 to 1035 from one boot to the next, with messages and with rings alike** (virtio's stay about 1300-2000). Something in that path sometimes waits for a timer; not looked into here.
- **The TCP buffers are 16 KiB** (`net::tcp::Buffers::default`): a connection takes at most 16 KiB from the program until the other side acknowledges. That, more than the messages, may be what limits the card's path now; step 5 of K228.

## What I learned

The first doorbell was about a reader that sleeps; a byte stream needs the second, for a writer that waits, and it is the same eventcount turned round. The order problem - bytes in a message and in a ring at the same time - disappeared once the service simply passed nothing on until the program said which way it reads.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `netbench` against `netbench-host.py` (`make netbench64-test`) | each TCP line ending `(rings)`, loopback `(rings, rings)` |
| `httpd`, fetched from the host (`make http64-test`) | the 1 MiB file whole, through rings |
