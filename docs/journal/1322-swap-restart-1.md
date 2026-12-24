# swap-restart-1 (E5, K208): a program's swap memory goes with the program, not when swapd gets round to it

*Journal entry · MaK-WSL, 2026-12-24 (M5). On night-r5-1 (e9ec2422f; its kernel f050389). TheTaaJ: `user/src/bin/swapd.rs`, `user/src/bin/memd.rs`, `user/src/allocator.rs` (a comment). `documentation/04-memory.md` (reclaim's level). TheKernel `swap-restart-1` (7257023; the margin 859c8d0): `kernel64/src/memory/reclaim_level.rs` (new: the levels, with host tests), `kernel64/src/reclaim.rs`, `abi/src/lib.rs` (HANDLE_DUPLICATE's doc), `kernel64/src/cap.rs` (`duplicate_as`, a test), `kernel64/src/ipc.rs` (`Object::PagerMemory`, `held_as`, `pager_side`), `kernel64/scripts/swap-test.sh` (a failure message).*

## Why

`aarch64-swap-test` failed in round 3's full test and again in round 4's (r5-full-1), both times on a loaded host (load 13-16), with `swap memory was not read back as written across the file service's restart (swapd-keep-1)`. Rerun alone in round 3, it passed. The question was whether this is only slowness - a test whose memory assumes a fast host - or a bug.

It is a bug, set off by a race that a slow host makes more likely. The race is r2-test-1's hole B: memory ran out while the file service was restarting. The bug: when memd ended the program that held the memory, none of it came back. The memory was the program's swap object, and swapd's handle kept it alive. swapd was waiting on the file service, and the file service was waiting for that same memory. After 5 s the kernel ended the file service as well.

## Bugs

