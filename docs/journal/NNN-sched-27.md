# K252: Linux beside TheTaaJ on the same QEMU, and the x2APIC by default (sched-27)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On main (e5643edf5). Item 4 of the night's list (the user's yes, 2026-12-16): "K252: the cross-CPU wake measured, a Linux guest in the same QEMU". sched-14 (entry 693) made the x2APIC switchable and left the measurement for a night that never ran it. This entry runs it, and acts on it as sched-14 said to.*

## Why

K252's question was why a thread woken onto a busy CPU took 28-42 µs, against "Linux's 2-7 µs on the same PC". That Linux number was from another setup: Linux on the host, not a guest. TheTaaJ runs in QEMU, where every interrupt between CPUs costs a VM exit, so the fair comparison is a Linux guest on the same QEMU.

## What is new

- **`tools/schedbench-linux/`** (`linux-guest.sh`, `init.c`): TheTaaJ's own `schedbench.c`, built for Linux (glibc, static, `-D_GNU_SOURCE` for `pthread_setaffinity_np`), as the only program of a Linux guest.
  - Same QEMU, same acceleration and CPU model (`TAAJ_CPU`), on 1, 2 and 4 CPUs, as `schedbench-test.sh` boots TheTaaJ.
  - As J115's smallfiles harness, the kernel is the host's own (on WSL, `C:\Program Files\WSL\tools\kernel`), and the initramfs is written by `tools/smallfiles/cpio.py`.
  - `init.c` puts PATH at the root, so schedbench's `posix_spawnp("schedbench")` finds itself as it does on TheTaaJ, then switches the machine off.
- **The x2APIC by default** wherever the CPU has one, as Linux does (`smp::apic_mode`, now returning the mode and why).
  - In order: no x2APIC → the xAPIC (TCG's `qemu64`, so TheJat-VM's boots are unchanged); the firmware left it on, or a CPU's id needs it → the x2APIC, whatever was asked; `apic=xapic` → the xAPIC (new: the way back for a PC whose x2APIC misbehaves); `apic=x2apic` → the x2APIC; the DMAR's X2APIC_OPT_OUT flag → the xAPIC (new; Linux honours it too); otherwise the x2APIC.
  - The DMAR's flags are read before the APICs are set up (`platform::read_x2apic_opt_out`; `vtd::Dmar::x2apic_opt_out`, flags bit 1).
  - A kernel feature `xapic`, beside `x2apic`, for boots with no command line (the BIOS loader): `make schedbench64-test KERNEL64_FEATURES=xapic` measures the old mode.
  - The boot log says the mode and why: `[apic] x2APIC mode: the CPU has one (apic=xapic for the xAPIC)`, `[apic] xAPIC mode: the firmware's DMAR opts out of the x2APIC`, `[apic] xAPIC mode: no x2APIC on this CPU`, ...

## The measurements

MaK-WSL, KVM, `TAAJ_CPU=host`, the same hour. These are schedbench's own lines, medians unless "worst". "Busy" means the woken thread's CPU runs a busy program; "idle" means it halts.

| | Linux 2 CPUs | Linux 4 CPUs | TheTaaJ xAPIC 2 | TheTaaJ xAPIC 4 | TheTaaJ x2APIC 2 | TheTaaJ x2APIC 4 |
|---|---|---|---|---|---|---|
| wake onto another busy CPU | 9 µs (worst 37) | 9 µs (worst 2781) | 43 µs (104) | 38 µs (88) | **21 µs (59)** | **22 µs (52)** |
| wake onto another idle CPU | 147 µs (750) | 131 µs (389) | 77 µs (301) | 122 µs (327) | 99 µs (297) | 126 µs (308) |
| wake on the same CPU | 0 µs (7) | 1 µs (8) | 4 µs (15) | 6 µs (7) | 4 µs (10) | 4 µs (8) |
| loaded wake, nice 0 | 10 µs (worst 3311) | 9 µs (1326) | 17 µs (49) | 18 µs (34) | **7 µs (14)** | **8 µs (52)** |
| handoff (mutex and condition, one way) | 12.5 µs | 11.4 µs | 9.1 µs | 9.1 µs | 5.4 µs | 8.9 µs |
| yield | 65 ns | 61 ns | 229 ns | 253 ns | 214 ns | 235 ns |
| spawn and wait | 426 µs | 431 µs | 2686 µs | 2717 µs | 2690 µs | 2700 µs |
| nanosleep of no time | 60 µs | 63 µs | 0.5 µs | 0.5 µs | 0.5 µs | 0.5 µs |

