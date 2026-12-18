# Colemak, Swedish, Finnish, Portuguese, Swiss German and Russian keyboards (layouts-2: K234)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-18. On `main` (63ee58680, TheKernel 0c2b8b6). No kernel change. Boot tests: for a night test.*

## Why

K234 asks for "more keyboard layouts than US and Dvorak". desktop-5 (entry 406) added German and French, layouts-1 (entry 591) the UK, Spain and Italy, settings-layouts-1 (entry 608) put them in the settings window: seven in `input::Layout::ALL`. The next most asked for on Linux are Colemak, the Nordic keyboards, Portugal's, Switzerland's and the Cyrillic ones. This branch adds six: `colemak`, `se`, `fi`, `pt`, `ch` and `ru`.

## What changed

- **Six layouts in `input`** (`input/src/lib.rs`), on layouts-1's tables: 87 characters a level by set-1 scancode (to 0x56, the ISO key), plain, Shift and AltGr, dead keys as combining marks. `Layout::ALL` is 13 long; the new ones go at the end (places 7 to 12), so the values the settings window and `search` already send (0 to 6) keep their meaning.
- **The tables come from xkb, generated, not typed.** libxkbcommon 1.13.1 (through ctypes) compiled each layout from xkeyboard-config 2.46's symbols files in `/usr/share/X11/xkb/symbols` and was asked, key by key, which keysym Shift and AltGr (Mod5, xkb's ISO_Level3_Shift) give, and at which level. The files:
  - `us`, section `colemak` (which includes `us(colemak_base)` and sets `key <CAPS> { [ BackSpace ] }`);
  - `se`, section `basic` (`latin(type2)` + `se(se)`);
  - `fi`, its default section `kotoistus` (SFS 5966:2019);
  - `pt`, section `basic` (`latin(type4)`);
  - `ch`, section `de` (which is `ch(basic)`: `latin` + the Swiss German keys);
  - `ru`, its default section `winkeys` (ЙЦУКЕН from `ru(common)`, with № ; : ? on Shift+3 to 7 and `.` `,` right of Ю; its ₽ on AltGr+8 is unreachable: the right Alt is Alt_R).
  
  The same generator, run on `de`, `fr`, `gb`, `es`, `it`, `us` and `us(dvorak)`, gives the existing plain and Shift tables character for character, except the three places listed under Bugs and Limits - so the generator reads the tables as they were meant.
- **AltGr is xkb's whole third level** for the new six (ł æ ß ¶ ... included), where the first five keep a subset of "signs". A key whose type has no third level makes nothing with AltGr, as the existing tables do (xkb would give the plain character). xkb's dead keys beyond the five `compose` knows (cedilla, ogonek, caron, breve, ring, macron, hook, belowdot, stroke, horn, double acute) make nothing.
- **Finnish and Swedish are the same without and with Shift**: checked by the generator (identical strings) and by a host test, so `Layout::Fi` uses `SE_PLAIN` and `SE_SHIFTED`. Their AltGr differs: Finland's (kotoistus) has ‰ on 5 and € on E only, ‚ on 6, ə ʒ ı and many dead keys, and the plain letter on AltGr where Sweden has `latin(type2)`'s signs (AltGr+Q is q, Sweden's ω; Sweden's € is on 5 and E).
- **Colemak's Caps Lock is a Backspace** (`Layout::caps_is_backspace`, in `Decoder::feed`): xkb's `us(colemak)` maps CAPS to BackSpace, Colemak's own design. Its ISO key is `-` `_`, as xkb has it.
- **Russian works end to end, and keeps Ctrl and Alt working.** A Cyrillic letter is a `Key::Char`, sent to the terminal as UTF-8 (`terminal_bytes`, two bytes, the way ñ already goes), and the terminal's DejaVu Sans Mono has Cyrillic (`fonts/README.txt`). But `terminal_bytes` makes control codes and Alt's ESC only from ASCII letters, so Ctrl+С (the C key) would have sent "с", not Ctrl-C. Now, on a layout whose letters are not Latin (`Layout::latin_shortcuts`, Russian), with Ctrl or Alt held the key makes the US character: Ctrl+С is 0x03, Alt+Ф is ESC a - what VTE, Konsole and GTK do on Linux. xkb's `ru` has no AltGr (its right Alt is Alt_R), so neither has this.
- **Every place that lists layouts:**
  - the settings window (`user/src/bin/settings.rs`): "colemak" in the Keyboard row (value 7), a row "Others" with ch, se, fi, pt, ru (11, 8, 9, 10, 12). The window is 520 by 464 (was 440 by 420): three buttons in 440 pixels were 74 pixels each, too narrow for "colemak" (84); each row stays 32 pixels tall. No boot test looks at its size or clicks it (edit-test uses Tab and Enter on the first button, which has not moved);
  - `search` (`user/src/bin/search.rs`): "keyboard colemak", "se", "fi", "pt", "ch", "ru";
  - the shell's `help display` (`user/src/bin/shell.rs`) names all 13; `display layout` with no name lists them from `Layout::ALL`, unchanged;
  - `documentation/15-graphics-desktop-and-input.md`: the six layouts, the design table, the settings row.
  
  The boot tests' layout lines (`gui-test.sh`: `display layout dvorak`, `[display] keyboard layout: dvorak` and `: us`) are unchanged.

