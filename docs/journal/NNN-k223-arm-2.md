# k223-arm-2 (K223): k223-arm-1's review - PMR before a CPU is set up, the dump and switched-off CPUs, the watchdog's report without the allocator

*Journal entry · MaK-WSL, 2026-12-25. On k223-arm-1 (TheTaaJ 75aec6a1b, TheKernel 35ec7d6), which is not merged; this branch is meant to be merged with it or after it. TheKernel k223-arm-2: `arch/aarch64/{smp.rs, pnmi.rs, mod.rs, gic.rs}`, `gic.rs` (`CLEAR_PENDING`, `CLEARED_AT_START`, host-tested), `dump.rs`, `threads.rs`, `backtrace.rs`. TheTaaJ: this entry, k223-arm-1's journal (its correctness point 10), K223's row.*

## Why

TheJat-WSL reviewed k223-arm-1 by reading, and sent four points: two to fix, two to check.

1. **Fix:** a CPU that loses the STARTING race calls `halt_forever` before its GIC is set up, and with pseudo-NMIs on that touches ICC_PMR_EL1.
2. **Check:** the stop is now an NMI, so it halts CPUs that may hold locks. Does anything after `stop_other_cpus` take one?
3. **Fix:** `nmi_others_for_dump` asks CPUs switched off by K256.
4. **Check:** a frame walk that faults inside the NMI. Is AArch64 guarded as x86 is?

## Bugs

### 1. A CPU could touch ICC_PMR_EL1 before its GIC system registers were on

- **Evidence:** TheJat-WSL's review. In `secondary_main`, a CPU that loses the STARTING race (the boot CPU gave up waiting for it) calls `halt_forever()` before `vectors::init()` and `gic::init_here()`.
  - With pseudo-NMIs on, `halt_forever` starts with `disable_interrupts`, which writes ICC_PMR_EL1.
  - On a real GICv3 that access is UNDEFINED, or traps to EL2, while the CPU's ICC_SRE_EL1.SRE is clear. Its VBAR_EL1 is not yet the kernel's, so the exception goes nowhere useful.
  - QEMU and KVM give every CPU SRE set from the start, so no boot can show it.
- **The other ways to the same access**, found by reading every path from `secondary_start` to `gic::init_here`:
  - **Any panic or fault there.** The panic's `kprintln` takes the console's lock, and that masks by PMR. A fault after `vectors::init` reaches `exception`, which reads PMR on the way in and would fault again on the read, over and over.
  - **The K256 bring-back.** A CPU switched on again starts at `secondary_start` with its registers reset by the firmware: the same path, so the same exposure.
  - **Not reachable:** an interrupt or an NMI. PSTATE's masks are all set (`daifset #0xf`), and nothing is enabled at the redistributor until `init_here`.
  - **The steps in between take no lock:** `debugregs::init_this_cpu`, `id_registers::note_this_cpu` (a compare-exchange loop), `enable_pan`, `low_half_off`.
  - **Not exposed: the boot CPU.** `pnmi::on()` is false until `decide`, which runs after `gic::init` set SRE there. The other CPUs are started after `decide` (main.rs: `init_interrupts` before `smp::start`), so `on()` does not change under a starting CPU.
- **Cause:** k223-arm-1 made every mask go through PMR once `pnmi::on()`, a global flag. It did not check that each CPU could reach PMR when that flag was read.
- **Fix:**
  - **The race's loser** stops by the new `halt_unready`: `msr daifset, #0xf`, then a `wfi` loop. It never touches PMR or the GIC. This is the review's suggestion, and it suits a CPU the kernel has given up on: it should touch nothing.
  - **The winner** sets ICC_SRE_EL1.SRE first (`pnmi::system_registers_here`), before its vectors and before anything that can mask. From there on PMR is reachable on that CPU, so any panic or fault can mask as it does on every other CPU. A CPU switched on again (K256) runs the same lines.
    - Only that CPU's own register; the GIC is untouched until `init_here`.
    - The order is Linux's: its secondary CPUs write PMR (`local_daif_restore`) before the GIC driver's per-CPU setup. EL2's ICC_SRE_EL2.Enable was set on the way down (`leave_el2`).
    - Nothing without pseudo-NMIs (a GICv2 may not have the register at all).
