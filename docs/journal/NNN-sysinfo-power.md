# sysinfo shows power (sysinfo-power: K246, K247 with K227)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 4. `sysinfo-1` (TheJat-WSL/Track D's) and `power-2` merged, and one line on top. Merge after both.*

## What changed

- **The merge** (both repositories): TheKernel's `abi/src/lib.rs` and `kernel64/src/ipc.rs` had both branches' new calls at the same place - `MACHINE_INFO` (74, sysinfo-1) and `ENERGY_INFO` (75, power-2). Resolved by keeping both, `MACHINE_INFO` first; nothing else conflicted. TheTaaJ: only the kernel pointer.
- `sysinfo` has a **Power** line: the profile, and the package's watts or why there are no energy counters (`Power          profile balanced; no energy counters (a virtual machine)`), from ENERGY_INFO as `energy` reads it.
- `sysinfo-test.sh` checks it.

## How I checked it

- Builds: the ISO.
- `sysinfo64-test`'s x86 boot (BIOS) under the test lock (KVM): passed - `Power          profile balanced; no energy counters (a virtual machine)`. AArch64's reason ("not read on this architecture yet") was wrong before power-2's fix, merged here; `aarch64-sysinfo-test` after it, under the lock: passed.

## Bugs

- The automatic merge of `ipc.rs`, both sides kept, lost the closing brace of `machine_info` (the two functions were added at the same line): a compile error, the brace put back.

## Testing note

`sysinfo64-test` and `aarch64-sysinfo-test` now also look for the Power line.
