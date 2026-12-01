# Budgets, classes and fair shares, tested before they schedule anything

*Journal entry #254 · a first step for MaK-WSL/sched's K97 (scheduling contexts), K99 (classes) and K100 (fairness between groups): their rules as host-tested bookkeeping, not yet what `sched` does. K65 is not built: see the end. Written on MaK-WSL/sched, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

The scheduler's priorities are strict (K20, entry 124):
- a busy important thread that never blocks leaves nothing for the rest;
- threads of one priority get one share each, whatever process they are in: a program with ten threads gets ten times one with one.

K97, K99 and K100 replace that with three things:
- budgets: so much time in each period, for real-time threads;
- classes: real-time, normal and background;
- fair shares by weight, between groups and then between threads.

`sched` is lock-free in places (K193, K194), and what its queues are ordered by is published in atomics that other CPUs read (entry 153's "peeking"). Changing it is a step of its own, which a night with no one watching the boots is not. What can be done first, and safely, is the rules themselves, written and tested on the host. The step that puts them in `sched` then changes only where they are used.

## What changed

**`kernel64::policy`** (new, in the library; nothing calls it yet):

- **`Budget`** (K97): a capacity in each period. `charge` spends it, `throttled_until` says until when a spent one waits, `remaining` refills it when a period begins. Time not used is not saved: a thread that slept for a minute comes back with one period's worth, not a burst.
- **`Fair`** (K99): EEVDF ("earliest eligible virtual deadline first"), as Linux has had since 6.6.
  - Each thread has a weight, from its nice value: Linux's table, nice 0 = 1024, each level about 1.25 times the next.
  - Its virtual run time grows by the time it ran times 1024 over its weight.
  - A thread is *eligible* when its virtual time is at or below the queue's weighted average. Of the eligible, the one whose slice ends first, in virtual time, runs.
  - A thread that joins starts at the average: owed nothing for the time it was away, and not behind either.
- **`Groups`** (K100): the same with two levels: a group (a process, or a user) has a weight, and its share is split among its threads by theirs.
- **`Class` and `Runqueue`** (K99), in the order they are served:
  - real-time, by fixed priority, but only while its budget lasts;
  - normal, by `Fair`;
  - background, only when nothing else is runnable.

**Host tests** (`policy::tests`, 6):
- a budget gives its capacity each period and saves nothing across a long sleep;
- shares follow the weights: two of nice 0 equal within 1%, nice 0 against nice 5 in their weights' proportion within 2%;
- a thread that joins after 10,000 ticks gets half from then on, neither starved nor paid back;
- with 5 threads, no one waits more than the others' slices;
- a group of 1 thread and a group of 4 get half the CPU each, and the 4 a quarter of their half each;
- real-time threads take exactly their budgets (3 in 10 and 2 in 10 over 1000 ticks), the normal threads the rest, and background nothing until they are gone.

## Bugs

**1. Mine, seen on reading it back, before it was compiled:** the first `Fair::charge` updated the queue's floor while holding a reference into the queue, and `remove` read the average after taking out the last thread (so always the old floor). The floor is now taken before the removal, and `charge` does not touch it.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree; KVM):

| Test | Result |
|---|---|
| `kernel64-test` | passed, with `policy`'s 6 host tests: budgets, the classes' order, EEVDF's weights, a late joiner, the wait bound, groups |
| `boot64-test` (with `smp64-test`) | passed: the kernel builds and boots with the module (nothing calls it yet) |

A full `make test64` has not been run on this branch.

## What is still missing

- **Using them in `sched`** (K97, K99, K100's real step):
  - each queue ordered by class, then by EEVDF's deadline within the normal class (the published key becomes the class and the deadline);
  - virtual time kept per CPU, with a thread moved between CPUs keeping its lag;
  - budgets charged on each tick and on each switch;
  - nice values from SCHED_SET.
  It changes what every thread gets, so it needs the user's yes on the design first, then `schedbench` before and after.
- **Scheduling contexts as capabilities** (the rest of K97): a kernel object holding a `Budget`, given out by init and never made by a program for itself; a call to run a thread on one.
- **K65, priority inheritance across a call: not built.** It needs K61's `channel_call` (not built), so that the kernel knows which server works for which client. K98, which replaces K65, comes after K97 and K61.

## Testing note

```
cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu policy
```

| Look for | You should see |
|---|---|
| the test output | 6 tests, all ok |
