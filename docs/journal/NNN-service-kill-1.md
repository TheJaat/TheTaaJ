# A fault that happens (service-kill-1: K214)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `crash-count-1`. Milestone 2 part A.*

## Why

The soak with faults held for 20 minutes and 37 faults, and 12 of those had not happened (`soak-faults-1`'s entry, bug 3). No test could crash a service of its choosing: `kill PID` is for the shell's jobs, `service restart` ends a service in order, and only the file service, the network service, the registry, the disk's driver, the terminal and the window manager have a request to crash.

## What it is

- **`service kill NAME`** (init.services, Kill 7): init ends the service's process at once and says nothing more. It then finds it ended, as after any crash: the restart is counted, the hold taken back, and five in half a minute is giving up. Refused for the shell and for what stays to the end. Only the `service` program is given init.services, as before.
- **Every fault must leave its trace.** `tools/soak.py` knows the line each kind of fault writes to the log (`EVIDENCE`), and a fault without it is a problem. `tools/faults.py` checks the same for services and memory.
- **Memory is really starved:** `memuser grab` (`memory-manager-1`), which `memd` ends, in place of `bigmem big`, which fitted in the machine.

## What it says about earlier results

Entry 382's "service" faults, and its memory ones on a machine with room, tested the writer and the power but not what they were named for. The other kinds - the disk's driver, the display's, the power cut - did happen: their lines are in the logs.

## Testing note

- Automated: `make inithang64-test` (a service killed and started again, the shell refused); `make soak64 SOAK_MINUTES=20 SOAK_FAULTS=20`; `make faults64 FAULTS_RUNS=10`.
- By hand: `service kill dev`, then `service status dev`: `running, restarted once`.
