# k92-discard-1 (K92): heapswap zero's "129 of 128 discarded given back" - the reader's stack, not the discard

*Journal entry · MaK-WSL, 2026-12-24 (M6). On night-r5-1 (round 4's full test, which holds k92-objects-1). TheTaaJ: `user/src/bin/heapswap.rs` (`zero`). TheKernel: unchanged (its branch k92-discard-1 is night-r5-1's kernel).*

## Why

Round 4's full test failed `heapswap64-test` on one line. Every other clause of `heapswap zero` passed; the count of pages a discard gave back was one too many. Before merging K92 that line has to pass, and it has to be known whether the kernel gave back a page it should not have (a frame freed twice, or one uncharged that was never charged) or the program counted wrong.

## Bugs

1. **heapswap zero counted the reader thread's stack as discarded.**
   - Evidence: `build/heapswap64.log` (round 4, night-r5-1), line 523:
     `heapswap: zero: 256 pages touched, 0 asked of the pager, 4 counted when read first, 260 once written; 129 of 128 discarded given back; ...; a second mapping read first saw every write`, then `[process] 93 "heapswap" exited with code 1`. `heapswap-test.sh` wants `128 of 128`. All the other terms of `right` held (pager 0, 4 <= 8, 260 in 256..=264, no wrong words), so `dropped == half` alone failed.
   - Cause: k92-objects-1 added a reader thread on a second mapping, and joined it between `written` (the `memory_used` after the writes) and the discard. `dropped` was `written - memory_used()` after the discard, so it took in everything given back in between. `JoinHandle::join` (`user/src/thread.rs`) unmaps the thread's stack, reserved memory, and `process::unmap_memory` uncharges every page of it that was touched (`uncharge_own(taken.len())`). The reader touched one page of its stack, before it said step 1, so before `written`: 128 + 1 = 129. Before k92-objects-1 the zero step had no reader and `written` was taken just before the discard: the code was right then, and was made wrong by the reader's join landing in the window. It was never booted on k92-objects-1 (its journal: "Not booted"), so the merge with the other branches is not the cause.
   - The kernel's count was checked by reading and is exact:
     - `process::discard_paged` frees and uncharges only the frames `begin_discard` returns, one per Present page; the 128 written pages are each Present once, and a Fresh page (shown the zero page or not) returns none.
     - No page table is freed by a discard or an unmap (`PageTables::unmap` keeps them; the comment above `Forget`).
     - A thread's kernel stack is not charged to the process.
     - The merge of `memory_object.rs` in night-r5-1 is right: K288's `stores` (the vector, its fill in `paged`, its count in `end_eviction`, `give_back`) and K92's `Pages::new(pages, zero)?` are both there, and neither touches the discard path. `give_back` takes only a missing page, never a Filling or Fresh-of-ZERO one.
   - Fix: `zero()` takes `memory_used()` again just before `memory_discard` (`kept`), and counts `dropped` from that. A comment there says why. `touched` still counts from `written`, which is taken before the join.
   - Proof: by reading, as above - the only thing given back in the window apart from the discard is the reader's stack, and it is one page, which is the one page over. No host test can show it: the cause is in the user program's arithmetic, not in the kernel's library, and the kernel's discard accounting is already checked after every step by `memory::paged`'s model. The boot is the proof (Testing note). Not booted here: a full test was running on this machine.

## Tests

Every command capped (`systemd-run --user --scope -q -p CPUQuota=100% -p IOWeight=10 -p MemoryMax=3G nice -n 19`), `-j 1` for cargo: a full test was running.

- `make user64`: built, exit 0. `cargo build -j 1 --release --bin heapswap` after a touch of the file: no warnings.
- `cd kernel/kernel64 && cargo test -j 1 --lib --target x86_64-unknown-linux-gnu memory`: **53 passed**, 0 failed (the kernel is unchanged; run to show night-r5-1's merged memory code passes its host tests).
- `cd kernel/kernel64 && cargo test -j 1 --lib --target x86_64-unknown-linux-gnu`: **762 passed**, 0 failed, 3 ignored.
- No hand mutation: the one that matters, `dropped` counted from `written` again, is the code that failed in round 4; only a boot shows it.
- Not booted.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Unchanged: the kernel is not touched |
| Fast | Unchanged |
| Reliable | The test measures what it says: pages a discard gave back, not a thread's stack as well |
| Small kernel | Unchanged |

## Testing note

**Not booted.** For the full test:

1. `make heapswap64-test` and `make aarch64-heapswap-test`: pass, with `heapswap: zero: 256 pages touched, 0 asked of the pager, N counted when read first, M once written; 128 of 128 discarded given back; ZERO alone refused; every page zeros at its first touch, as written, and zeros again once discarded; a second mapping read first saw every write`, N 0-8, M 256-264 (as in k92-objects-1's note).

Automated: `make heapswap64-test`; `make aarch64-heapswap-test`.
