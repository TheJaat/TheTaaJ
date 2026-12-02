# K133 on AArch64: the boot menu, its command line through the device tree

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. A group of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged): MaK-WSL/boot's K133, its AArch64 part. Stacked on `sched-3`.*

## Why

**What K133 had:** the boot menu (entry 256) and its editing (entry 258), on the PC's UEFI loader only. On AArch64, the loader booted `\kernel\Image` and nothing else, with no command line.

**What was in the way:** a recovery start ("recovery", which init reads) could not be chosen there.

**Why AArch64 is a step of its own:** the kernel is given no boot-information block, only a device tree. A command line therefore goes where every AArch64 kernel looks for one: the tree's `/chosen` node, property `bootargs`.

## What changed

**The AArch64 loader (`bootloader/src/boot/uefi/aarch64.c`):**
- **The menu:** if the partition has `\kernel\menu.cfg`, the loader lists it and lets the user choose, with the PC's own `menu.h`: number keys, Enter, a timeout, "e" to edit. "default" as an entry's kernel is `\kernel\Image`.
- **The chosen kernel file is read.** A missing one says `cannot read \kernel\...`.
- **The command line goes into the tree's copy.** The loader already rewrites the tree, to list the memory the firmware keeps. Now `CopyStructure` also walks the structure block token by token:
  - it puts `bootargs` first in `/chosen`, leaving out any `bootargs` the firmware's tree had;
  - if there is no `/chosen`, it makes one at the end of the root;
  - the property's name is added after the old strings, and the sizes in the header follow;
  - a block it cannot make sense of is copied as it was, without the line.
- **No menu:** with no menu, or an empty command line, the tree is copied as before.

**The kernel:**
- `devicetree::Machine` reads `/chosen`'s `bootargs` into a `CommandLine`. It is copied, up to `abi::COMMAND_LINE_MAX` bytes and cut at a character's edge, because init is told it after the tree's memory may have gone to others.
- The kernel says it as the PC's does: `  command line   recovery`.
- It hands it to init as the message `cmdline`. init already reads that message on the PC ("recovery": no network, the kernel not marked good), and now does so on both machines.

**A/B (K132) is still the PC's only.** The AArch64 loader does not read `boot.state`.

## How I checked it

- **`kernel64-test`'s new devicetree test:** `bootargs` read; none when it is absent or empty; a long one cut to 126 bytes at a two-byte character's edge. The 29 devicetree tests pass.
- **`make aarch64-menu-test` (new, in `make test64`).** AArch64 under QEMU's UEFI firmware (AAVMF), whose keys come from the serial port. They are written to it here, once the menu is up. The partition gets a menu of three entries, and is booted three times:
  1. **No key:** the menu is listed, the first entry boots after its timeout, and the kernel says no command line.
  2. **"2":** `booting Recovery`, and the kernel says `command line   recovery`. It read its memory and CPUs from the rewritten tree.
  3. **"3":** `cannot read \kernel\nothere`.
- The loader builds with `-Werror`. No AArch64 boot passes `-append`, so the other AArch64 tests boot with no command line, as before.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

**1. The test's QEMU outlived its boot.**
- **Evidence:** the first run passed boot 1, then failed boot 2 with `Failed to get "write" lock` on the partition's image. Boot 1's QEMU was still running.
- **Cause:** the script killed `$!`, which is `boot-slots.sh`, the wrapper that waits for a free boot slot - not QEMU.
- **Fix:** QEMU is told to quit through its monitor, as `uefi-menu-test.sh` does, and the wrapper is waited for.
- **Proof:** the second run passed all three boots, and no QEMU was left.

## What is still missing

- **K132 and K134 on AArch64:** A/B kernels, and updating them.
- **BIOS:** no menu, no A/B. An installed disk does not boot from BIOS.

## Testing note

`make aarch64-menu-test`: `build/aarch64/menu/boot-{1,2,3}.log`. On AArch64 a command line from the menu is in the device tree's `/chosen` `bootargs`; the kernel prints `  command line   ...` after `[tree] machine`.
