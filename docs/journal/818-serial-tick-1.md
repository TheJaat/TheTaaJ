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
   - Proof: PROOF

## Limits

- In a flood CPU 0 still spends most of its time writing to the port: its ticks come, but its threads get little of it. Other CPUs take threads that wait. A share of each tick for the port would bound it; not done here.
- AArch64 has not shown it: its timer and its port have the same priority in the GIC, and QEMU's then gives the lower number first, the timer's.

## Testing note

- `make logspace64-test`. The watchdog's `KERNEL HUNG` or a long `CPU 0 had no tick for` in a flood of output is this.