- **Proof:**
  - By reading: the only PMR accesses before `init_here` are now after `system_registers_here`, and the loser's path has none.
  - The boots still pass with the new order (Tests): every GICv3 boot in `aarch64-test` starts its CPUs through it, the K256 off-and-on self-test included.
  - No boot can show the old failure, since QEMU's SRE is always set. This is the gap the review named.

### 2. The state dump asked CPUs that were switched off, and waited for them

- **Evidence:** TheJat-WSL's review. `nmi_others_for_dump` sent SGI 2 to every started CPU, those switched off by K256 included. By reading, it does two kinds of harm:
  - **A request left pending.** An SGI sent as a CPU switches itself off stays pending in its redistributor. `wake_v3` disabled the CPU's private interrupts as it came back, but did not clear their pending state. So the request is taken as soon as `enable_software_interrupts` turns the dump's SGI on again. At that point the CPU answers a dump long over, or another dump that did not ask it.
  - **A false lead in a hang's report.** `dump_for` waited for every CPU's slot, so it spun the whole WAIT_SPINS for a CPU that could never answer. It then said `did not answer (its interrupts may be blocked even to an NMI, or it is stopped)` - in the watchdog's own report.
- **Cause:** k223-arm-1 copied the CPU loop of `stop_others`, which predates K256's switching off. A stop that reaches no switched-off CPU is harmless; a dump that waits for one is not.
- **Fix:**
  - **AArch64's `nmi_others_for_dump`** asks only `threads::to_ask(...)`: the started CPUs less this one and any that is `Off`. That is the set TLB shootdowns already use (`hotplug::Cpus::to_ask`, host-tested).
  - **`dump_for`** waits for none that is off, and says `[dump] CPU n: switched off (K256), not asked` for them. That is accurate without pseudo-NMIs too. The PC's CPUs are never switched off, so x86's dump is unchanged.
  - **`wake_v3` clears the dump's pending SGI** (the redistributor's ICPENDR0, `CLEAR_PENDING` 0x280, with `gic::CLEARED_AT_START`). This covers a request sent in the moment before the CPU said it was `Off`.
    - Only the dump's is cleared. A stop must still reach a CPU that comes back while the kernel stops. One extra look at the queue (the poke) is harmless, and a starting CPU looks anyway.
- **Proof:**
  - **Host test** `gic::tests::a_starting_cpu_forgets_only_a_dump_request`, with three hand mutations, each caught:
    - the stop's bit in place of the dump's;
    - the poke's bit added;
    - ICPENDR0 at 0x200 (the set-pending register) in place of 0x280.
  - `hotplug`'s tests already hold `to_ask` and `off()` (`only_the_ones_switched_off_are_left_out`, `a_shootdown_waits_for_no_cpu_that_is_off`).
  - **The boots** (Tests): `aarch64-test`'s K256 self-test switches a CPU off and on again with the clear in its path; `aarch64-hang-test`'s dumps are unchanged.
  - **Not booted:** a dump taken while a CPU is off. No test takes one, and a self-test that did would print a whole dump into every full boot.

### 3. The watchdog's report allocated, in an NMI, on a CPU that may hold the allocator's lock

Found while checking review point 2 (below).

