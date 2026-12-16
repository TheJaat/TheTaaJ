# Where a thread switch's time goes, measured inside `schedule` - and one idea that made it worse (switch-measure-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-16. On main (e5643edf5). K254 (a faster thread switch) and K252 (a woken thread on a busy machine), the next step named by sched-9 (entry 689: "a measure inside the kernel ... not guessing") and sched-11 (entry 685: "what `schedule`'s ~250 ns are, part by part"). Measurement only: no code is changed on this branch.*

## Why

sched-9 found that QEMU's default CPU model (no PCIDs, so separate page tables flush the TLB on every system call) hid most of the switch's cost. sched-11 split a channel call's round trip into steps, but `schedule` itself stayed one number. Before cutting anything, this entry measures inside it.

## How it was measured

- `ipcparts64-test` with `TAAJ_CPU=host`, the real PC's CPU model (PCIDs, no separate tables: the CPU does not leak). Untraced numbers are the ones to compare: each trace point costs ~150 ns while tracing is on (traced round trip 9.1 µs, untraced 6.2 µs, 1 CPU).
- A temporary patch to `threads.rs` (not committed): TSC stamps between the parts of `schedule_as`, summed per part and printed every 4096 switches. Their averages over all switches are below.

## The numbers (KVM, `TAAJ_CPU=host`)

From `ipcparts64-test`, medians:

| | 1 CPU | 2 CPUs |
|---|---|---|
| an empty system call, untraced | 145 ns | 147 ns |
| the round trip, untraced | 6255 ns | 6243 ns |
| the server woken -> its thread chosen (traced) | 1213 ns | 986 ns |
| the caller woken -> its thread chosen (traced) | 1831 ns | 1479 ns |

(QEMU's default model: an empty system call 392-421 ns, the round trip 6577-6729 ns.)

Inside `schedule_as`, ns per switch, during the round trips:

| Part | 1 CPU | 2 CPUs |
|---|---|---|
| before `charge`: the trace point | 9-43 | 15-166 |
| before `charge`: `timer_resume_ticks` | 20-50 | **200-3170** |
| before `charge`: the clock read | 31-36 | 33-103 |
| `charge`: the process's CPU time | 19-61 | 35-129 |
| `charge`: `policy.account` (the CPU's lock) and the governor | 140-236 | 120-476 |
| `charge`: the sched context | 18-32 | 28-42 |
| choosing (`pick_next` and its retries) | 250-561 | 300-997 |
| `tell_idle_cpus` | 95-132 | 99-315 |
| FP registers and the thread pointer | 35-328 | 143-404 |
| the address space, the stack, debug registers and I/O ports | 354-1072 | 453-1302 |

Early in the boot, while it mostly switched between kernel threads (no address space to change), a switch cost about 350 ns in all: charge ~60, choosing ~140, `tell_idle_cpus` ~90.

What it says:

1. **On 2 CPUs the largest single part was turning the ticks back on.** An idle CPU other than 0 stops its ticks (K72). Leaving idle starts them again, which sets the local APIC's timer. Under KVM that is a VM exit. CPU 0 never stops its ticks, hence 20-50 ns there.
2. **Changing address space is the largest part between processes** (350-1300 ns). That covers the CR3 load with its PCID, `spec::entering` (K110, another program's branch predictions dropped), the debug registers and the I/O bitmap. Not yet split further.
3. **Choosing is 250-1000 ns.** That is several times sched-11's estimate of ~250, which was taken under the other CPU model.

## Tried, and taken back: idle CPUs stopping their ticks only after a whole tick

Because of point 1, an idle CPU was made to leave its tick running and stop it only once a tick had come while it idled, as Linux keeps the tick for a short idle. A CPU back within the tick would then not touch the timer at all.

- `ipcparts64-test`: no change (round trip 6241 and 6258 ns, against 6255 and 6243). A call's wake-ups are sync (K192, K199): the server runs on the caller's CPU, so the other CPU never bounces in and out of idle in this test. The resume cost came from the other switches averaged in.
- `schedbench64-test` (`TAAJ_CPU=host`), before and after:

| | before, 2 CPUs | after, 2 CPUs | before, 4 CPUs | after, 4 CPUs |
|---|---|---|---|---|
| hand-off, one way | 7489 ns | **14889 ns** | 6315 ns | **13646 ns** |
| wake-to-run, median | 40 µs | 37 µs | 39 µs | 41 µs |
| busy wake to another CPU / another idle, median | 40/67 µs | 41/71 µs | 39/91 µs | 40/75 µs |

- **The hand-off between two CPUs doubled, so the change was taken back.** Not proven why. The likely reading: with its tick still due, the idle CPU's expected sleep is short, so it chooses a lighter idle state, or is woken another way.

## Not done

- **Why a wake-up to another CPU costs ~40 µs** (busy) and 67-91 µs (idle) under KVM, against ~5 µs to the same CPU. That is K252's real gap, and it is the IPI to a halted vCPU and the host's wake of it, not `schedule`: K192's finding (polling did not help) stands. Next: measure the IPI's send to the target's first instruction, and Linux in the same VM, to compare like with like.
- The address-space part split further (CR3, `spec::entering`, debug registers, I/O bitmap).
- `wake_and_wait` as one step (sched-11's proposal): one lock instead of three. Worth it only for the ~140-480 ns of `policy.account`'s lock and the choosing, now measured.

## Testing note

- Measurement only: `ipcparts64-test` and `schedbench64-test` under `TAAJ_CPU=host`, with and without the temporary patches described. Nothing to test by hand: no code changed.
