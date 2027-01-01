# The boot menu's line editor gets a cursor (menu-edit-1)

*Journal entry #1071 · MaK-WSL/boot, 2026-12-18. On `main` (63ee58680). K133 (the boot menu), its follow-on: the entry editor of entry 258 only added at the end and took off the last character. TheBootloader: src/boot/uefi/lineedit.h (new), menu.h, the UEFI Makefile, tests/lineedit_test.c (new), the tests' Makefile and harness; TheTaaJ: the pointer, this entry, a who-does-what row. No ABI, no kernel change; no file of TheJat-WSL's.*

## Why

"e" at the UEFI menu edits an entry's command line before it boots (K133, entry 258) - the way to boot once with `selftest=quick` taken out, `aslr=off` or `recovery` put in. But the editor was append-only: typed keys went on the end, Backspace took the last one off. To change one word in the middle of a line meant deleting back to it and typing the rest again. With boot-11 every ordinary boot's line is `selftest=quick`, so editing it is now the usual way to ask for something else once.

## What changed

**bootloader/src/boot/uefi/lineedit.h (new), pure C.** A `LineEdit`: the buffer, its length, its capacity, the cursor (0..Length: before which byte the next goes) and the window's first byte.
- `LineBegin` (the cursor at the end, as before; a text longer than its buffer cut, zero-ended), `LineInsert` (printable ASCII only, at the cursor; refused when the buffer and its zero are full), `LineBackspace` (the byte before the cursor), `LineDelete` (the byte under it), `LineLeft`/`LineRight`/`LineHome`/`LineEnd`.
- `LineWindow(Width)`: the field shows the cursor; the cursor may stand after the last byte, so it has a cell of its own and at most Width - 1 bytes come before it. The window follows the cursor past either edge, stays put while the cursor moves inside it, and comes back when the line gets shorter so the field stays filled. `LineShown` says how many bytes the field shows.
- No firmware, no screen: built by stage 2's 32-bit compiler in the host tests as it is by clang in the loader - the code tested is the code that boots (as crashrec.h and relocate.h).

**menu.h.** `MenuEdit` reads keys and draws; lineedit.h edits.
- Keys: printable - inserted at the cursor; Backspace (8); EFI scan codes Left (0x04), Right (0x03), Home (0x05), End (0x06), Delete (0x08) when `UnicodeChar` is 0 (UEFI 2.10, table 12.3); Enter ends, as before. Anything else does nothing.
- Drawing (`MenuDrawLine`): `\r`, the prompt, the window's text padded with spaces to the field's width, then the console's cursor brought back onto the editor's with backspaces - UEFI's OutputString takes a backspace as "one column left", erasing nothing. So nothing needs `SetCursorPosition` or `QueryMode` (untyped in efi.h, never used by the loader), and a serial console sees only `\r`, text and `\b`. The field is 63 cells: an 80-column console (mode 0, which every UEFI console has) less the 16-cell prompt, less the last column, where writing wraps the cursor to the next line on some consoles.
- The line is redrawn only when a key changed something (a refused key, Left at the start: nothing is drawn).
- The firmware's cursor is turned on while editing (`EnableCursor`, cast to its real type; a console that cannot answers Unsupported, and the line is right all the same) and off after.
- menu.h's opening comment says what the editor does now.

**The UEFI Makefile.** `menu.h` and `lineedit.h` are in both object rules' dependencies: before, `main.obj` did not list menu.h at all, so a change to the menu alone did not rebuild the PC's loader.

**tests/.** `lineedit_test.c` (new), its object in the tests' Makefile, `lineedit_tests()` in the harness.

## Bugs

**Bug 1 (found writing the tests): the UEFI loader did not rebuild when only menu.h changed.**
- *Evidence:* bootloader/src/boot/uefi/Makefile's rule for `%.obj` (main.c) listed efi.h, common.h, elf64.h, relocate.h, verify.h... but not menu.h, which main.c includes; aarch64.obj's rule had it.
- *Cause:* menu.h was added (K133) to aarch64's rule and not to the PC's.
- *Fix:* menu.h and lineedit.h in both rules.
- *Proof:* by reading the two rules; make rebuilds an object exactly when a listed file is newer.

**Bug 2 (in my own first test, before the commit): a test that could not see a lost zero.** A mutation that stopped `LineInsert` moving the line's ending zero passed every check: the test's buffer happened to hold zeros past the line. Fixed by filling every test buffer with 0x55 first; the same mutation now fails 13 checks.

## Tests

- Bootloader host tests (`make -C bootloader/tests`): 459 checks, 0 failed. New in `lineedit_test.c`: begun at the end; typed at the end, start and middle; Backspace and Delete in the middle and at both ends (refused where there is nothing); Left/Right stopping at the ends; control characters refused; the buffer full refused at the end and at the start, its zero kept; a text longer than its buffer cut; the window - the end of a long line shown with the cursor's cell, Home bringing it back, not moving while the cursor is inside, following right and left, coming back after the line got shorter; and every cursor place at every width 0-19, the cursor always inside its field.
- Mutations, each seen failing, then restored: the window giving the cursor no cell of its own (4 failed), `LineInsert` not moving the zero (13 failed, after Bug 2's fix).
- `make uefi-loader` (BOOTX64.EFI) and the AArch64 loader (BOOTAA64.EFI, `make -C bootloader/src/boot/uefi aarch64`): both built under `-Werror`, no warnings but lld-link's existing `-dll:no` one.
- Not booted (the night tests are TheJat-WSL's).

## What is still missing

- **The BIOS loader's menu** (k133-bios-1, unmerged, not on main) has its own editor; once it is merged, it can use lineedit.h too (it is pure C, and stage 2's compiler already builds it in the tests).
- A console wider or narrower than 80 columns: the field stays 63 cells (QueryMode would give the real width; mode 0 is always 80x25).
- No undo, no Escape to give back the file's line (Enter, then the next boot, has the file's line again anyway).

## The goals

A recovery path that is pleasant to use: changing one word of a boot line before it boots, as GRUB's editor allows. The editing is pure, host-tested C - every cursor place at every width checked - and the drawing uses only what every UEFI console has.

## Testing note

Hand steps (`make run64-uefi`, or a real PC): at the menu press `e`, then `1`; the line `selftest=quick` appears with the cursor after it. Home, then Right three times: the cursor under `f`; type `X`: `selXftest=quick`; Delete: `selXtest=quick`... Backspace twice from the end, End/Home, and a line typed past 63 characters (it scrolls; Home shows its start). Enter boots with the line as edited (e.g. `selXtest=quick` is not `selftest=quick`, so every self-test runs). Boot tests that cover the loader with no editing: boot64-uefi, aarch64-uefi, secureboot64; the bootloader host tests (`make -C bootloader/tests`, part of the host tests).