- **Evidence:** by reading. `hung_in_nmi` and `dump_for` named addresses with `backtrace::name`, which returned an `alloc::format!` String. They named each CPU's thread with `threads::running_on`, another String.
  - `hung_in_nmi` runs inside the watchdog's NMI on the hung CPU itself, which may have hung inside the allocator.
  - On AArch64 the allocator's locks (`IrqLock`: the CPU's magazines, the heap) mask by PMR now, and the NMI comes through PMR. So the NMI can arrive with this CPU holding its own allocator lock.
  - In that case the first `name()` waited for that lock for ever. No `[watchdog] CPU n was at` line, no dump, no reset - only the hardware watchdog, if there is one.
  - x86's NMI watchdog has had the same exposure since nmi-watchdog-1; k223-arm-1 brought it to AArch64.
- **Fix:** `backtrace::name` returns `Named` and `running_on` returns `RunningOn`. Both are written straight into the line with `{}`, and nothing is allocated. Their text is byte for byte as before.
- **Proof:**
  - The builds below.
  - `aarch64-hang-test`'s checks match those lines (`hang_here` in the dump, the reporter's `was at` line) and still pass (Tests).
- **Not done:** the thread list at the end of the dump (`threads::report_all`) still collects into a `Vec` and takes the scheduler's per-thread locks. It already gives up on the thread table's lock after a bounded wait. Making the whole list allocation-free and lock-free is a change to K222's dump on both architectures, so it is left for its own step (What is still missing). The lines that matter most - where each CPU was - come before it.

## Checked and found safe

### Review point 2: the stop NMI halts CPUs that may hold locks

Every AArch64 path that calls `stop_other_cpus`, and everything after it:

| After `stop_other_cpus` | Locks |
|---|---|
| `console::break_lock` | breaks the console's lock (bounded wait, then `force_unlock`), as on x86 |
| `kprintln` while stopping | the console's lock, just broken; `pl011::write_bytes` polls the port without a lock; `logtap::last_words` writes the crash record without one |
| `backtrace::report` (panic, fatal exception) | `threads::current_for_report` (no lock, by design); `symbols::walk` with `mm::may_read_stack` (arithmetic); the symbol table (read-only) |
| `logtap::to_firmware` (panic, `halt_forever`) | a `DONE` flag; `crashrecord` on the reserved area; `efi::set_variable`, guarded by its `BUSY` flag (a halted CPU inside SetVariable leaves it set, and the call is refused, not waited for) |
| `watchdog::reset_soon`, `reset_now_if_no_hardware` (the watchdog's report) | atomics and the SBSA frame's registers; nothing on AArch64 |
| `smp::stop_others` → `gic::send` | a barrier and ICC_SGI1R_EL1 |
| `halt_forever` | `disable_interrupts`, `daifset`, `wfi` |
| the vectors' fatal report, `stack_ran_out` | `vector_name`, `Syndrome`, `mm::kernel_layout`, `is_stack_guard`: arithmetic |

- **Nothing allocates after the stop.** The `{info}` of a panic is formatted straight to the console.
- **The x86 NMI stop path makes the same choices**: `break_lock`, the lock-free crash record, `current_for_report`'s no-lock read. AArch64 shares all of them, so there was no try-lock to add.
- **What the check did find** is before the stop: the watchdog's report allocating in the NMI (bug 3).

### Review point 4: a frame walk that faults inside the NMI

- **AArch64 walks with the same code and guard as x86:**
  - `dump::record` (shared) calls `kernel64::symbols::walk`. That reads a frame record only when `mm::may_read_stack(from, to)` and `(from, to + 8)` allow it: both words on one thread's stack above its guard page (a stack in use is mapped whole), or both in the kernel image's data (the boot stack), not in its guard page.
  - The walk also stops at a record that is not above the last one, or is misaligned.
- **Nothing extra is needed for AArch64:**
  - A program's frames are never walked. `nmi_one` gives ring 3 for SPSR's M[3:0] = 0 (EL0t, and AArch32 user mode 0b10000 too), and `record` walks only ring 0.
  - The NMI's x29 is always the kernel's. A pseudo-NMI is taken only with PSTATE.I clear, which the vectors keep set until the handler (or the way out) has saved everything. So x29 is never a program's frame pointer just taken over at entry.
  - The watchdog's own NMI walks from its own frame (`record(me, ...)` with `arch::frame_pointer()`). That is on the stack it was taken on: the interrupted thread's, since AArch64 takes the exception on SP_EL1.
- **The same as x86:** if a walk faulted anyway, the fault would be a fatal kernel exception, reported and stopped - not a silent hang. That is true on both architectures; neither has a fault fixup for the walk.

## Tests

Only what ran, on MaK-WSL (WSL2; AArch64 always TCG). Each boot ran under `flock /tmp/taaj-test64.lock`, one at a time.

### Host tests and builds

- **kernel64's host tests** (`cargo test --lib`): 783 passed, 0 failed, 3 ignored (k223-arm-1's 782 and the new `gic` test).
- **Hand mutations:** bug 2's three, each caught by `a_starting_cpu_forgets_only_a_dump_request`. The file was put back by copy and touched (k223-arm-1's bug 4); `gic::tests` passed after.
- **`cargo check --release`, no warnings:** AArch64 plain and `fault-hang-all`; x86_64 plain and `fault-hang-all`; RISC-V; LoongArch64 (`dump.rs`, `threads.rs` and `backtrace.rs` are shared).
- **`make kernel-aarch64`:** no warnings (the AArch64 programs and the kernel, 1578 functions in its symbol table).

