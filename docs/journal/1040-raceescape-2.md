# raceescape's boot test: raceescape-test.sh and its two Make targets, on the ordinary test disk (raceescape-2)

## Why

raceescape-1 (K248's race step) added the program and its host-tested judge, `racecheck`, but no boot: the fork that built it could not boot, and `race-test.sh`, the model, is MaK-WSL's, so its journal proposed the script for MaK-WSL to write. Without a boot step the program never runs, and a double fetch in OBJECT_WAIT_FOR or in the robust-list walk would go unseen.

## What changed

TheKernel 4306631 (branch raceescape-2) holds the script; this branch points to it.

- **`kernel/kernel64/scripts/raceescape-test.sh`** (new, MaK-WSL's): `ARCH IMAGE DISK LOG [ROUNDS=20000] [SEED=1]`. It boots with four CPUs (`SMP=4`, or `-smp 4 SLOTS=4` on AArch64) so the racer and the discarding thread truly run beside the call. It types plain `raceescape ROUNDS SEED`, then `echo still here`. It fails on:
  - a kernel panic or CPU exception;
  - any `raceescape: ESCAPE` line, with the first twenty shown;
  - any `raceescape: odd` line, with the first five shown;
  - a missing start line (`raceescape: ROUNDS rounds, seed SEED`, or any number for `random`);
  - a missing waits or robust line with every count non-zero;
  - a missing `raceescape: done - 2 probes, 0 escapes, 0 odd` (the hang check);
  - the shell not answering after it.
- **Makefile:** `raceescape64-test` and `aarch64-raceescape-test`, after `race64-test`, both in `TEST64_PARTS` after the race pair.
- **documentation/16-security.md:** what `raceescape` races and how it is run.

Two choices differ from the journal's proposal (raceescape-1's testing note), found in review against the Makefile:

1. **The ordinary test disk** (`make-test-disk`, `make-test-disk-from` on AArch64), not a bare disk with the program put at its root as race-test.sh does. raceescape is a DISK_PROGRAM (raceescape-1 added it), so on that disk it is in `/bin`, signed, with its empty manifest packaged. The run is then under exactly the authority the program claims - none - and is checked by the same signature check every installed program meets. A program put loose at the root would be neither, and keyescape-test.sh already runs a plain-named DISK_PROGRAM from this disk, so the path is a proven one.
2. **720 seconds, six `~~` waits**, not 600 and five. The robust probe starts and ends a thread each round (2,000 at the default), the slowest work here under TCG. The run must not be cut off before its done line on the slower machine.

## Bugs

No bug found in the kernel or the program: the test has not booted yet (the user's rule: no boots in the day; TheJat-WSL runs the night tests).

In my own review before committing, one mistake of mine:

1. **My first draft ran `with programs raceescape` from a bare disk**, copying race-test.sh. Evidence: comparing it with the proposal and with keyescape-test.sh. Cause: race-test.sh's program starts a third process, so it needs `with programs`; raceescape starts nothing. Running it with more than its manifest weakened what an escape test proves, and a loose program bypassed the signed `/bin`. Fixed: the ordinary test disk and the plain command, as above. Proof: the script and both targets as committed; `make -p` lists both targets, and `sh -n` passes on the script.

## Tests

- `sh -n kernel/kernel64/scripts/raceescape-test.sh`: no error.
- `make -p -n` lists `raceescape64-test` and `aarch64-raceescape-test`, and both are in `TEST64_PARTS`.
- Each `said` pattern checked against the program's `println!` lines (raceescape.rs lines 119, 147, 158 and 173): the same words and order. The start line prints ROUNDS after `.max(10)`, so a ROUNDS below 10 is not supported by the script; the defaults and the night tests use 20,000.
- Not booted: the boots run in the night test (TheJat-WSL).

## What is still missing

- **The first boot**, x86_64 and AArch64, under TCG and KVM; the results go in the testing note below.
- **Proof the probes are not blind**, as race-1 had: a kernel with a double fetch added on purpose to OBJECT_WAIT_FOR's list and to the robust walk, run once, must be caught. Planned once the plain run passes.
- The later calls listed in raceescape-1's "What is still missing".

## The goals

- **Security, proved:** the two lists raceescape races are now tried on every full test, on both architectures, by a program holding nothing.
- **Tests that tell the cause:** an odd answer fails with its own line, not only through a missing done line.

## Testing note

Not run yet: `make raceescape64-test` and `make aarch64-raceescape-test` (each "... passed") must pass before a merge; the results are added here.
