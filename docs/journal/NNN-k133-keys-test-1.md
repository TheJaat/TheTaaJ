# K133: a boot test of the boot menus' keys (k133-keys-test-1)

*Journal entry · TheJat-WSL, 2026-12-25. K133 (the boot menu), TheJat-WSL's part: "a boot test of the keys (`uefi-menu-test.sh`, TheJat-WSL's)". MaK-WSL owns the menus' line editor (lineedit.h in the UEFI loader; the BIOS menu's use of it is still to come). TheKernel: kernel64/scripts/uefi-menu-test.sh, kernel64/scripts/bios-menu-test.sh. No loader code changed.*

## Step 0: what was there

- **The row** (era-21.md): the UEFI menu (entries 256, 258), AArch64 (294), the BIOS menu (`k133-bios-1`, entry 1011); `menu-edit-1` (a cursor, entry 1071) and `menu-edit-2` (Ctrl+U/K/W/A/E and Escape, entry 1072). Left: "the BIOS menu using `lineedit.h`; a boot test of the keys (`uefi-menu-test.sh`, TheJat-WSL's); consoles not 80 wide; what else recovery should leave out".
- **Branches:** `k133-bios-1`, `menu-edit-1`, `menu-edit-2` are all merged (TheTaaJ and TheBootloader). No branch has the BIOS menu on lineedit.h yet, and none has a key test. Nothing redone.
- **What the boots already drove:** `bios-menu64-test` (k133-bios-1) and `uefi-menu64-test` each boot a menu of three entries and type: nothing (the timeout), "2" (the recovery entry, its line), "3" (a missing kernel), and "e 2 debug Enter" (an edit). So "choose an entry, edit the command line, the recovery entry" was booted for both loaders already.
- **What no boot drove:** every key menu-edit-1 and menu-edit-2 added - the arrows, Home, End, Delete, Ctrl+A/E/U/K/W, Escape - and the help line. menu-edit-2's journal: "Not booted: the key wiring in menu.h is checked by the compiler and by reading only", and "a run with `ctrl-w` and `esc` would prove OVMF's delivery of Ctrl+letter as 0x01-0x1A end to end. Asked of its owner". Nor, in either loader, "any other key stops the countdown" or "Enter for 1", nor Backspace past the start of a line.

## What is new

**uefi-menu-test.sh** - after its four boots, nine more, each `e 2` on the recovery entry ("recovery") and then keys, through QEMU's PS/2 keyboard to OVMF, with the line the kernel got checked:

| Boot | Keys after `e 2` | The kernel's line |
|---|---|---|
| 5 | Ctrl+W, `quiet` | `quiet` |
| 6 | ` debug`, Escape, ` x` | `recovery x` |
| 7 | Ctrl+A, `safe `, Ctrl+E, ` one` | `safe recovery one` |
| 8 | Left x4, Ctrl+K | `reco` |
| 9 | Left x2, Ctrl+U | `ry` |
| 10 | Home, `x`, End, `z`, Left, Delete | `xrecovery` |
| 11 | Ctrl+U (at the end) | none at all |

Boot 4's log must also have the editor's help line. Then the countdown: **12**, Space, 2 s with no key (longer than the 1 s timeout), "2" - the recovery entry boots, which it cannot if the countdown went on (the first entry would have booted); **13**, Space, 2 s, Enter - the first entry.

**bios-menu-test.sh** - the BIOS menu's own keys (int 16h), four more boots: **6**, `e 1` and `recovery` typed into the first entry's empty line; **7**, `e 2`, ten Backspaces (two past the line's start, which take nothing) and `safe` - the line `safe`; **8** and **9**, the countdown stopped by Space, then "2" after 2 s, and Enter after 2 s. The BIOS editor has Backspace alone until it takes up lineedit.h (MaK-WSL's); its keys then can be added here as in the UEFI test.

Both scripts' typing loop takes a word `pause`: 2 s with no key.

## Bugs

None found in the loaders. Two in the new test, found by its runs:

1. **Boot 11's check failed on a run that was right.** `FAIL: Ctrl+U emptied the line, but the kernel got one`: the check looked for "command line" anywhere in the log, and the editor's own prompt prints `command line: ...` as it redraws. The kernel says `  command line   <line>`; the check now looks for that form alone, as boot 1's sibling checks for lines do. The log of that run had no such line: the loader was right.
2. **Boot 10 could not tell Delete from Backspace** (see Tests: the mutant that survived); the key typed after End is `z` now.

## Tests

- **Boots** (KVM, 2026-12-25): **uefi-menu64-test passed** (13 boots: `the UEFI boot menu: listed, ... the editor's keys - Ctrl+W, Escape, Ctrl+A/E, Left with Ctrl+K and Ctrl+U, Home, End and Delete - each gave the kernel the line expected; a key that is no choice stopped the countdown, and Enter chose the first entry`); **bios-menu64-test passed** (9 boots).
- **Hand mutants of the loaders** (the keys the test is meant to catch going wrong; each built, the menu test booted, the file put back): in menu.h, Ctrl+W ignored, Escape ignored, Ctrl+E ignored, Ctrl+K killing to the start, Ctrl+U killing to the end, Delete acting as Backspace, Home ignored, a key not stopping the countdown, Enter no choice; in bootmenu.h, a key not stopping the countdown, Backspace past the line's start, Enter no choice: **12 of 12 killed**, each by the boot meant for it (`the kernel's command line is "recoveryquiet", not "quiet"`, `... "very", not "reco"`, `a key that is no choice did not stop the countdown:   booting TheTaaJ`, ...). Mutants that left a line-editor function unused were first refused by the compiler (-Werror); they were rerun with the function still referenced, so each was killed by a boot.
- **One survived at first: Delete acting as Backspace.** Boot 10 typed `y` after "recovery", so the Delete (the `y` after the cursor) and a Backspace (the `y` before it) gave the same line. The key typed is now `z`: the mutant gives "xrecoverz" and is killed; the test passes with the loader as it is.

## Left

- **The BIOS menu on lineedit.h** (MaK-WSL's): when it comes, the UEFI test's boots 5-11 apply to it word for word (int 16h gives Ctrl+letter as 0x01-0x1A in AL, Escape as 0x1B; the arrows, Home, End and Delete as scan codes with AL 0).
- Consoles not 80 wide, and what else recovery should leave out: as the row says.

## The goals

Every key the menus offer is pressed in a boot, by the firmware's own keyboard path, and the line the kernel gets is the one the keys should give.

## Testing note

- `make uefi-menu64-test`: 13 boots, each stopped at the kernel's memory map (about 3 s each with KVM).
- `make bios-menu64-test`: 9 boots.
- By hand: `make run64-uefi`, at the menu `e`, `2`, then the keys of the table above.
