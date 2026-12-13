# A clean end is not a broken connection (k52-tcp-1)

*Journal entry #NNN · k52-tcp-1, written on TheJat-WSL, 2026-12-13. K52, one of M0's flaky tests (J95), in the `network` lane. On origin/main bb502c6e3 (night-b6; TheKernel 4cf1520).*

## Why

`aarch64-tcp-test` failed now and then on a busy host. K52's row knew one way: `netinfo` once counted an answered "no such connection". `make repeat` on main found another way, round 3 of 10: `FAIL: a connection broke`, from `tcpecho: 20000 bytes echoed to 10.0.2.2:55770 - and then the connection broke`. The host had 18.7 GB free, so it was not memory pressure.

## What it was

The packet dump (`LOG.pcap`) of that connection shows nothing wrong. All 20000 bytes were echoed, the host's FIN came with its last data, and TheTaaJ's FIN went out after the echo and was ACKed. So the error came from the program's side, not from the wire.

Since net-rings-1 (K210), `TcpStream::shutdown` puts the end in the ring of what is to be sent, then rings the service's doorbell if the service said it would sleep. But the service reads every ring each time round its loop, doorbell or not. So it can take the end, send the FIN, see it ACKed (both sides done: closed) and close the connection's channel, all before the program rings. The doorbell then gets PeerClosed. `closed()` sees `ended` set and answers RESET, so `shutdown` failed after an end that was clean.

The log could not say which call failed (tcpecho said only "broke"). This is the one path that matches the dump: the read had already returned the end, and the service closes the channel only once the connection is closed, which needs the FIN that only the shutdown sends.

## The change

- `user/src/net.rs`, `send_to_ring`: PeerClosed on the doorbell after the **end** was put in the ring is a clean end, unless the service said a failure first. Those messages are read (`STREAM_FAILED` comes before the close). A failure is still a failure. PeerClosed after data, not the end, is as before.
- `user/src/bin/tcpecho.rs`: a broken connection now says which step and why, e.g. `- and then the connection broke (shutdown: ...)`. The test's patterns are unchanged ("broke" is still the word it fails on).

## How I checked it

| Run | aarch64-tcp-test | tcp64-test |
|---|---|---|
| main, `make repeat` 10 rounds (10 parts at once) | 1 failed of 10 (the above) | 0 of 10 |
| this branch, `make repeat` 20 rounds (4 parts at once) | 0 of 20 | 0 of 20 |

1 in 10 before is too few failures to call 0 in 20 proof. The fix is for the cause the dump shows, and tcpecho now names the step if it ever comes back. `cargo check` of the user programs is clean, and `make unsafe-check` passes.

## Not done

- **K52's first way** (one answered "no such connection" in a full `test64`) did not come back in 30 runs. The packet capture and `tcp-resets.py` (entry 156) are still in place for when it does.

## Testing note

`make repeat PARTS="aarch64-tcp-test tcp64-test" TIMES=20`. It needs `j95-flaky-1`'s fix to `tools/repeat.py` to name a failed part. Without it, a failed round stops with "no part is named".
