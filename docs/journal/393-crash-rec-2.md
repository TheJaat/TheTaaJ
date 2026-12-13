# The AArch64 kernel writes its crash record to the firmware too (crash-rec-2, K224)

*Journal entry #393 · MaK-WSL/boot (Track D), 2026-12-10. K224 (`docs/items/era-22.md`): the last words kept through a power-off in the UEFI variable `TaajCrash`. `crash-rec-1` did the loaders' half and the PC kernel's `efi::set_variable`. TheJat-WSL's `crash-words-1` and its follow-up `crash-words-2` made the PC kernel write the variable whenever it stops. This entry does the same on AArch64. It is stacked on `crash-words-2`, and TheJat-WSL was told first (mailbox, from-mak-wsl 71).*

## What was missing

On AArch64 the loader already handed the last boot's record over (`/chosen`'s `taaj,crash-record`), but nothing wrote one: `efi.rs` was built for x86_64 only, `logtap::to_firmware` too, and AArch64's `halt_forever` only halted. An AArch64 machine that crashed kept its last words only in memory (K188), which a power cut loses.

## What was done

**The loader** (TheBootloader, `src/boot/uefi/aarch64.c`, the new `runtime.h`).
- `/chosen` gets `taaj,efi-runtime`, in big-endian like every number in a tree: the runtime services table's address, then a base, length and kind (`TAAJ_RUNTIME_CODE`, `_DATA`, `_MMIO`) for each region the firmware marks `EFI_MEMORY_RUNTIME`, 8 bytes each.
- It is made from the final memory map, after `ExitBootServices`, where it only computes. The table's address is taken before exit; it does not change then.
- The tree is now rewritten whenever the firmware has runtime services, not only when there is a command line or a record. Its room grew by the property's most, 8 + 24 × 64 bytes.
- `runtime.h` holds what both loaders share: `EFI_MEMORY_RUNTIME`, `RUNTIME_REGIONS_MAX` (64) and `RuntimeKind()`. They moved out of `main.c`, which now uses them.
- The loader's header comment no longer says the kernel stays ignorant of UEFI. It may call one service, SetVariable, when it stops.

**The kernel** (TheKernel).
- **`efiruntime.rs`** (library, host-tested) reads the property. It refuses anything that is not one: too short, not whole regions, a null table, a region that wraps past the top of memory, or an unknown kind.
- **`efi.rs` serves both architectures.**
  - `keep(table, regions)` is the shared way in. The PC's `take(info)` calls it from the boot info; AArch64's `main.rs` calls it from `/chosen`, after the tree is read again through the direct map.
  - `init` (the tables), `set_variable` (`BUSY`, never waits), `available` and `test_write` (`crashrec=write`) are one code for both.
  - Only the call itself is per architecture: `call()` on x86_64 is the CR3 switch it was.