### Boots

| Test | Result |
|---|---|
| `aarch64-test` | **passed**, first run |
| `aarch64-hang-test` | **passed**, first run |

- **aarch64-test:**
  - 8 boots with pseudo-NMIs (`[irq] pseudo-NMIs: interrupts off by priority`), each CPU now setting SRE before its vectors.
  - `smp4-v3`: `[smp] CPU 3 awake again (K256)` and `[selftest] CPU 3 taken offline and back (K256): switched off by the firmware (PSCI CPU_OFF) and started again; ...` - the bring-back through `system_registers_here` and the pending dump request cleared.
- **aarch64-hang-test** (the lines bug 3 rewrote, unchanged in text):
  - **one:** `[dump] CPU 1: in the kernel at 0xffffffff800f61c8  kernel64::watchdog::hang_here+0x38, stack ..., running thread 262 "user" of keeper (process 47)`.
  - **all:** `*** KERNEL HUNG: CPU 0 ... - found by its own timer pseudo-NMI, its interrupts off`, then `[watchdog] CPU 0 was at 0xffffffff800f5914  kernel64::watchdog::hang_here_all+0x38` - `name()` in the NMI, allocating nothing.
  - **off:** `[dump] CPU 1: did not answer (not asked: this CPU has no NMI here)`, as before.

### Not run here

- **A real GICv3 with SRE clear at reset** (bug 1's failure): QEMU and KVM cannot show it.
- **A dump with a CPU switched off** (bug 2): no test takes one.
- **`make test64`:** the task's rule.

## What is still missing

- **The dump's thread list without allocating or locking** (`threads::report_all`, K222's, both architectures): bug 3's "Not done".
- k223-arm-1's list stands otherwise.

## The goals

- **Reliability:** a real ARM machine's secondary CPUs can no longer fault on their way up or out because of pseudo-NMIs. A hang's report no longer waits for a CPU that is switched off, or calls it silent. The watchdog's report no longer depends on the allocator's lock.
- **Microkernel:** no new system call or right.
- **Cost:** one `mrs`/`orr`/`msr`/`isb` per CPU start, one register write per redistributor wake. The dump reads the hotplug states once.

## Testing note

- **AArch64, a dump on a machine with a CPU switched off** (CPU_STATE offline, then Ctrl+Alt+SysRq): `[dump] CPU n: switched off (K256), not asked`, at once - not `did not answer` after the wait.
- **A real GICv3 machine with several CPUs** (none here yet): the CPUs start, and `[irq] pseudo-NMIs: ...` is said, with no exception at a CPU's start. If one does fault there, boot with `pseudo_nmi=0` and report the machine.
