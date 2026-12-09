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
| TCP stays in a restartable service | The rings belong to one connection; a service that dies closes the channel, and the program's mapping keeps the memory until it has read what was there. `kill64-test` and `crash64-test` kill and restart the service |
| Both sides of every ring check the other | The `ring` crate's checks, unchanged; either side that finds a ring wrong cuts the connection off (`STREAM_FAILED`, RESET) |
| A program gets the network only when handed it | The rings come on the connection's own channel, which only its program holds |

## Bugs

- **`TcpStream` stopped being `Send`.** `httpd` hands each connection to a thread; the rings' mapping is a raw pointer. `StreamRings` is `Send` now, with the reason written at it: the mapping is the value's alone.
- **A program that broke the ring of what arrives was never cut off.** My first `send_in` treated a wrong position like a full ring: the stream would have waited for a doorbell that could never mean anything. Found reading the diff; it returns `Err` now, and the connection is reset, as for a wrong ring the other way.
- **A write waiting for room took a closed channel for a timeout.** `receive_one` with no deadline fails only when the channel is closed; my first version said `TimedOut`. It says why the connection ended now (`closed`), as a message write does.

## How I checked it

- **Host:** `ring`, 11 tests (2 new): the room doorbell once a wait and only when waited for, `fits`, an impossible position seen by `fits`; and two threads passing 100,000 records through a ring of 1 KiB, the writer waiting for room whenever it is full and the reader sleeping whenever it is empty - either doorbell lost hangs one of them. All 11 under Miri as well. `protocols` 41, `abi` 62; `idl-check`.
- **Boot tests:** see the table below.
- **Measured:** see the table below.

## Not done

- **K228's step 0, measured beside Linux** (MaK-WSL/sched's): a Linux guest in the same QEMU, on a tap with vhost-net. This machine has `/dev/vhost-net`, but making a tap needs root once (`sudo ip tuntap add dev taaj0 mode tap user $USER`), which is the user's to run.
- **One copy fewer.** The service copies what arrived from the connection into a buffer, then into the ring; it could write straight into the ring. The same the other way. Step 2 of K228.
- **The TCP buffers are 16 KiB** (`net::tcp::Buffers::default`): a connection takes at most 16 KiB from the program until the other side acknowledges. That, more than the messages, may be what limits the card's path now; step 5 of K228.

## What I learned

The first doorbell was about a reader that sleeps; a byte stream needs the second, for a writer that waits, and it is the same eventcount turned round. The order problem - bytes in a message and in a ring at the same time - disappeared once the service simply passed nothing on until the program said which way it reads.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `netbench` against `netbench-host.py` (`make netbench64-test`) | each TCP line ending `(rings)`, loopback `(rings, rings)` |
| `httpd`, fetched from the host (`make http64-test`) | the 1 MiB file whole, through rings |
