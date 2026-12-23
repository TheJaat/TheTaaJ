# swapd-safe-1 (K208): a full volume or an unreadable page stops nobody but the program it is lost to; a first touch waits only while reclaim gets somewhere

*Journal entry · MaK-WSL, 2026-12-23. On swap-default-1 (TheJat-WSL's M5 stack, handed over in mail 395). TheTaaJ: swapd, init; TheKernel `swapd-safe-1`: reclaim, process.*

## Why

A review of the M5 stack (seven branches, read before merging them) found that swapd-keep-1's never-give-up loops turned a lost page into a stopped system:

- **A write the file service refused was tried again each tick, and swapd read no channel meanwhile.** Every FILL wrote what was pending first. So on a full volume (swapd's limit is the volume's *size*, not its free room, and the homes share it) or a disk error, every swapped program's next page-in waited for ever - the shell's too, so nobody could delete a file to make room. Before swapd-keep-1 the same pages were lost without a word; after it the machine stood still.
- **A read that failed was tried again each tick for ever,** inside the single-threaded swapd: one unreadable block, or `/var/swap` gone, and no program got a page again.
- **A first touch of a heap page waited up to 2 s while memory was short,** even when reclaim could take nothing more (every swap page already out, or the shortage made by reserved memory or the kernel): with every service's heap swapped since swap-default-1, a program touching 1 MiB would have waited about eight minutes.
- **swapd and fs were not ordered at shutdown:** swapd reaches the file service by `grant files.out`, not `uses files`, so only "the last started stops first" kept fs alive while swapd saved.

## Design

- **The pages swapd keeps cost nothing more while they wait.** The kernel frees a page's frame as it sends the STORE, so the bytes in swapd's memory are the page's memory, moved. Keeping them there while the file service refuses is not a leak; it is what the page cost before.
- **So a write is tried once, never waited on.** What is refused stays waiting (its bytes the only copy, as swapd-keep-1 made sure), and `main` tries again each second (`RETRY_TICKS`), woken by its port wait's deadline only while something waits. While writes fail, a full batch does not ask again: only the timer does, so a full volume is not asked a hundred times a second. `write_pending` stops at the first refused run and keeps the rest without asking.
- **A FILL for a page still waiting is answered from memory,** the latest copy (a page kept twice waits twice; the later one is the one written last), opened with its seal as a read page is. FILLs no longer write first.
- **Reads: patience for what may pass, none for what will not.** A read the file service may yet answer (unreachable - restarting - or `Busy`) is tried again for up to 30 s (`READ_PATIENCE_TICKS`), as long as init takes to start a file service again. Then, or at once for a lasting error (a disk error, the file gone, read-only), the page is **not given**: the one program that touches it waits, and can be ended, and swapd goes on serving every other. Zeros would have been that program's memory changed without a word. (The kernel has no "this page is lost" answer for MEMORY_SUPPLY; ending the toucher at once would need one - K288's neighbour.)
- **An object or a session that ends drops its waiting pages before its stretch is given back** (`Keeper::drop_waiting`): nobody can read them, and written later they would land under the next object's pages. Before, a write that waited until done made sure of that. `forget_unstored` is the old `forget`, for an object given back as it was made.
- **The kernel waits for reclaim only while it gets somewhere.** `reclaim::given()` is the pages given back so far (dropped + stored). A first touch of a Fresh page waits while that moves, gives up after 10 ticks with none (`IDLE_TICKS`), and notes the count (`note_stalled`): later first touches do not wait at all until reclaim gives some back. Still at most 200 ticks, as before.
- **Shutdown order** (`init::uses_names_of`): a service is stopped before the one serving a handle it is *granted* (swapd, keyd, logd, mnt, settingsd, chooser, auditd, packages and term before fs), and the swap edge counts only services actually given "swap" (a namespace, no `swap no`), not the 28 without one. Every new edge ends at fs, which uses only `disk` and `power.watch`: no cycle (and `stop_order` breaks any).

## What changed

- `user/src/bin/swapd.rs`: `RETRY_TICKS`, `READ_PATIENCE_TICKS`, `may_pass`; `fill(..., waiting)`; `Keeper::failing`, `Keeper::write` (once), `Keeper::drop_waiting`; `forget` / `forget_unstored`; `main`'s port wait has a deadline while pages wait; `write_pending` stops at the first refusal.
- `user/src/bin/init.rs`: `uses_names_of` - granted handles, and "given swap".
- TheKernel `kernel64/src/reclaim.rs`: `given`, `stalled`, `note_stalled`; `kernel64/src/process.rs`: the first touch's wait.

## Bugs

The four above are the bugs; each was found by reading (a review of the M5 stack, 2026-12-23), confirmed in the code before changing it.

## Tests

- Host: `cargo check --release` of swapd and init, and the kernel (x86-64, with the programs it embeds stood in for), with no warnings.
- **To run (the machine was under M4's night test while this was written):** heapswap64, swap64, aarch64-heapswap, aarch64-swap, boot64; and a proof by injection, never pushed: swapd built to have its writes refused as `Full` after N pages, and its reads fail - the old swapd (swapd-keep-1) must stop every swapped program, this one must go on serving, answer FILLs of waiting pages from memory, and say `kept in swapd's memory`.

## Not done

- **A swap that refuses pages it cannot keep** (K288): the kernel keeps the page if swapd says no. Until then a full volume moves pages from programs into swapd, at no cost but no gain.
- **A "this page is lost" answer to MEMORY_SUPPLY,** to end the toucher at once instead of leaving it waiting.
- The rest of the review (rows): LiveMemory charged to swapd, a per-program cap on sessions, MEMORY_DISCARD missing Asked/Evicting pages, the `swap no` list for K286, a program that cannot reach swapd turning swap off for good, a failed `watch` after `serve` ignored.

## The goals

Reliability first: a full disk or a bad block must never stop the machine, and a program's memory is never silently changed - a page that cannot be had is said, and costs only the program it belongs to.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswapc 32` | `heapswapc: 32 MiB of heap from malloc: every page as written` |
| the boot log, after a shutdown | `[init] stopped swapd` before `[init] stopped fs` |

Automated: `make heapswap64-test`, `make aarch64-heapswap-test`, `make swap64-test`, `make aarch64-swap-test`, `make boot64-test`.
