# power's Route made 12 (k14-power-route-12, K14)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `k14-route-first` (TheTaaJ d29d19e39). TheKernel: branch `k14-power-route-12` (99b0955) on `devices-ops-renumber`'s 187919e. TheJat-WSL's yes for their `idl/power.idl` and `idl/abi.lock` (mailbox 30, answering 170).*

## Why

K14's `Route` (init asks power where a PCI pin arrives) took request 4 in the power protocol: the next free number on `main`. On the power stack, 4 to 11 are already taken:
- `Hibernate` 4, `Woke` 5, `Battery` 6, `Batteries` 7 (suspend-1, battery-2);
- `Watch` 8, `Event` 9, `Hold` 10, `Ready` 11 (power-usb-1).

So merged together, init's route question and power's hibernate request would be one number. power would answer a hibernate as a route, or the other way round. The merge plan's trial found it (devices.md, N).

## What changed

- `idl/power.idl`: `request Route 12`. `idl/abi.lock`: `power 2 Route 12 bus:u8 device:u8 pin:u8`. These are the two lines TheJat-WSL said yes to.
- `make idl` wrote `protocols/src/power.rs` (`OP_ROUTE` 12), `protocols/include/taaj/power.h` and `docs/protocols/power.md` again.
- TheKernel's `abi::power::ROUTE`, the byte init sends and power matches, is now 12 too, with a comment saying why.
- `user/src/bin/power.rs` gets a build-time check, `const _: () = assert!(power::ROUTE == protocols::power::OP_ROUTE);`. The ABI constant and the IDL's number can no longer drift apart. I didn't add a test to `protocols/src/tests_nic_power.rs` because it is TheJat-WSL's file.

## How I checked it

- `make idl-check` passes.
- protocols' tests: 41 pass.
- The kernel `cargo check --release` is clean.
- `init` and `power` build for x86_64 and AArch64, and the new assertion holds.
- Boot tests: for the night (`prt64-test`; after the merge, `suspend64-test` and `power64-test`).

## Bugs

1. **K14's `Route` and the power stack's `Hibernate` were both request 4.**
   - **Evidence:** the trial merge (devices.md, N): `idl/power.idl` had `request Route 4` and `request Hibernate 4`.
   - **Cause:** K14 counted only `main`'s numbers.
   - **Fix:** 12, with the build-time check.
   - **Proof:** `idl-check`; no branch on origin uses 12 in `power.idl` (surveyed 2026-12-11).

## Testing note

- `prt64-test` must route as before.
- If init's routes are never answered after the merge, power was built with an old `abi`: the question's first byte must be 12.
