# layouts-1: UK, Spanish and Italian keyboards (K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). Stacked on `reader-queue-1`. Boot tests: for a night test.*

## What was missing

K234 asks for "more keyboard layouts than US and Dvorak". desktop-5 added German and French, with AltGr and dead keys. Every branch, the mailbox and docs/items were searched first, and nobody had added more. The coordinator chose the UK, Spain and Italy next, after reader-queue-1.

## What changed

- **`input::Layout::Uk`, `Es`, `It`** (`uk`, `es`, `it`), on desktop-5's tables. Each layout is 87 characters a level, by set-1 scancode, with AltGr as a third level and dead keys as combining marks. They follow Linux's xkb `gb`, `es` and `it`, which is what a Linux user of these keyboards knows:
  - **UK:** £ on Shift+3, `"` and `@` swapped, `#` `~` beside Enter, `\` `|` on the ISO key, ¬ with Shift on the key left of 1, and AltGr+4 for €.
  - **Spanish:** ñ, ç, º and ¡ on their keys, with ¿, ª and · on Shift. The dead keys are ` and ´ (^ and ¨ with Shift), and ~ on AltGr+¡. AltGr gives `|` `@` `#` `~` `¬` `€` `[` `]` `{` `}` `\`.
  - **Italian:** è ò à ù ì on their keys, with é ç ° § £ on Shift. AltGr gives `[` `]` on è and +, `@` `#` on ò and à, `{` `[` `]` `}` on 7 to 0, `` ` `` `~` on ' and ì, and €. It has no dead keys.
- **Caps Lock** upper-cases ñ and ç as letters (desktop-5's rule: a key whose Shift is its capital), and leaves Italian's ò alone, whose Shift is ç.
- **The tables were generated, not typed:** a script started from the US tables and changed only each layout's keys, so no character can slip one key along the row. A host test checks each table is exactly 87 characters.
- **`search`** offers "keyboard uk", "keyboard es" and "keyboard it" (`abi::display::LAYOUT` 4, 5, 6, their places in `Layout::ALL`). `display layout NAME` takes them by name, through `Layout::ALL`, with nothing else to change.

## Bugs

1. **A test of mine took every layout's Q key for a letter** (found by the new `every_layout_has_a_name_it_is_found_by_and_whole_tables`, on its first run).
   - **Evidence:** it failed on `dvorak`.
   - **Cause:** on Dvorak, scancode 0x10 (the US Q) is `'`. The test assumed QWERTY's letter keys, not the layouts'.
   - **Fix:** it checks the A and C keys' places (0x1E, 0x2E), which are letters on every layout (a, a, q, a; j on Dvorak's C).
   - **Proof:** 114 input tests pass.

## Limits

- **The settings window's Keyboard page lists us and dvorak only.** `settings.rs` is not this lane's, so de, fr, uk, es and it are not on it. Its owner needs only add them (LAYOUT 2 to 6). Until then they can be chosen with `display layout NAME` or `search`.
- **xkb's fourth level** (AltGr with Shift) is not kept: only rare signs need it. Windows' Italian puts { } there (AltGr+Shift+è, +); here they are AltGr+7 and 0, as on Linux.
- **The UK's "extended" AltGr vowels** (á é í ó ú) are Windows', not xkb's `gb`, and are not here.

## Testing note

- Host:
  - `input`, 114 tests, 4 new: `the_uk_layout_has_its_pound_hash_and_backslash`, `spanish_has_its_letters_and_dead_accents` (´a, `e, ¨u, Caps on ñ ç, AltGr's signs, the dead ~ then n), `italian_has_its_accented_letters_and_altgr_signs`, and `every_layout_has_a_name_it_is_found_by_and_whole_tables`;
  - `make user64 unsafe-check`.
- **For a night test:** gui-test's layout step could switch to `es` and type `´` `a` and `ñ`, then require `á` and `ñ` at the shell's echo. Not added tonight (development only).
