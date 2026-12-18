# Ordinary boots take the quick self-tests: a menu for use on the run CD, the stick and installed disks; every test boot unchanged (boot-11, K259)

*Journal entry #NNN · MaK-WSL/boot, 2026-12-18. On `main` (63ee58680). TheTaaJ: Makefile, docs/items/era-21.md.*

## Why

The user, 2026-12-18, asked whether ordinary boots should default to `selftest=quick` (K259's step 2: the desktop in about 1.2 s under KVM, against 7-8 s with every self-test), and answered: **"yes, make selftest=quick the default for ordinary boots"**. The condition, from the same exchange: every test boot keeps running all the self-tests.

boot-5 (entry 464) added the kernel option `selftest=quick` (the memory and timer checks only) and boot-9 measured the boot for use with it (quickboot64-test): the desktop in 1.18 s, the shell in 1.35 s, UEFI under KVM. Which boots got it was left to the user. Until now no boot a person makes did.

## What changed

**The design: the kernel's own default stays "every self-test", and only the images a person boots carry a menu that asks for the quick ones.** A test image has no menu.cfg, the loaders then boot with no command line, and every self-test runs exactly as before - so no test script and no test's expected line changes. The alternative (the kernel's default flipped to quick and `selftest=full` added to every test boot) would have touched most of the boot test scripts, which are TheJat-WSL's, and every test that boots by default.

The menu (`use-menu` in the Makefile):

    # The boot for use (K259, boot-11): the quick self-tests.
    # 2 or 3 pressed as the machine starts: every self-test, or recovery.
    timeout 0
    entry TheTaaJ | default | selftest=quick
    entry TheTaaJ, every self-test | default |
    entry Recovery, every self-test | default | recovery

- **`default`, not `\kernel\kernel.elf`:** both loaders boot A/B's kernel (K132) for `default` and move boot.state on; a named file is "not a try" (main.c, and k133-bios-1's bootmenu.h). An installed system with a kernel path would never try a new kernel.
- **timeout 0:** no wait, which is K259's point. A number pressed while the machine starts is still read first: the UEFI menu's loop reads a key before it looks at the time left, and the BIOS menu (k133-bios-1) asks for a key with no ticks left, which takes one already waiting.
- **Recovery keeps every self-test:** a recovery boot is for a machine that is not well, where a check that finds something is worth its 6 s.

Each boot path, before and after:

| Boot | Before | After |
|---|---|---|
| `make run64` (BIOS, CD) | the tests' ISO, no menu: every self-test | `run-iso64`'s CD; the BIOS loader reads its KERNEL/MENU.CFG once k133-bios-1 is in (in full-1220) - until then it reads no menu and every self-test runs, as before |
| `make run64-uefi` (UEFI, CD) | the tests' ISO: every self-test | `run-iso64`'s CD, its ESP with the menu: quick |
| `make run64 RUN_SELFTEST=full` (new) | - | the tests' ISO: every self-test |
| `make stick64` / `run64-stick(-uefi)` | the tests' ISO tree and ESP: every self-test | run-iso64's tree and ESP: quick (UEFI now; BIOS with k133-bios-1) |
| a disk installed from the stick or a run disk (`install`) | /boot had no menu.cfg: every self-test | run-disk with RUN_DISK_BOOT=yes puts /boot/menu.cfg; `install` copies it to the ESP (it already copied one if /boot had it): quick, A/B kept |
| every test image (image64.iso, the test disks, quick-iso64, the menu tests' own menus, install64's, ab64's, stickinstall64's, satainstall64's, handtest's disks - all `put-boot` without the menu) | as before | as before |

`run-iso64` copies `build/iso64` to `build/run64/iso`, writes the menu to `kernel/menu.cfg` there (the ISO 9660 tree's KERNEL/MENU.CFG, as KERNEL/KERNEL.ELF is the BIOS loader's kernel) and into its `efiboot.img` (`::/kernel/menu.cfg`), and makes `build/run64/run64.iso` as quick-iso64 makes its image. The tests' `image64.iso` and `build/iso64` are not touched. stick64 builds its hybrid image from that tree instead of `ISO64_DIR`.

The run disk's menu is put after `put-boot`, not inside it: `put-boot` is shared with install64, ab64, handtest, stickinstall64 and satainstall64, whose installed disks must keep booting with every self-test.

docs/items/era-21.md: K259's row says the choice was made and built here; "the self-tests' default (the user's)" leaves its "Left".

## Bugs

None found in the change. One consequence handled: docs/testing-notes.md has about 60 steps that read a `[selftest]` line in the log after `make run64` (the testing notes of entries 044 on). With a quick boot those lines are not printed. `make run64 RUN_SELFTEST=full` boots the tests' CD for them, as before; pressing 2 at the start does the same. testing-notes.md is rebuilt from the journals by tools/testing-notes.py (TheJat-WSL's), whose header could say so - asked of TheJat-WSL.

## Tests

- `make -n -o iso64 run-iso64`: the copy, the menu, the mcopy into the copy's ESP and the mkiso of build/run64/run64.iso, nothing written into build/iso64.
- `make -n ... run-disk RUN_DISK_BOOT=yes`: put-boot, then the menu put as boot/menu.cfg.
- `make -n run64`: `-cdrom build/run64/run64.iso`; with `RUN_SELFTEST=full`: `-cdrom build/image64.iso`.
- The menu text parsed by the shared parser itself (k133-bios-1's headers/boot/bootmenu.h, compiled on the host): 3 entries, timeout 0, the first `selftest=quick`, the second no command line, the third `recovery`, all three `default`. The UEFI loader's MenuParse (menu.h) splits the same way (read side by side).
- No test target depends on run-iso64, stick64, run64 or run-disk (grepped the Makefile and every script).

## What is still missing

- The BIOS half waits for k133-bios-1 (in full-1220): until it is merged, a BIOS boot of the run CD or the stick reads no menu and runs every self-test.
- AArch64's ordinary boots (`run-aarch64`, `run-aarch64-uefi`) are not changed: their ESP (aarch64-esp) is shared with the AArch64 tests. A copy for use, as run-iso64 is, is the next step.
- `make run64-pc` (tools/handtest, TheJat-WSL's) is not changed.
- A boot of each changed path (run64-uefi, the stick, an install from the stick) to see `self-tests: the quick ones only` in the log: none was run (development only today).

## The goals

The desktop in about a second for a person who just boots TheTaaJ, while every test keeps checking everything at every boot: speed where it is felt, proof where it is needed. Nothing hidden: the menu says which entry is quick, every self-test is one key away, and recovery checks everything.

## Testing note

Docs and Makefile only; nothing in the kernel or the loaders changed. Every test boot must be unchanged - boot64, boot64-uefi, aarch64, quickboot64, install64, ab64, bios-menu64, uefi-menu64, aarch64-menu, stickinstall64, satainstall64, handtest64 - since none boots run-iso64's CD, the stick, or a run disk's /boot: their images have no menu as before. To see it by hand: `make run64-uefi` - the log shows `booting TheTaaJ` and `[kernel] self-tests: the quick ones only (selftest=quick)`, and the desktop comes up in about a second and a half; press 2 while it starts for every self-test. `make run64 RUN_SELFTEST=full`: every `[selftest]` line, as the older testing notes expect. `make stick64`, boot it with `make run64-stick-uefi`, run `install` to a second disk, and boot that disk: quick again, and `\kernel\menu.cfg` on its ESP.
