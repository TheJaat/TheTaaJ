# Device op numbers made unique: ROUTE 10, PIN_AT_ROOT 11 (devices-ops-renumber)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `gpu-pin-2` (TheTaaJ d65b28963). TheKernel: branch `devices-ops-renumber` (187919e) on gpu-pin-2's a418c5d. Approved by the coordinator after the merge plan (`docs/merge-plans/devices.md`, N).*

None of TheJat-WSL's files.

## Why

The merge plan's trial merges found device op 8 (`abi::device`) claimed three times:
- `desktop-6` (Track F): `DMA_PIECES`, claimed first in the mailbox (2026-12-09);
- `devpower-1` (mine): `POWER`;
- `k14-prt-1` (mine): `ROUTE`.

`k14-prt-3` then took 9 for `PIN_AT_ROOT`, the same 9 the plan gives `POWER`. Two ops with one number would dispatch one call to the other's handler. Only a merge brings the two together, so each branch on its own passed its tests.

## What changed

- `abi::device::ROUTE` 8 becomes **10**, and `PIN_AT_ROOT` 9 becomes **11**, with their comments saying why.
- Every user goes through `op::ROUTE` and `op::PIN_AT_ROOT` (the kernel's `device.rs`, `user/src/device.rs`), so nothing else changes.
- `POWER` becomes 9 on the power stack, in a branch of its own: `devices-ops-renumber-power`, on `pss-2`.
- Power's protocol `Route` (4, the same as `Hibernate`) is not changed here. It is TheJat-WSL's `power.idl` and `abi.lock`, waiting for their yes (mailbox 170).

## How I checked it

- The kernel `cargo check --release` is clean. abi: 63 host tests pass.
- `init` and the drivers build for x86_64 and AArch64.
- Mailbox 166's claim of 9 for `PIN_AT_ROOT` is corrected in mailbox 171.

## Bugs

1. **Device op 8 was claimed three times, and 9 twice.**
   - **Evidence:** the merge plan's trial merge of `k14-prt-1` after `devpower-1`: `abi/src/lib.rs` conflicted on `POWER = 8` against `ROUTE = 8`. A survey of every branch on origin found `DMA_PIECES = 8` on 64 branches (desktop-6's stack).
   - **Cause:** mailbox 70 (devpower-1) and the K14 branches each took "the next number after DMA_MAP (7)", counting only main's ops. Nobody looked at the other branches' claims.
   - **Fix:** this branch (ROUTE 10, PIN_AT_ROOT 11) and `devices-ops-renumber-power` (POWER 9).
   - **Proof:** after both, no number in `abi::device`'s ops is used twice on any branch (the survey in devices.md, N).

## Testing note

- No boot changes. `prt64-test` and `power64-test` must pass as before: they reach the ops only through their names.
- If a K14 boot says `the kernel refused ...'s route: InvalidArgument`, the kernel and `user` were built from different `abi` versions. Rebuild both.
