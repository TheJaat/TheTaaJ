# K252: KVM's paravirtual IPI measured - no faster than the command register here (pv-ipi-1, journal only)

*Journal entry #939 · MaK-WSL/sched, 2026-12-17. On `sched-28`. sched-28 left a busy wake at 16-17 µs against a Linux guest's 9 µs on the same QEMU. Its largest step was the interrupt's flight (POKE → POKED, about 9 µs): the waker's write to the x2APIC's command register (a VM exit), plus KVM interrupting the target vCPU. It asked for KVM's paravirtual IPI (`KVM_HC_SEND_IPI`, a hypercall) to be measured before being built, since a hypercall is a VM exit too. Measured here; not built.*

## How it was measured (throw-away, taken out)

- **The kernel:** `apic::send` made a `vmcall` with `rax` = 10 (KVM_HC_SEND_IPI), `rbx`/`rcx` = the bitmap, `rdx` = its lowest APIC id, `rsi` = the command's low half. It fell back to the register if KVM said no. It was used only in a kernel built with `TAAJ_PV_IPI=1`, and when CPUID 0x4000_0001 offered bit 11 (KVM_FEATURE_PV_SEND_IPI).
  - `rbx` is LLVM's, so it was swapped in and out around the `vmcall`.
  - `poke` timed each send with the TSC and logged the mean of every 4,096.
- **QEMU doesn't offer the paravirtual IPI on its default CPU model**, unlike the paravirtual end of interrupt. Both kernels ran on `qemu64,kvm-pv-ipi=on`, so the only difference was the path. Each boot's log said which path was on.
- **The runs:** sched-28's `wakeparts-test.sh` (2 and 4 CPUs, KVM), three rounds, the two kernels interleaved.

## Results

Medians in ns, from wakeparts' table, busy target:

| | ICR, 2 CPUs | PV, 2 CPUs | ICR, 4 CPUs | PV, 4 CPUs |
|---|---|---|---|---|
| the interrupt's flight | 8464 / 8257 / 8174 | 8281 / 8043 / 8727 | 8169 / 8203 / 8494 | 8406 / 8221 / 8611 |
| the whole wake | 15349 / 15450 / 15114 | 15755 / 15384 / 17292 | 16898 / 16156 / 17546 | 16388 / 15720 / 17083 |
| schedbench, not traced, µs | 15 / 18 / 15 | 15 / 16 / 18 | 18 / 19 / 15 | 19 / 16 / 17 |

The sender's own cost per send, as the mean of each 4,096, over all the boots:
- ICR: 11,369-32,408 cycles;
- PV: 11,208-33,939 cycles.

That is 4-12 µs at this guest's 2.9 GHz.

- **No difference beyond the noise.** On this machine both paths are a VM exit of the same cost.
- **The sender pays about 4 µs a send** whichever path it takes: about half the flight. The rest is KVM getting the interrupt into the busy vCPU.
- This host is nested: WSL2's kernel runs KVM inside Hyper-V. Each exit first goes to Hyper-V, which hands it to KVM. Both WSL machines are nested the same way, and TheJat-VM (VMware) has no KVM. Where KVM runs on the metal, an exit costs a fraction of this: the flight could be far shorter there, and the two paths could differ. Telling that needs a real PC with Linux and KVM.

## What it means for K252

- The paravirtual IPI is not built: no gain here, and code paid for at every send.
- The Linux guest's 9 µs on the same QEMU pays the same exit, so the gap is not in the send. What sched-28 did not take apart is what remains: how the Linux guest's woken thread gets there sooner after the interrupt. That is the next step for K252: the same split for the Linux guest (tools/schedbench-linux, sched-27), with ftrace's `sched_wakeup` → `sched_switch` and the IPI's entry, to compare step by step.
- One thing to try from these numbers: a wake whose target CPU is busy and has a tick due very soon could skip the IPI, letting the tick pick the thread up. That trades latency for exits, so it's only for the saver profile, if ever. Not taken further.

## Bugs

None found. This is a journal-only measurement; the throw-away code was taken out.

## Testing note

- Measurement only; the code was taken out. `wakeparts-test.sh` run by hand with `TAAJ_ACCEL=kvm TAAJ_CPU=qemu64,kvm-pv-ipi=on`, on ISOs built from `sched-28` with and without `TAAJ_PV_IPI=1`, three rounds interleaved. Every run passed its own checks.
