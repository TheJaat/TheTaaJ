# Frames through shared rings

*Journal entry #NNN · K54, in a branch (`net-6b`) stacked on `net-6`. Written on TheJat-WSL/ci, the night of 2026-12-02 (the user asleep: built the recommended way). K54's other half (a program's socket) is the new K210; K203 (the service on a pool of threads) is on a branch of its own - see the end.*

## Why

K53 measured the network for the first time (entry 279): TCP through loopback moved 468 MB/s, through the card 31 MB/s out and 39 in. The stack is the same both ways. What only the card's path has is its messages: every frame went from the driver to the network service, and back, as messages of at most 1 KiB - a 1514-byte frame two of them, each a system call to send and one to receive, each copied by the kernel.

## What it is

- **The `ring` crate.** Records - a length, a tag, the bytes - from one program to another, through memory both map:
  - the producer writes a record and moves its position on; the consumer reads it and moves its own;
  - a system call only to wake a consumer that said it is going to sleep: a doorbell, a byte on a channel the two share already (an eventcount, with a fence each side, so that a doorbell is never lost);
  - neither side trusts the other: each keeps its own position and only publishes it; what it reads of the other's is checked. A ring found wrong is `Broken`, and given up;
  - a record is at most half the ring, so that an empty ring always has room for one.
- **`LISTEN_RING` (`abi::nic`, `idl/nic.idl`).** As LISTEN, with a memory object of two rings: the frames received (the driver writes them) and the frames to send (the client does). `RING_READY` and `RING_SEND` are the doorbells. The driver says it took the rings in a word at the memory's start, before it answers the INFO that follows, so a client finds out without a new answer.
- **The drivers** (`nic_service.rs`: `nic` and `e1000` both): a listener's frames go into its ring; a full ring drops and counts, as a full channel did. Before each wait the driver sends what the rings hold, while the card has room. A ring found broken: the listener's channel closed, as for one that went away.
- **The network service** listens with rings, and with messages if the driver does not take them. `taaj::nic`'s `send` and `Frames` work either way, so nothing else in `net.rs` changed but its wait: frames already in a ring come without a doorbell while the service is awake, so before it waits it looks in the rings' memory - no system call - and if one has frames it takes from the port only what is ready now.
- **niccheck** runs its checks through the rings as well: every awkward length out and back, a burst of 100 nobody reads (a channel holds 16), long frames until the ring is full (171 arrive, the rest dropped and counted), the ring to send full while the driver is kept busy (the client told, then all 171 sent in order), a second ring listener taking over.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a ring holds | Records of any length up to half the ring | Slots of a frame's size: a TSO segment (16 KiB) would not fit one, and short frames would waste most of theirs |
| Waking | A doorbell only when the consumer said it sleeps | One per record: a system call per frame again, which is what this removes |
| Trust | Each side's positions its own, the other's checked; records copied out before they are read | Trusting the driver: a client should not be able to make a driver read outside the ring, nor the other way round |
| Where the memory comes from | The client makes it and gives it to the driver | The driver: then a client could not know it is fresh, and a driver restarted would have to hand out new memory to clients it does not know |
| An older driver | It closes both handles; the client finds the word unset and listens with messages | A new answer to LISTEN_RING: LISTEN has none, and INFO after it already says the driver took it in |
| Size | 256 KiB each way: 171 whole frames | 64 KiB: a burst from the host fills it before the service runs |
| A program's socket | K210 | Here: see "Not done" |

## Bugs met

- **Loopback got slower by a third**, though loopback never touches the card. Before each wait the service asked each card's `Frames` whether it was ready - in ring mode a `poll` of the doorbell channel, a system call every time round. The port already says what came on the channels; before waiting, only the rings' own memory needs looking at. Found by the A/B, which ran loopback as well.
- **`bigendian-nvme` failed the night's first branch** (main's K10 test, under Miri): fixed on night-11 - see that journal.

## How I checked it

- **Host:** `ring`, 9 tests - records in parts, full and empty, the longest record wherever the positions are, thousands of records of every length round the ring, a record too long to read skipped, wrong positions and records found broken, the doorbell once a sleep, and two threads with 200,000 records and a consumer that sleeps whenever it catches up (a lost doorbell would hang it). All 9 under Miri as well, its data-race detector included. Coverage 100%. `protocols`' tests know the three new requests.
- **Found on the way:** `servicefile`'s and `protocols`' host tests were never run by `make` (they pass: 9 and 37). They are in `kernel64-test` now, with `ring`'s.
- **Boot tests, all passed:** boot64, net64 and aarch64-net (niccheck through the rings), e1000-64 (82540EM polled, 82574L with MSI), e1000-64-tcp, e1000-64-ip, tcp64, aarch64-tcp, http64, route64 (two cards, two rings), lossy64, kill64 and crash64 (the driver killed mid-send, a new one, the service listening again with new rings), netbench64; unsafe-check, coverage, idl-check.
- **Measured** (`netbench64-test`, net-6 and net-6b alternated, twice, beside the night test - so the numbers are lower than a quiet machine's, but the same for both):

| MB/s | net-6, messages | net-6b, rings |
|---|---|---|
| virtio, TCP out | 29, 23 | 52, 57 |
| virtio, TCP in | 35, 29 | 65, 74 |
| e1000e, TCP out | 23, 20 | 28, 43 |
| e1000e, TCP in | 16, 14 | 24, 28 |

## Not done

- **K210, a program's socket through rings** (K54's other half). A stream already moves 16 KiB a message (K63), and loopback - all messages, no card - ran 468 MB/s; the card's path, now twice as fast, is still a tenth of that. Rings for streams need more than frames did: a doorbell for room as well as for data, both of `TcpStream`'s ways, and libc's `poll` and `select` waiting on the doorbells. Worth it once something shows the messages are what limits a stream.
- **K203, the network service on a pool of threads.** The port (K55) hands each key to one waiter, which is what a pool needs. But every handler works on the one stack and sends to programs while it does: a pool that only takes a lock around today's handlers is one thread at a time with more steps. It needs each connection's copies to and from its program outside the lock, and its messages kept in order. That is a change to the whole service, on a branch of its own.
- **A paged memory object** (K88) given as the rings would stall the driver on its first page until the pager answers. Only `net` and the card's test listen today; the driver could refuse objects with a pager when the kernel can tell it which they are.

## What I learned

A ring is mostly about who may believe what. The positions are easy; the doorbell is the part that loses frames if it is wrong (the two-thread test catches it in seconds), and the trust is the part nobody would notice was wrong until a driver read outside its memory. The slowdown nobody asked about - loopback - was found only because the benchmark measures loopback beside the card.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `niccheck` (with a peer: `make net64-test`) | `[niccheck] N checks, all passed`, the rings' among them |
| `netbench` against `netbench-host.py` | TCP out and in about twice what net-6 showed |

Automated: `cargo test --release` in `ring/`, `make net64-test`, `make netbench64-test`.
