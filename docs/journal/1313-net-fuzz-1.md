# net-fuzz-1 (K189 follow-up): the network service's server answers fuzzed - DNS, DHCP, NTP, and the hosts file

*Journal entry · TheJat-WSL, 2026-12-24. On main (1966dc74); TheKernel at main's (37e4c7d), unchanged. TheTaaJ: fuzz/src/bin/net_apps.rs (new), tools/fuzz.sh (its seeds). No library change, no kernel, ABI, .service or .manifest change.*

## Why

The network service believes three kinds of server:
- a DHCP server, for its address, router, resolver and time server;
- a resolver, for every name;
- a time server, for the clock.

Anyone who can put a UDP packet on the wire before the real server answers can be any of them. `net_wire` follows a frame down to UDP and TCP, but it never gives the UDP payload to the DNS, DHCP or NTP readers. Those readers had no fuzz target, and neither did the hosts-file reader, which is text a user or a package writes.

## What changed

- **New fuzz target `net_apps`.** The first byte picks the reader:
  - **DNS:** `answer`, `addresses` (A, AAAA, CNAME) and `pointer`, for three names, short to deep.
  - **DHCP:** `parse`.
  - **NTP:** `answer`, then `offset` at three clocks, the extremes included.
  - **hosts:** `lookup`, `entries` and `name_of`.
- So the fuzzer reaches the parsing, the target writes our id into a DNS reply's first two bytes, and our transaction id and hardware address into a DHCP reply. Each reader is also given the input as it came, unchanged, so the "not ours" refusals are covered too.
- **Seeds:** a DNS answer with a compression pointer to the question, a DHCP offer with seven options, a stratum-2 NTP answer, and a hosts file with IPv4, IPv6 and a comment.

## Bugs

None found: see the Tests. These readers were already written defensively: every length is checked against the message, and compression pointers are bounded.

## Tests

- `tools/fuzz.sh run 300 net_apps`, stopped early for the hand-over: cov: 691 ft: 2015 corp: 673 exec/s: 45965 oom/timeout/crash: 0/0/0 time: 163s, 0 crashes, no timeout, no out-of-memory.

## What is still missing

- The DNS reader over TCP, for truncated answers, is not reached.
- DHCPv6 and router advertisements (stack6.rs) belong in `net_wire`'s IPv6 path, which is not checked here.
- The TCP connection's state machine is fuzzed only as a segment parser (`tcp::parse`). A target that drives a `Connection` with hostile segments would be the next one.

## Testing note

**Not booted.** No library changed: nothing to boot.
- On the host: `FUZZ_JOBS=1 tools/fuzz.sh run 300 net_apps`.
