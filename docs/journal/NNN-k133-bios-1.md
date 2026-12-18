# K133's last part: the BIOS loader's boot menu (k133-bios-1)

*Journal entry #NNN · MaK-WSL/boot, the night of 2026-12-17. Item 8 of the night's list (the user's yes). TheBootloader and TheKernel commits on branch `k133-bios-1` of each.*

## Why

K133 asked for a boot menu: which kernel, the command line edited, a recovery entry. The UEFI loader got it in entry 256, editing and recovery in 258, AArch64 in 294. The BIOS loader had none (documentation/02-booting.md: "The BIOS loader has no menu."), so a PC without UEFI, or one booted from the CD by BIOS, could not start recovery or give the kernel an option. That was the row's last part.

## The change

- **The rules, once more, with no I/O:** `bootloader/headers/boot/bootmenu.h`. It parses `menu.cfg` with the UEFI loader's rules (`uefi/menu.h`): `timeout N` (60 at most), `entry NAME | PATH | COMMAND LINE`, at most 9 entries, the same field sizes. The choice works the same way: a number boots that entry, Enter the first, no key for the timeout the first, any other key stops the countdown, and `e` then a number edits that entry's line (Backspace takes a key back). The prompt and the list are worded the same, so the boot tests' checks match too. It is pure C with no globals, because stage 2 is freestanding. Keys come from a callback, so the host tests can drive it. `uefi/menu.h` is not shared because it is written in UEFI's 16-bit characters and calls the firmware's console.
- **Keys and time through the BIOS:** `bios_wait_key(ticks)` in `stage2.asm`, built like `bios_transfer`: down to real mode, `int 16h` AH=01 to look for a key and AH=00 to take it, `hlt` between looks. It counts changes of the BIOS's tick count at 0040:006C (18.2 a second), so midnight's wrap does not matter. 0xFFFFFFFF waits for ever, 0 looks once. It goes through the BIOS, not the keyboard controller's ports, because a PC's USB keyboard reaches a loader only as the BIOS presents it.
- **`menu.c` in stage 2:** it reads `KERNEL/MENU.CFG` from the CD's ISO 9660 tree, or `kernel/menu.cfg` from an installed disk's EFI partition (the same file the UEFI loader reads, `install` copies it from `/boot`). It says the menu on the screen and the first serial port, and gives back the kernel path and command line. An entry's path, written the UEFI way (`\kernel\kernel.elf`), becomes the volume's: no leading separator, `/`, and upper case on the CD, whose names are upper case and compared exactly.
- **`load_kernel` (vfs.c):** the menu first. `default`, or no menu, keeps what stage 2 always booted: on an installed disk A/B's choice (`fat_choose_kernel`, which now returns the slot instead of writing the command line), else `KERNEL/KERNEL.ELF`. A kernel named by its file is no A/B try, so it gets no slot, as in the UEFI loader. The command line is `BootMenuCommandLine`: the entry's, then `slot=x` last (`recovery slot=a`). `g_commandLine` grew from 16 to 136 bytes for it. A kernel that cannot be opened is now said on the serial port too (`  cannot open KERNEL/NOTHERE.ELF`), so the test can see it; before, only the screen said "Failed to open KERNEL/KERNEL.ELF", whatever the name was.
- **`boot_print`** steps back a column for `\b`, used by the editor's "\b \b".
- With no `menu.cfg`, nothing changes: no wait, no lines, no command line.

## Bugs

### 1. The menu would have waited for ever: every IRQ is masked in stage 2

- **Evidence:** found in review, before any boot. `stage2.asm` writes 0xFF to both PICs' masks ("Disable the all irq lines") before protected mode. The first `bios_wait_key` turned interrupts on in real mode and waited for the BIOS's clock and keyboard interrupts, which a masked PIC never delivers.
- **Cause:** `bios_transfer`, which the routine was modelled on, never needed an IRQ: BIOSes poll their disks.
- **Effect it would have had:** the tick count never moves, so the countdown never ends; `hlt` never wakes; on SeaBIOS no key reaches `int 16h`. The first boot with a `menu.cfg` would have hung at the prompt.
- **Fix:** the routine saves the master PIC's mask, unmasks IRQ 0 and 1 for the wait, and puts the mask back after `cli` on the way up. The PIC is not remapped in stage 2, so they reach the BIOS's vectors 8 and 9.
- **Proof:** `bios-menu64-test`'s first boot ends its 1 s countdown by itself, and its second and fourth take keys (below).

### 2. Backspace would have drawn a glyph on the screen

- **Evidence:** found in review. `boot_print` writes every byte but `\n` as a character, and code page 437's 8 is a glyph (◘).
- **Fix:** `\b` steps back a column. The serial port gets the bytes as they are, which a terminal reads as a step back.
- **Proof:** the host test checks what the editor says ("recovery debugz\b \b"). The screen was not looked at.

### 3. The test's first boot stopped before the menu

- **Evidence:** the first `bios-menu64-test` (2026-12-17) failed with "the menu did not list its first entry". `build/bios-menu64/boot-1.log` ended at `[stage2] screen mode chosen; reading the kernel`, with no menu and no error.
- **Cause:** `boot` stops QEMU once the log has its text, and the text was the UEFI test's `memory map`. Under BIOS, stage 2 prints `[stage2] memory map, A20 and GDT done` long before the menu, so the boot was stopped at once. The loader was not at fault: ab64-test's steps 8 and 9, in the same run, read a menu from FAT and passed.
- **Fix:** every boot waits for the kernel's `^  memory map` (at a line's start, as ab-test does), and a comment says why.
- **Proof:** the second run (below).

No other bug found by review or by the tests below.

## Testing note

- **Host tests** (`make -C bootloader test`, with LLVM 18.1.3): 468 checks, 0 failed. `tests/bootmenu_test.c` is new. It covers menu.cfg's parsing (skipped lines, the timeout cut at 60 and a huge one, at most nine entries, long fields cut), `default`, paths for FAT and ISO 9660, the command line with and without a slot (the longest line and its slot both fit; in a small buffer the slot is kept whole), and the choice from scripted keys: the countdown asked as 36 ticks for 2 s, a key that is not a choice stopping it, a timeout of 0 as one look, editing with Backspace past the start, and a full line taking no more. The build gives no new warning.
- Boots (MaK-WSL, 2026-12-17, TheBootloader 98b1ce8, TheKernel 8baf8b4, KVM): `bios-menu64-test` passed (72 s, all five boots; the first run, at TheKernel's first commit, failed with bug 3 and booted nothing past stage2's map), `uefi-menu64-test` (13 s: the UEFI loader's menu, unchanged), `ab64-test` (73 s, steps 8 and 9 new), `install64-test` (72 s) and `boot64-test` (622 s: a BIOS boot with no menu.cfg goes straight on, as before).
