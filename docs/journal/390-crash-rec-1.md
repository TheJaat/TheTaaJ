# The last boot's crash, kept through a power-off: the loader's side (crash-rec-1, K224)

*Journal entry #390 · MaK-WSL/boot (Track D), 2026-12-09. K224 (`docs/items/era-22.md`), its loader and firmware half, agreed with TheJat-WSL in the mailbox (TheJat-WSL 4: the record; MaK-WSL 9, 19, 32: the fields). The other half, writing the record when the kernel stops and putting it in the system log, is TheJat-WSL's (`lastwords.rs`, the log). Built on `sysinfo-1`, whose `Smbios` field at byte 136 the new fields follow.*

## What was missing

When TheTaaJ's kernel stops, it says why on the serial line and on the screen, and writes the same words into memory that a warm reset keeps (K188, entry 164). The next kernel finds them there. A power-off clears that memory, and so does a reset on a machine that clears its RAM. On a real PC, the usual way out of a hung machine is the power button, so the last words were lost exactly when they were needed.

UEFI firmware keeps variables in flash, where they survive a power-off. Linux's efi-pstore uses them for the same purpose. TheTaaJ had no way to read a variable at boot and hand it over, and its kernel could not call the firmware once the loader had gone.

## What was done

**The record.** This is TheJat-WSL's layout, unchanged. The variable is `TaajCrash`, vendor GUID `83d82157-5b8a-4eda-9c6d-ae5e827113c0`, attributes non-volatile + boot service + runtime. Its body is little-endian and packed:
- `TJCR`;
- version 1 (u16);
- the text's length, at most 1024 (u16);
- the boot's generation (u64);
- the text;
- CRC32, zlib's, of everything before it.

The checks are written twice, with the same tests:
- in C for the loader (`bootloader/src/boot/uefi/crashrec.h`);
- in Rust for the kernel (`kernel64/src/crashvar.rs`).

The kernel checks the loader's bytes again rather than trust them.

**The loaders** (`uefi/crashvar.h`, used by both):
- **`CrashTake`** reads the variable. Whether the record is good or not, it deletes the variable, so a bad record is not met at every boot. It hands the record on only if every check passes: the magic, the version, a length of at most 1024 that makes the size exact, and the CRC. The console says which way it went: `the last boot's crash record: N bytes, handed to the kernel and deleted`, or `not a whole one (why), deleted`.
- **x86_64:** the bytes are copied into the boot info's block. `TaajBootInfo_t` grows from 144 to 176 bytes, with these fields appended:

  | Offset | Field |
  |---|---|
  | 144 | `CrashRecord` |
  | 152 | `CrashRecordSize` |
  | 156 | `RuntimeRegionCount` |
  | 160 | `RuntimeServices` |
  | 168 | `RuntimeRegions` |

  `RuntimeRegions` lists every descriptor of the final memory map marked `EFI_MEMORY_RUNTIME`, as code, data or MMIO (`TAAJ_RUNTIME_*`). The kernel needs it to call the firmware.
- **AArch64:** the bytes go into the device tree as `/chosen`'s `taaj,crash-record`, after `bootargs`. The AArch64 loader passes a tree, not the boot info. The tree is now rewritten when there is a record even with no command line, and a firmware `bootargs` is kept when the menu gives none.
- **`crashrec=plant`**, a test-only word on the command line, has the loader write a record as a panic would. A test can then follow a record without crashing a kernel.

**The kernel:**
- `lastboot.rs` keeps the record at boot. On a PC that is before the loader's memory can be reused; on AArch64 it is from `/chosen`, after the tree is read again. The kernel shows the record on serial as `[crash] the last boot (generation G) stopped: ...` followed by one `[crash] | ...` line per line of text. `lastboot::record()` is there for the system log, which is TheJat-WSL's half.
- `efi.rs` (x86_64) makes UEFI's `SetVariable` callable after boot, from the panic path too.
  - **Why it needs its own tables:** the loader does not call `SetVirtualAddressMap`, so the firmware runs at its physical addresses. The kernel's tables map nothing low, and they map memory no-execute.
  - **The tables:** `efi::init` makes a set of its own. They hold the kernel's upper half, which has this code, its stack and the arguments, and each runtime region identity-mapped: code executable, MMIO uncached, and never `GLOBAL`.
  - **The call:** `efi::set_variable` switches to those tables with interrupts off, and saves the FPU/SSE registers (`fxsave64`) around the call, because the firmware may use the ones its calling convention allows.
  - **It never waits:** a second caller gets `Busy`. A panic that interrupted a call cannot hang on it.
