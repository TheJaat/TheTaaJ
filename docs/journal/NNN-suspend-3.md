# Programs waited for before a suspend, with a time limit (suspend-3: K158's other half)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `power-events-1` (K159's `power.watch`, which this builds on). TheKernel: branch `suspend-3` on power-events-1's `358b0d4` (abi's constants and the suspend test).*

**TheJat-WSL's yes: mailbox 18** (their answer to 87). It covers the two new requests on power's protocol (`Hold 10`, `Ready 11`), their lock lines in `idl/abi.lock`, the generated files and the protocol test. It stacks on power-events-1, whose protocol lines they said yes to in mailbox 16 and whose shell.service line in mailbox 18.

## Why

K158 asks for suspend and resume end to end: "services told before and after, devices saved and restored, the clock corrected". suspend-1, suspend-2, devpower-1 and devpower-2 did the devices and the clock. power-events-1 tells every watcher "suspending" and "back", but waits for nobody. A program with something to do before the machine sleeps cannot get it done:
- an editor saving a document;
- a service flushing a disk it owns;
- a network client telling its peer it is going.

The coordinator's condition: one stuck program must not be able to block a suspend. A laptop whose lid is closed must sleep, or its battery dies in a bag.

I searched every branch first (`git log --all -S K158`, docs/items on every origin branch). devices-acpi (entry 264) and devpower-1 mention K158 but built nothing for services.

## What changed

- **power's protocol** (`idl/power.idl`, version 2, still unmerged; `make idl`; lock lines appended):
  - `Hold 10` (`name: text`), from a watcher on its watch channel: wait for my Ready before each suspend.
  - `Ready 11`: done, sleep now.
- **abi::power:** `HOLD`, `READY`, `SUSPEND_WAIT_MS` (2000).
- **`devices::suspend_hold::Round`:** the wait's bookkeeping, apart from the channels so the host tests it.
  - Holders are kept by index, with a deadline of SUSPEND_WAIT_MS from the start.
  - `ready`, `gone` and `over` track the round; `waiting` says who did not answer.
- **The power service, on each suspend** (asked, or by the lid):
  1. `read_holds`: each watcher's queued messages are read. A HOLD marks it a holder, by its name. A READY left from an earlier round that ended without it (it came too late) is dropped here, so it cannot answer this round.
  2. "suspending to RAM" is told to everyone.
  3. `wait_for_holders`: every holder's READY, waited for at most 2 s in all. A holder whose channel closes is not waited for.
  4. The log says what happened: `[power] suspend: 1 of 1 holders ready`, or `0 of 1 holders ready; not answered in 2000 ms, suspending anyway: powerwatch`.
  5. Then the devices, `_PTS`, S3, as before.

  Nothing is waited for where the machine cannot suspend.
- **`taaj::power_hold(watch, name)` and `taaj::power_ready(watch)`:** for any program.
- **`powerwatch [N] [hold [MS]]`:** with `hold`, it asks to be waited for, and answers MS milliseconds after it is told a suspend is coming (`powerwatch: ready after MS ms`). An MS over 2000 shows a stuck program.

## How I checked it

- **Host tests:**
  - `devices` (46, 3 new):
    - a round ends when all are ready, and a second READY, or one from a non-holder, changes nothing;
    - one stuck holder ends the round at the deadline and is named;
    - nobody holding is no wait; a holder gone is not waited for; a clock of 0 ticks a second still waits one tick.
  - `protocols` (41): Hold with its name and Ready encode as their abi bytes.
  - `abi` (62).
- **`make idl-check`:** passes.
- **Builds:** `power` and `powerwatch` for x86_64 and AArch64.

**Boot tests: for the night:** `make suspend64-test`.
- Boot 1 runs `powerwatch 3 hold 100 &` before `suspend`. It needs:
  - `[power] suspend: 1 of 1 holders ready`;
  - powerwatch told `suspending to RAM (suspending 0)`;
  - `ready after 100 ms`;
  - `... slept N s, and back (woke 1)`.
- Boot 3 (4 CPUs) runs `powerwatch 2 hold 5000 &`. It needs `0 of 1 holders ready; not answered in 2000 ms, suspending anyway: powerwatch`, and the suspend still happens. Every check that was there passes as before.

## Bugs

None found while writing it. One hazard was designed out before it could happen: a READY that arrives after its round has timed out would otherwise sit in the queue and answer the *next* suspend at once, skipping the wait. `read_holds` reads and drops it before each round's "suspending" is told.

## What is still missing

- **No holder yet among the services:** the file service (TheJat-WSL's) flushing its write-back before S3 is the obvious first. It needs `uses power.watch` in its service file, `taaj::power_hold`, and a flush on the event. Theirs to add: they will, after these branches merge (mailbox 18).
- **After the wake** nobody is waited for: "back" is told, and programs act on it as they like.
- **The 2 s is fixed** (abi). A setting could make it longer for a machine whose disks are slow to flush.

## Testing note

If suspend64-test's boot 1 fails at "power did not wait for the program that held", look for `[power] a watcher added`. If it is missing, `powerwatch` did not get `power.watch` (power-events-1's shell.service line). If boot 3's 2 s message is missing but the machine slept, power did not see the HOLD: read_holds runs only when a suspend comes, so the HOLD must be sent before it.
