# stall-1 (K186): stall64-test's stall in the middle of the writing again

*Journal entry #NNN · TheJat-WSL, 2026-12-21. On `j110-1` (the batch of five full-m4a tested: open-max-1, kernel-build-1, user-build-1, k262-2, j110-1, on main cdb77dd16); TheKernel `stall-1` on open-max-1's 56c36fa. A test's change only: TheKernel's kernel64/scripts/stall-test.sh and the test program killcheck's count.*

## Why

`stall64-test` (K186, services-7) writes files in the background (`killcheck times t 400 &`), and once 20 are acked types `disk stall 3`: the disk's driver answers nothing for 3 s, init stops it at 2 and starts another. It then checks that the stall came **in the middle** of the writing (at least 20 files acked before init stopped the driver, at least 1 after it was started again), and that every file and its time are as written, on the machine and on the medium.

In full-m4a (2026-12-21) it failed in test64 and again on its retry, and before that on dump-slot-1 (main plus a tfstool-only change), each time "the stall was not in the middle of the writing (400 acked before, 0 after)": every file was acked before `disk stall 3` had been typed. Everything else the test checks held - blk stopped at 2 s and restarted (code -1001), "killcheck: wrote 400 of 400 ... 0 tries again", "400 files of t, all as written, each with its time". The margin was always thin on x86_64: full-1222 passed with 388 before and 12 after. The faster small-file writes since (j115-8/9) took the last of it. Typing the 13 keys of `disk stall 3` takes 1-2 s (a key at a time over QMP, see qemu-boot.sh's `press`), and init waits 2 s more.

AArch64, emulated, is far slower, and kept a wide margin with 400 (42 before, 344 after in full-m4a).

## Design

- **More files where the writing is fast:** stall-test.sh writes N files, N = 3000 on x86_64 (`STALL_FILES` to change it) and 400 on AArch64, as before. Every count the script checked (the keys typed, "wrote N of N", "N files of t", the files fetched from the medium, the last two now N-2 and N-1) follows N. 3000 files of 8 KiB are 24 MB of the test disk's 128.
- **killcheck's count up to 10000** (was 1000): a test program's limit with no reason behind its number; the first try with 3000 was refused ("COUNT 1 to 1000") and wrote nothing.

Not chosen: asking for the stall at the first ack rather than the twentieth (the typing time is most of the gap, and the "20 before" check would go), or pacing killcheck's writes (it would no longer write as fast as it can, which is what the stall is to interrupt).

## What changed

- TheKernel `stall-1`: kernel64/scripts/stall-test.sh - N per CPU, the counts from it, the header saying why.
- user/src/bin/killcheck.rs: COUNT 1 to 10000, in the check and the usage line.

## Bugs

None in the system: the failure was the test's premise. **The test's bug:** "in the middle" depended on how fast the machine writes against how fast a key is typed, with one fixed count for both CPUs; a faster file service made it fail.

## Not done

- The split still depends on speed: on a host much faster than this one's, x86_64 could again write 3000 files before the stall. The x86_64 split here is about 840 before and 2160 after, so writing would have to get about 3.5 times faster first.

## Testing note

- Under the lock, fix10 at j110-1 (4c0844ec8) with TheKernel stall-1, x86_64 SMP=2:
  - with 3000 and killcheck's old limit: failed, "0 acked before, 0 after" - killcheck refused the count (the reason for the second change);
  - after both changes, `stall64-test` passed: "3000 files written and timed with the disk's driver stopped as hung in the middle (841 acked before, 2159 after, 1 tries again); every file and its time as written, here and on the medium".
  - then three more, one after another: `stall64-test` passed twice (the last: 835 before, 2165 after, 1 tries again), and `aarch64-stall-test` passed with its 400 (71 before, 316 after, 1 tries again) and killcheck's new limit.
