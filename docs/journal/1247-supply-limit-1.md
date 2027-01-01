# supply-limit-1 (K208): a pager's answer refused at the maker's limit ends its toucher, not leaves it waiting

*Journal entry · TheJat-WSL, 2026-12-22. On k208-zero-1. TheKernel `supply-limit-1`: memory_object.rs, process.rs, heapswap-test.sh; TheTaaJ: heapswap. M5 item 5's first blocker (1136's Not done).*

## Why

A page of a swap object that was sent to swap comes back when touched: the kernel asks the pager (FILL), and the pager answers with MEMORY_SUPPLY. The kernel charges the page to the object's maker, which for a heap piece is the program itself.

If the program is at its memory limit, the supply fails (OutOfMemory). swapd tries again for 50 ticks, then gives up. The page stays Asked, and **the toucher waits for ever** (killable). 1136 found this and left it: "a refused supply should end the toucher". It must be closed before every program's heap is made of swap (K208's default), or any program at its limit would hang instead of being ended.

A first touch of reserved memory, or of a ZERO page since k208-zero-1, ends the program "out of memory - N MiB used, its limit is M MiB". A page coming back from swap should do the same.

## What changed

- **TheKernel memory_object.rs:**
  - a page state `Refused`: the pager answered, but the page would have taken the maker past its limit;
  - `supply`: when the charge fails and the page is Asked, it becomes Refused and its waiters are woken. With no frame, it becomes Missing again and its waiters are woken (Bug 2). The pager is told OutOfMemory either way;
  - `supply` fills a Refused page too, if a later answer is within the limit;
  - `take_refusal(n)`: the toucher's half. A Refused page becomes Missing again (asked for at its next touch), and true says the toucher is to be ended. Only one toucher takes a refusal; another waiting for the same page asks again;
  - `begin_discard`: a Refused page becomes Fresh, as a Missing one does.
- **TheKernel process.rs, the fault:** before asking the pager, `take_refusal`; if it was refused, `Fault::OverLimit`, which ends the process as for reserved memory.
- **TheTaaJ heapswap: `heapswap limit`**, heapswap as its own pager:
  - a swap object (not ZERO) of 256 pages, mapped;
  - the program's limit lowered to its use plus 16 pages;
  - every page read. The pager thread answers each FILL; past 16 pages the supply is refused;
  - it must be ended "out of memory". The line after the loop says WRONG and is never meant to be printed.
- **TheKernel heapswap-test.sh:** runs `heapswap limit &` (in the background, so that a kernel that hangs it fails only this check), waits for the kill, and checks for `"heapswap" killed: out of memory - N MiB used, its limit is M MiB`.

## Bugs

1. **1136's hang.**
   - Evidence: 1136's Not done; the code (supply refused, the page left Asked, the fault waiting while Asked).
   - Cause: nothing told the toucher.
   - Fix: Refused, above.
   - Proof: Tests.

**Found by an independent review of the first commit, fixed:**

2. **The same hang with no frame instead of no room under the limit.**
   - Cause: a supply that found no frame left the page Asked. swapd gave up after 50 tries, and the toucher waited for ever.
   - Fix: the page is Missing again and its waiters woken. The toucher asks again. While memory is short, a toucher that has already asked in the same fault waits a tick and reclaim's turn first, so that it and the pager do not trade FILLs and refusals as fast as they can. A first ask never waits: every swap-in is one.
3. **swapd tried a refused supply 50 times, a tick apart.**
   - Effect: every other program's swap waited meanwhile. A program could send FILLs on its session's pager channel for its own pieces, at its own limit, and make swapd do so 64 times a turn.
   - Fix: swapd supplies once. The kernel tells the toucher (Bugs 1 and 2).
4. **A refusal outlived its reason.** If the toucher waiting for a Refused page left (a signal), the next toucher was ended though the account might have room again. `take_refusal` ends the toucher only while the account is at its limit; otherwise the page is asked for again.

**Found by my own boot:**

5. **The test missed `heapswap limit`'s line on AArch64.**
   - Evidence: sl1's aarch64-heapswap-test, "heapswap limit did not start". The log has `taaj:/> heapswap: limit: 96 KiB, 32 KiB used; touching 256 pages of a swap object` and then `"heapswap" killed: out of memory - 0 MiB used, its limit is 0 MiB`. The kernel did its part.
   - Cause: `heapswap limit &` runs in the background, so its first line can come right after the shell's prompt. The check was anchored at the line's start. `survive &`'s check had the same anchor and was lucky.
   - Fix: both are found at the line's start or after `> ` (TheKernel 2ff90f9).
   - Proof: the script's checks, run on that log without a boot, all pass up to the disk step (which needs the boot's disk); before, the same log failed there.

## Tests

Boots by TheJat-WSL, 2026-12-22, one at a time:

- **Before the fix** (slb: TheTaaJ 0725dddc4, the test's step on k208-zero-1's kernel; TheKernel 904b221): heapswap64-test FAILED, as it had to: "a swap object's page touched past the limit did not end its toucher (supply-limit-1; 1136's hang)".
- **With it** (sl1: TheTaaJ 188319885, TheKernel 5f8ba58):
  - heapswap64-test passed (21:36-21:38);
  - swap64-test passed (21:42): `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in 1551 ticks; every page as written`;
  - aarch64-heapswap-test failed on the check's anchor (Bug 5); the kernel ended heapswap as it should.
- **With Bug 5 fixed** (TheKernel 2ff90f9): aarch64-heapswap-test passed (22:06-22:10) on swapd-hostile-1 (TheTaaJ ef1c0275f, TheKernel 2ff90f9), which carries this branch with the fix.
- Host, on bee208d8f (2026-12-23): servicefile's `cargo test --release`, `make idl-check`, `make libc-test` and lanes-check passed; `cargo check --release` of user/ on x86-64 and AArch64, and of the kernel on x86-64, with no warning. The kernel for AArch64 was compiled with no warning in this branch's AArch64 boot (sh1, aarch64-heapswap, on the same TheKernel 2ff90f9); its `cargo check` on the host needs the AArch64 programs built first. journal-check and ready-check passed with this entry in the branch.

## Not done

- The kill message gives whole MiB: a small limit says `0 MiB used, its limit is 0 MiB` (heapswap limit's 96 KiB). It was so for reserved memory too.

- **`Memory` objects (E5) are swapd's**, so their pages are charged to swapd. If swapd ever had a limit and reached it, a program touching such a page would be ended for swapd's limit, and the message would give swapd's numbers. No service file gives swapd a limit today.
- A toucher in another process than the maker is ended for the maker's limit. For a heap piece they are the same; for an object shared between programs, the maker's limit is the page's.

## The goals

- **Reliable:** a program over its limit is ended, and says why; nothing waits for an answer that will not come.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `heapswap limit` | `heapswap: limit: N KiB, M KiB used; touching 256 pages of a swap object`, then `"heapswap" killed: out of memory - ... its limit is ...`, and the shell's prompt again |

Automated: `make heapswap64-test`, `make aarch64-heapswap-test` (both in `make test64`).