- **On AArch64 the call is `efi_set_variable_through`, in assembly.** The kernel's half lives in TTBR1, so the services' tree, from the same `new_user`, holds only the runtime regions, and goes in TTBR0, a process's place, for the call. The assembly:
  - saves q0-q31, FPCR and FPSR (UEFI runs with FP on, and a thread's registers may be live), and x18, which AArch64 firmware need not keep;
  - puts the tables in TTBR0 with ASID 0, drops ASID 0's TLB entries (another tree may have left some), and turns the low half on (clears EPD0);
  - reads `SetVariable` from the table through the new tables (the table is runtime data, mapped where it is), and calls it with the caller's arguments;
  - puts TCR and TTBR0 back as they were and drops ASID 0's entries again: these mappings must not outlive the call. A process with an ASID of its own keeps its TLB entries.

  The entries come out right without new flags: not user, not global (so ASID-tagged), executable at EL1 unless MMIO, and MMIO as device memory (`paging.rs`'s AArch64 encoding).
- **Stopping writes the record, as on the PC.**
  - `arch::aarch64::stop_other_cpus` records the stopping CPU (`STOPPER`, its `MPIDR_EL1`). A second CPU that tries to stop the system halts instead, as on x86_64: one report, one call into the firmware.
  - It spins a moment after sending the stop interrupts, so that the others have halted before the firmware runs.
  - `halt_forever` calls `logtap::to_firmware()` on that CPU. That covers a panic, a fatal CPU exception and init's end.
- **`logtap::to_firmware()` loses its `#[cfg(target_arch = "x86_64")]`**, as agreed with the coordinator. Both architectures run the same function: the same `DONE` once-only flag, the same `crashvar::make` body with the time as its generation, and the same `[crash]` lines. The panic handler's call is no longer x86-only; it was always written once, so the later call from `halt_forever` finds it done.
- `crashrec=write` is read on AArch64 too (`options`).

**The test** (`scripts/crashrec-test.sh`, `make aarch64-crashrec-test`). AArch64 now runs the PC's five boots:
1. the loader plants a record;
2. it is handed over;
3. the kernel writes one with `crashrec=write`;
4. that one is handed over;
5. nothing is left.

Then two more:
6. A kernel built with `fault-null` reads address 0. It must stop with `CPU EXCEPTION 0x25: data abort` and say the last words are in `TaajCrash`.
7. The normal kernel must be handed them.

The Makefile now gives the script `OBJCOPY`, `KERNEL_SIGN` and `KERNEL_KEY`, for the fault kernel.

**Documentation:** chapter 2 (the crash record, "On AArch64"), K224's note in `era-22.md`, comments in `efi.rs`, `aarch64.c` and `arch/aarch64/mod.rs`.

## How it was checked

- `cargo test --lib` (kernel): 352 tests pass, among them `efiruntime`'s 3 (a property as AAVMF's would be, one with no regions, and seven ways it is not one).
- TheBootloader's host tests (`make -C bootloader test`): 265 checks, 0 failed.
- Builds with no warnings:
  - the AArch64 kernel (`make kernel-aarch64`);
  - the same with 64 KiB pages (`--features pages-64k`);
  - the PC kernel (`make kernel64`);
  - both UEFI loaders (`BOOTX64.EFI`, `BOOTAA64.EFI`).
- **Boot tests: for the night** (the user's rule for the day). The exact list:
  - `aarch64-crashrec-test`: the seven boots above, the AArch64 write and the fault kernel's.
  - `crashrec64-test`, `crashstop64-test`: the PC's path, now through the shared `efi::call` and `keep`.
  - `aarch64-uefi-test`, `aarch64-menu-test`, `aarch64-secureboot-test`: the AArch64 loader rewrites the tree on every UEFI boot now.
  - `aarch64-test`: the kernel without UEFI, where there is no `taaj,efi-runtime` and nothing changes; its fault kernels now set `STOPPING`.
  - `smp64-test`, `boot64-uefi-test`.

## Bugs

None found in the code. Writing it, two traps were seen and avoided, and are recorded here for whoever changes the assembly:
- `stp` of x registers reaches only 504 bytes from its base, and FPCR/FPSR sit at 560. They are stored with `str`, as `switch_context` does.
- `grep` without `-E` reads `|` literally: boot 6's wait uses `\|`.

## What is left

- The boots tonight. They are the first time the AArch64 kernel calls the firmware: AAVMF's SetVariable reaches its flash through the `EFI_MEMORY_RUNTIME` MMIO region that the property lists.
- K224's real-PC debugging (the user, 2026-12-09: with K1-K4, when it is needed).

## Testing note

- `cargo test --lib` (kernel) for `efiruntime`; `make -C bootloader test` (265 checks).
- For the night: `aarch64-crashrec-test` (seven boots: plant, handed over, `crashrec=write`, handed over, nothing; a `fault-null` kernel stops and writes, the next boot is handed it), `crashrec64-test`, `crashstop64-test`, `aarch64-uefi-test`, `aarch64-menu-test`, `aarch64-secureboot-test`, `aarch64-test`, `smp64-test`, `boot64-uefi-test`.
- What to look for on AArch64: `[efi] runtime services at 0x...: N regions, M pages mapped where they are`. A fault kernel says `[crash] these last words (N bytes) are in the firmware's variable TaajCrash`. If it says `was not written: Status(...)`, the firmware refused, and its status is the lead.
