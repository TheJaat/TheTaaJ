# test-robust-1: boot-test checks that a cut or doubled log line cannot fail - the kernel's slot line for the loader's, PCR 9 read as tpm-update reads it, services' lines found anywhere on a line, and waits that wait for new text

*Journal entry · 2026-12-31. On `test-robust-1` (TheTaaJ fab70a843; TheKernel dfa23ac3). The coordinator's item, after stack-batch-1's test64 (two of its three test-side failures were cut lines: ab64 and tpmupdate64, TheKernel 739c5104) and its watch64 fix (dfa23ac3, a `ps` header broken by a log line). Test scripts only: 28 in TheKernel's `kernel64/scripts/`; no program, service or Makefile changed.*

## Why

A boot test reads one log, and several writers share it. Four ways a line the test wants can arrive not whole:

1. **UEFI's two consoles.** `qemu-boot.sh` gives OVMF COM1 and (unless `TAAJ_VCONSOLE=0`) a virtio console, both appended to the one log. Everything the firmware and TheTaaJBoot write goes to both, and the copies interleave: `BdsDxe: startingeTaaJBoot (UEFI)`, `  measured  measured the kernel into the TPM: PCR 9 is  the kernel into ... PCR 9 is 47e6...`. After ExitBootServices the kernel writes to COM1 alone: every `  command line   ...` and `  loader  TheTaaJBoot` line in 238 UEFI logs is whole.
2. **A shared serial terminal.** On AArch64 (and RISC-V, i686) the shell's prompt, the echo of the keys typed, and every program's and service's log line share one serial line. A service's line printed while the shell runs follows the prompt (`taaj:/> [shell] ready`, 351 times in the logs kept) or lands inside a line being typed (`wi[keyd] ready: ...`, `tcpsend 10.0.2.[net] this machine is ...`, `tp[power] PSCI: ...`, `dkillcheck: acked t27`). A background program's lines do the same.
3. **Waits already met.** `see:` (qemu-boot.sh) takes its text anywhere in the log, so a step whose text an earlier step printed does not wait at all.
4. **A line after the prompt:** case 2's commonest form, the line whole but not at the start.

A check anchored with `^`, or a phrase that runs across the place where a copy can be cut, fails on a machine that did everything right. This item finds those checks and makes each robust, keeping what it proves.

## How the checks were looked at

