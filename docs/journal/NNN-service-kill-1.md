# A fault that happens (service-kill-1: K214)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `crash-count-1`. Milestone 2 part A.*

## Why

The soak with faults held for 20 minutes and 37 faults, and 12 of those had not happened (`soak-faults-1`'s entry, bug 3). No test could crash a service of its choosing: `kill PID` is for the shell's jobs, `service restart` ends a service in order, and only the file service, the network service, the registry, the disk's driver, the terminal and the window manager have a request to crash.

## What it is

- **`service kill NAME`** (init.services, Kill 7): init ends the service's process at once and says nothing more. It then finds it ended, as after any crash: the restart is counted, the hold taken back, and five in half a minute is giving up. Refused for the shell and for what stays to the end. Only the `service` program is given init.services, as before.
- **Every fault must leave its trace.** `tools/soak.py` knows the line each kind of fault writes to the log (`EVIDENCE`), and a fault without it is a problem. `tools/faults.py` checks the same for services and memory.
- **Memory is really starved:** `memuser grab` (`memory-manager-1`), which `memd` ends, in place of `bigmem big`, which fitted in the machine.
- **The log of a boot between two power cuts is packed (`.gz`), not deleted.** It was deleted when nothing was wrong, and with it the proof of what its faults had done.

## The run (2026-12-14, 20 minutes, seed 3)

33 faults, two of them power cuts: each answered again within 3 s, a hung init within 29 s, a power cut within 10. 7 services killed for good (chooser, dev, imaged, keyd, memd, proc twice), memory taken whole four times (446 MiB, three programs each time, each ended by `memd`, and no service with them). No file lost, no handle, channel or thread more at the end than at the start. Each fault was seen in the log as it happened; of the 7 kills two, and of the 4 times without memory three, are in the logs that were kept.

`make faults64 FAULTS_RUNS=10` (seeds 1 to 10): 10 of 10 recovered, every acked file there - the disk's driver 4, the display 3, memory 1, the power 1, and one service really killed (display). One service in ten runs is little: the kills are the soak's to cover.

## What it says about earlier results

Entry 382's "service" faults, and its memory ones on a machine with room, tested the writer and the power but not what they were named for. The other kinds - the disk's driver, the display's, the power cut - did happen: their lines are in the logs.

## Reviewed and not built: K148 for the disk drivers

A service refuses a request that it died over twice. Left open was the same for the drivers. It would do harm there:

- A disk request's bytes are the kind and the sector; the data is in a memory object beside it. Two deaths over "write sector 0", whatever the cause, and every later commit of TaajFS to that superblock slot would be refused: a disk nobody can write to any more, in place of a driver that was started again.
- Up to the disk's depth of requests are in flight together, so the one in hand at the death is not known. The record has room for one.
- What a request can do wrong - a sector past the end, a count too big, a handle without the right - is checked before the disk sees it, and answered.

What is left is what there was: a driver that dies five times in half a minute is given up on.

## Testing note

- Automated: `make inithang64-test` (a service killed and started again, the shell refused); `make soak64 SOAK_MINUTES=20 SOAK_FAULTS=20`; `make faults64 FAULTS_RUNS=10`.
- By hand: `service kill dev`, then `service status dev`: `running, restarted once`.
