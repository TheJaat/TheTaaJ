# TCP's window scale, timestamps, selective acknowledgments and keepalive

*Journal entry #NNN · K35, in a branch (`net-6`) stacked on `net-5`. Written on TheJat-WSL/ci, the night of 2026-12-02 (the user asleep: built the recommended way). The group was K35, K54 and K203; K54 (shared rings) and K203 (the network service on a pool of threads) moved to `net-6b`, so that the night's merges could start in time - see the end.*

## Why

TheTaaJ's TCP did what RFC 9293 asks, and little of what every TCP since does:

- a window of at most 65535 bytes, however fast the link;
- one round trip timed at a time, and none at all when something was sent again;
- after a loss, the sender told only where the gap starts, so that past the first lost segment it sends everything again;
- a connection whose other end vanished staying for ever.

## What it is

Each of these is used only if both SYNs ask for it: a connection TheTaaJ opens asks for all four; one it accepts asks for those the other side did.

- **Window scale (RFC 7323).** This side asks for a shift of 7, so a window of up to 8 MiB. A SYN's own window is never scaled. A window said in the scale's steps can end before the last one said did, and what was promised is never taken back: segments sent up to the old edge are still taken.
- **Timestamps (RFC 7323).** Every segment carries this side's clock and echoes the other's latest. The echo in an acknowledgment times the round trip of whatever it acknowledges - sent again or not - instead of one segment at a time.
- **Selective acknowledgments (RFC 2018).** The receiver says which pieces past a gap it has (`ahead`, kept since the start). The sender keeps a scoreboard of them:
  - after three duplicate acknowledgments it sends the first hole again;
  - after that, the next hole only once three segments' worth past it have arrived (RFC 6675 - on a network that changes the order, a hole is often only late);
  - after a timeout, it passes over what the other side has.
- **Keepalive (RFC 1122).** A connection quiet for two hours, with nothing on its way, is probed every 75 s; nine unanswered, it ends with a reset. The stack sets it on every connection.
- **The options on the wire** (`net::wire::tcp::Options`): read and written - MSS, window scale, SACK permitted, SACK blocks (four alone, three beside timestamps), timestamps - laid out to whole words. A segment's data is shortened by the options it carries (1448 bytes beside timestamps), so a frame still fits; the stack moves the data up behind a longer header.
- **A lossy network, for tests.** net.admin's `LossSet` (`idl/net.idl`; `netfilter loss PERCENT`): the network service drops that many frames in a hundred, each way, on purpose. QEMU's network loses nothing; this makes one that does.

```
[net] 10 frames in a hundred dropped on purpose from now on, each way
httpd: 10.0.2.2 "GET /big.bin" 200 1048576 bytes
tcp      2064 segments in, 322 sent again, 0 answered "no such connection"
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which options | Each only if both SYNs ask | Always: a peer that does not know one would read the segments wrongly |
| The scale asked for | 7 (8 MiB) | 14, the most: the step grows to 16 KiB, and a window would be said in big lumps |
| When a hole is lost | Three segments' worth past it (RFC 6675) | Every duplicate after the third: with the test network's late segments, more was sent again with SACK (117) than without (96) |
| Keepalive | On for every connection, at RFC 1122's two hours | A program's option: none asks yet, and a connection left for ever is a leak |
| Testing loss | The network service drops frames on purpose | A program on the host between two machines: two TheTaaJ machines would need addresses of their own, and QEMU passes frames only one way at a time through a socket |
| The old tests | Opened plainly (`connect_with(.., false)`), unchanged | Rewritten for the options: they test what TCP did before, which it still does when asked plainly |

## Bugs met

- **Loopback crawled at under 1 MB/s** (it ran 468 before): the receiver's window update after a read set its promise from the window it would offer now - in the scale's steps, smaller - so segments already sent inside the old promise were refused, answered as duplicates, and sent again. A promise is never taken back now; a window update goes out only when there is more to offer. 366 MB/s.
- **A window test sent 524,176 of 600,000 bytes and stopped**: the same promise, seen from the side that accepts segments - checked against the window it would offer, not the one it had promised.
- **SACK sent more again than plain TCP** over the test network, until a hole counted as lost only with three segments' worth past it.
- **The lossy test stopped the machine while the last fetch was on its way**: httpd counts a connection served when the stack has its data, not the host; a fourth, small fetch now comes after the three.
- **The commit landed on the wrong branch**: TheKernel's `net-6` had not been made; the commit was moved, and `net-5` put back where its remote is.

## How I checked it

- **Host:** net, 105 tests, 7 new:
  - the options written and read back;
  - the options used only if both ask, with windows read shifted;
  - a window past 65535;
  - SACK: three lost of twenty, and exactly those three sent again - plain TCP more;
  - the receiver saying what it has past a gap;
  - keepalive probes, answered and not;
  - 2 MB through loopback with a slow reader, to the end of the data.
- **Boot tests, all passed:** lossy64 (new: three fetches of 1 MiB, whole, at 10% loss each way, 322 segments sent again), netbench64 (loopback 366 MB/s), http64, aarch64-http, tcp64, aarch64-tcp, net64, route64; idl-check, unsafe-check.

## Not done

- **K54, K203** - in `net-6b`: frames through shared rings between the card's driver and the network service, and the service on a pool of threads.
- **PAWS** (old segments told apart by their timestamps).
- **Bigger buffers by default**: connections keep 16 KiB each way, so the scale shows only when a program asks for more.

## What I learned

The timestamps and SACK were the easy part; the window scale was the hard one. One rounding (saying a window in steps of 128) broke one of TCP's oldest rules (never shrink the window) in a way only the fastest path, loopback, showed. Every host test passed until one of them read slowly.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `netfilter loss 10` (with net.admin), then `httpd 80` and a browser on a forwarded port | pages still load, a little slower; `netinfo` counts segments sent again |

Automated: `cargo test` in `net/`, `make lossy64-test`, `make netbench64-test`.
