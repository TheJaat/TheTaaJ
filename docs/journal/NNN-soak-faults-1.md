# A soak test that hurts its machine (soak-faults-1: K213, K214)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `init-hang-1`. Milestone 2's finish line is "a 24-hour soak test with faults injected at random times passes"; this is the test.*

## Why

Entry 382 has two harnesses: `soak64` keeps one machine busy and allows no fault; `faults64` gives a fresh machine one fault. Neither shows what many faults do to one machine over a day: what each restart leaks, whether the tenth works as the first did, whether two faults near each other meet.

## What it is

`make soak64 SOAK_FAULTS=N`: the soak as it was, and every N seconds on average one fault, chosen by the seed, at a random moment while `killcheck` writes 40 files and `tcpecho` listens:

| Fault | How often, against the others |
|---|---|
| A running service killed | 8 |
| The disk's driver crashed in its Nth write from now | 4 |
| `service restart` of a running service | 2 |
| The disk's driver stalled; the file service stalled; the registry, the window manager or the terminal crashed; init started again; init hung; memory starved; the power cut | 1 each |

After each, within 90 s:
- the shell answers, and a program runs from the disk;
- every service that ran before the first fault runs again;
- all 40 files were written, and read back as written (after a power cut: every file acked is on the disk, checked on the host, and the machine is booted again from it);
- the listener from before the fault takes a connection.

A restart nobody asked for, a service init gave up on, and memory, channels or handles that only grow are failures, as a stall, a panic and wrong data were. The report has a table: each kind of fault, how many, the longest it took to answer again, the restarts.

Also: the harness looks only at the log's new part, not the whole of it ten times a second. A day's log is 17 MiB and more.

## The first runs

| Run | Faults | Found |
|---|---|---|
| 12 minutes, seed 1 (2026-12-14) | 16, of 12 kinds: services killed and restarted, the disk's driver crashed three times, the registry and the terminal crashed, init hung twice | Each answered again within 2 s; a hung init within 29 s, its limit being 30. No file lost, every listener still there, memory, channels and handles not growing. Three problems said, all the harness's own (below) |
| 20 minutes, seed 2, on `crash-count-1` (2026-12-14) | 37, two of them power cuts | Held: each answered again within 5 s, the power cuts within 10; no file lost, nothing growing. But 12 of the 37 were empty: bug 3 |

## Bugs

1. **The harness said the terminal was not running again.**
   - Evidence: `service list` had `term running, restarted once`.
   - Cause: it looked for the word `running`, and that one has a comma. So it had never looked at the watched services either (`fs running, watched`).
   - Fix: the comma taken off.
2. **A disk crash could fall in a later step.** `disk crash 30` is the 30th write from then; with the writer nearly done it came a minute later, in another step's time. It is now waited for, with writes until it has come.
3. **A killed service was not killed, and starved memory not starved.**
   - Evidence: in the run that held, `kill 67` was answered `kill: no job 67 (see jobs)`, nine times, and `bigmem big` touched 256 MiB, which the machine had, three times. "0 restarts" in the report's table gave it away.
   - Cause: the shell's `kill` ends the shell's own jobs, and rightly so. Entry 382's `faults64` had used it the same way since it was made: its "service" faults killed nothing either.
   - Fix: `service-kill-1` (a kill that init does), and a fault that leaves no trace in the log is now a problem the run reports.

## Not done

- The desktop: no window is opened by hand (no mouse in the harness yet).
- A disk pulled out while it is written.

## Testing note

- `make soak64 SOAK_MINUTES=12 SOAK_FAULTS=25` is a short one; a day is `SOAK_MINUTES=1440 SOAK_FAULTS=60`, on a machine of its own. `--kinds kill,power` gives only those faults. The report is `build/soak64.log.report`.
