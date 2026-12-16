# What the full test of the night stack found (full-test-fixes-1)

*Journal entry #NNN · MaK-WSL, 2026-12-16. On `settings-kept-1`, with `imaged-fix-1` merged in. Milestones 2 and 3.*

## Why

The user said yes to a full test64 of `settings-kept-1`, then to merging it if it passed. The stack holds the night's 14 branches and, below them, all of `combined-m2-1` and `combined-m3-1`. This was the first full test of any of it. It failed 13 parts in 210 minutes (KVM, MaK-WSL); none of them were in TheJat-WSL's branches. Every cause is written up below, with its proof.

## Bugs

1. **A disk driver killed mid-write made the file service refuse writes for longer and longer** (kill64-test, `blk: set b: the files read back are not all as written`).
   - Evidence: `[fs] the disk refused a write: files are only read for 40 s`, and `killcheck: b5: ... given up after 20 tries`. The rests went 10, 20 and 40 s over sets a, b and c. Every acked file was on the disk; no data was lost.
   - Cause: disk-gone-1's rest after a refused write (K215) also ran when the write failed because the driver died. A driver that stopped is not a disk that refuses writes: init starts another one at once.
   - Fix: `taaj::disk` notes when a request found the driver's channel closed (`driver_stopped`). Then fs keeps no rest for the next service: `[fs] the disk's driver stopped: the next one is not left to rest`.
   - Proof: kill64-test passed with the failing seed (`KILL_SEED=26611`). It needed 4 retries per driver, against 10-20 and a give-up before.

2. **`imaged-fix-1` was never put into the stack** (imaged64-test, aarch64-imaged-test: `chello's headers could not be changed`).
   - Cause: it was branched off `combined-m3-1` on 2026-12-15, beside the stack, and never merged into it.
   - Fix: merged (TheTaaJ f640565b0, kernel 35d2b8b).
   - Proof: both parts passed.

3. **The profiler's kernel samples gave away KASLR's move** (profile64-test, `the kernel's idle loop was not named by its symbols`; 51.9% of the time was in `kernel (past the code)`).
   - Cause: since k135-bios-1 both loaders move the kernel. The timer's sample recorded the address as it runs, while `profile`'s symbols are the linked ones. Worse, any program holding `trace` could read the slide from it.
   - Fix: the x86 timer sample subtracts `image_slide()` from kernel-mode addresses (`idt.rs`). User addresses are unchanged. The other architectures don't move their kernel (`image_slide` is 0 there).
   - Proof: profile64-test passed.

4. **`kernels try` needed room for three kernels** (ab64-test, `kernels: copying boot/kernel.elf to the EFI system partition: no room left`).
   - Cause: the new kernel was written beside both old ones, then renamed over the slot being replaced. At 10.7 MiB a kernel, three no longer fit in the 32 MiB partition. `install`'s partition is the same size, so an installed machine would have failed the same way.
   - Fix: the slot being replaced (never the good one) is deleted first, and the state stops trying it, so two kernels are enough.
   - Proof: ab64-test passed.

5. **clang-test.sh still built C the old way** (clang64-test, `bin/chello2 ... is not the build's chello`).
   - Cause: aslr-c-1 made the build's C programs static-PIE (`-fPIE`, `-pie --no-dynamic-linker -z text`). The test's copy of the flags still said `-fno-pic` and a fixed address.
   - Fix: the test's flags follow the build's again.
   - Proof: clang64-test passed.

6. **Touching 64 MiB of a reservation took 66 MiB** (bigmem64-test, `touching 64 MiB took 67588 KiB`).
   - Cause: a fault fills a whole 2 MiB window with a big page when the window is wholly in the reservation. Reservations were only page-aligned. After aslr-c-1 put C programs at random pages, a reservation rarely started on a 2 MiB boundary. The window holding the touch's end was then filled whole: 2 MiB more than touched.
   - Fix: reservations of 64 MiB or more go on a 2 MiB boundary, as `map_memory`'s objects do (K93).
   - **A first fix was wrong.** Aligning every reservation of 2 MiB or more also aligned threads' 8 MiB stacks. Their top window then lay wholly inside, and the first push took a whole big page: bigmem's `60 threads' stacks took under 8 MiB` failed on both architectures. The threshold is now 64 MiB, above any stack.
   - Proof: see the results below.

7. **memd ended the wrong program** (aarch64-bigmem-test, `the machine never ran out of memory`).
   - Evidence: `[memd] no memory left: 76 "bigmem" ended, which had 2048 MiB`. That was the quiet hold. exhaust, with 1869 MiB, was asking for memory, and should have gone first by memd's own rule (the one asking goes first if it has at least half of the largest).
   - Cause: memd read who was waiting only after its 5-tick grace. A program touching memory as fast as it can waits, gets a page that came back, and waits again. Read between two waits, it does not count as asking.
   - Fix: memd also remembers who was waiting when the wait began, and counts them as asking after the grace.
   - Proof: see the results below.

8. **Two checks missed lines that landed after the shell's prompt** (aarch64-memmanager-test, `the holder did not take memory until it ran low`; fsbench64-test, `the steps did not all run`).
   - Evidence: `taaj:/> memuser: holding 207 MiB, memory low` and `taaj:/> == end ==`.
   - Cause: a background program's line, or an echo split by typing, lands after the prompt, and the checks were anchored with `^`. bigmem-test already allowed for this.
   - Fix: the patterns allow `> ` before the line. What is checked has not changed.
   - Proof: both passed.