## Bugs

1. **Spanish's dead tilde was on the wrong key** (layouts-1's table, found by comparing it with xkb's `es`).
   - **Evidence:** the generator gave, for `ES_ALTGR`, nothing at 0x0D (¡'s key) and dead tilde at 0x27 (ñ's); the table had dead ~ at 0x0D and a plain `~` at 0x27. `/usr/share/X11/xkb/symbols/es`: `key <AE12> { [exclamdown, questiondown, dead_cedilla, dead_ogonek] }`, `key <AC10> { [ ntilde, Ntilde, dead_tilde, dead_doubleacute ] }`. layouts-1's journal says it follows xkb's `es`; its test typed AltGr+¡ then n and asked for ñ, so it held the mistake too.
   - **Cause:** typed from memory of a picture, not from the file.
   - **Fix:** 0x0D nothing (xkb's dead cedilla, which `compose` does not know), 0x27 the dead tilde. The plain `~` stays on AltGr+4. The test now types AltGr+ñ then n, and asks that AltGr+¡ makes nothing.
   - **Proof:** with the old `ES_ALTGR` put back, `spanish_has_its_letters_and_dead_accents` fails; with the new one, 142 tests pass.
2. **Two of my tests were wrong on their first run**, not the tables: Colemak's dead ´ then e was typed with AltGr still held (AltGr+F is ã), and Swedish's Shift+7 (/) was taken for Shift+8 ((). Both tests fixed; the tables matched xkb.

## Tests

- `cd input && cargo test`: 142 (136 before), 6 new:
  - `colemak_moves_the_letters_and_its_caps_lock_is_backspace` (the top and home rows, the ISO key, Shift, AltGr's á é ñ ä €, the dead ´, Caps Lock as Backspace there and a lock elsewhere);
  - `swedish_and_finnish_share_their_keys_but_not_their_altgr` (å ö ä § + ' <, Shift's Å ½ " # ¤ ( * >, AltGr's @ £ $ € { } \ | µ, the dead ´ ` ¨ ~, Caps Lock on å ö ä; Finland's tables equal Sweden's without and with Shift, its AltGr's @ $ ‰ € q ə ʒ |);
  - `portuguese_has_its_cedilla_ordinals_and_dead_tilde` (ç º « ' + \, Shift, AltGr, ã é ñ ô à through the dead keys);
  - `swiss_german_is_qwertz_with_its_accents_on_shift` (z y ü ö ä § $ ', Shift's + " * ç è é à ! £ °, AltGr's | @ # ¢ [ ] { } € \, the dead ^ ¨ and AltGr's ´ ~);
  - `russian_types_cyrillic_and_ctrl_keeps_the_latin_keys` (the three rows, the ISO and backslash keys, Shift's Й Ё " № ; : ? , / |, Caps Lock, the UTF-8 bytes through `keyboard::Keyboard`, no AltGr, Alt+A as ESC a, Ctrl+С as 0x03, and German's Ctrl+Z still z);
  - `every_layout_is_listed_once_with_a_name_of_its_own` (ALL's length 13, no layout or name twice, `from_name` round trips, names within `LAYOUT_NAME_MAX`, ALL's order as the settings window and `search` send it, xkb spellings like `gb` and `ch(de)` refused).
- **Mutations:** `latin_shortcuts` false and the Colemak Caps line removed: the Colemak and Russian tests fail (2 of 142); the old `ES_ALTGR`: the Spanish test fails.
- `cargo check --release` of `settings`, `search`, `shell` and `display` (`user`, its own target directory): no errors, no warnings.

## What is still missing

- **The first five keep their subset of AltGr** (layouts-1's and desktop-5's choice); xkb's third level has more (¹ ¼ ½ ¶ ŧ ← ↓ → ø þ æ ð ...). Filling them in from the generator is a small next step.
- **French follows Windows, not xkb, in two places**, not changed here: AltGr+2 and AltGr+7 are dead ~ and dead ` (xkb's `fr`: plain `asciitilde`, `grave`), and Shift+² makes nothing (xkb: `~`). desktop-5's journal does not say xkb, and its tests ask for the dead keys.
- **US and Dvorak's ISO key makes nothing** (xkb's pc105: < >): kept as they were, a host test asks for it.
- **Caps Lock leaves a letter whose Shift is another letter alone** (Swiss ü ö ä, whose Shift is è é à; Italian's ò): xkb upper-cases them (Ü Ö Ä). The decoder's rule is desktop-5's (a key whose Shift is its capital).
- **Colemak's Caps-Backspace does not repeat when held**: `keyboard::repeats` leaves key code 58 out, whatever the layout.
- **xkb's fourth level** (AltGr with Shift) and **its other dead keys** (cedilla, ogonek, caron, ...) are not kept, as before.
- **No key switches between two layouts** (xkb's `grp:alt_shift_toggle`): from `ru`, a shell command in Latin letters cannot be typed, so the way back to `us` is the settings window (the pointer, or Tab and Enter).
- **Other Cyrillic layouts** (Ukrainian, Bulgarian, Serbian) and Greek would need only their tables now that Ctrl and Alt work on a non-Latin layout.

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel: the layouts are data in the display's `input` crate, chosen in user space |
| Correctness | Every table generated from xkb's own files and checked against the generator; the existing tables compared with it too (one bug found and fixed); host tests of characteristic keys on each level |
| Security | Nothing changes in who may set a layout (the display's `LAYOUT` setting) |
| Speed | The same lookup per key press (`chars().nth` on 87 characters) |

## Testing note

- Host: `cd input && cargo test` (142, the six tests above new); `cargo check --release` of `settings`, `search`, `shell`, `display` in `user`.
- **For a night test:** gui-test's layout step could switch to `ru` (`display layout ru`), type the keys labelled `ghbdtn` and Enter, and require `[shell] line: "привет"`, then Ctrl+C at an empty line and require a new prompt. It must come back to US through the settings window (Tab to "us", Enter): `display layout us` cannot be typed on Russian keys. And `colemak`: the keys labelled `hkuu;` type `hello`, as Dvorak's step does.
- By hand: in the settings window, Tab to "ru" in "Others" and Enter; the display logs `[display] keyboard layout: ru`; the terminal then types Cyrillic.
