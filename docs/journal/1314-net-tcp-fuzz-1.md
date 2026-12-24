# net-tcp-fuzz-1 (M5, K189): a TCP connection fuzzed against a hostile peer, its byte streams checked

*Journal entry · MaK-WSL, 2026-12-24. On misc-1 (4b0a7b77c: main with fat-fuzz-1, fuzz-more-1 and net-fuzz-1). TheTaaJ: fuzz (a new target `net_tcp`), tools/fuzz.sh (its seed case). No kernel change.*

## Why

TheJat-WSL's hand-over (mail 412, section 6) named the next fuzz targets after last night's new ones found 9 real bugs. The first named was "a TCP `Connection` driven by hostile segments".

`net_wire` fuzzes the segment's parser, but no target drove what a connection does with a parsed segment. That covers the state machine, the windows, reassembly past gaps, SACK, retransmission and its timers, and the program's reads and writes in between. Any machine on the network, or anyone who can put a segment on the wire first, chooses those segments.

## What changed

**`fuzz/src/bin/net_tcp.rs`.** The input is a set-up byte, then up to 256 steps.
- **The set-up:** accept (a SYN from the peer first) or connect; K35's options offered or not; one of four buffer sizes; starting numbers just below 2^32, so both sides wrap early.
- **The steps:**
  - a segment from the peer, with any flags, window, MSS, window scale, SACK-permitted, timestamps, up to four SACK blocks and up to 1020 bytes;
  - the program writing, reading, or peeking then consuming part;
  - the clock moving on (and `tick`);
  - close, shutdown, abort;
  - an ICMP error.

  Sequence and acknowledgment numbers are given relative to what the connection last acknowledged and last sent, so the fuzzer gets past "not for this connection".
- **Checked, not only "no panic":**
  - **The receive stream.** Every byte the peer sends is the low byte of its own sequence number. So what the program is handed (read, or peeked and consumed) must count up by one across every call, and in the accept case start at the byte after the peer's SYN. A gap, an overlap or a byte handed over twice breaks the count.
  - **The send stream.** The program writes bytes the same way from our side. Every segment the connection sends must carry the bytes its own sequence number says, and never a byte past what was written.
  - The connection never holds more for the program than its receive buffer, and `write`, `read` and `peek` never claim more than they were given.
  - Once closed, nothing but a RST comes out of it, even after two minutes of clock.

**`tools/fuzz.sh`.** A `net_tcp` seed case: three conversations in the target's own steps.
- `accept`: data both ways, a segment past a gap then the gap filled, the peer's FIN, then a close.
- `connect`: with the options, data, a 5 s clock jump (a retransmission), and a SACK block.
- `reset`: a reset connection.

## Bugs

None found in the first runs (see Tests).

## Tests

- `net_tcp` built with fuzz.sh's own flags (sancov, libFuzzer from LLVM 18.1.3). Only this target was built, while round 3's full test ran, under a 1.5-CPU cap.
- **60 s from the three seeds:** 633,602 inputs, no crash and no check broken; coverage 435, 2235 features, a corpus of 817 inputs.
- The seed case was checked by running it by hand: it writes `accept` (61 bytes), `connect` (45) and `reset` (24).
- **Not yet run for long.** A run of an hour or more, with `tools/fuzz.sh run 3600 net_tcp`, is next, on an idle machine.

## Not done

- **IPv6** (net/src/stack6.rs): it shares this `Connection`, so this target covers its TCP. Its own parsing is `net_wire`'s, for IPv4 only.
- **The stack around the connection** (net/src/stack.rs: the table of connections, listening sockets, the SYN queue) is not driven. A target giving whole frames to a `Stack` would be next.

## The goals

No segment from anyone on the network can crash the network service, or make it hand a program bytes that were not sent in that order, or send bytes the program did not write.

## Testing note

Automated: `tools/fuzz.sh run 60 net_tcp` (it builds every target first). Any crash is kept in build/fuzz/ with the input; `fuzz/target/x86_64-unknown-linux-gnu/release/net_tcp CRASH_FILE` replays it.
