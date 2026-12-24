# m5-review-2: an independent review of k293-1, k291-1, k294-1, k289-1, k286-1 and k292-1, and its fixes

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheKernel: `kernel64/src/memory_object.rs` (`begin_discard`, `supply`, `Page::Lost`'s doc), `kernel64/src/process.rs` (`discard_paged`, `user_pages`). TheTaaJ: `user/src/allocator.rs` (`Late`, `late_piece`, `answer_within`), `user/src/bin/swapd.rs` (`fill`).*

## Why

The six M5 commits of the morning were read by a reviewer who had not written them. It read the code only, ran `servicefile`'s tests, and booted nothing. Each finding below was checked against the code before it was fixed.

## Bugs

1. **k291-1: MEMORY_DISCARD could wait for ever, holding the heap's lock.**
   - Evidence, by reading: `discard_paged` waited while a page was Asked. Only the pager's answer (`supply`, or `lose`) ends Asked; nothing clears it when the pager's channel closes. The way there:
     - a toucher of a swapped heap page is interrupted by a signal, and the page stays Asked;
     - swapd ends (restarted, or the session ended) with that FILL unread;
     - the program frees a block of 64 KiB or more over the page.
     The discard then waits with no limit, under the heap's lock (`allocator.rs` `to_list`), and every allocating thread waits behind it.
   - Fix: an Asked page is not waited for. `begin_discard` makes it Fresh and wakes its toucher, who zero-fills it. `supply` passes over a page of a ZERO object that is Fresh (it was never asked for, so an answer to it is stale), so the old bytes can't come back after the discard. Evicting is still waited out: the kernel always ends an eviction.
   - Proof: by reading, and the kernel's `cargo check`. **To run:** `make heapswap64-test` (its discard checks) and `make swap64-test`.
2. **k293-1: a timed-out piece leaked at swapd, once per slow time.**
   - Evidence, by reading: on TimedOut, `add_piece` unmapped the piece and closed its answer channel. swapd reads the Piece later all the same and keeps it, along with its file stretch, `session.bytes`, one of 64 per session and one of 256 for the whole machine. Since K293 a program asks again after 10 s (doubling up to 600 s), so each slow time leaked another piece. Many programs time out together exactly while swapd is slow, so about 256 dead pieces could make swapd answer FULL to every heap.
   - Fix: a piece without an answer in time is kept as `late`: still mapped, its answer channel open. At the heap's next growth `late_piece` polls the channel:
     - swapd took it: the piece becomes the heap's;
     - swapd refused it or is gone: it is unmapped;
     - still no answer: it waits.
     No other piece is asked for while one is late, so at most one per program is in the air. The session is never closed for it: that would drop the pieces it already serves.
   - Also: `again_wait` is back to its first 10 s when a piece is given, as its comment said, not only when a new session opens.
   - Proof: `cargo check` of the user programs for x86-64 and AArch64. **To run:** `make heapswap64-test`, `make aarch64-heapswap-test`.
3. **k294-1: the remaining zeros path in swapd.** `fill` still gave zeros, with a line, for a page whose bytes were waiting to be written when their seal check failed. Now that page is `lose`, as one read back from the file is.
4. **k294-1: a lost page in a system call was failed by accident.** `user_pages`' pre-fault loop looked only for NoMemory. Lost (already turned back to Missing by `take_loss`) fell through to NotOurs and then to BadAddress: right, but by the long way round. It is now failed there, explicitly, with BadAddress. The Lost arm in `user_page` is never reached (`fill` gives no Lost), and its comment now says so.
5. **k294-1: `Page::Lost`'s doc was wrong.** It said the page is asked for again at the next touch. That happens only when its toucher took the loss; a Lost page whose toucher was ended first ends the next toucher unasked. The doc now says this.

Found sound by the review:
- k289-1: no leftovers; `Swap` cleans up on every error path; its pages now count against the asker's limit, which `swap-test`'s `swapcheck 160` will show at its boot.
- k286-1: a reused handle slot gets a new generation, so a stale binding never names a new namespace; 256 namespaces fit `BINDINGS_MAX`.
- k292-1: the new lines parse, and its test passes.

## Tests

- Host: the kernel's `cargo check --release` (its embedded programs stood in by empty files), and swapd and heapswap for x86-64 and AArch64, no warnings.
- **To run** (in m5-all-1's test): `make heapswap64-test`, `make swap64-test`, `make aarch64-heapswap-test`, `make aarch64-swap-test`.

## The goals

Reliability: a pager that dies can't freeze a program's heap, and a slow swapd can't be filled up with pieces nobody uses.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswap` | its summary line, every check passed |

Automated: `make heapswap64-test`.