1. **A program's swap memory outlived the program for as long as swapd took to notice it had ended, so memd's choice freed nothing.**
   - Evidence: `r5-full-1/kept/swap.log` (round 4), the second `swapcheck 160 &`:
     - l. 674-692: seventeen `[init] looks N ticks late at its services` lines, N up to 196: the guest was starved of CPU.
     - l. 693: `[memory] memory short: 554 clean pages ..., 16493 sent to their pagers first`. This line is the test's cue to kill fs.
     - l. 699-703: fs killed and restarted. The new fs says `mounted in 463.638 ms` (177 ms at this boot's start; 142 ms in a passing swap64 run).
     - l. 707-709: `[process] 73 "swapcheck" killed: out of memory - the machine has none left, and it was chosen, with 142 MiB`, then `[memd] no memory left: 73 "swapcheck" ended, which had 142 MiB`, then `... ended by signal 0`.
     - l. 710-714: `[memd] no memory left, and no program to end for it`, five times. memd sleeps END_WAIT (100 ticks) after each and waits GRACE (5) before each, so memory was still short at least 4 s after a 142 MiB program had ended.
     - l. 715-717: `[process] user write at 0xb4f70d6398, for 0x19568d1d0000`, then `[process] 75 "fs" killed: out of memory - the machine has none left`. This is aarch64's data abort line (`arch/aarch64/vectors.rs`): the program counter of a user-mode write, then the address it touched. `fault_in` found no frame for it, waited WAIT_TICKS (500, 5 s) for memd to make room, and then `out_of_memory` ended fs. Five memd rounds of about 105 ticks each come to that one 500-tick wait.
     - l. 720: the third fs says `the last one died serving a request (a8c4a06c50e7a036)`.
     - l. 724: `[swapd] 54 pages not written: the file service stopped before answering`. swapd had been waiting on the second fs for its write. It learned of the failure only when that fs died.
     - l. 728: `[swapd] no pages wait to be written any more`. Only `drop_waiting` says this, and only `end_session` -> `forget` calls it. So swapd ended swapcheck's session, and closed its handle on swapcheck's memory, only after the second fs had died. That was more than 5 s after swapcheck ended.
   - Cause: a paged object's frames are freed only when the object is dropped (`impl Drop for MemoryObject`). A program registers each swap piece with swapd by sending it a copy of the handle (WRITE | TRANSFER, no READ). swapd answers FILLs through that copy (MEMORY_SUPPLY), and gives pages back through it (K288). The copy was a strong `Object::Memory`, so the object lived until swapd closed it. swapd closes it only in `end_session`, after it reads that the session's channel has closed. swapd runs on one thread, and `write_pending`'s file write blocks until the file service answers. Here that service was the restarted fs, which was waiting for a frame. So when memd ended swapcheck, its 142 MiB stayed allocated: no mapping or program handle held them any more, only swapd's copy. `MEMORY_HOLDERS` still counted swapcheck, because "a process that has ended is there until its pages are back". memd found no other program to end. The fs's wait ran out, and the kernel ended the service that swapd was waiting on.
     - It is not KVM's or TCG's doing, and it is not a test assumption. A machine with swap, a file service that needs memory to come back, and memd ending a program can all meet it. A slow host only makes the window wider.
   - Fix: a copy of a swap object's handle without READ is its pager's handle, and it holds the object weakly (`Object::PagerMemory(Weak<MemoryObject>)`).
     - `HANDLE_DUPLICATE` makes this kind of copy through `held_as`, using `CapTable::duplicate_as`, which has duplicate's own checks.
     - The pager's calls still work while the object lives: `pager_side` serves MEMORY_SUPPLY, a loss and a give-back, and `memory_size`. After the object has gone, they return PeerClosed.
     - With no READ, the copy can never show the pages: it cannot be mapped (that needs READ), and rights never widen. So the pages matter only to the program's own handle and its mappings, and they now go when those go. That happens at the program's end, whatever swapd is doing.
     - Only swap objects are affected. A buffer handed on write-only for someone else to fill may be read by the kernel or a device, so that case is left as it was.
     - swapd: when MEMORY_SUPPLY or a loss returns PeerClosed, it says nothing (no program waits for that page). When a give-back returns PeerClosed, swapd answers Kept, the same as for an object it cannot find: the page is dropped when the session ends. It does not answer Unsupported, which would stop every other program's give-back. The `end_session` comment says what changed. The allocator's "(and swapd its copy)" comment is corrected.
     - HANDLE_DUPLICATE's doc in `abi` describes the change.
   - Proof:
     - Host: `cap::tests::a_copy_without_read_can_hold_its_object_weakly`. A table holding `Arc`s, copied with `duplicate_as` and `held_as` as `ipc.rs` writes it. It checks that a copy without READ is weak and a copy with READ is strong, and that duplicate's checks hold (no widening, DUPLICATE needed). It then checks that the object stays while a handle with READ is left, goes with the last one even though the pager's handle is still in the table, and that the pager's handle then upgrades to nothing. Two hand mutations each fail it:
       - `duplicate_as` cloning the object and ignoring `held_as` (panics at the "weak" assert);
       - `duplicate_as` without the DUPLICATE check (panics at the AccessDenied assert).
       Restored, it passes.
     - The boot is the proof for the system: the Testing note below. **Not booted:** a full test was running on this machine.

2. **memd's lines did not say whom it ended a program for.** Round 4's log cannot show who waited first: the restarted fs, or swapcheck itself. memd now names one waiting process:
   - `[memd] no memory left: 73 "swapcheck" ended, which had 142 MiB, for 75 "fs" waiting`
   - `[memd] no memory left, and no program to end for it (75 "fs" waits)`
   The holders are read again with the same buffer, so memd still takes no new memory. `memory-manager-test.sh`'s pattern is not anchored at the end, so it still matches.

3. **swap-test.sh said "not read back as written" when the second swapcheck had in fact been ended for want of memory.** If a swapcheck is `killed: out of memory`, the test now says so, with memd's first `no memory left` line. That line now names the waiter (Bug 2). A run like round 4's would now fail with: `a swapcheck was ended for want of memory, across the file service's restart (swapd-keep-1): [memd] no memory left: 73 "swapcheck" ended, which had 142 MiB` (checked on host against the kept log, below).

## Hole B (r2-test-1), why memory ran out at the restart: closed by the user's choice, a wider margin

Bug 1 made memd's answer useless, and that is what turned a short shortage into a 5 s stall, a second fs death and failed writes. But memd's answer was still to end swapcheck, and the test needs swapcheck to live. That first step is **r2-test-1's hole B**, which was already known and was left open in 1255-r2-test-1's "Not done".

- A program swapping left a restarted fs only the frames between reclaim's aim and the kernel's reserve: about 1660 on 192 MiB.
- The dying fs's frames are taken by swapcheck within two ticks, because memory is not short at that moment.
- The new fs needed about that much to start: it was traced from 507 to 1574 frames in 5 ticks.
- When fs reaches the reserve it waits. swapd's writes wait on fs, and memd ends swapcheck.

fs-mount-mem-1 (TheJat-WSL, in night-r5-1 and so in round 4) narrowed hole B: fs's cache now stops growing at the pressure level. Round 4 shows that was not enough on a starved guest. Its new fs mounted in 463 ms rather than 140-180 ms, and swapcheck ended at 142 MiB, which on this machine is where frames reach the reserve. The log cannot show who waited first: it has no times and no counts per process. Bug 2's line will show that next time.

**The user's choice (2026-12-24): a wider free margin**, r2-test-1's option 1. The other options were a smaller fs start, or memd not ending a program for the service swap waits on.

- **Where:** the levels' arithmetic moved into the kernel's library, `kernel64/src/memory/reclaim_level.rs`, so it can be tested on the host. `reclaim.rs`'s `wanted` calls it.
- **Before:** reclaim ran, and a swap page's first touch waited, only under the pressure level, 2 x reserve. Reclaim aimed for 2 x reserve + 256.
- **Now:** both happen under the **swap level, 3 x reserve**, and the aim is **3 x reserve + 256**. A program swapping now waits with 2 x reserve + 256 frames still above the reserve: **3064 frames (12 MiB) on 192 MiB, where it was 1660**. That room is for the file service and swapd, which do not wait at the swap level.
- **The cost:** about 5.5 MiB of the 192 MiB machine that programs can use before they swap.
- **Unchanged:**
  - The pressure signal stays at 2 x reserve, so caches (fs's, imaged's) give back only there. fs's cache may grow in the new margin, which is the room meant for it.
  - The kernel's reserve, memd, and the per-CPU pools' levels are not changed.
- **How it scales:** the margin above the pressure level is the reserve again, a 32nd of the memory free at boot, from 1 MiB to 64 MiB. A bigger machine runs a bigger file service (more files, a bigger cache) and has more pages waiting, so its margin grows with it at the same 1/32.
  - On small machines the margin has a floor, `RESTART_FLOOR`, 4 MiB. Below about 128 MiB free, a 32nd is less than a restarted fs needs without its cache, which fs-mount-mem-1 stops at the pressure level. What remains is fs's image (about 360 frames), its heap, and a write's whole-file block lists (about 240 at the peak), rounded up to 4 MiB.
  - At 192 MiB, where the user chose the numbers, the floor does not apply: exactly 3 x reserve + 256.
- **Proof:** `memory::reclaim_level`'s four host tests:
  - the user's numbers on 192 MiB, both CPUs' reserves (1404, 1424): level 3 x reserve, aim 3 x reserve + 256, room 3064;
  - the levels in order at every size, without overflow;
  - the floor on a small machine, and the reserve on the biggest;
  - reclaim wants nothing at or above the level, and up to the aim below it, including between the pressure level and the swap level.

  Four hand mutations were each caught:
  - no floor: 2 tests failed;
  - the old level (2 x reserve): 4 failed;
  - `<=` at the level: 1 failed;
  - the aim without its 256: 3 failed.

  Restored, all four pass. The boot is the system's proof (Testing note). **Not booted.**
- **The tests' expectations:** no script prints or checks a free-frame count or the level where reclaim starts.
  - swap-test.sh, heapswap-test.sh and pagecheck want `[memory] memory short: ...` lines and pages given back. Those now come sooner (at 3 x reserve), not later.
  - bigmem, imaged-restart and pagecheck wait on the pressure signal, which has not moved.
  - So no expectation changed. `documentation/04-memory.md`'s reclaim paragraph says where reclaim starts now, and why.

What Bug 1's fix changes if a hole-B run still happens (a margin can be outrun): swapcheck is ended, its memory is back at once, and the file service goes on. fs is not killed a second time, swapd's writes do not fail, and no "no program to end" stall follows. The test then fails with Bug 3's message, which names the waiter.

## Tests

Every command capped (`systemd-run --user --scope -q -p CPUQuota=100% -p IOWeight=10 -p MemoryMax=3G nice -n 19`), `-j 1` for cargo: a full test was running on this machine.

- `cd kernel/kernel64 && cargo test -j 1 --lib --target x86_64-unknown-linux-gnu cap::`: 15 passed, the new test among them. The two mutants above each failed it (1 failed); restored, it passed.
- `cd kernel/kernel64 && cargo test -j 1 --lib --target x86_64-unknown-linux-gnu -- --test-threads=1`: **763 passed**, 0 failed, 3 ignored.
- `cd kernel/kernel64 && cargo check -j 1 --release` (x86-64): no warning, no error (after a touch of `ipc.rs`).
- The same for `aarch64-unknown-none-softfloat`: only `include_bytes` errors for user programs not built for AArch64 in this tree, and no other error or warning.
- `cd user && cargo check -j 1 --release --bin swapd --bin heapswap --bin swapcheck --bin memd`, x86-64 and `--target aarch64-unknown-none`: no warning. A deliberate type error added to memd.rs was reported, so the check really compiled it; it was then removed.
- swap-test.sh: `sh -n` passes. Its new check, run on host against round 4's kept log, prints the message above; against the passing swap64 log (`TheTaaJ-wt-img/build/swap64.log.text`) it finds no `killed: out of memory`.
- `memory::reclaim_level` (the margin, above): `cargo test -j 1 --lib --target x86_64-unknown-linux-gnu reclaim_level`: 4 passed; the four mutants failed 2, 4, 1 and 3 of them; restored, 4 passed. The whole library again with it: **767 passed**, 0 failed, 3 ignored. `cargo check -j 1 --release` of the kernel, x86-64 and AArch64: as above, no warning.
- Not booted.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | No right is widened. A pager's handle can do less than before: it cannot keep a program's memory alive after the program has gone |
| Fast | Memory comes back when its program ends, not when swapd is next free. Swapping starts about 5.5 MiB sooner on 192 MiB (1/32 of memory in general): the price of the margin, chosen by the user |
| Reliable | memd's choice frees what it says. A file service restart under memory pressure no longer ends that service for want of memory that a dead program still held, and it has nearly twice the room to restart in (hole B) |
| Small kernel | One handle kind and two small functions; the rule follows from rights the kernel already checks |

## Testing note

**Not booted.** For the full test, ideally on a loaded host as in rounds 3 and 4:

1. `make swap64-test` and `make aarch64-swap-test`: pass. Both swapchecks say `every page as written`, and fs is restarted during the second. With the wider margin (hole B), this should hold on a loaded host too. Run each several times under load if there is time: rounds 3 and 4 failed about one run in a few there.
2. If either fails with `a swapcheck was ended for want of memory`, the line it quotes now says whom it was ended for (`for N "fs" waiting`, or another). With this branch, no `no program to end for it` lines should follow it, and fs should not be `killed: out of memory`. If they do appear, this fix did not do what it says.
3. `make heapswap64-test`, `make aarch64-heapswap-test`, `make memmanager64-test` and `make aarch64-memmanager-test`: pass. They cover swapd's sessions (hostile included), give-back and memd's lines, which this branch touches.

Automated: `make swap64-test`, `make aarch64-swap-test`, `make heapswap64-test`, `make aarch64-heapswap-test`, `make memmanager64-test`, `make aarch64-memmanager-test`.
