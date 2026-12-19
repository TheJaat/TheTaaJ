# test64-memory-1: a test64 part's next line waits while the host is short of memory

*Journal entry #1045 · TheJat-WSL, 2026-12-18. On mak-1221 (TheTaaJ 73932af72). TheTaaJ: tools/part-time.sh.*

## Why

full-1220's second night run, 21:34 UTC:
- bigendian-fileserver's Miri process had grown to 12.5 GB.
- The aarch64 big-memory guest held 4 GB, and ten more parts ran beside them.
- The host had 1 GB available of 19, and 7.2 of its 8 GB swap in use.

Guests stalled while the host swapped:
- pipe64's kernel spun 15.7 s in `console::transmit_ready` waiting for QEMU to take a serial byte, and its watchdog reset the machine.
- aarch64-bigmem's watchdog reset it the same way.
- On aarch64, attrs64's init stopped fs, which hadn't answered for 4 s.

None of those parts was wrong. Their retries, alone, are the proof (full-1220-fix-2).

## What

Every recipe line of a test64 part goes through tools/part-time.sh, which measures it (entry 149). Now, before a line starts:
- it waits while less than `TAAJ_PART_MEM_MB` (3072) is available (MemAvailable), checking every 5 s;
- what is running ends and gives its memory back first, so a 4 GB guest doesn't start beside a 12 GB Miri;
- it says once that it waited, and for how long;
- after `TAAJ_PART_MEM_WAIT` seconds (3600) it runs anyway and says so, so a part bigger than the host fails as before, visibly, rather than waiting for ever;
- the wait isn't counted in the line's time, so the next run's order (longest first) stays right.

Only test64's parallel parts are affected: they're the only ones with `TAAJ_PART_TIMES`. The retries, `make` by hand, and the gates run as before.

The night runner (full-1221 on) also runs test64 with TEST_JOBS 8, not 12, and writes a `LOW MEMORY` line to full.res when less than 2 GB is available, so a failure can be matched to a stall.

## Bugs

1. **test64 let parts pile onto a host out of memory.** Three parts failed with no defect of their own, and a fix round followed. Fixed above.

## Tests

- part-time.sh by hand:
  - with plenty of memory: no wait, the line's status passed through (3), and its time written;
  - with `TAAJ_PART_MEM_MB` above the host's memory and `TAAJ_PART_MEM_WAIT=5`: "waited 5 s for memory ... running it anyway", then it ran (status 0), and its time was written;
  - without `TAAJ_PART_TIMES`: plain /bin/sh, status passed through (4).
- The night run of full-1221 is its test under load. A `test64: ... waited` line in build/test64-parts.log shows where it held a part back.

## Testing note

- Nothing to see by hand.
- In a night run's build/test64-parts.log, `grep 'waited .* for memory'` lists the parts held back, if any. Without such lines, nothing changed.
