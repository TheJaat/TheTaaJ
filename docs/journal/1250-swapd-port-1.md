# swapd-port-1 (K208): swapd waits on a port - 256 heap sessions, not 90

*Journal entry · TheJat-WSL, 2026-12-22. On supply-limit-1. TheTaaJ only: swapd, heapswap. M5 item 5, K208's default.*

## Why

swapd waited with `object_wait`, which takes 256 handles at most, and waited on two for each heap session (its channel and its pager channel). So it allowed 90 sessions at most (k208-1, entry 1136). With K208's default, every program's heap would have a session: 90 programs is too few. 1136 named the way: "swapd on a port".

A port (`port_create`, `port_bind`, `port_wait`) takes 4096 keys. Each key is handed out once when its channel is ready, and sleeps until bound again.

## What changed

- **swapd's loop:**
  - one port. Its keys are the kernel's pager channel, swapd's requests, each `Memory` object's life, and each heap session's channel and pager channel. Each key is a kind (high 32 bits) and an index into `objects` or `sessions`;
  - each key served is bound again. A session that keeps sending goes to the back of the port's queue, so no session keeps the others waiting. That is what the turn counter did before;
  - a session's keys, and an object's life key, are unbound before their handles are closed: a binding outlives a closed handle;
  - **a key handed out for something already ended**, or for the next session given the same place in the same batch: swapd looks first whether the key's handle has anything. If not, it binds it again and goes on. Without the look, the new session's empty channel would read as closed, and swapd would end it;
  - the requests are in `take_request`, as they were in the loop.
- **Limits:** `SESSIONS_MAX` 256 (was 90). swapd's handle table (1024) is the bound now. A few of its own, 128 for 64 `Memory` objects, 256 for the pieces, 512 for the sessions: 904, with room for a request's handles. The port's keys: 2 + 64 + 512 of 4096.
- **heapswap hostile:** opens sessions until FULL (up to 300 tries); 128 to 256 must open before FULL (before: under 100).

## Bugs

1. **The kernel's pager channel lost its place first** (an independent review of this branch).
   - Evidence: object_wait answered its first handle first, and the pager was first. On the port, its key waited behind every key ahead of it, each session's taking up to 64 messages.
   - Effect: reclaim's STOREs wait in a queue of 32; with it full, pages stay in memory when memory is short.
   - Fix: before each other key, the pager is served if it has anything.
   - Proof: Tests (swap64-test and heapswap's pressure under memory short).

**Found by the same review, not fixed here (each existed before this branch):**
- **A program can stop swapd for good.** swapd receives on channel ends that programs hand it: a heap session's, and a `Memory` object's life. A program can keep a second handle to the same end (duplicate) and read its own message between swapd's look and swapd's receive, which waits. Every program's swap then stops. The fix is in the protocol: swapd makes those channels itself and gives the program only the sending end. A new version of `idl/swap.idl` (a reply with two handles) is next, as `swapd-hostile-1`.
- **No cap per program on sessions:** one program can open all 256, and every other heap then takes reserved memory. swapd cannot tell programs apart by a session.

## Tests

Boots by TheJat-WSL, 2026-12-22 (sp1: TheTaaJ 657ad5cbe, TheKernel 5f8ba58 - this branch before its rebase onto supply-limit-1's test fix):

- **heapswap64-test passed** (21:42-21:45): `heapswap: hostile: 251 more sessions then FULL, 64 swap memory objects then FULL; swapd answered every step and served the others` (it was 90 before the port). `heapswap: pressure: 160 MiB of heap: 40960 pages written and read back in 1128 ticks`.
- **swap64-test passed** (21:45), **boot64-test passed** (21:45-21:53), **aarch64-swap-test passed** (21:55-21:57).
- **aarch64-heapswap-test failed** on supply-limit-1's Bug 5 (heapswap limit's line after the prompt), fixed below this branch since. Its hostile line says 251 there too. The fixed checks, run on its log, pass up to the disk step.
- With the rebase: aarch64-heapswap-test passed (22:06-22:10) on swapd-hostile-1 (TheTaaJ ef1c0275f, TheKernel 2ff90f9), which carries this branch with the fix.
- Host, on 454ed8221 (2026-12-23): servicefile's `cargo test --release`, `make idl-check`, `make libc-test` and lanes-check passed; `cargo check --release` of user/ on x86-64 and AArch64, and of the kernel on x86-64, with no warning. The kernel for AArch64 was compiled with no warning in this branch's AArch64 boot (sh1, aarch64-heapswap, on the same TheKernel 2ff90f9); its `cargo check` on the host needs the AArch64 programs built first. journal-check and ready-check passed with this entry in the branch.

## Not done

- A session is still two handles. A port key per session and one pager channel for all would need the kernel to tell swapd whose a STORE is (the key does, but a program holds its session's sending end; 1136's "kernel-only pager channel").
- swapd still serves on one thread.

## The goals

- **Scalable:** no fixed table of 256 on swapd's path; every program can have a heap session.
- **Reliable:** a session cannot be ended by another's end, nor keep the others waiting.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswap hostile` | `heapswap: hostile: N more sessions then FULL, 64 swap memory objects then FULL; swapd answered every step and served the others`, N between 128 and 256 |
| `heapswap touch 32` | as before (1136): `[swapd] a heap's session opened (K208): 1 open` in the log |

Automated: `make heapswap64-test`, `make aarch64-heapswap-test`, `make swap64-test`, `make aarch64-swap-test` (all in `make test64`).
