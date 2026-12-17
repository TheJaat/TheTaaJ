# Where a program start's time goes on one CPU (onecpu-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-17. On `call-reply-1`. K212. cache-data-2's journal found that on one CPU, 12 chello starts kept the CPU busy the whole time, about 8 ms a start against 1-2 ms on two, and that init's answer grew to a tick. This entry takes the time apart. No code changes: measurements, the cause, and what to change (one part TheJat-WSL's, one part mine).*

## How it was measured, and two traps

- 24 chello starts from a shell script on the disk (`sh p24`; `sh n24` sends each one's output to /dev/null), so that the line typed is short. A typed 240-character command costs CPU in kbd, the shell, term and display for every key, and was mixed into the first numbers.
- CPU per process from `ps` before and after each batch, and `time`'s "worked for".
- **Trap 1: the host stalls.** One `sh n24` took 1.67 s, with e1000 charged 750 ms and kbd 164 ms. The same batch took 0.12-0.13 s in the next boots, and 0.06-0.11 s in nine more. Windows' own load stops this WSL machine now and then, and the time is charged to whichever thread runs then. e1000 is woken at every tick (it is polled), so it was often the one running. Single boots prove nothing on this host now; everything below is three boots or more.
- **Trap 2: the order of boots.** Seen in sched-30's ipcbench runs: whichever boot of a pair came second was slower. Variants were interleaved.

## What a start costs on one CPU (KVM, MaK-WSL)

| | about |
|---|---|
| each log line written to the serial console | **0.85 ms** |
| log lines a start writes | 4: the registry's 2 refusals, init's "started", the kernel's "exited" |
| the start's own work (search, read, spawn, answers) | 1-1.5 ms |
| a line the program prints in the terminal | 1.5-2 ms more (term, display) |

- **A serial byte costs about 14 us under this nested KVM** (measured in console-fast-1, where `rep outsb` was found no cheaper: KVM and QEMU still take one byte at a time). A 60-byte line is 0.85 ms. The console writes it at the tick, when idle, or from the port's interrupt, so on one CPU it takes CPU from whoever runs. That's why a start "kept the CPU busy" and why init's answer grew to a tick.
- **The proof** (three boots each, interleaved, 24 starts, `time`):

  | registry | printing | to /dev/null |
  |---|---|---|
  | as now | 0.13-0.19 s | 0.10-0.11 s |
  | answers first, then logs the refusal | 0.12-0.21 s | 0.10-0.18 s |
  | no refusal line | 0.09-0.15 s | 0.06-0.08 s |

  The asker does not wait for the line, so answering first changes nothing. Leaving the two lines out saves 1.5-1.7 ms a start, a third of a silent start.
- **The two refusals:**
  - Every program's runtime builds its namespace at start by asking the registry for each of the five mounts (`taaj::MOUNTS`: tmp, mnt, dev, packages, proc; `with_mounts`).
  - A program not given /mnt and /system (the shell's children) gets two refusals, and the registry logs each one: `[registry] sh asked for "mnt": it is not in its namespace`, named after the registry channel the child inherited.
  - A missing mount is normal, not news. No test checks these lines (`grep` of the scripts).
- **The kernel's "exited" line stays:** 37 test scripts check it.

## On a real PC

A UART's `out` costs about 1 us, so a line about 0.06 ms; a PC without one costs less. So this is mostly this host's emulated serial port. But every test boot pays it, on every start, and the refusal lines are noise on any machine.

## What to change

1. **The refusals (TheJat-WSL's: `taaj::with_mounts` and the registry).** Either `with_mounts` asks the registry's `List` once and looks up only the mounts that are there (one round trip and k lookups, no refusals), or the registry does not log a refusal for a name of `MOUNTS`. About 1.6 ms a start on one CPU here, and 3 fewer round trips. Proposed in mailbox 332, with an offer to build it.
2. **The terminal's 1.5-2 ms a printed line (mine, the desktop lane).** Next: taken apart the same way.

## Testing note

Measurement only; nothing changed. The batches and scripts are described above (`p24`, `n24` put on a copy of the test disk, chello and sh rebuilt from this tree).
