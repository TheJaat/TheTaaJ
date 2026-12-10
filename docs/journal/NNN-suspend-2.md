# Suspend with every CPU: the others parked and started again (suspend-2: K18)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `suspend-1`. The user chose option (B) (the coordinator, 2026-12-10): park the other CPUs before the sleep and bring them back after the wake through the existing AP start path, leaving the scheduler's per-CPU state valid. Track A owns the scheduler and the SMP code, so every hunk in those files is listed below and was announced. Developed and host-tested by day; the boot tests are tonight's.*

## Why

suspend-1 refused to suspend with more than one CPU. Every real laptop has more than one.

## The design

Each other CPU stops in a known place with its state saved, and comes back to exactly that place. The thread it was running then goes on as if it had only been interrupted, which is all that happened from the scheduler's point of view. Nothing in the scheduler changes.

- **Parking:**
  - The boot CPU first sends every IOAPIC entry to itself (`platform::route_all_to`).
  - It then sends PARK_VECTOR (0xF2) to each other CPU.
  - Each handles it in `suspend::park_here`, with interrupts off, so it holds no IrqLock. It saves its state with `hibernate::save_into` into a context of its own; PAT is saved too, since S3 resets it.
  - It then writes back its caches, marks itself in `PARKED_SET`, and halts with interrupts off.
  - The boot CPU waits at most 1 s. A CPU that does not stop may be waiting, with its interrupts off, for the boot CPU, whose interrupts are off too (a TLB flush, for example). In that case exactly the CPUs that did stop are started again, the routes are put back, and SUSPEND returns InvalidArgument. The machine stays up and nothing is lost. INIT is never sent to a CPU that is still running.
- **The wake:** the firmware wakes only the boot CPU, which goes on as in suspend-1. Then, for each parked CPU, one after another:
  1. The trampoline's fields are set: entry `s3_ap_wake`, the CPU's context as the argument, and the shared wake stack.
  2. The boot CPU sends INIT-SIPI, exactly as `smp::start` does at boot.
  3. `s3_ap_wake` loads CR0, CR4 and XCR0 (the same on every CPU) and jumps to `context_resume`. That puts back CR3, the GDT and TSS, the IDT, the MSRs (GS bases, LSTAR, and PAT among them) and the FPU state, and `save_into` returns RESUMED in `park_here`.
  4. **The TSC handshake:** S3 reset every counter. The CPU asks, the boot CPU answers with its own counter, and the CPU writes that value at once. The skew is a cache line's transfer (well under a microsecond); the counters were synchronised by the reset at boot before.
  5. The CPU turns its local APIC and timer on, then returns from the interrupt.
  6. The boot CPU puts the IOAPIC entries back where they were, and logs `[acpi] suspend: N of M other CPUs parked and started again`.
- **Which CPU suspends:** the firmware wakes the boot CPU, so the state it resumes must be the boot CPU's own. SUSPEND therefore moves the calling thread to CPU 0 (`threads::set_affinity(me, 1)`, then yields until it is there, at most 100 times), suspends, and gives the thread its affinity back. `sleep` checks that it is running on CPU 0.
- **hibernate.rs:** `hibernate_save` takes the context to save into (rdx), and `context_resume` resumes any context (rsi). `hibernate_resume` is now `context_resume` with hibernation's own context, so hibernation is unchanged.

## The hunks in Track A's files (announced to the coordinator for Track A)

- `kernel64/src/arch/x86_64/platform.rs`:
  1. `PARK_VECTOR` = 0xF2 (after TLB_VECTOR);
  2. the PARK_VECTOR arm in `handle_interrupt` (EOI, then `suspend::park_here()`);
  3. `rearm_after_sleep` split in two. A new `rearm_this_cpu` turns on the local APIC and starts the timer, and the IOAPIC part moves to `restore_routes`;
  4. new `route_all_to(apic_id)` and `restore_routes(saved)`;
  5. `save_for_sleep` (from suspend-1).
- `kernel64/src/arch/x86_64/smp.rs`: only `wake_trampoline` (from suspend-1), which copies the trampoline to the low page with a given entry, argument and stack. Nothing in `start`, `ap_main` or the CPU numbering changed. `apic_id_of` (already public) is used.
- `threads.rs`, `sched.rs`: **no change**. SUSPEND uses the public `threads::current`, `scheduling`, `set_affinity` and `yield_now`.

## What changed

- TheKernel:
  - `arch/x86_64/suspend.rs`: parking, `s3_ap_wake`, `unpark`, the TSC handshake, and `sleep` on CPU 0 with parking around it;
  - `hibernate.rs`: `save_into`, `context_resume` and `Context::new`;
  - `platform.rs` as listed above;
  - `power.rs`: the move to CPU 0, and the 1-CPU refusal removed;
  - `abi`: SUSPEND's description;
  - `suspend-test.sh`: boot 3, with 4 CPUs.
- TheTaaJ: this journal, and the kernel pointer.

## How I checked it

- Host tests: kernel64 350 pass, abi 62 pass.
- Builds: `make iso64` builds, and so does the AArch64 kernel.
- No boot by day. The parking runs only on real or emulated hardware, so tonight's boot 3 is its test.

## Bugs

1. **The IOAPIC lock would have been taken twice** (found while writing it). The first `route_all_to` called `save_for_sleep()` while holding `IO_APICS`'s lock, and that function takes the same lock: the boot CPU would have deadlocked with interrupts off. *Fix:* the entries are read through the lock already held (`io.entries()`). *Proof:* by reading the code. Tonight's boot 3 exercises it.
2. **A timed-out park would have left CPUs halted for good** (found while writing it). The first draft could not tell which CPUs had stopped, so it either sent INIT to all of them (which resets a running CPU mid-thread) or left them all halted. *Fix:* `PARKED_SET`. Each CPU marks itself before it halts, and only the marked CPUs are started again.

## What is still missing

- **Interrupts arriving while the others are parked.** An MSI aimed at a parked CPU in that short window stays pending in its APIC, which INIT then clears. The devices are quiet by then, and their drivers are restarted after the wake anyway.
- **SPEC_CTRL and the other per-CPU MSRs** that the kernel may set are not saved for parked CPUs. Only the hibernation set and PAT are saved.
- **s2idle** is not needed on the machines tested: S3 now works with every CPU.
- **Decision 2** (the passphrase for hibernate on lid close) still waits for the user. It is logged, as in suspend-1.

## Testing note

**Boot tests: for the night:**

1. `make suspend64-test`, now 3 boots:
   - boots 1 and 2 as in suspend-1, with one CPU;
   - **boot 3, with 4 CPUs:** `suspend`, then `system_wakeup`. It checks:
     - `[acpi] suspend: 3 of 3 other CPUs parked and started again`;
     - `uptime` reports 4 CPUs and has gone on by at least the time asleep;
     - `threadcheck` passes, with its threads on every CPU;
     - a file is written and read;
     - `ping 10.0.2.2` answers.
2. Also `make hibernate64-test`, because `hibernate_save`'s registers changed; plus `make smp64-test`, `make thread64-test` and `make power64-test`.