- `crashrec=write` has the kernel write a record through `SetVariable` at boot, as `lastwords` will when it stops. The next boot shows it.
- The boot info's later fields are read through `BootInfo::after(offset)`, only when `Size` covers them, so a kernel booted by an older loader goes on without them. The Rust structure stays at 136 bytes.

## How it was checked

Under the test lock, on MaK-WSL (KVM for x86_64; AArch64 emulated):

- **Host tests.**
  - `stage2-test`: `274 checks, 0 failed`. It was 181 before; the loader's crash-record checks add 93. They cover zlib's CRC32 check value, every byte of a record changed one at a time, every cut, a byte after the CRC, version 2, a length of 1025, and the longest and the empty record.
  - `cargo test --lib crashvar` (kernel): 6 tests pass. Besides the checks above, they test that the GUID's bytes are the agreed ones and that a long text keeps its end.
- **`crashrec64-test`: pass**, five boots on OVMF with one variables file:
  1. `crashrec=plant`: the loader writes a record.
  2. The loader says `the last boot's crash record: 80 bytes, handed to the kernel and deleted`; the kernel shows `[crash] the last boot (generation 42) stopped` and `[crash] | KERNEL PANIC: planted by crashrec=plant (crash-rec-1's test)`.
  3. `crashrec=write`: there is no record (it was deleted). The kernel says `[efi] runtime services at 0x1f9ecb98: 5 regions, 1861 pages mapped where they are, in tables of their own`, then `[efi] crashrec=write: a crash record of 78 bytes written with SetVariable`.
  4. The kernel's own record is handed over: `generation 7`, `KERNEL TEST: written through SetVariable (crashrec=write)`.
  5. Nothing is handed over.

  It was run again after the machine restarted at 23:32 UTC and passed again.
- **`aarch64-crashrec-test`: pass** (199 s), on AAVMF. The record is planted, handed over in `/chosen` and deleted, and the next boot has none.
- **The loaders' other boots still pass:**

  | Test | Time | What it covers |
  |---|---|---|
  | `aarch64-menu-test` | 603 s | the tree rewritten with or without a command line |
  | `uefi-menu64-test` | 1775 s | |
  | `boot64-uefi-test` | 1280 s | the whole system booted by the new loader and kernel |

  All three waited in a long lock queue.

## Bugs

1. **The boot test's first run failed at boot 3** (`FAIL: boot 3: the kernel's SetVariable did not write the record`). The log ended at the `[efi] runtime services` line, and the test had waited for exactly that line, so it quit QEMU just before the kernel printed the result of its call. This was the test's bug, not the kernel's. The fix: every boot now waits for the kernel's first self-test line, which comes after the record, the tables and the call (or for a panic line). The proof: the next run passed all five boots, and boot 3 shows the write.

## What is left

- **TheJat-WSL's half (K224):** `lastwords` writes the record when the kernel stops (`crashvar::make`, then `efi::set_variable`, after the screen). The log ring takes `lastboot::record()` as "the last boot's crash", and `log` shows it.
- **AArch64's kernel does not write a record yet.** It receives one. Its runtime services need tables of their own in TTBR0, with the firmware's memory attributes, and the loader would have to pass the runtime regions in the tree.
- **A real PC's firmware** may need more mapped than its runtime regions (some touch ACPI NVS or reserved memory). Linux maps more for that reason. With K1-K4.
- **Variable space:** a full variable store refuses the write. A record is at most 1044 bytes, and one is kept at a time.

## Testing note

The record cannot be seen in `make run64`: it needs a firmware variables file kept from one boot to the next, and a crash.

| Type | You should see |
|---|---|
| `make crashrec64-test` | `the crash record (x86_64): planted by the loader, handed over and deleted; written by the kernel through SetVariable, handed over and deleted`, then `crashrec64-test passed` |
| `make aarch64-crashrec-test` | `the crash record (AArch64): planted by the loader, handed over in /chosen and deleted`, then `aarch64-crashrec-test passed` |
