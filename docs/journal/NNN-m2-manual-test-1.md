# The tests by hand of Milestones 1 and 2, on a simulated PC (m2-manual-test-1)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `watchdog-wdat-1`.*

## Why

A milestone's simulated half is done when the user has tried it by hand. Milestone 1 is about a PC started from a stick, with a disk to install on and other people's sticks in a hub. No command put those together: `run64` has a CD and one disk, `run64-stick` a stick and nothing else.

## What it is

- **The PC:** `tools/handtest/pc.sh`: UEFI, an empty 8 GB NVMe disk, two USB controllers, a hub on the second one with a FAT32, an exFAT, an NTFS and an ext4 stick. `make pc64` builds it in `build/pc/`; `make run64-pc` starts it and builds nothing, so files stay; `PC_STICK=no` pulls TheTaaJ's stick out. It never opens `build/taaj-disk.img`.
- **The pages:** `docs/milestones/M1-manual-test.md` and `M2-manual-test.md`. What "you should see" is copied from a real run.
- **The test:** `make handtest64-test` (in `make test64`) types the pages' steps on the same PC, three starts. A step that stops working fails here before the user meets it. Not typed: the SysRq key (`sysrq64-test` presses it) and the menu's Power Down (the monitor presses the same button).

## Testing note

- Automated: `make handtest64-test`.
- By hand: the two pages.
