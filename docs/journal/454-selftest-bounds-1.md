# The AArch64 timer self-tests held to what a correct kernel prints after a host stall

*Journal entry #454 · MaK-WSL/boot (Track D) for the sched lane, 2026-12-10. Found by reading the kept night logs (`~/.cache/taaj-night/logs`, 2026-12-03 to 08). Development only (no boots tonight); boot tests listed.*

## What failed, and why it was not the kernel

`aarch64-test.sh` checked three timer self-tests against a quiet host's numbers, tighter than the kernel's own checks. A part failed when the kernel had passed:

| Self-test line | Script wanted | Seen in the kept night logs (about 2600 AArch64 boots) |
|---|---|---|
| `timer: 10 interrupts in N ms` | 90-299 | 86 and 89 ms in 4 boots that the script failed; 77 ms in a boot it does not check (`keyring.log.first`) |
| `late interrupts: ... moved on by N` | 3-9 | 13, once |
| `interrupts masked for 35 ms ... unmasked: N` | 3-9 | 12, once |

Six failed parts, each a retry of a whole `make test64` part.

Why a correct kernel prints them: when the host stops the emulated machine for a moment, the timer interrupts it owes come together afterwards - "two or three at once" (journal entry 128). The tick count is read from the counter (clock.rs), so it has every period that passed.
- Ten interrupts can then come two or three periods early: 77-89 ms.
- Thirty-five ms masked becomes 120 ms with the stall in it, and 12 or 13 ticks are right.
- The kernel's own comment already said so ("its timer delivers the interrupts it owes close together", `selftest.rs`), and its bound is 50 ms.
- In three of the four fast boots no `CPU 0 had no tick` line was printed: the delay was under its 250 ms threshold.

## The change (the coordinator's conditions: not loosened just to pass)

**The kernel measures and checks an upper bound** (TheKernel `selftest-bounds-1`). The kernel's own check was only "at least 3", with no upper bound. It should have one: a count *ahead* of the time that passed is a bug (ticks counted twice, a wrong counter frequency), not a busy host.
- Both self-tests (`selftest.rs`'s late interrupts, `arch/aarch64/mod.rs`'s masked interrupts) now read the counter's time from the start to the end, `elapsed`.
- They assert the count is no more than `elapsed * HZ / 1000 + 1`: the periods that passed, plus one for where the start fell.
- They print `elapsed`: `... moved on by 4 (at least 3) in 36 ms`, `... unmasked: 4 counted at once, 36 ms after masking`.

**The script (`aarch64-test.sh`'s new `timer_selftests`):**
- **Ten interrupts:** 90-299 ms pass quietly. 70-89 ms pass with `note: ... host stall suspected`. Below 70 ms fails: three periods early is the most owed ticks explain; more means the timer runs fast. Over 299 ms fails, as before.
- **Late and masked:** 3-9 pass quietly. Up to the periods that passed (`elapsed / 10 + 1`) pass with the note. Above that fails, and so does below 3.
- **A measured time over 35 s fails.** The longest host stall seen was 31.1 s (`clang64.log`, 2026-12-07, `blk-stall-2`).
- The notes keep drift visible: a night with many is a host to look at.

x86's `check-boot.sh` looks for the late-interrupt line by its start only; it still matches.

## How it was checked

- **`timer_selftests` run on made-up logs:**
  - quiet (99, 4, 4) passes with no note;
  - a consistent stall (77 ms, 13 ticks in 125 ms, 12 in 118) passes with three notes;
  - each of these fails: a count ahead of its time (13 in 36 ms), 65 ms, 300 ms, 2 ticks, 36001 ms, a missing line.
- **`cargo check --release`** for x86_64 and AArch64: clean.
- **The night logs' values:** the four 86/89 ms boots had 4 ticks late and masked, well within their periods.
- **Not run:** a boot with the new lines (no boots tonight).

## Bugs

**1. `aarch64-test.sh` failed correct kernels after a host stall** (above).
- Evidence: 4 + 1 + 1 failed parts in the kept night logs.
- Cause: quiet-host bounds, tighter than the kernel's, with no reason given.
- Fix: bounds from what owed ticks can do, and from the measured time.
- Proof: the made-up logs above; the boots below.

**2. The kernel's "at least 3" had no upper bound**: a count running ahead of the time would have passed. Now bounded by the measured time.

## Testing note

Boot tests (when tests run again): `aarch64-test` (every boot of it checks `timer_selftests`), `smp64-test` and `boot64-test` (x86's late-interrupt line).

A `note: ... host stall suspected` in a part's output is not a failure. Many in one night mean the host was busy; look at it as at `CPU 0 had no tick`.
