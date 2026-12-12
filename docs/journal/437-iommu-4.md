# iommu-4: what only the superseded branches had - edu on AArch64, the GICv2m line, AHCI's PRD limits (K27, K80)

Branch `iommu-4`, on `iommu-3`. MaK-WSL/devices (Track E), 2026-12-10. TheKernel: the same branch name.

`smmu-1` and `k80-ahci-1` (2026-12-10) were superseded by `iommu-2`/`iommu-3` (the coordinator's decision, the same day): kept for reference, not to merge. This branch carries over the parts of them that `iommu-3` did not have.

## What changed

TheKernel:

- `programs.rs`: `edu` (QEMU's teaching device's driver, `user/src/bin/edu.rs`) is built into the AArch64 kernel too, among its programs. `init` starts it there as on the PC; nothing in the driver is the PC's. (`iommu-2`'s journal left this: "edu on AArch64".)
- `scripts/aarch64-pci-test.sh`, with `SMMU=1` (`make aarch64-smmu-test`): an edu device on the AHCI machine. The test wants edu's four lines (its own DMA memory; a page mapped for it, read and written; after the mapping closed, its write did not land; all passed), and the SMMU's refusal of that last write, at the page the mapping had, said from the event queue - the only refusal on that machine, none on the other three. Until now the SMMU test showed no refusal at all: that the SMMU confines was shown only by things working.
- `main.rs` (AArch64): when the SMMU is in use and the machine's messages go through a GICv2m frame (no ITS), the boot log says once `[iommu] MSIs through GICv2m: a device can raise any of the frame's interrupts, not only its own (an ITS would tell devices apart)`. The SMMU confines a device's DMA, but the v2m frame takes any SPI number from any writer, and its page is mapped for every device. The test wants the line on GICv2 machines and refuses it on GICv3 ones (`GIC=3`).

TheTaaJ:

- `ahci/src/lib.rs`: `PRD_MAX` (4 MiB, the most one PRD entry moves: a 22-bit count less one) and `prd_can_say(address, bytes)`: an even address and an even count (AHCI 1.3, 4.2.3.3 reserves bit 0 of both), from 2 bytes to 4 MiB. `begin_at` asserts it.
- `user/src/bin/ahci.rs`: `start_at` (a client's memory lent through the IOMMU, K80) returns None for a run one PRD entry cannot say, and block_service then copies it through the slot, as for any transfer a driver cannot do directly. Today's requests are at most 128 KiB and page-aligned, so neither edge comes up; this guards a later change instead of silently masking the count (`prd` keeps only 22 bits).
- `docs/items/era-15.md` (K80's row), `docs/who-does-what.md` (MaK-WSL's devices row, the same as `vtd-ir-2`'s).

## Not carried over

- **The SMMU's faults by interrupt** (`smmu-1` took the event queue's wired SPI): not ported. `iommu-3` reads the SMMU's and AMD-Vi's event queues at CPU 0's tick (`iommu::poll`), on purpose - the SMMU's interrupt may be wired or a message board by board. A refusal is said within one tick either way, and nothing waits on it: faults are only reported. Porting would add the tree's `eventq` interrupt, a kernel-owned GIC line and a branch in the AArch64 handler for no gain in what is confined. Left as it is.
- **edu's read-only check** (`smmu-1`'s edu wrote to a page mapped read-only): `iommu-3`'s edu has no such step; adding one is edu's driver changing on both architectures, and `iommu-test.sh` then expects a second refusal on the PC. A later step, if wanted.

## How I checked it

- `cargo test` in `ahci`: 28 passed, 1 new, `one_prd_entry_says_only_even_runs_up_to_4_mib` (a sector; an even address that is not a page's start; exactly 4 MiB, its count stored as `PRD_MAX - 1`; 4 MiB + 2, an odd address, an odd count and 0 refused).
- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 350 passed.
- `cargo check --release` of `edu` and `ahci` for AArch64 and of `ahci` for x86_64; of the kernel for both (the embedded programs replaced by empty files): no errors, no warnings.
- `bash -n` on `aarch64-pci-test.sh`.

## Boot tests: for the night

1. `make aarch64-smmu-test`: the four machines as before; edu's lines and its one refusal on the AHCI machine; the v2m line on each.
2. `make aarch64-pci-test`, `aarch64-its-test` (or whichever runs `GIC=3`), `aarch64-noncoherent-test`: unchanged (no edu without `SMMU=1`; no v2m line without the SMMU).
3. `make iommu64-test`, `iommu64-amd-test`: the AHCI runs as before (`iommu64-amd-test`'s ahci half: clients' memory still mapped, no copies).
4. `make aarch64-test`: edu is now among AArch64's programs; with no edu device it is never started.

## Bugs

None found in this branch's own work.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night", so that `docs/testing-notes.md` has it. The day's rule: develop only, tests at night - no boot of this branch has run.

Host tests and builds, done:

- `cargo test` in `ahci`: 28 passed (1 new: one PRD entry's limits).
- `cargo test --lib` in `kernel/kernel64`: 350 passed.
- `cargo check --release` of edu and ahci (AArch64), ahci (x86_64), and the kernel for both: clean.
- `bash -n` on `aarch64-pci-test.sh`.

For the night, on this branch as pushed:

1. `make aarch64-smmu-test`: edu's lines and its one refusal on the AHCI machine; the v2m line.
2. `make aarch64-pci-test` and the `GIC=3` and noncoherent runs: unchanged.
3. `make iommu64-test`, `iommu64-amd-test`: unchanged.
4. `make aarch64-test`: unchanged.
