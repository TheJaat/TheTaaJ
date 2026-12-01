# Programs' output on a busy AArch64 machine, no longer 3200 bytes a second

*Journal entry #263 · a step, MaK-WSL/devices' K22 (its part that needs no interrupt). K79, K27 and K80, planned for the same branch, are not built: see the end. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

Programs' output waits in the kernel's queue (`console`). Two things write it out:
- an idle CPU, in its idle loop, a chunk at a time until the queue is empty;
- CPU 0's timer tick, 32 bytes (`TICK_CHUNK`). On a machine with no idle CPU this is the only writer: 32 bytes 100 times a second, 3200 bytes a second.

The limit was chosen for a real line at 115200 baud, which carries 115 bytes a tick: a tick never waits on the line for long. QEMU's line takes each byte at once, so there the limit is only the kernel's. A busy AArch64 machine wrote its programs' output slowly, and dropped what overflowed ("[log] N bytes of program output are missing").

K22 asks for a transmit interrupt: the port says when it has room, and is filled then. That part is not built (below).

## What changed

**The tick writes more while the port's own queue is empty** (`console::write_on_tick`, `TICK_MORE`).
- After its 32 bytes, the tick goes on a chunk (16 bytes, 32 with every "\n" a "\r\n") at a time, up to 1024 bytes, while `arch::console_empty()` says the port could take a chunk without waiting.
- **AArch64:** the PL011's "transmit FIFO empty" flag (FR bit 7; `pl011::transmit_empty`). Its queue holds 32 bytes. Under QEMU it is always empty, so a tick writes up to 1 KiB: about 100 KB a second.
- **On a real line** the queue is empty again only once 32 bytes are out (2.8 ms). The tick finds it so rarely and writes about what it did, and never waits.
- **x86:** `console_empty` says no, and the tick is as it was. The PC's 16550 has the same question to ask (LSR's "transmitter empty"); it was left for when it is measured there.

## Bugs

None found.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree; KVM for the PC boots, AArch64 emulated):

| Test | Result |
|---|---|
| `aarch64-test` | all passed: every AArch64 boot, its serial output now written while the transmitter is empty, not 32 bytes a tick |
| `aarch64-keys-test` | passed: typing at the serial port, with a program computing |
| `boot64-test` (with `smp64-test`) | passed: the PC unchanged (`console_empty` is false there) |

A full `make test64` has not been run on this branch.

## What is still missing

- **K22's transmit interrupt.** The PL011 has one interrupt line for receiving and sending. The receiving side belongs to the user-space `serial` driver: it is given the interrupt, and it writes the port's interrupt mask itself. The kernel taking the sending side means sharing that line, and that register, between the kernel and a driver it may restart. That needs its own design (the kernel keeps the mask and the driver asks it, or the driver does the writing too), and the line's real speed to test it on (K1-K4).
- **K79, several interrupt vectors and queues per device (MSI-X): not built.** It comes with NVMe's several queues (K8's rest, K10), which are not built either.
- **K27, an IOMMU (VT-d, AMD-Vi, SMMU): not built.** It is the size "L", and a mistake in it stops every device's DMA. It needs a step of its own: QEMU's `intel-iommu` device, and boot tests for each driver under it.
- **K80, DMA into a program's own memory: not built.** It waits for K27, which keeps it safe.

## Testing note

```
make aarch64-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/*.log` | the same output as before; on a busy machine it comes out sooner |

Automated: the AArch64 boot tests (`make test64`).
