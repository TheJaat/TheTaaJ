# K?-blk-stall's close-out: not seen since entry 314 - every stop of `blk` came after the machine stood still

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-10. K?-blk-stall was to be closed "if the night tests until 2026-12-09 have no `blk has not answered`" (entry 285). They had some. This entry reads every kept night log since entry 314 and sorts out what they were. Analysis only: no kernel change, no boot (a development day).*

## The question

Entry 285 found K?-blk-stall - `blk` stopped by init's watchdog during `aarch64-bigmem-test` - gone since K91's `unmap_range`, and left it open to be watched. Entry 286 added `[clock] CPU 0 had no tick for N ms` to tell a stuck service from a machine that did not run.

A plain `grep "blk has not answered"` over the night runner's kept logs (`~/.cache/taaj-night/logs`, every run since 2026-11-28) finds hundreds. Most are asked for: `stall64-test` and `aarch64-stall-test` stall the disk on purpose (`disk stall 6`).

## How

`tools/stall-scan.py` (new) lists only the stops no test asked for: none of "disk stall" or "[blk] asked to stall" since the boot's last "Hello from TheTaaJ". For each, it says:
- which program ran then;
- the longest "had no tick" gap in the 40 lines before;
- how many other kept logs, last written within 3 minutes of this one, also had a gap of a second or more. Many means the host stood still for every machine; none means this machine alone.

```
tools/stall-scan.py --since 20261203
```

Its output for the runs of 2026-12-03 to 2026-12-08 (16 run directories) is the first table below. TheJat-WSL's tls-2 servers held the test64 lock on 2026-12-10, 13:00-15:27Z (mailbox 17); no kept log is from that day, so nothing here is in that window.

## What was found

7 logs, 6 night-test parts, all AArch64 (emulated, TCG). In **every one**, CPU 0 had just gone seconds without a tick: the machine, not `blk`, stood still.

| Run, branch, log | What ran | Longest gap before | Others silent within 3 min | Kind |
|---|---|---|---|---|
| 12-03, sched-contexts-2, `aarch64/clang.log` | clang linking `cwords.c` with `libc.a` | 2830 ms | 0 of 141 | this machine |
| 12-04, sched-yield-2, `conformance/aarch64.log` | `/ct/regression_malloc-oom` | 3790 ms | 1 of 115 | this machine |
| 12-04, shell-1-5, `conformance/aarch64.log` | `/ct/regression_malloc-brk-fail` | 2220 ms | 0 of 82 | this machine |
| 12-06, boot-4, `conformance/aarch64.log` | `/ct/regression_malloc-oom` | 5560 ms | 0 of 119 | this machine |
| 12-07, night-checks-2, `conformance/aarch64.log` | `/ct/regression_malloc-brk-fail` | 4240 ms | 3 of 88 | this machine |
| 12-04, sched-yield-5, `aarch64/ip.log.user` | `niccheck stall` | 2390 ms | 15 of 147 | the host |
| 12-07, night-checks-2, `fsbench64.log.aarch64.1` | `fsbench all` | 490 ms | 5 of 87 (x86 `clang64.log`: 31100 ms) | the host |

**None during `bigmem`**, the test K?-blk-stall was about. So K?-blk-stall - `blk` stuck while its machine ran - is **closed**: not seen in the night tests of 2026-12-03 to 2026-12-08.

What remains is two other things, neither `blk`'s:

**1. The host stood still (2 of 7).** On 2026-12-04 at about 22:48Z, 15 other machines had gaps of 1-3.7 s in the same minutes; on 2026-12-07 at about 04:5xZ, 5 did, one of 31 s. These are the host's stalls of entry 314 (`sched-5`), still seen after its `defer+madvise` setting - fewer, not gone. The 31 s one is a separate question for the host.

**2. A program using up memory stops an AArch64 machine (5 of 7) - new: K?-oom-stall.** libc-test's four memory tests (`malloc-brk-fail`, `malloc-oom`, `pthread_create-oom`, `setenv-oom`) wait for memory to run out. While they run:

| | AArch64 `conformance/aarch64.log`, 38 kept | x86_64 `conformance/x86_64.log`, 38 kept |
|---|---|---|
| Gaps of 1 s or more | 537 in all, up to 53 in one boot; 26 of 38 boots had some | 3 in all |
| Of those, during the four memory tests | **536 of 537** | 3 of 3 |
| Shorter gaps (250 ms - 1 s) during them | (not counted) | 384 of 389 of any length, up to 104 in one boot |
| `blk` stopped | 5 boots | none |

The machine alone stands still (0-3 others silent), so it is the guest, or QEMU emulating it - not the host. Entry 197 (conformance) saw this first, as "one program's memory took the disk driver down", and ran those tests last so that they hide nothing. The new line says more: it is not `blk` that starves, it is CPU 0 that takes no interrupt for seconds. Candidates, not yet tested:
- a lock with interrupts off held while frames are looked for or reclaimed (`pressure`, `swapd`'s path, the frame allocator's slow path) - entry 286 found one such, the zeroing in `MemoryObject::new`;
- TCG: QEMU stops every virtual CPU for a broadcast TLB flush (entry 285); a program faulting page after page as memory runs out may cause many.

x86_64 (under KVM here) stands still too during the same tests, but for under a second nearly always - below init's 2 s - so it is not AArch64's alone; AArch64's are longer. Who takes it: the memory lane's (TheJat-WSL's) or sched's - to be agreed; listed in the sched lane for now, since it is how K?-blk-stall ends.

**3. Not explained: `fsbench`'s stop with a gap of only 490 ms.** In that boot init stopped every service at once (tmp, mnt, dev, proc, auditd, settingsd, blk...), yet CPU 0's longest gap was 490 ms. The host stalled other machines at that time; init's watchdog counts the host's time (entry 285's "What is still missing"), and the tick may not see a stall of the whole QEMU process if its virtual clock stopped too. Left as an observation.

## Bugs

**1. My first filter counted the file service's self-test as a disk stall.** The first scan counted a stop as asked for after any "asked to stall" line. `[fs] asked to stall: answering nothing for 100 ticks` is printed by every boot's file-service self-test, so every stop looked asked for, and the scan said "none since 2026-12-03" - the opposite of the truth.
- Evidence: `clang.log` and `ip.log.user` turned up only when listing the asked-for stops in tests that never stall the disk.
- Fix: only "disk stall" and "[blk] asked to stall" count (`tools/stall-scan.py` says why in its docstring).
- Proof: the 7 logs above, each read by hand: no disk stall asked in any.
- Lesson: a filter that makes a question go away gets checked against a case it should still find.

**2. My first push of this journal had the conformance counts estimated, not counted** ("45 kept", "622 of 623"). Evidence: counted afterwards, 38 boots each and 536 of 537. Fix: the table now has the counted numbers, and x86_64's row its own count. Lesson: no number in a journal that a command did not print.

## What is still missing

- K?-oom-stall: shown in the logs, not yet reproduced or explained. First step: `aarch64-conformance-test`'s four memory tests alone, with the kernel's IrqLock hold times (`trace`) and QEMU's TLB-flush count, under the test64 lock - a night job.
- The host's stalls: fewer since 2026-12-03, not gone (2026-12-04 22:48Z, 2026-12-07 04:5xZ).

## Testing note

Nothing to boot: `tools/stall-scan.py` reads logs only. To use it after a night test: `tools/stall-scan.py --since YYYYMMDD` (default service `blk`; `--service fs` for another). A stop whose "longest gap before" is a second or more is the machine standing still, not the service; see whether other logs were silent then.

boot tests: none (analysis only).