- **The corpus:** every log in `~/scratch-taaj` (batch1b and batch2's failed logs, the batch1b proofs, saved-builds' nights, j95, night5), de-duplicated by content: 5283 files, 2012 x86 and 1286 AArch64 logs, one line per row.
- **Every anchored check** in the AArch64-capable scripts (978) was run against the AArch64 logs, anchored and unanchored: a line its rest matches only unanchored is a prompt prefix or a cut. The x86 logs have no prompt and no typed echo (the shell's `[shell] line:` and `[shell] ran` say what was typed); a cut there needs a program's output without a new line before a service's line (`no new line, and still here[process] 270`), and none was found under a check.
- **The writers** of each line: the kernel before init (nothing else writes then), a foreground program (its lines start where the shell's echo ended), or a service or background program (any time).
- **Typing** on AArch64 starts at `[serial] serial port ready`, after init has started the shell. A disk driver's lines come before the file service is ready, so before the shell and before typing: those were left.

## The changes

Each change carries a comment naming test-robust-1 and saying why.

| Script (TheKernel) | Check | Risk | Change |
|---|---|---|---|
| `tpm-update-test.sh` hangback, fallback | the loader's `B was tried and not marked good` / `A was ...` | 1: OVMF's copies cut it anywhere (j102-pkg-1's `  kernel ernel B was tried ...`) | the kernel's own `^  command line   slot=a$` / `slot=b$` (COM1 alone, whole), as 739c5104's `tried`; the `[kernels] ... was tried and did not come up` and PCR 9 checks already follow |
| `keyring-tpm-test.sh` first boot | `measured the kernel into the TPM: PCR 9 is [0-9a-f]{64}` | 1: 2 of 120 tpmupdate boots in batch1b's proofs have no whole copy (`planted`, `crb.undefined`) | `grep -aoE 'PCR ([^ ]* )*is +[0-9a-f]{64}'`, tpm-update's `pcr9` reading |
| `keyring-test.sh` (5 checks) | `'^'"$PROMPT"'\[keyd\] ...'` | 2: `wi[keyd] ready: locked; no ring yet` (fsbench64 and live64, AArch64) | `\[keyd\] ...` unanchored; `PROMPT` gone |
| `aarch64-netdebug-test.sh` | `UNTIL` and 5 serial checks `^\[net\] this machine is`; the negative `^\[e1000\] ` | 2: `tcpsend 10.0.2.[net] this machine is`, `ud[net] ...`, `taaj:/> ht[net] ...` | unanchored; the negative too (a driver's line after a prompt must not hide). The host's UDP log checks are left |
| `riscv64-netdebug-test.sh` | the boot loop's wait, 2 serial checks `^\[net\] this machine is` | 2 (the same service, the same shared line) | unanchored |
| `i686-test.sh` | wait for `^\[net\] this machine is ` | 2: the line comes after the prompt by design (its comment) | unanchored, so it does not sit out its 30 s |
| `aarch64-sound-test.sh` | `^\[vsound\]` (2 checks, 2 negatives) | 2: vsound is no disk driver; `played` comes at the end of a stream, while the shell runs | unanchored (its `playing` check already was) |
| escape, fuzz, keyescape, netescape, portrace, race, raceescape, settingsescape, viewescape, udpdrain | `said '^\[shell\] ran "echo still here"'` | 2 and 4: the shell's `ran` line reaches the log after its next prompt (29 `taaj:/> [shell] ran "threads last"`) | unanchored |
| `sysrq-test.sh` (AArch64 part) | `^\[hid\] Ctrl\+Alt\+SysRq`, `^\[shell\] ran "echo == end =="$` | 2 | unanchored |
| `udpdrain-test.sh` | negative `^\[init\] net has not answered` | 2: after a prompt it would hide, a false pass | unanchored |
| `handles-test.sh` | `^\[init\] started: .* fs tmp `, `^\[proc\] ready: ` | 2: init's list comes after the shell starts (aarch64-pci-test's round 4: `ec` before `[init] started:`) | unanchored |
| `route-test.sh` | `^\[init\] started: .* card2 ` | 2, the same | unanchored |
| `imaged-test.sh` | `^\[imaged\] ready` | 2: its `[packages]` line beside it was found cut (`ask[packages] in use`, m6-all-1) | unanchored |
| `netinfo-test.sh` | 5 `^\[net\] ...` (the service's account of each change), the count of `^\[net\] a route set` | 2: written as `route` ends and the shell writes its prompt (the kernel's line was found after one, night-c1) | unanchored; the count still 1 |
| `pagerrestart-test.sh` | `^\[fs\] paged objects taken back ...` | 2: the restarted service writes it while pagerrestart writes its own | unanchored |
| `power-test.sh` (AArch64) | `^\[power\] PSCI: SYSTEM_OFF and SYSTEM_RESET; ready$` | 2: `tp[power] PSCI` (an AArch64 http.log) | unanchored |
| `signcheck-test.sh` | `^\[shell\] ls is not signed` (twice), negative `^\[shell\] cat is not signed` | 2: the shell's own lines, through the log | unanchored |
| `stall-test.sh` | the counts of `^killcheck: acked t`, `^killcheck: wrote`, `^killcheck: N files of t` | 2: killcheck runs with `&`: `taaj:/> killcheck: acked t0`, `dkillcheck: acked t27`. Typed text never holds `killcheck: ` | unanchored |
| `thread-test.sh` | `grep '^threadcheck share [13]: from ...'` then awk's fields | 2: `share 3` runs with `&` | `grep -aoE 'threadcheck share [13]: from [0-9]+:.*'`: cut at its own start, so awk's fields stay right |
| `debug-test.sh` | `see:pc`, `see:going,on`, `see:as,asked` | 3: the first `regs`, `cont` and `stop` printed them | `next:` (after the key just typed) |

No shared helper was added: the change is the same small one each time (drop the `^`, or read from the line's own start), and the scripts' existing idioms (`(^|> )`, `grep -o`, `part()`'s `> == x ==`) already cover the rest.

## Checks left, and why

| Checks | Why left |
|---|---|
| The kernel's lines before init: `[tree]`, `[memory]`, `[cpu]`, `[irq]` (the controller's), `[pci]`, `[clock]`, `[random]`, `[selftest]`, `[psci]`, `[iommu]`, `[virtio]`'s discovery (aarch64-test 424), `[gdb]`, `[dump]` | nothing else writes before init: never cut in the corpus (`[dump]` 66 times whole) |
| aarch64-test's `^\[blkcheck\] ... all passed` count (337) | the kernel's own disk selftest, before init: blk and blkcheck only; never cut |
| Disk drivers' lines in aarch64-pci (`[dma]`, `[ahci]`, `[nvme]`, `[usb]`, `[blk]`, `[irq] message interrupt`), aarch64-cpuoff's `[nvme] .*MSI-X`, basics' `[blk] virtio disk ... a write cache` | the system disk's driver speaks before the file service is ready, so before the shell and before typing (it starts at `[serial] serial port ready`): 1606 `[blk] virtio disk` lines, none cut |
| power-test's `stopped_in_order` (`^\[init\] stopped`) | written after `poweroff`, the shell stopped first and nothing typed after: never cut |
| Foreground programs' lines (`^debug:`, `^basics:`, `^handles:`, `^tmp-says-hello$`, `[rusthello]`, `[keycheck]` ...) and `[init] build-code` lines during a foreground command | they start where the shell's echo ended. The one exception found: the first command typed before the shell read it (`taaj:/> == info ==`, 6 of 1250 marks, aarch64-pci only), which its `part()` already allows |
| `== end ==` marks | the same: never after a prompt but in that one case |
| x86-only scripts' `^` checks, keyring-tpm and tpm-update's `$PROMPT` checks | x86's log has no prompt and no typed echo |
| tpm-update's `pcr9` and its cut-boot alternatives | made for case 1 in 739c5104 |
| secureboot, uefi-menu, uefi-place, ab-test's own boots | their QEMU has `-serial file:` only: one console, whole lines (boot-signed/off/tampered, uefi-menu's boot-N) |
| ab-test | fixed in 739c5104 |
| watch-test, heapswap, sshd | fixed before (dfa23ac3, `(^|> )`, d336c406) |
| check-boot.sh's `loader +TheTaaJBoot.*\($METHOD\)`, its typed-echo count (>= 5), the EXPECT lists | the loader line is the kernel's (whole); the count allows misses; EXPECT's AArch64 translation exists and the logs pass it |
| qemu-boot.sh's `^\[dump\] done`, `^\[display\] the screen is off` | the kernel's line; a missed screen-off only skips a wake Shift |
| mode-test's `see:still,here` | met early by `[shell] line:`, but the final check covers it |

## The offline proof

No boots and no builds: batch 2's test64 was running on this machine. `~/scratch-taaj/test-robust/prove.py` runs each changed check's old and new pattern:

- **On the real logs** whose names fit the check (5283 files): no log the old passes fails the new. The new passes where the old failed: keyring-tpm's PCR 9 on `tpmupdate64.log.planted` and `crb.undefined` (OVMF's copies, no whole line); keyring's `[keyd] ready` on fsbench64.aarch64.1 and live64.aarch64; imaged's `[imaged] ready` on imaged-restart64's smoke log; power's `[power] PSCI` on an AArch64 http.log. tpm-update's hangback and fallback: the new `slot=` check passes all 6 real logs of each, as the old did.
- **On synthetic copies** of each line: whole, deleted, after `taaj:/> `, cut by a typed piece in front (`wi...`) and the rest of the typed line after it, and for UEFI interleaved (each copy cut inside the phrase: neither whole) and doubled. The new passes every whole, prompted, cut, interleaved and doubled copy and fails every deleted one, and the negatives (`[e1000]`, `[init] net has not answered`) see their line in every form; the old fails the prompted and cut copies (and tpm-update's interleaved loader line, keyring-tpm's interleaved PCR line). thread-test's awk gets its fields whole from a cut line. 22 checks, 0 errors.
- `sh -n` on all 28 changed scripts.

## Bugs

1. **tpm-update's hangback and fallback** waited for the cut of the loader's line (the phrase kept in 739c5104 can be cut too). Fixed: the kernel's slot line.
2. **keyring-tpm's PCR 9 line** fails on 2 of 120 recorded boots (OVMF's copies). Fixed: `pcr9`'s reading.
3. **Services' and background programs' lines anchored** on a shared serial line (keyd, net, vsound, init, proc, imaged, fs, power, shell, hid, killcheck, threadcheck). Fixed: unanchored, or read from the line's own start.
4. **Two negatives** (`[e1000]` in netdebug, `[init] net has not answered` in udpdrain) would have missed their line after a prompt: a false pass. Fixed.
5. **debug-test's second `regs`, `cont` and `stop`** did not wait. Fixed: `next:`.
6. **Found while auditing, left:** none.

## Tests

Booted on MaK-WSL (KVM for x86_64; AArch64, RISC-V and i686 emulated) on 2026-12-31, after this tree's first build (`make kernel64`'s ISO, `cprogs64`, `user64`, `tfstool-rs`, `tpm-legacy`, then `kernel-aarch64 user-aarch64 cprogs-aarch64 kernel-i686 i686-disk kernel-riscv64 riscv64-disk`), each target once, one at a time, under the test and build locks (other agents' builds and boots were waiting on the same locks, so the times below include waits):

| Target | Result | Wall time |
|---|---|---|
| `tpmupdate64-test` | passed | 1719s |
| `keyringtpm64-test` | passed | 421s |
| `keyring64-test` | passed | 664s |
| `aarch64-keyring-test` | passed | 1088s |
| `aarch64-netdebug-test` | passed | 572s |
| `riscv64-netdebug-test` | passed | 275s |
| `i686-test` | passed | 382s |
| `aarch64-sound-test` | passed | 358s |
| `escape64-test` | passed | 198s |
| `aarch64-escape-test` | passed | 28s |
| `fuzz64-test` | passed | 160s |
| `aarch64-fuzz-test` | passed | 549s |
| `keyescape64-test` | passed | 518s |
| `aarch64-keyescape-test` | passed | 1143s |
| `netescape64-test` | passed | 239s |
| `aarch64-netescape-test` | passed | 235s |
| `portrace64-test` | passed | 283s |
| `aarch64-portrace-test` | passed | 263s |
| `race64-test` | passed | 250s |
| `aarch64-race-test` | passed | 110s |
| `raceescape64-test` | passed | 262s |
| `aarch64-raceescape-test` | passed | 62s |
| `settingsescape64-test` | passed | 24s |
| `aarch64-settingsescape-test` | passed | 25s |
| `viewescape64-test` | passed | 21s |
| `aarch64-viewescape-test` | passed | 85s |
| `udpdrain64-test` | passed | 40s |
| `aarch64-udpdrain-test` | passed | 231s |
| `sysrq64-test` | passed | 26s |
| `handles64-test` | passed | 38s |
| `aarch64-handles-test` | passed | 196s |
| `route64-test` | passed | 76s |
| `aarch64-route-test` | passed | 37s |
| `imaged64-test` | passed | 308s |
| `aarch64-imaged-test` | passed | 292s |
| `netinfo64-test` | passed | 282s |
| `aarch64-netinfo-test` | passed | 206s |
| `pagerrestart64-test` | passed | 229s |
| `power64-test` | passed | 49s |
| `aarch64-power-test` | passed | 59s |
| `signcheck64-test` | passed | 524s |
| `stall64-test` | passed | 86s |
| `aarch64-stall-test` | passed | 1399s |
| `thread64-test` | passed | 112s |
| `aarch64-thread-test` | passed | 90s |
| `debug64-test` | passed | 648s |

**46 of 46 passed**, every one the first time: no failure to compare against the old checks, and nothing to fix. The AArch64 part of `sysrq-test.sh` ran inside `sysrq64-test` (it boots both when qemu-system-aarch64 is here). These boots did not hit the case for the ten escape tests' shared check: no `[shell] ran "echo still here"` with text before it in any of their logs; the AArch64 logs did carry three cut service lines of the kind this item is about - `esc[keyd] ready: ...` (aarch64-netescape), `dra[net] this machine is ...` (aarch64-udpdrain), `wi[power] a watcher added` (aarch64-viewescape) - none under a check in those targets. The cut, prompted and doubled forms are the offline proof's.

## Testing note

```
make tpmupdate64-test keyringtpm64-test
make keyring64-test aarch64-keyring-test
make aarch64-netdebug-test riscv64-netdebug-test i686-test
make aarch64-sound-test
make escape64-test aarch64-escape-test fuzz64-test aarch64-fuzz-test
make keyescape64-test aarch64-keyescape-test netescape64-test aarch64-netescape-test
make portrace64-test aarch64-portrace-test race64-test aarch64-race-test
make raceescape64-test aarch64-raceescape-test settingsescape64-test aarch64-settingsescape-test
make viewescape64-test aarch64-viewescape-test udpdrain64-test aarch64-udpdrain-test
make sysrq64-test handles64-test aarch64-handles-test route64-test aarch64-route-test
make imaged64-test aarch64-imaged-test netinfo64-test aarch64-netinfo-test
make pagerrestart64-test power64-test aarch64-power-test signcheck64-test
make stall64-test aarch64-stall-test thread64-test aarch64-thread-test debug64-test
```

Each target above passed once on 2026-12-31 (Tests); test64 runs them all again.
