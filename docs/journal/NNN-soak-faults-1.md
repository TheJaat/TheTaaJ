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

## Not done

- The desktop: no window is opened by hand (no mouse in the harness yet).
- A disk pulled out while it is written.

## Testing note

- `make soak64 SOAK_MINUTES=12 SOAK_FAULTS=25` is a short one; a day is `SOAK_MINUTES=1440 SOAK_FAULTS=60`, on a machine of its own. `--kinds kill,power` gives only those faults. The report is `build/soak64.log.report`.
