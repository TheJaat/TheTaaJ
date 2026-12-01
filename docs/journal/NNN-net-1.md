# Loopback, UDP and non-blocking sockets from C, poll on sockets, more sockets

*Journal entry #NNN · K33, K49 and K55, in one branch (`net-1`), stacked on `libc-1`. Written on TheJat-WSL/ci. The `network` lane's first three.*

## Why

- **K33.**
  - This machine could not reach itself: a packet to 127.0.0.1, or to its own address, had no route ("nothing here delivers to itself").
  - A C program had TCP only: `socket(AF_INET, SOCK_DGRAM, 0)` was refused, and nothing could be asked not to wait.
  - Network code written for Unix uses all three.
- **K49.** libc's `poll` called every socket always ready (entry 100). A program that polled a socket was told to read, and then waited in the read.
- **K55.** The network service waited on every socket, listener and connection in one `object_wait`, 256 handles at most. So it had room for 10 UDP sockets, 4 listeners with a backlog of 4, and 16 connections. A web server, or a download in parallel, needs more.

## What it is

### K55: more sockets

The service waits on one port (`ipc-2`'s): its card, its requests, and every socket, listener and connection, each under a key of its own. Each turn of its loop it brings the port's bindings to what it would have waited on: a key handed out or with a new channel is bound again, one no longer wanted unbound. Its slots and their logic are as they were.

| | Before | Now |
|---|---|---|
| TCP connections | 16 | 64 |
| Listeners (and their backlog) | 4 (8 in the stack), 4 | 16, 16 |
| UDP sockets | 10 | 64 |

### K33: loopback

- **127.0.0.0/8 and this machine's own address reach this machine.** The stack routes them `Local`: the frame is queued inside it rather than given to the card. The service takes the queue each turn and receives each frame as one from the card. UDP, TCP and ping all work this way.
- **The source address.** A packet to 127.x comes from 127.0.0.1, so the answer goes to the address that was asked, and a TCP connection to 127.0.0.1 finds its replies.
- The service never sleeps while frames it sent itself are waiting.

### K33: UDP and non-blocking sockets from C

- **`SOCK_DGRAM`**: `bind`, `sendto`, `recvfrom`, and `connect`, which names where `send` goes and from where `recv` takes. A datagram socket is the service's from its first `bind`, `sendto` or `connect`.
- **Non-blocking**: `SOCK_NONBLOCK` in `socket`'s type, `fcntl`'s `O_NONBLOCK`, or `MSG_DONTWAIT` for one call. A read with nothing come, a write with no room, or an accept with nobody waiting fails with `EAGAIN`.
- `SOCK_CLOEXEC`, and `sendto` and `recvfrom` in `sys/socket.h`.

### K49: poll on sockets

`poll` and `select` ask each socket:

- **readable**: bytes held or come, the end, a failure to report, a connection waiting (for a listener: the service is asked for one first), or a datagram;
- **writable**: room in its channel (K64).

If a socket is neither, they wait on its channel for that: `OBJECT_WAIT_FOR`, READY or WRITABLE. For programs, `taaj::net` has `readable`, `writable`, `acceptable` and `try_write`. A stream's write now waits for room (K64) instead of sleeping a tick at a time.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K55: how | The port, its bindings kept equal to the set the service would have waited on | Rewriting the service around the port: every slot's handling would change, for the same result |
| K33: loopback where | In the stack: a route of its own, frames queued and received back | In the service, before the stack: TCP's handshake and its timers are the stack's, and must see the packets |
| K33: the source of a packet to 127.x | 127.0.0.1 | This machine's address: the answer would come from another address than the one asked, and TCP would not take it |
| K33: non-blocking connect | Not yet: it waits | `EINPROGRESS`: a connection made in the background, which poll then reports. A protocol change with the service |
| K49: a listener in poll | Ask the service for one connection, then wait on the channel | A message from the service at every connection: listeners would hear of connections nobody asked for |

## Bugs met

- **Two of the stack's tests said the opposite of K33**, on purpose before it: sending to this machine's own address was "no route", and a TCP connection to it was not even tried. They now say it is delivered (`this_machine_reaches_itself`).
- **A TCP connection to this machine was refused before it started**: `tcp_connect` asked for a next hop, and this machine is none. Found by the new host test.
- **`cnet self` asked for more descriptors than a C program has.** Its first run on TheTaaJ passed 26 of 28. The two that failed were EMFILE: libc gives a program 32 descriptors, and the test held 40. That is libc's limit, not the service's. The test now stays within it and still goes past the service's old limits: 24 sockets (10 before), and 12 connections, which are 24 to the service (16 before).

## How I checked it

- **Host:** the network stack's tests, 79, one new: UDP to 127.0.0.1, to 127.1.2.3 and to its own address, and a TCP connection to itself carrying bytes, with nothing on the wire.
- **`cnet self`** (new, in `tcp64-test`): this machine to itself from C, 28 checks:
  - a datagram to 127.0.0.1 and its answer, with `recvfrom`'s address;
  - `MSG_DONTWAIT` and `O_NONBLOCK` give `EAGAIN`;
  - poll: a datagram, a connection to accept, bytes come, room to write, the end;
  - a TCP connection to 127.0.0.1 through a non-blocking listener;
  - 24 datagram sockets and 12 connections at once (24 to the service), within the 32 descriptors a C program has here: more than it had room for before.

  The same source passes the same 28 checks on Linux.
- **Boot tests by hand, all passed:** `tcp64-test` (`cnet: self: 28 checks, all passed`, with the host's connections as before), `e1000-64-test` (the same through an e1000), `net64-test`, `aarch64-net-test`, `ip64-test`, `http64-test`, `virtio-modern64-test`, `boot64-test`, `conformance64-test`, `pipe64-test`.
- The full `make test64` is for the night.

## Not done

- **A non-blocking `connect`** (`EINPROGRESS`).
- **The service with several threads** (K?-netpool, `ipc-2`): its half "on a port" is done here; several threads are not.
- **A datagram bigger than a packet** (no IP fragments), and frames in one message (K54).
- **More than 32 descriptors in a C program** (libc's OPEN_MAX, with close-on-exec kept as one bit each in 32): a program with more sockets than that is the Rust one, for now.

## What I learned

The port made K55 a change of how the service waits, not of what it does: the set of channels it wanted was already worked out each turn, and the port only needed telling of the difference. Loopback was the same. Everything after the route already treated a frame as a frame, wherever it came from.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `cnet self` | `cnet: self: 28 checks, all passed` |

Automated: `make tcp64-test`, `make test64`.
