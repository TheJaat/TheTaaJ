# The lossy network test took httpd's patience for a TCP fault (lossy-wait-1)

*Journal entry #772 · lossy-wait-1, written on MaK-WSL, 2026-12-13. On night-b19 (2fb4ba9c2); one script of TheKernel.*

## Why

`lossy64-test` fails its first run now and then, and passes the next: five runs of the night tests so far, the last night-b8's third try. Each costs a retry.

## Bugs

### 1. A request that came too late counted as a fetch that did not come whole

**Evidence.** night-b8, try 3: "host: 2 of 3 fetches whole", and in the machine's log `httpd: 10.0.2.2 sent no request`, then two answers of 1048576 bytes. `lossy64.log.got1` was not written in this run at all. The second fetch began 10 to 12 s after httpd, as its time and the third's say. shell-3's fourth try (2026-12-05) has the same two lines. The other three runs' logs were not kept.

**Cause.** httpd gives a new connection 10 s for its request (`REQUEST_WAIT`), so that one who says nothing does not hold it for ever. With a frame in ten lost each way, the request itself can be lost more than once, and each time the sender waits longer before it sends again. Past 10 s httpd closes, rightly, and curl has an empty answer (its code 52). The sender's own waits were not recorded: that part is inferred from the times.

**Fix.** `lossy-test.sh`: a fetch with no byte of an answer is asked again, twice at most in a run; how often is said in the result. One cut short or with a wrong byte is never asked again, and fails as before. httpd is started for 6 connections, and small fetches fill them up.

**Proof.** The host's side of the script alone, against three small servers: a good one (3 of 3, none asked again), one that closes two connections without a word (3 of 3, 2 asked again), one that cuts an answer 5 bytes short (2 of 3: fails). Booted three times on each CPU (2026-12-13): 6 of 6 passed, every fetch whole; in two of the six one fetch was asked again, where the test would have failed before.

## Risks

- A fault in TCP that loses a connection's first bytes for ever, at most twice in a run, would show as "asked again" and pass. The number is in the test's output.

## Testing note

```
make lossy64-test aarch64-lossy-test
```

Says `host: 3 of 3 fetches whole, N asked again`.
