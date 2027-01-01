# nmi-tables-1: an NMI on the kernel's own tables loads nothing - the machine resets that round 3's fault tests met

*Journal entry · MaK-WSL, 2026-12-24. On main (1966dc74d, TheKernel 37e4c7d). TheKernel: hwdebug.rs (`debug_entry`'s rule, its tests), idt.rs (the NMI's and the #DB's ways in). A fix of r2-test-1 (entry 1255), which is on main.*

## Why

Round 3's full test (2026-12-24, 01:57-03:44Z) failed every fault test except page, smep and smap: double, nx, rodata, stack, thread-stack, page-20 and init. crashstop64 failed too.
- **QEMU quit** "before the kernel finished - a triple fault?", and the serial log was cut mid-line.
- **The quiet rerun failed them again**, so it was not the host's load alone.
- **Booted outside the full test, they passed**: alone, with 16 busy loops on the host, and seven at once, in four batches. They failed only among the full test's other machines.

Every failure was at the same moment: the kernel stopping the other CPUs with NMIs (`stop_other_cpus`), for the deliberate fault's report or for init's end.

## Bugs

1. **The NMI's way in loaded a stale or absent CR3 when the NMI came to the kernel's own tables.**
   - **Evidence:**
     - The failing mix ran again, the fault boots with `-action shutdown=pause` (a test-tree change, not committed). With `-no-reboot` a reset is a shutdown, so the machine froze there, and qemu-boot.sh's dump saved every CPU's registers.
     - fault-double: CPU 0 in `apic::nmi`, sending the stop; CPUs 1 and 2 in `halt_forever`; CPU 3 at `nmi_entry+0x9f`. That is the instruction right after `mov cr3, rax`, which had loaded `gs:[kernel_cr3]`: the next instruction fetch faulted.
   - **Cause:**
     - r2-test-1 gave the NMI its own way in. In ring 0 it asks `hwdebug::debug_entry` whether a program's GS and tables are loaded, as the #DB's way in does for CVE-2018-8897.
     - The tables rule was "CR3 is not this CPU's `kernel_cr3`". That holds only in the entry code's few instructions. Elsewhere the CPU runs on the kernel's own tables (the idle thread, kernel threads, the boot tables), and `kernel_cr3` is written only when the CPU switches to a process (`activate_space`). So there it is 0 before the CPU's first process, or an ended process's, whose tables may have been freed.
     - An NMI there loaded that value: CR3 0 or a freed root, a page fault, a double fault on the same stack, a reset.
     - How often an NMI lands there depends on where the other CPUs are when the stop comes. Among the full test's machines it was every time. Alone it was never.
     - r2-test-1's own test was sysrq64 (the dump's NMI, CPUs running programs). Only its failed parts were rerun after the fix, so the fault tests first met it in round 3.
   - **Fix, first try:** load only if the interrupted RIP is in the entry code (`.text.user_entry`).
     - It was not enough: fault-stack still reset, CPU 2 at the same instruction. The interrupt stubs are in that section too, and an idle CPU woken by its timer runs them on the kernel's tables.
   - **Fix:** load the kernel's tables only if CR3 is exactly this CPU's `user_cr3` (the program's tables, as the way out loads them), and the RIP is in the entry code.
     - The kernel's own tables, current or stale, are never a program's user tables.
     - Both stubs pass the RIP's place as `debug_entry`'s sixth argument, and `user_cr3` in place of `kernel_cr3`. The #DB's way in had the same hole for a #DB taken in the kernel (a kernel watchpoint), and is fixed with it.
     - The GS rule (read from the two MSRs) is unchanged.
   - **Proof:** Tests.

## Tests

- **Host:** hwdebug's 9 tests pass, among them a new one, `an_nmi_on_the_kernels_own_tables_loads_nothing`: the idle thread before any process, and after one, away from the entry code and in an interrupt stub, a process's own kernel tables; the GS rule unchanged. The old rule fails it.
- The x86-64 kernel builds.
- **The failing mix** (round 3's rerun set: the 10 fault tests, crashstop64, power64, suspend64, stickinstall64, ipcparts64, bt-sim64, AArch64 keys and heapswap, `make -k -j12`), with the pause-on-reset diagnostic:
  - **without the fix:** all 7 failing fault tests and crashstop64 failed;
  - **with the first try:** 9 of 10 fault tests and crashstop64 passed; fault-stack still reset (Bugs, the first try);
  - **with the fix:** all 10 fault tests, crashstop64, bt-sim64 (with bt-keyring-1's bug 6 fixed), suspend64, stickinstall64 and AArch64 keys passed. power64's PC reboot, ipcparts64 and AArch64 heapswap failed: other causes, in round 3's notes.
- Every CPU's registers at the reset were the evidence (Bugs): it is worth keeping `-action shutdown=pause` in mind for any boot that resets with nothing said.

## The goals

An NMI, the dump's, the watchdog's or a stop's, never changes a CPU's tables unless that CPU was in the few instructions where a program's are loaded; a stop always reaches its report.

## Testing note

Automated: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu hwdebug`; `make fault64-test crashstop64-test sysrq64-test`, best inside a full `make test64`, where the other CPUs are busy when the stop comes.
