# A hung init is started again (init-hang-1: E3, K147's rest)

*Journal entry #826 · MaK-WSL, 2026-12-14. On `mnt-disks-1`. Milestone 2 part A: every service, init and the registry included, can be restarted without losing work.*

## Why

init watches every service: one that does not answer is stopped and started again. keeper watches init, but only for its end (entry 299). An init that ran and did nothing was not noticed. The machine went on as it was, but nothing supervised it: no program could be started from the shell, a service that ended stayed ended, and `poweroff` did nothing. Only the power switch was left.

## What it is

- **init says it is alive.** Each time round its loop, and every 2 s at least, it sends keeper `ALIVE` with a limit: how long at most until the next one. 30 s; 5 minutes before it stops a service or restarts the drivers after a sleep, which may take long; none before it switches the machine off or hibernates.
- **keeper ends a silent one** and starts the next, exactly as for one that ended: five times a minute at most, the services adopted.
- **Nothing is lost.** init's channels are kept with keeper, so what was asked of the hung init is answered by the next one. Typed while init is hung, `ls` waits, and then lists.
- **A machine that stood still is not a hang.** keeper, woken more than half a second later than it asked to be, gives init its time again, once (`servicefile::alive`, host-tested).
- **`service stall init`** hangs init, for the test and for faults put in, as `fs stall` and `disk stall` do for theirs. Only who may restart init may do it (`init.services`).

A new init has no limit until its first `ALIVE`: how long a start takes is the machine's devices' to say, and a resume from hibernation may wait for a passphrase.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| Who asks | init says it is alive, with its own limit | keeper pings init, as init does the services: init would have to answer from inside each long job |
| How long | 30 s. While init is hung only what is asked of init waits, and an init stopped by mistake on a loaded machine would be worse | The services' 2 to 4 s |

## Bugs

1. **An init that ended in the middle of a question to keeper left the answer for the next one** (since entry 299).
   - Evidence: in the code. The channel to keeper is the same for every init; an answer not read stays in it, and the next init would take it for the answer to its own first question, and every later answer for the one before it. Not seen in a boot: init has ended only between questions so far. An init stopped from outside, as now, can be stopped anywhere.
   - Fix: when init ends, keeper does what it had still asked, then empties the channel of unread answers (`settle`).

## Not done

- A new init that hangs before its first `ALIVE`, at its start.
- keeper itself: it is the first process, and as small as it can be. If it ends the kernel stops the machine, and the hardware watchdog (entry 735) is the kernel's.

## Testing note

- Automated: `make inithang64-test`: one CPU, and init hangs in a loop that never waits, twice. Meanwhile the shell writes a file, and `ls` is answered by the next init; a program in the background goes on; a service is stopped and started by the new init; `poweroff` stops them all in order. `cd servicefile && cargo test alive` (the limits); `cd protocols && cargo test` (the new request).
- By hand: `service stall init`, then type `ls`: it lists within about half a minute. `log` shows `[keeper] init does not answer - stopping it`.
