# Waking a thread on another CPU under KVM: measured, not fixed

*Journal entry #NNN · a finding, MaK-WSL/sched's K192 - no code changed. Entry 128 (K24, one-shot timers) found that waking a thread on another CPU had become slower under KVM: a two-CPU wake-to-run median of 46-109 us against `main`'s 4. The guess was the host's side: with one-shot timers a halted virtual CPU stays halted longer, the host stops polling for it, and waking it costs the host's scheduler. Tested tonight, the guess does not hold; what the numbers say instead is below, with the next step.*

## Why

So that the next attempt starts from measurements, not from the guess.

## What was measured

All on MaK-WSL (WSL2: this KVM is itself inside Hyper-V - nested), `schedbench64-test`'s wake-to-run median on 1, 2 and 4 CPUs, alone on the machine (under the test lock). Main is entry 174's.

**1. Idle polling** - an idle CPU, under KVM only (CPUID's hypervisor name), looking for work for a while with interrupts on before it halts, as Linux's guest `haltpoll` does. Two runs of each:

| An idle CPU polls | 2 CPUs | 4 CPUs |
|---|---|---|
| not at all (main) | 38, 27 us | 39, 29 us |
| 50 us | 27, 39 | 35, 39 |
| 100 us | 25, 31 | 50, 35 |
| 200 us | 21, 28 | 27, 34 |

One CPU: 2 to 5 us throughout. The differences are no bigger than between two runs of the same kernel: polling is not the answer, and it would cost CPU time on every machine that idles. Undone.

**2. Main before K24** (entry 127), measured again tonight, the same way:

| | 2 CPUs | 4 CPUs |
|---|---|---|
| entry 127, two runs | 6, 6 us | 56, 56 us |

So on this host, before K24 too, a wake that crosses to another CPU cost tens of microseconds - 56 on four CPUs, slower than main today. What was fast before K24 is the two-CPU case only.

## What it means

A wake that stays on its CPU costs a few microseconds here (one CPU: 2 to 8 us); one that crosses costs 25 to 56, before K24 and after, whether the target polls or halts - the interrupt from one virtual CPU to another, nested twice. K24 did not make crossing slower; on two CPUs it changed whether the benchmark's wake crosses. A wake goes to an idle CPU first, its last one by preference (`offer_from`), never to the waker's own while that is running - so with two CPUs the sleeper goes to the other one. Before K24, the waker's 2 ms `nanosleep` lasted to the next tick, and both threads probably ran on the same CPU more often; that is not proven - nothing records where each wake ran.

## Next

Count where the benchmark's wakes run - the waker's CPU, the sleeper's last, another - on both kernels. If it is placement, the question becomes K101's ("a thread prefers its last CPU") and whether a thread woken by one that is about to wait should go to the waker's CPU, as Linux's wake-affine does. Not a KVM matter, then: it would show on real machines too, smaller.

## How I checked it

The table's runs: `schedbench64-test`, under the test lock, nothing else running, each kernel built for it. The polling experiment's code (8 files, the KVM test with a host test of its own) is not kept.

## Testing note

```
make schedbench64-test
```

| Look for | You should see |
|---|---|
| `build/schedbench64.log.2.text` | `schedbench: wake median N us, ...` - on MaK-WSL tonight, 21 to 39 |

Automated: `make schedbench64-test`
