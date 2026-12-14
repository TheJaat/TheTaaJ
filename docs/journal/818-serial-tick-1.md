# The clock goes before the serial port (serial-tick-1)

*Journal entry #818 · MaK-WSL, 2026-12-14. On `j95-flaky-2`. Found by the full test of that branch.*

## Why

`logspace64-test` failed twice in two full runs: the watchdog (K223) said CPU 0 had had no timer interrupt for over 10 s, and reset the machine. The first time another program had starved the laptop, and entry `j95-flaky-2` put it down to that. The second time the laptop was quiet.

## Bugs

1. **A flood of output keeps CPU 0 from its timer until the output ends.**
   - Evidence: both logs. CPU 0 without a tick for 12.3 s and for 16.8 s, each beginning in `logcheck flood` (1.5 MiB of lines) and ending as the watchdog's own words stopped the flood. In the second, CPU 0 was found in the interrupt handler itself (`isr_common`), over a thread that only waited. Both say `bytes of program output are missing here`: the queue had stayed full.
   - Cause: COM1's transmit interrupt had vector 0x22 and the timer 0x20. Of the interrupts waiting, the local APIC delivers the highest vector first, within one priority class too. `transmit_ready` writes 8 to 16 bytes, and an emulated port has room again at once, so the next interrupt waits before the handler ends. While anything is queued the timer is never the highest. At ~14 us a byte (entry 618) a queue of 64 KiB takes about a second, and a program that keeps it full makes that as long as it likes. A thread on CPU 0 hardly runs meanwhile.
   - Since `devices-irq-dma` (2026-12-03), which gave COM1 its interrupt. A real port at 115200 baud has room every 1.4 ms, so the timer gets its turn there.
   - Fix: COM1 has the lowest vector, 0x20, and the timer 0x22; an assertion at compile time keeps it so.
   - Proof: `logcheck flood 65536` (64 MiB of lines, no pauses) on two CPUs under KVM, eight boots at once, the kernel before and after, 16 boots each. The queue then stays full however fast the port is.

     | | before | after |
     |---|---|---|
     | Reset by the watchdog | 7 of 16 | 0 of 16 |
     | CPU 0's longest time without a tick, per boot | 6.3 to 10.7 s | under 0.25 s in 10 boots, 0.29 to 0.41 s in 6 |

     The short gaps that are left fit a host with 16 vCPUs on 16 CPUs; their cause was not looked for.
   - Tried first, and shows nothing: `logspace64-test`'s own boot 32 times each, 16 at once. All 64 passed. There the port kept up with the flood (72 bytes polled took 0.1 to 0.3 ms); in the two failures it was 10 to 40 times slower (2.8 and 4.0 ms), and the queue stayed full.

## Limits

- **In a flood services are still starved.** CPU 0's ticks come, but it spends most of its time writing to the port. In the 64 MiB flood init stopped services that "had not answered" in every boot: 30 to 50 times in the 9 boots that were not reset before, 3 to 30 times after. Only 2 of the 16 boots after the fix ended the flood in the 240 s given (5 of 16 before). So `logspace64-test` could still fail, for a service restarted, on a host whose port is very slow. A bounded share of each tick for the port would mend it: a change of its own, not done here.
- AArch64 has not shown it: its timer and its port have the same priority in the GIC, and QEMU's then gives the lower number first, the timer's.

## Full test

On TheJat-WSL, 2026-12-14, 12:26 to 13:30Z, of exactly this version (TheTaaJ 0a9746150a, TheKernel 0fb74a2086, TheBootloader 886e433d5d), entries 816 and 817 with it: `make test64 TEST_JOBS=12` passed, 276 parts, none failed and none tried twice. `cargo64-test`, `aarch64-rustc-test`, `aarch64-cargo-test`, `riscv64-disk-test`, `riscv64-pci-test` and `loongarch64-test` passed after it, each asked for by name. In `logspace64-test` a kernel line took 3 us on its own and 12 us behind 2 KiB queued.

## Testing note

- `make logspace64-test`. The watchdog's `KERNEL HUNG` or a long `CPU 0 had no tick for` in a flood of output is this.