The kernel's own self-test of an idle CPU's wake was 97 µs (2 CPUs) and 102 µs (4) in xAPIC mode, and 94 µs and 152 µs in x2APIC mode. That is within its noise: an idle wake's time is the host waking a halted vCPU, the same in both modes.

What it says:
- **The busy cross-CPU wake halves with the x2APIC** (38-43 → 21-22 µs), and **the loaded wake falls to Linux's level or under it** (17-18 → 7-8 µs, Linux 9-10 µs). That is sched-14's condition for the default ("if the loaded wake falls clearly ... the default becomes the x2APIC"). In xAPIC mode, each interrupt to another CPU is an APIC-access exit through two hypervisors (KVM inside WSL2's Hyper-V). In x2APIC mode it is one WRMSR that KVM handles on its fast path.
- **Linux is still 2× faster onto a busy CPU** (9 against 21 µs). What is left is the busy CPU's switch after the interrupt: the per-part numbers of switch-measure-1 (`timer_resume_ticks` 0.2-3.2 µs, the address-space change 0.35-1.3 µs, the choice 0.25-1 µs), plus the return to user mode. That is the next K252 step, in the scheduler, not the APIC.
- **TheTaaJ's worst cases are far smaller than Linux's** (loaded wake worst 14-52 µs against 1326-3311 µs; busy wake worst 52-59 against 37-2781).
- **Waking an idle CPU is as fast as Linux's or faster** (77-126 µs against 131-147 µs).
- **Not K252's but worth noting:**
  - a spawn costs 6× Linux's (K212, already its own item);
  - a yield costs 3.5× (a system call into the kernel's scheduler, against Linux's `sched_yield` fast path);
  - Linux's nanosleep of no time costs 60 µs, from its 50 µs timer slack, where TheTaaJ answers at once (K254).

## Bugs

None found. The change was checked for these before it was made:
- **Interrupt remapping:** VT-d's entries use xAPIC destinations (EIME 0) and AMD-Vi's the 32-bit format. Both name CPUs by 8-bit ids, which an x2APIC still takes while every id is under 255 (as Linux runs the x2APIC without remapping). Checked by booting `iommu64-test` and `iommu64-amd-test` in x2APIC mode.
- **Logical destinations:** no part of the kernel uses the xAPIC's logical mode (LDR/DFR), whose x2APIC form differs. Every interrupt is sent physical.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The busy cross-CPU wake halved, the loaded wake at Linux's level, on every KVM boot |
| Safe | The firmware's opt-out honoured; `apic=xapic` as a way back; the x2APIC path is K7's, booted since sched-14 by smp64 and protect64 |
| Microkernel | Nothing moves into or out of the kernel |
| Portable | x86 only. TCG's `qemu64` (no x2APIC) keeps the xAPIC, so the other laptop's boots are as before |

## Not done

- **The busy CPU's switch after the interrupt** (Linux 9 µs, TheTaaJ 21 µs): the next K252 step.
- **A hibernated image resumed in another mode** (made in x2APIC mode, resumed with `apic=xapic`, or the other way): the resumed kernel would think the APIC is in the image's mode. Both boots choose the same mode unless the command line differs between them. It should be checked, with K245's resume, before `apic=xapic` is offered in a boot menu.
- **A real PC** (K1-K4): an x2APIC from the firmware's xAPIC on real hardware has not been booted by TheTaaJ.

## Testing note

- Host: the kernel's 643 tests (`cargo test --lib --target x86_64-unknown-linux-gnu`). `smp::the_x2apic_by_default_with_the_ways_back` is new, and `vtd`'s QEMU test now reads the opt-out flag. `cargo check` passes for x86_64 plain and with `--features xapic`.
- Boots (KVM, x2APIC now the default): smp64 (2, 4 and 20 CPUs), protect64, iommu64, iommu64-amd, suspend64, hibernate64, hibernate-user64, boot64, boot64-uefi, audio64, usb64. Under TCG: smp64 (the xAPIC: `qemu64` has no x2APIC).
- The measurements above: `tools/schedbench-linux/linux-guest.sh` with `TAAJ_CPU=host`, and `make schedbench64-test TAAJ_CPU=host` with `KERNEL64_FEATURES=x2apic` (then the xAPIC's plain default) and without.
- By hand: the boot log's `[apic]` line says the mode and why. `apic=xapic` in a UEFI menu entry gives `[apic] xAPIC mode: asked for (apic=xapic, or built with xapic)`.
