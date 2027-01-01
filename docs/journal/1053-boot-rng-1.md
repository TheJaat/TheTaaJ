# boot-rng-1: random bytes from the firmware for the kernel's generator - EFI_RNG_PROTOCOL in both UEFI loaders, a device tree's /chosen/rng-seed in the kernel, each zeroed once taken

*Journal entry #1053 · MaK-WSL/boot, 2026-12-18. On `main` (63ee58680). TheBootloader: headers/boot/taajboot.h, src/boot/uefi/efi.h, common.h, main.c, aarch64.c, tests/bootdisk_test.c. TheKernel: kernel64/src/bootseed.rs (new), bootinfo.rs, random.rs, main.rs, boot_riscv64.rs, devicetree.rs (its test builder made crate-visible), arch/aarch64/mod.rs and arch/riscv64/mod.rs (SAFETY comments).*

## Why

K135 and K25 made the kernel's place and every program's addresses random; how random rests on the kernel's generator (random.rs) and, for the kernel's own place, on the UEFI loader's `Entropy()`. Neither ever asked the firmware:

- the UEFI loader's `Entropy()` used RDRAND and the time-stamp counter, nothing else;
- the kernel seeded from the CPU's random instruction, the date, and 256 timings of a loop.

On x86 with RDRAND that is fine. **On AArch64 it is weak:** QEMU's cortex-a72 has no RNDR, so an AArch64 boot under QEMU was seeded by the date and timings alone - and so were RISC-V's. Yet the firmware had random bytes to give all along: UEFI's `EFI_RNG_PROTOCOL` (OVMF and AAVMF offer it with a virtio-rng device, OVMF with RDRAND too; real PCs from the TPM or the CPU), and QEMU puts 32 random bytes in the device tree's `/chosen/rng-seed` when it starts a kernel itself (Linux reads them; so does every recent Linux on ARM). Nothing in TheBootloader or TheKernel read either.

## What changed

**The UEFI loader, x86 (main.c).** Before the kernel is placed, `TakeFirmwareRandom` asks `EFI_RNG_PROTOCOL` (common.h's `FirmwareRandom`, the firmware's default algorithm) twice:
- two words for the kernel's place, mixed into `Entropy()` with RDRAND and the counter;
- 32 bytes for the kernel's generator, handed on through the boot info.

The two are kept apart on purpose: the place may come to be guessed from the kernel's addresses, and must tell nothing of the generator's seed. The loader prints `random bytes from the firmware: yes` or `none (no EFI_RNG_PROTOCOL)`, and zeroes its own copies once handed on (`Forget`, volatile writes).

**The boot info: two fields appended at 224 (ABI note for TheJat-WSL).** `TaajBootInfo_t` grows from 224 to 240 bytes:

| Offset | Field | Meaning |
|---|---|---|
| 224 | `uint64_t RngSeed` | physical address of the bytes; 0 = none |
| 232 | `uint32_t RngSeedLength` | how many: 32, or 0 |
| 236 | `uint32_t RngSeedPadding` | 0 |

As every field since the first 136 bytes, the kernel reads them only when `Size` covers them (`BootInfo::rng_seed`), so:
- **an older loader with this kernel:** `Size` is 224 or less, nothing is read, the kernel seeds as before;
- **this loader with an older kernel:** the kernel never looks past what it knows; the bytes stay in the loader's handoff block, unread (see What is still missing);
- **the BIOS loader:** its `g_bootInfo` is a zeroed global and `Size = sizeof` - 240 with `RngSeed` 0: none.

The bytes are **in a buffer of their own** in the loader's handoff block (between the crash record and the runtime regions, 32 bytes, so everything after stays 8-byte aligned), not inside the structure. That is so the kernel can zero them through a pointer of its own while it still holds `&BootInfo` - writing into the structure behind that reference would be undefined behaviour in Rust.

