# K212: init's answer taken apart with both sides' clocks; what an IBPB costs (spawn-9, measured, no code)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (the user's "keep doing next items"). Measured on `vconsole-2` (TheTaaJ 22eb94f73, TheKernel db88d02): the log goes through the virtio console, so COM1's stalls (K280) are out of the numbers. The IBPB part was measured on `unmap-walk-1`'s kernel (6d3a3bf).*

## Why

spawn-8 found init's own part of a start to be 20-40 µs, while libc waited 118-343 µs for init's answer. The rest was "getting there and back", with no clock on either side to say which way. K280 then took COM1's stalls out. This entry puts the two sides on one clock.

## How it was measured

- Two scratch commits, never pushed:
  - TheTaaJ b5d885a4 adds the absolute monotonic time to the timing lines: libc's `spawn times` says when it sent the request and when the answer came; init's `[init] spawn times` says when it had the request and when it replied.
  - TheKernel 64fe840 is spawn-8's scratch schedbench (12 starts of itself with `TAAJ_SPAWN_TIMES=1`).
- Round 49: `schedbench64-test` at 1, 2 and 4 CPUs, KVM, `TAAJ_CPU=host`. Each libc line was paired with the one init line whose two stamps fall inside its call, and every line found its pair (71, 75 and 81 starts).

## init's answer, in three parts (medians, p90 in brackets, µs)

| CPUs | there: sent → init has it | init's own | back: replied → the asker has the answer | whole |
|---|---|---|---|---|
| 1 | 55 (71) | 31 (43) | **86 (363)** | 195 (461) |
| 2 | 58 (137) | 74 (101) | 31 (86) | 184 (313) |
| 4 | **149 (210)** | 85 (132) | 29 (126) | 288 (411) |

What it says:
1. **On one CPU the way back is the largest part.** init's reply wakes the asker, but init keeps the CPU: it writes its two log lines, goes round its loop, and only lets go at its next wait. The asker runs after that. spawn-3 already moved the log line after the reply; on one CPU that only moves the wait. Either init yields after replying, or the reply hands the CPU over as a call's answer does (`wake_all_answering`, sched-30's hold). That is init's code (TheJat-WSL's) and the channel's send (mine): to be agreed.
2. **On 4 CPUs the way there is the largest part:** init is woken on another CPU. The self-test's "a thread woken by a busy CPU ran on an idle one N µs later" is 150-250 µs here (round 48), and that is the same path: an idle CPU woken by an interrupt, under nested KVM (WSL2 under Hyper-V). sched-33 stops a woken thread being left behind; it does not make the wake itself faster.
3. **init's own work doubles from 1 CPU to 2 and more** (31 → 74-85 µs). The kernel's spawn_image is most of it, and with more CPUs its memory changes are announced to the others (shootdowns). Not taken apart further here.

## What an IBPB costs (K254, K110)

The switch between two programs drops the CPU's branch predictions (IBPB, `arch/x86_64/spec.rs`), at every change of process. Linux by default does that only for programs that ask (prctl, seccomp). In a microkernel nearly every call changes process, so its cost was measured before anything was weighed:
- **ipcbench, IBPB on against off** (a scratch kernel with `IBPB_ON` false, round 49, two runs each, 1 CPU): the round trip between two programs was 5931 and 5955 ns on, 5933 and 4559 ns off. The runs differ too much to read: this host's i7-13620H has P- and E-cores, and the vCPUs land on either.
- **Timed directly** (a scratch kernel, never pushed: 1000 writes of PRED_CMD at boot, `TAAJ_CPU=host`, round 51, six rounds in two boots): **590-606 TSC cycles each**, about 200 ns. For comparison, a read of SPEC_CTRL takes 138-166 cycles: KVM passes PRED_CMD through.
- So a call between two programs pays about 400 ns of IBPBs, two per round trip. That is about 7% of the ~6 µs round trip, plus the predictions each IBPB throws away.

**Decision: nothing changed.** About 7% is not worth weakening the guard between programs. The services hold keys (keyd, crypto) and every program talks to them. A switch to Linux's opt-in policy would be the user's call, and is not proposed.

## Bugs

None: no code changed.

## Testing note

No code changed. To measure again:
- **init's answer:** put the two scratch commits (TheTaaJ b5d885a4, TheKernel 64fe840) on a tree with the virtio console. Run `TAAJ_CPU=host SCHEDBENCH_CPUS=N make schedbench64-test` and pair the lines' stamps: `sent at`/`answered at` in libc's line, `got at`/`replied at` in init's.
- **The IBPB timing:** TheKernel 97fa054 (scratch) says `[spec] SCRATCH round N` at boot.