9. **The network service's sockets were lost after a crash** (e1000-64-tcp-test, `netsurvive found a socket, a listener or a connection not as K59 says`).
   - Evidence: no `taken back` line after netsurvive's two crashes, on e1000 only. With diagnostics added, the take-back's keeps were refused: `[hold] keep udp.49175 failed: QueueFull`.
   - Cause: `Hold::keep` and `forget` send without waiting, and a refused one was dropped without a word. At its take-back, net took each entry, forgot it and kept it again: 24 keeps at once while init was starting it. init served one hold request per wake, and the 32-message queue filled. Which entries survived depended on timing, which is why tcp64 (virtio) passed and e1000 failed.
   - **A first fix was wrong.** Making `keep` wait for room (up to 1 s) did not help: init was busy starting net and took nothing, so every keep waited its full second and was then refused anyway (`[hold] udp.49162 could not be kept`). net stood still meanwhile, and tcpecho's three connections failed in tcp64-test and e1000-64-tcp-test.
   - Fix:
     - The take-back takes a copy and leaves what is kept as it is (keeper's TAKE copies). Only an entry that cannot be served again is forgotten, so there is no burst at all.
     - init serves every waiting hold request when woken, up to a queue's worth. After the first request it checks with `poll` that another is waiting before receiving it.
     - **The drain's first version was wrong too.** It called `receive` until there was nothing left, but `receive` waits on an empty queue. So after the last request init stood still, keeper said `init does not answer - stopping it` every 30 s, and tcp64, e1000-64-tcp, bigmem64, kill64 and boot64 all failed in the rerun. `answer_pings` already drained with `poll` first, and the drain now does the same.
     - A keep that is refused says so (`[hold] NAME could not be kept: init's queue is full`) instead of vanishing.
   - Proof: see the results below.

10. **pkg's streamed check answered TooBig where `open` answers Truncated** (found by the coverage floor: `stream.rs:118` never ran).
   - Evidence: the line turned a `Truncated` from `table()` into `TooBig` when the front was full (FRONT_MAX) and the package longer. No test reached it.
   - Cause: FRONT_MAX is the sum of every field's limit (header, manifest, FILES_MAX rows of the longest path), so an allowed table is never cut off by it. The only way there is a table whose file sizes add up past u64, which `open` refuses as `Truncated`. So the streamed check gave a different answer for the same package.
   - Fix: the special case is gone, and `table()`'s answer is passed on, as `open` passes it on. A comment says why.
   - Proof: `sizes_past_u64_past_front_max` (stream.rs) builds that package, signs it, and gets `Truncated` from both `open` and `index`.

11. **The imaged-fix-1 merge left a conflict line in `docs/who-does-what.md`** (`||||||| base`, line 325 of the merge commit, not pushed). Found while adding this step's row; removed. `git grep` finds no other conflict lines in the tree.

## Not bugs of this stack

- **aarch64-snapshot-test** (`the encrypted volume: the snapshot: device error: disk flush`) is the 817-j95-flaky-2 pattern: mnt stopped three times by init on a loaded host. It passed alone.
- **fuzz64**: the `100 were stopped after 2 s` line is still there, as before race-1. It is to be looked at separately.
- **coverage**: registry, pkg, devices and keyring were under their floors from new code with no tests for some paths. The three of this stack are at 100% of lines again with new host tests:
  - registry: `two_names_for_one_given_handle_keep_one_copy` (a session narrowed with two names for one given handle; `given_order` keeps it once).
  - pkg: `a_list_of_more_programs_than_allowed_is_too_big`, `refusals_and_verdicts_say_what_they_are` (programs.rs); `a_block_not_the_length_its_tail_says_is_refused` (signature.rs); and bug 10's test.
  - devices: `a_pts_that_fails_is_told` (acpi_sleep.rs: a `\_PTS` that fails is told, and the sleep goes on).
  - keyring is TheJat-WSL's (users-4); asked in mail 310.

## Results (2026-12-16, MaK-WSL, KVM)

| Part | Full test | After the fixes |
|---|---|---|
| kill64 (seed 26611) | failed | passed |
| imaged64, aarch64-imaged | failed | passed |
| profile64, ab64, clang64 | failed | passed |
| aarch64-memmanager, fsbench64 | failed | passed |
| aarch64-snapshot | failed | passed (alone) |
| bigmem64, aarch64-bigmem | failed | failed with the first fix of bug 6; passed with the second |
| e1000-64-tcp | failed | failed twice more (the cause found); the first fix failed tcp64 too; the second's drain stalled init (tcp64, bigmem64, kill64, boot64 failed with it); with the drain fixed, passed 4 times of 4 |
| tcp64, kill64, boot64 (init changed) | passed | passed |

**The full test of `full-test-fixes-1`** (TheTaaJ 01df0c2fe, TheKernel bff585d; 2026-12-16, 09:50-12:02Z, 132 min):
- 205 parts passed and 6 failed. All 13 parts above passed.
- Five of the failures came from the host being slow, and each passed in `make test64-again` (16 min):
  - update64: a 550 ms stall inside the serial self-test's 50 ticks;
  - power64: a slow second boot;
  - logspace64: logd fell behind the flood;
  - aarch64-tcp: a timer self-test;
  - audio64: a silence only in QEMU's recording, with no underrun inside.
- The sixth, coverage, failed only on keyring (users-4's code). TheJat-WSL added its test as `keyring-cover-1` (be6df21884, on this branch), and keyring was then at 100% of lines and functions.
- fuzz64's `stopped after 2 s` line did not show in this run.

## Testing note

- Automated: the parts above, then a full `make test64`, then `make test64-again` for the parts that failed.
- Three self-tests should tolerate a host stall rather than be rerun: the serial self-test's 50-tick limit, logspace's flood and audio64's recording. They are open in MaK-WSL's list.