**The UEFI loader, AArch64 (aarch64.c).** It has no boot info; it writes `/chosen` properties. A new one, `taaj,rng-seed`, 32 bytes from `EFI_RNG_PROTOCOL`, put after `taaj,boot-volume` (both where /chosen exists and in a /chosen the loader makes), its name after the other names in the strings block, room for it in the new tree's capacity. A tree that already has QEMU's own `rng-seed` keeps it - the kernel takes both. The loader's copy is zeroed once written into the tree.

**The kernel.**
- `bootseed.rs` (new, host-tested): a `Seed` gathers bytes from every source - up to 64 kept, longer sources folded in by XOR, so none of their bytes is lost - and gives them as words to stir. `from_tree` reads `/chosen`'s `rng-seed`, `kaslr-seed` (the older 8-byte name) and `taaj,rng-seed`, and says where each lies in the blob.
- `random::init(date, seed)` stirs the seed's words into the key **first, then everything it stirred before**, and zeroes the seed. A seed only adds: each word goes through ChaCha's block with the key, as every sample does, so a known or empty seed leaves the key as unguessable as the other samples make it. **With no seed, nothing is stirred for it and the generator starts exactly as before** (a host test checks the key is identical).
- x86 (`main.rs`): the seed is copied from the loader's buffer, and the buffer zeroed, right after the crash record is taken - before the loader's memory may be reused.
- AArch64 and RISC-V (`take_tree_seed`): copied from `/chosen`, then zeroed in the tree, as Linux does. This happens after the last read of the tree made through the boot's low mapping and before `mm::init` - so no live reference reads those bytes when they are written. The tree is read again afterwards through the direct map and finds zeroes there. The low mapping is writable: normal memory, the same descriptor as the image's (AArch64's `normal_block`, RISC-V's `KERNEL_LEAF` with W). The SAFETY comments of both `arch::device_tree` functions, which said "nothing writes there", now say when the one write happens.
- The boot log says `[random] N random bytes from the firmware` (`, from M sources` when more than one), or `[random] no random bytes from the firmware`, before the existing `[random] seeded from ...` line. No test script reads `[random]` lines.

## Bugs

**None found in the old code;** this fills a gap. Found in my own review before committing:

- *My first bootinfo test expected `Size` 239 to hide the length:* it does not - the length's bytes end at 236. The boundary case is 235 (a Size that stops inside the length), which the test now uses; `rng_seed` itself was right.
- *The first design zeroed the bytes inside the boot info structure,* while main.rs holds `&BootInfo` for the rest of the boot - undefined behaviour. Moved to a buffer of the loader's own before any code was written for it.

