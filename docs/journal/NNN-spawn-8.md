# K212: where a start's time goes on full-1218 - the read first, then init's answer (spawn-8, measured, no code)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-17 to 18 (the night list's item 13). On `tick-keep-1` (fdb3ab73d, on `full-1218`). schedbench's spawn is 1.0-1.4 ms here against Linux's 0.36-0.49 ms. Its step "init and kernel at least" was 548 us (19:35Z): the call's time less the bench's own search and read of the file. This takes that step apart.*

## How it was measured

A throw-away schedbench (TheKernel scratch commit 5f1f4b6, never pushed) adds 12 starts of itself (`schedbench exit`, 309 KiB, static) with `TAAJ_SPAWN_TIMES=1` in the child's environment. libc then says its steps on stderr, and init its own in the log (spawn-2's timings). `schedbench64-test` at 1, 2 and 4 CPUs, KVM, `TAAJ_CPU=host`. These ran with experiment B of sched-31 in the same kernel, which does not touch the start path.

## The steps (medians of 12, the range in brackets, us)

| | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| search (PATH) | 17 | 20 | 35 |
| size | 14 | 14 | 31 |
| memory_create | 8 | 8 | 10 |
| **read_into** (the file into the new program's memory) | **310** (291-413) | **310** (293-384) | **394** (342-439) |
| seal | 0 | 0 | 1 |
| header and imaged | 16 | 16 | 18 |
| **init's answer** (as libc sees it) | **118** (110-167) | **326** (125-2781) | **343** (159-481) |
| - init's own: the request read | 4 | 4 | 5 |
| - init's own: the kernel's spawn_image | 14 | 18 | 32 |
| - init's own: the reply | 2 | 2 | 2 |
| init's log line, after the reply | 1 | 94 | 115 |

## What it says

1. **read_into is the biggest part:** 310 us of a start on 1 CPU, more than everything else together. It is the file service's READ_INTO from TaajFS's cache (cache-data-2 keeps file data; the first start reads the disk). 309 KiB in 310 us is about 1 GB/s, against about 10 GB/s for a copy in memory. fsbench says the same from outside: 8 MiB read into memory at 274-286 MB/s (fsbench64-test, 2026-12-17). The service maps the whole object writable, at once and not page by page (`process::map_memory` maps every frame when it is mapped, so there are no page faults), copies the file in through `serve_into`, and unmaps it. So the time goes in the read path between `serve_into` and TaajFS's cache: fileserver's and TaajFS's code, TheJat-WSL's lane. Timing its parts is the next step. Asked in mailbox 364.
2. **init's answer is mostly getting there and back.** init's own work is 20-40 us. On one CPU, libc sees 118 us: about 80-100 us go in the two switches and init's way from its wait to the request. A yield is 0.5 us here, so this is not the switch itself. On 2 and 4 CPUs it is 160-480 us, with one of 2.8 ms: a cross-CPU wake-up of init, which call-reply-1 and sched-30 cut where the server waits before it closes. init logs after answering (the log line, 90-130 us on 2 and 4 CPUs, 1-2 us on one). Its next request waits for that, and the asker may be woken to the other CPU meanwhile. init's order is TheJat-WSL's (mailbox 329, again in 364).
3. The rest (search, size, the memory object, the header) is 55-95 us together.

## What is still missing

- **The read path's parts**, inside the file service and TaajFS (TheJat-WSL's).
- **init's 80-100 us on one CPU** outside its own work: where init's thread is between the request arriving and its decode (its port wait, other channels served first).
- **The cross-CPU wake to init** on 2 and 4 CPUs: K252's loaded wake, and whether the asker should stay on init's CPU through the call (sched-30's hold covers only after the answer).

## Bugs

None: no code changed.

## Testing note

No code changed. To measure again: put the scratch schedbench (TheKernel 5f1f4b6, not pushed: `bench_spawn_timed` in `kernel64/scripts/schedbench.c`) in a kernel and run `schedbench64-test`. The libc lines read `spawn times: search ...`, and init's `[init] spawn times: request read ...`, in `build/schedbench64.log.N`.
