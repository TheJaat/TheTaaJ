# A boot menu in the UEFI loader

*Journal entry #NNN · a step, MaK-WSL/boot's K133 (a boot menu; its UEFI part). K132 (two kernels, A and B) and K134 (where kernels live), planned for the same branch, are not built: see the end. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

The loader booted one file, `\kernel\kernel.elf`, with no command line. To try a new kernel, keep an old one to go back to, or boot with something different on the command line, the machine needs a menu.

## What changed

**1. `\kernel\menu.cfg`** (the bootloader's `src/boot/uefi/menu.h`). When the ESP has it, the x86 UEFI loader lists its entries. A number key boots that entry, and Enter the first. After `timeout` seconds with no key the first boots by itself; any other key stops the countdown.
```
timeout 3
entry TheTaaJ | \kernel\kernel.elf |
entry Recovery | \kernel\kernel.elf | recovery
```
- Each entry is a name, a kernel file on the ESP, and the command line the kernel is given: the protocol's `CommandLine`, which the kernel prints ("command line   recovery").
- Lines over 255 bytes, names over 47, paths over 95, command lines over 127 are cut. At most 9 entries. A timeout over 60 is 60.
- **With no menu.cfg nothing changes**: the loader boots `\kernel\kernel.elf` at once. No boot test waits on a menu.
- A missing kernel file is said by name ("cannot read \kernel\nothere.elf"), and the loader stops, as it did for the one kernel.

**2. `uefi-menu64-test`** (`scripts/uefi-menu-test.sh`; in `make test64`). It copies the ESP, gives it a menu of three entries, and boots it three times, as far as the kernel's first lines:
- no key: the first entry boots after its timeout, with no command line;
- "2" typed at the menu: the recovery entry boots, and the kernel says its command line;
- "3" typed: the loader says it cannot read the missing kernel.

It runs QEMU itself: `qemu-boot.sh` types only once the kernel's keyboard driver is ready, long after a menu in the firmware is gone.

## Bugs

None found.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (KVM):

| Test | Result |
|---|---|
| `uefi-menu64-test` | passed: three boots - no key (the first entry), "2" (its command line `recovery` reached the kernel), "3" (`cannot read \kernel\nothere.elf`) |
| `boot64-uefi-test` (with `smp64-test`) | passed: the UEFI boot with no menu file is as before |

A full `make test64` has not been run on this branch.

## What is still missing

- **The recovery entry does nothing different yet.** The kernel prints its command line but does not pass it on. init would have to read it, and start only a shell for "recovery".
- **BIOS and AArch64 have no menu.** The BIOS loader is in 16-bit assembly and C (stage2), and AArch64's UEFI loader is `aarch64.c`; `menu.h` can serve the second as it is.
- Editing a command line at the menu.
- **K132, two kernels A and B: not built.** "Tried once, marked good once it has booted, back to the other if not" needs the loader to write the ESP (a count of tries) and TheTaaJ to mark a boot good on the ESP (J68 writes FAT). With the menu, two entries can already name two kernel files.
- **K134, where kernels live and how they are updated: not built.** It is a decision for the user (on the ESP, or a loader that reads TaajFS), with K12.

## Testing note

```
make uefi-menu64-test
```

| Look for | You should see |
|---|---|
| `build/uefi-menu64/boot-2.log` | the menu's three lines, `booting Recovery`, and the kernel's `command line   recovery` |

To try it by hand: put a `menu.cfg` in the ESP's `\kernel\` and `make run64-uefi`.