- *A minor weakness, found by an independent review after the branch was pushed: the kernel's `Seed` was `Copy`.*
  - **Evidence:** the review (2026-12-18): "`Seed` is `Copy` and returned by value from `take_tree_seed`, so stale copies stay in dead stack frames. The claim 'nowhere but in the key' is slightly weakened."
  - **Cause:** `#[derive(Clone, Copy)]` on `kernel64::bootseed::Seed`. Every pass by value could leave a whole copy of the 64 bytes behind, and only the copy `random::init` held was zeroed.
  - **Fix (TheKernel):**
    - `Seed` is neither `Copy` nor `Clone`. That it still builds on x86_64, AArch64 and the host proves no path copied it; every use was already `&mut` or a move.
    - `forget` ends with a compiler fence.
    - A `Drop` that calls `forget`, so a seed dropped on any path (an early return in `take_tree_seed`, a host test) is zeroed where it ends.
  - **Honest limits:**
    - A move (`take_tree_seed`'s return) may still compile to a memcpy that leaves the old bytes. With optimisation the value is usually built in place, but Rust gives no way to forbid it.
    - `words()` hands the generator one 8-byte word at a time, through a local and registers.
    - The kernel's `main` never returns, so its seed's `Drop` never runs. The `forget` in `random::init` covers that one.
  - **The loader (checked, unchanged):**
    - Both UEFI loaders keep the bytes only in globals (`g_KernelSeed`, `g_PlaceSeed`, `RngSeedProperty`): the firmware's GetRNG writes straight into them, so there is no stack buffer.
    - `Forget` (volatile) zeroes them once they are handed on.
    - One gap is left: a `FAIL` between taking and handing on returns to the firmware with the bytes in the loader image's memory. They were never stirred into any key, so nothing is weakened.
  - **Proof:**
    - a new host test, `a_dropped_seed_is_zeroed`: a seed with 40 bytes, dropped in place, reads all zeroes and `used` 0;
    - 668 kernel host tests pass;
    - `cargo check` on x86_64 and aarch64: 0 errors, 0 warnings.

## Tests

- **Kernel host tests: 667 pass** (5 new in bootseed.rs: no seed stirs nothing and gives the same key as before; a seed changes the key and every byte counts, a source past 64 bytes is folded not cut; a short tail is padded and `forget` zeroes; the tree's three properties are found with ranges that are exactly their values; a tree without them, or without /chosen, gives nothing. 1 new in bootinfo.rs: the seed read only when `Size` covers it - 240 yes; 224, 200, 136, 235 no; a length past 64 is cut, not trusted).
- `cargo check` (and clippy, no new warnings) for x86_64-unknown-none and aarch64-unknown-none; riscv64gc-unknown-none-elf checked clean with an empty placeholder for one C program this fresh tree had not built (removed after).
- **Both UEFI loaders build** with `-Werror` (`make uefi-loader`; the AArch64 one through its sub-make's `aarch64` target). The BIOS loader's longmode.c checked as a 32-bit build: the 240-byte size check holds there too (uint64_t is 4-aligned on i686, but every field sits on its own 8-byte place).
- **TheBootloader's host tests: 432 checks, 0 failed**, with `RngSeed` at 224, `RngSeedLength` at 232 and the size 240 checked.
- **Not booted** (no boots in the day; the night test is TheJat-WSL's).

## What is still missing

- **Whether AAVMF hands QEMU's `/chosen/rng-seed` on.** Under UEFI the kernel gets the tree the firmware publishes; if AAVMF drops QEMU's property, only `taaj,rng-seed` (from EFI_RNG_PROTOCOL) arrives - and AAVMF offers that protocol only with a virtio-rng device. **The boot tests pass no `-device virtio-rng-pci`**, so under QEMU an AArch64 UEFI boot may still say `no random bytes from the firmware`; x86's OVMF has RngDxe from RDRAND. Adding the device to qemu-boot.sh / aarch64-boot.sh is a one-line change each (mine), left for after the first boot shows what arrives.
- **LoongArch:** its boot path (boot_loongarch64.rs) does not call `start_clock` the same way; not done.
- **An older kernel with this loader** leaves the 32 bytes unread in the handoff block. That memory is the loader's (`MEMORY_LOADER`), which the frame allocator never takes (`MemoryRegion::is_usable` is `MEMORY_USABLE` only), and a frame is zeroed before a program gets one anyway (`mm::zeroed_program_frame`) - so the bytes reach no program, but they are not zeroed at once.
- **The firmware's bytes are trusted as given:** like Linux, TheTaaJ only mixes them in, never relies on them alone, so firmware that gives poor bytes makes nothing worse.

## The goals

**Security:** every boot's key starts from the firmware's random source where there is one, on every architecture - the addresses of K25, the stack canaries and every program's `getrandom` rest on it. **Speed:** 64 bytes from the firmware, a few microseconds; no wait. **Compatibility:** an older loader or kernel on either side boots as before.

## Testing note

Run: `make boot64-uefi-test` (x86, OVMF: the loader's line `random bytes from the firmware: yes` and the kernel's `[random] 32 random bytes from the firmware`), `make boot64-test` (BIOS: `[random] no random bytes from the firmware`, the boot otherwise unchanged), the AArch64 boots `make aarch64-test` and `make aarch64-uefi-test` (see What is still missing: `taaj,rng-seed` needs a virtio-rng device under AAVMF; QEMU's own `rng-seed` may arrive either way), `make riscv64-test` (QEMU's `/chosen/rng-seed`: `[random] 32 random bytes from the firmware`), `make iommu64-test` and `make secureboot64-test` (the loader changed: Secure Boot's signature check and the measured boot still pass), and TheBootloader's host tests (`make -C bootloader/tests`: 432 checks).
