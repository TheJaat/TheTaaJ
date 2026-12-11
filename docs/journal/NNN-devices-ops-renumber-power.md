# Device op POWER made 9 (devices-ops-renumber-power)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `pss-2` (TheTaaJ e4dc38654), the power stack's top. TheKernel: branch `devices-ops-renumber-power` (f0277ed) on pss-2's 7ce641a. The other half of `devices-ops-renumber` (ROUTE 10, PIN_AT_ROOT 11, on `gpu-pin-2`); its journal has the whole story.*

None of TheJat-WSL's files.

## What changed

- `abi::device::POWER`, devpower-1's, goes from 8 to **9**. Track F's `DMA_PIECES` (`desktop-6`) claimed 8 first.
- Every user goes through `op::POWER` (the kernel's `device.rs`, `user/src/device.rs`), so nothing else changes.
- The branches above `pss-2` keep `POWER = 8` in their own history. They don't change that line, so when they are merged after this one, 9 stays.
- Track E's `ahci-4kn-iommu` carries the power stack too, and the same holds for it.

## How I checked it

- The kernel `cargo check --release` is clean.
- `audio`, the driver that uses `POWER`, builds.

## Bugs

1. Device op 8 claimed three times. See `NNN-devices-ops-renumber.md`'s Bugs; this branch fixes the third claim.

## Testing note

- `audio64-test` (the card in D3hot and back) and `suspend64-test` must pass as before.
- An `InvalidArgument` from `device::power` means the kernel and `user` were built from different `abi`s.
