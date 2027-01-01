# The boot menu's line editor gets the readline keys and Escape (menu-edit-2)

*Journal entry #1072 · MaK-WSL/boot, 2026-12-18. On `menu-edit-1` (unmerged). K133 (the boot menu), the second follow-on: entry NNN-menu-edit-1 gave the entry editor a cursor and left "no Escape to give back the file's line" missing. TheBootloader: src/boot/uefi/lineedit.h, menu.h, tests/lineedit_test.c; TheTaaJ: the pointer, this entry, a who-does-what row. No ABI, no kernel change; no file of TheJat-WSL's.*

## Why

"e" at the UEFI menu edits an entry's command line once, before it boots. The usual edits are taking an option out (`selftest=quick`, every ordinary boot's line since boot-11) or the whole line, and putting one in. With menu-edit-1's editor that was a Backspace a character; and a slip had no way back but Enter and a reboot. Anyone who has used a shell, GRUB's editor or a Unix terminal reaches for Ctrl+W, Ctrl+U, Ctrl+K, Ctrl+A/E - and Escape to undo.

## What changed

**bootloader/src/boot/uefi/lineedit.h** (pure C, as before):
- `LineSave(L, Copy)`: keeps the line as it is now in a buffer of the same capacity that the caller gives (the editor owns no memory; MenuEdit's is on its stack). `LineBegin` clears the field, so nothing is kept unless asked for.
- `LineRevert`: Escape - the kept line back, the cursor at its end and the window at the start, as when editing began. 0 (nothing to redraw) when nothing was kept or the line and cursor are already that; the same text with the cursor moved only puts the cursor back.
- `LineKillStart` (Ctrl+U: everything before the cursor), `LineKillEnd` (Ctrl+K: the cursor's byte and after), `LineKillWord` (Ctrl+W: the spaces just before the cursor, then the non-spaces before those - readline's unix-word-rubout, so `aslr=off` goes as one word, as the command line's options are space-separated). Each 0 when there is nothing to take.
- `LineRemoveRange(At, Count)` moves the rest, the zero included, down once; `LineRemove` (Backspace, Delete) is now `LineRemoveRange(At, 1)`.

**bootloader/src/boot/uefi/menu.h** - reads the keys:
- Escape: `ScanCode` 0x17 (`SCAN_ESC`) with `UnicodeChar` 0, as the spec gives it; also the character 0x1B, which a firmware passing a terminal's bytes through may give (EDK2's TerminalDxe turns a lone ESC into SCAN_ESC after a pause).
- Ctrl+letter: `EFI_INPUT_KEY` carries no shift state, and the spec lists only NUL, BS, TAB, LF and CR as control characters. But EDK2 - OVMF, AAVMF and most PC firmware - hands Ctrl+a..z to `ReadKeyStroke` as `UnicodeChar` 0x01..0x1A from its PS/2 and USB keyboard drivers, and its serial terminal driver passes the terminal's own byte, which is the same. So Ctrl+A 0x01, Ctrl+E 0x05, Ctrl+K 0x0B, Ctrl+U 0x15, Ctrl+W 0x17. Ctrl+W's 0x17 is a `UnicodeChar` and SCAN_ESC's is a `ScanCode` with UnicodeChar 0, so the two are told apart. A firmware that drops Ctrl combinations leaves those keys doing nothing; Home, End, Escape and the rest still work. Written in a comment by the defines.
- The help: a line above the field when editing begins, `  Enter boots, Esc undoes all, Ctrl+A/E home/end, Ctrl+U/K/W del start/end/word` - 79 cells, the last column left alone as for the field. The menu's own line ("Choose 1-3, Enter for 1, e to edit one; ...") is unchanged and still true. menu.h's opening comment and MenuEdit's say what the keys do.

## Bugs

None found. (The new code's own first review: Ctrl+W's 0x17 and SCAN_ESC's 0x17 could have been confused had Escape been tested on the code alone; the check is `C == 0 && ScanCode == SCAN_ESC`, and Ctrl+W is tested on `C`.)

## Tests

- Bootloader host tests (`make -C bootloader/tests`): 484 checks, 0 failed (459 before, 25 new in `lineedit_test.c`): Ctrl+W at the end, over one space, over two spaces and `a=b`, in the middle (the rest moved down), inside a word (only what is before the cursor), refused at the start, the zero kept; Ctrl+U in the middle, refused at the start and on an empty line; Ctrl+K in the middle, at the start, refused at the end; Escape with nothing kept, with nothing changed (no redraw), after a cursor move, after a longer line that moved the window (window back at 0), after an emptied line, after a changed last byte, after a line one shorter and one longer; the copy zero-ended, the line's zero kept. Every buffer filled with 0x55 first (menu-edit-1's Bug 2).
- Mutations, each seen failing, then restored: LineRevert taking a shorter line for the same (no check of the kept line's end): 2 failed; Ctrl+W not skipping the spaces before the cursor: 3 failed; LineRemoveRange not moving the zero: 19 failed.
- `make uefi-loader` (BOOTX64.EFI) and the AArch64 loader (BOOTAA64.EFI, the UEFI Makefile's `aarch64` target with TheTaaJ's variables): both built under `-Werror`, no warnings but lld-link's existing `-dll:no` one.
- Not booted: the key wiring in menu.h is checked by the compiler and by reading only (boots are the night tests', TheJat-WSL's).

## What is still missing

- **A boot test of the keys.** `uefi-menu64-test` (kernel/kernel64/scripts/uefi-menu-test.sh, TheJat-WSL's file) types `e 2 spc d e b u g ret` through QEMU's monitor; a run with `ctrl-w` and `esc` (QEMU's sendkey names) would prove OVMF's delivery of Ctrl+letter as 0x01-0x1A end to end. Asked of its owner, not written here.
- The BIOS loader's menu (k133-bios-1, unmerged) - once merged, it can use lineedit.h, these keys included.
- Escape gives back the line as editing began, not one step: no undo history.
- A console narrower than 80 columns: the help line and the field assume mode 0's 80.

## The goals

A recovery path that is pleasant to use: the keys everyone's fingers already know, in the one editor that runs before the kernel. The editing is pure, host-tested C, the code tested is the code that boots, and every key degrades to doing nothing on a firmware that does not deliver it.

## Testing note

Hand steps (`make run64-uefi`, or a real PC): at the menu press `e`, then `1`; the help line appears, then `selftest=quick` with the cursor after it. Ctrl+W: the line is empty. Escape: `selftest=quick` again, cursor at the end. Type ` aslr=off`, Ctrl+A (cursor at the start), Ctrl+K (empty), Escape (back). Home, Right four times, Ctrl+U: `test=quick`; Ctrl+E, Backspace six times... Enter boots with the line as edited. On a serial console (`-serial stdio`), Escape may come a moment late (the terminal driver waits to see it is not the start of an arrow key's sequence). Boot tests that cover the loader with no editing of these keys: boot64-uefi, aarch64-uefi, secureboot64, uefi-menu64 (its plain edit); the bootloader host tests (part of the host tests).
