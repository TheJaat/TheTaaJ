# AArch64's typed boots leave evidence too (cat-stall-2, K?-cat-stall)

*Journal entry #NNN · MaK-WSL/boot (Track D of the MaK-WSL/sched session), 2026-12-10. On `cat-stall-1`. Boot tests: for the night (the day rule: develop only).*

## What was asked

`cat-stall-1` made the PC's stalled boots leave evidence: when a typed line does not run, `qemu-boot.sh` keeps every CPU's registers, the interrupt controllers, and the kernel's state dump. AArch64's typed boots got nothing: `aarch64-keys-test` types `cat long` too. This branch gives them the same, as far as the machine allows.

The coordinator's condition: `serial-type.py`'s new non-zero exit must not change any test's verdict by itself. Every caller, on every branch, is checked below.

## What was done

- **`serial-type.py`**: when the last typed line did not run (its `has_run` waited 10 s for it in vain), it says so ("serial-type: the last line typed did not run") and exits with status 3. Before, it said nothing and exited 0.
- **`aarch64-boot.sh`**, serial typing only (`KEYS` without `SCREEN`):
  - QEMU gets a monitor socket (`$LOG.monitor`) instead of `-monitor none`;
  - only when `serial-type.py` exits non-zero, it keeps where each CPU is (`$LOG.cpus`: PC, SP_EL0/1, PSTATE), twice, a second apart;
  - and in `$LOG.stall`: `info registers -a` in full, `info pic` (the GIC) and `info irq`, a few KiB of text, kept by the night runner as `.log` files are (`cat-stall-1`).
  - Both files are removed at the next boot's start; the socket at its end.
- **No state dump on AArch64:** Ctrl+Alt+SysRq reaches the kernel through a keyboard driver, and these boots have only the serial line. An NMI has no AArch64 counterpart that QEMU's monitor can send. So the registers are what an AArch64 stall leaves.

## Every caller of serial-type.py (the coordinator's condition)

- Searched on `main` and every branch on origin (`git grep` in TheKernel and TheTaaJ, over scripts, tools and Makefiles).
- **The only caller is `kernel64/scripts/aarch64-boot.sh`**, in all of them; `typed_line.py` names it only in a comment.
- All 218 copies of `aarch64-boot.sh` on origin run under `set -u` alone: no `set -e`, no `pipefail`. So the exit status of `serial-type.py` is ignored by every one of them, and their verdict comes from the log only (the `FINISHED` patterns, then the test's own checks).
- In this branch, the one caller treats the exit only as "capture the evidence". `aarch64-boot.sh`'s own exit status is still decided at its end, by the log, exactly as before.
- **So no test's verdict changes.** A boot whose typed line did not run fails, or passes, on what its log shows, as it did.

## Merges

`git merge-tree` of TheKernel's change with the branches that change `serial-type.py` or `aarch64-boot.sh`: focus-check-1, stop-1, stop-2, term-6, term-8, term-9, term-10 and term-11. Clean with all eight.

## Bugs

None found. This adds evidence for K?-cat-stall (see `cat-stall-1`'s three hypotheses).

## Not done

- A state dump on AArch64's serial-only boots (above).
- `qmp-type.py` (AArch64 with a screen) is left as it is: no `cat long` is typed there.

## How it was checked

With no boots (the day rule):
- `sh -n aarch64-boot.sh`, and `serial-type.py` compiled;
- the callers searched, as above;
- `git merge-tree` against the eight branches;
- `python3 tools/ready-check.py`.

## Testing note

- `make aarch64-keys-test`: passes as before. A boot whose last typed line does not run now also says "serial-type: the last line typed did not run" and leaves `LOG.cpus` and `LOG.stall` beside its log.
