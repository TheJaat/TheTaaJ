# Every way the kernel stops leaves its last words in the firmware (crash-words-2, K224)

*Journal entry #392 · MaK-WSL/boot (Track D), 2026-12-10. Asked for by TheJat-WSL (their mailbox message 14). Stacked on their `crash-words-1`, which writes a panic's last words to the UEFI variable `TaajCrash` (on my `crash-rec-1`).*

## What was missing

`crash-words-1` writes the last words to the firmware from the panic handler (`logtap::to_firmware`). The kernel stops two other ways, and neither wrote them:
- **a CPU exception it cannot survive** (`arch/x86_64/idt.rs`: a page fault in the kernel, a double fault, an invalid opcode);
- **init's end** (`process.rs`, `stop_the_system`).

Both said why on the console and halted, and the next boot had nothing. TheJat-WSL found that under OVMF the record kept in memory (K188) does not survive even a warm reset. On UEFI, then, the variable is the only way the words reach the next boot.

## What was done

**One place: `arch::halt_forever`** (`arch/x86_64/mod.rs`). Every way of stopping ends there, after `stop_other_cpus`:
- the panic;
- the fatal exception;
- init's end.

That function now records which CPU is stopping the system (`STOPPER`, its initial APIC id from CPUID). In `halt_forever`, that CPU, and no other, calls `logtap::to_firmware()` before it halts. A new way of stopping is covered without anyone remembering to add the call.
- **Which CPU writes.** `halt_forever` is also where the other CPUs go when they are stopped (by NMI) and where a CPU that failed to start ends. Those only halt. Without the check, a stopped CPU could write the record while the stopping CPU is still printing the last words.
- **The id comes from CPUID, not GS or the local APIC.** A CPU stopped where it stood may have a program's GS, and the local APIC may not be mapped yet. CPUID touches no memory.
- **Safe at that point:**
  - interrupts are off and the other CPUs halted;
  - `efi::set_variable` waits for nothing (a call already running gets `Busy`);
  - `to_firmware` writes once, so the panic handler's own earlier call (kept: the crash-record test resets before reaching `halt_forever`) makes this one do nothing.

**A test-build-only fault, `fault-ud`:**
- **What it does:** `ud2` in the kernel, a #UD (exception 6) it does not recover from. A kernel built with it does that once; the next boot, finding the last words, goes on as usual.
- **The test:** `scripts/crashstop-test.sh` (`make crashstop64-test`, in `test64`) boots on OVMF with a variables file kept across boots:
  - the `fault-ud` kernel twice;
  - the `fault-init` kernel twice (init is a program that ends).

  The first boot of each must write the variable as it halts. The second boot's loader must hand the record over, and its kernel must show the words, beginning `*** CPU EXCEPTION 6` or `*** THE SYSTEM HAS STOPPED: init`.

## How it was checked

- **Builds:** the ordinary kernel, and the `fault-ud` and `fault-init` kernels, build with no warnings.
- **Boot tests: for the night** (the user's rule for the day: develop only, test at night). `crashstop64-test` was already under way when the rule was repeated, and passed (KVM):
  - `fault-ud`: `*** CPU EXCEPTION 6: invalid opcode`, then `these last words (759 bytes) are in the firmware's variable TaajCrash`. The next boot: `the last boot's crash record: 759 bytes, handed to the kernel and deleted`, `[crash] | *** CPU EXCEPTION 6: invalid opcode`, `[crash] |     on the CPU with APIC id 0`.
  - `fault-init`: `*** THE SYSTEM HAS STOPPED: init exited with code 42`, then 297 bytes written. The next boot showed them from its first line.

  The rest still runs tonight. The exact list for the night test, in this branch:
  - `crashstop64-test`: again, as part of the whole;
  - `crashwords64-test`: the panic's (TheJat-WSL's), with `halt_forever`'s new call made after the panic handler's own, which must still write once;
  - `crashrec64-test`: the loader's hand-over and the kernel's `SetVariable`;
  - `fault64-test`: every fault kernel still stops and says so, `halt_forever` changed under them all;
  - `boot64-uefi-test` and `smp64-test`: an ordinary boot, and the other CPUs' start and stop.

## Bugs

None found yet: the boot tests run tonight.

## What is left

- **AArch64:** `halt_forever` there does not write; its kernel cannot call the firmware yet (`crash-rec-1`'s "What is left").
- **A real PC's firmware** may take longer, or refuse a write at runtime; the console says which (`the firmware's variable TaajCrash was not written: ...`).

## Testing note

The words cannot be seen in `make run64`: they need a crash and a variables file kept from one boot to the next.

| Type | You should see |
|---|---|
| `make crashstop64-test` | `the last words through the firmware: a CPU exception's and init's end's, written as the kernel halted, handed over at the next boot`, then `crashstop64-test passed` |
