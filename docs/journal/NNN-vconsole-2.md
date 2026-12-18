# The log on a virtio console: the driver and the kernel's handover (vconsole-2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K280, the user's yes of 12-18: "build the virtio console for the log"). On main (85e38ce33, TheKernel de6d596). The first two of K280's five parts; logd's writer, init's wiring and the boot scripts' device are TheJat-WSL's (mails 372-374).*

## Why

Taking apart schedbench's 260 µs "init and kernel" step (mail 372) found the parent of a spawn waiting ~160 µs in three starts of five, on 2 CPUs, behind the CPU init runs on - which was busy in DEBUG_WRITE. Under KVM every byte on COM1 is an `outb` exit, ~26 000 cycles (~9 µs) nested; the driver is already as small as it can be (one `outb` a byte, the FIFO's 16). A transmit interrupt writing ~14 bytes holds the console lock with interrupts off for ~125 µs, and a program's start, with its ~100 bytes of log, costs ~0.9 ms of CPU. The serial port cannot be made cheaper; the bytes can go elsewhere. A virtio console takes a whole buffer per notify: one exit for a batch of lines.

The design was settled in vconsole-1 (80b8d6782, K280): a user-space driver, as every PCI driver here; the log service writes the console; COM1 keeps the kernel's early lines and its stops.

## What changed

**The driver** (`user/src/bin/vconsole.rs`, TheTaaJ; `virtio::console`):
- Modern PCI (`virtio-serial-pci`, 0x1af4:0x1003 transitional, 0x1043 modern); one port (MULTIPORT not accepted), queue 1 - the device's output - only. No features, no interrupt: the host takes a buffer at once, so a buffer given back is found free at the next write; with all eight held it polls for one, three seconds at most, then drops the message and says how many it dropped.
- Eight buffers of 16 KiB (a message, `abi::MESSAGE_MAX`), after a two-page queue: 34 pages of DMA memory. Each message from its channel goes into one buffer; every message already waiting is taken too, and the device told once for the batch.
- `virtio::console::Slots`: which buffers the device holds, by the head descriptor `Queue::submit` returned; a head given back that was never given - or given back twice - is refused, not trusted (host test `console_slots_are_free_until_the_device_gives_them_back`).
- Not wired yet: `devices::Kind::Console` makes init's device `match` non-exhaustive, and init is TheJat-WSL's (mail 374).

**The handover** (TheKernel: `abi`, `kernel64/src/console.rs`, `logtap.rs`, `syscall.rs`, `ipc.rs`):
- `CONSOLE_HANDOVER` (system call 98), `console_handover(ring, op, at)`. The right is a handle to the system log's ring - the memory the kernel gives init as "log", which init already hands to logd. No new right, no new grant. `logtap` keeps the ring object's address; `ipc::is_log_ring` compares a handle's memory object with it (a duplicate is the same `Arc`). Any other handle: AccessDenied.
- **TAKE**: kernel and program lines go only into the ring from then on. The call returns once COM1's queue and FIFO are empty (ten seconds at most, then the rest is written polled), with the ring place where COM1 stopped. The log service writes the ring from there (`abi::log::Reader::starting_at`): no line twice, and COM1's last bytes cannot land after the log service's first.
- **CARRIED, at**: the log service has written up to `at` (`Reader::place`). Also the heartbeat.
- **Taken back**: when console text has been owed - in the ring past the place last carried - for a second with no CARRIED (`abi::console_handover::SILENCE_TICKS`), the next tick takes the console back: the ring from that place replayed into COM1's queue (as much as it holds), then a line saying so, then everything as before. The clock is "owed since", not "last CARRIED": a log service with nothing to carry says nothing, and the first line after an hour's quiet must not find it an hour late.
- A stop (`break_lock`) and a deliberate halt, reset or power off (`drain`) take it back too, replaying the last 16 KiB not carried, polled, before their own words. A machine's last lines are never only in memory. The replay reads the ring without its lock (`logtap::replay`, lock-free by the ring's protocol): the stopping CPU may hold that lock for ever. It allocates nothing.
- Programs' text now goes into the ring *with* the console lock held (it was just after). Every piece meant for the console then reaches the ring in the order it reaches COM1's queue, so TAKE's place - the ring's end read under the lock - parts exactly what COM1 wrote from what it did not. A copy into memory; the lock is held a few hundred nanoseconds longer.

What the console looks like after a take-back: pieces from several writers are replayed in the ring's order, without the line merging COM1's queue does (`logmerge`); two programs writing half lines at once may interleave there.

## Bugs

1. **(Found in review, never run) A long TAKE would have been taken back at once.** Lines written while TAKE waited for COM1 set the "owed since" clock; with a wait over a second, the first tick after it would find them owed for over a second and take the console back before the log service had been told where to start. Fix: when TAKE finishes, anything owed is owed from then (`handover_take`). Proof: by reading - the take-back needs WATCHING, set in the same locked step that restarts the clock.

2. **(Found in review, never run) A halt during TAKE's wait left the console "watched" but not handed.** `drain` takes the console back; a TAKE still waiting for COM1 then set WATCHING regardless, a state no path expects (CARRIED refused it, but a later TAKE would have been watched while still draining). Fix: TAKE sets WATCHING, in its last locked step, only if the console is still handed. Proof: by reading - HANDED is changed only with QUEUE held, and that step holds it.

## Tests

- Host: `virtio` 41 pass (the slots test new); `abi` 86 pass (`a_reader_started_at_a_place_reads_from_it_and_says_where_it_is` new; `last_is_the_highest_call_number` holds with call 98).
- `cargo check`: the kernel for x86_64, AArch64, LoongArch64 (RISC-V needs `build/c-riscv64`, checked in the round); vconsole for x86_64 and AArch64, no clippy warnings of its own.
- `escape`: every handle a sandboxed program holds or makes up is refused TAKE and CARRIED; its own memory is refused as AccessDenied, not as a bad handle.
- Round 35 (KVM, MaK-WSL, TheTaaJ 4c10acea / TheKernel 21dffbe - before bug 2's fix, which is in TAKE's path only, never called by these tests): all passed - escape64 79 s, log64 54 s, crash64 26 s, power64 27 s, boot64 611 s, aarch64 202 s. The console is unchanged while nobody takes it.

## Testing note

Nothing takes the console until logd calls TAKE (TheJat-WSL's part): until then the serial line is as before, and boot64/aarch64 are the check. The handover's own proof - lines once, in order, the take-back line when logd is stopped, schedbench's spawn without the ~160 µs stalls - comes with logd's writer and the boot scripts' `virtconsole`.
