# Colemak, Swedish, Finnish, Portuguese, Swiss German and Russian keyboards (layouts-2: K234)

*Journal entry #1078 · MaK-WSL/desktop, 2026-12-18. On `main` (63ee58680, TheKernel 0c2b8b6). No kernel change. Boot tests: for a night test.*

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
- **Alt+Shift switches to US and back** (the second commit, after review: without it, `ru` was a trap - no shell command, not even `display layout us`, could be typed on it). Every chosen layout has US as its second; Alt and Shift pressed together and let go with no other key between switch (`Decoder::active`, xkb's `grp:alt_shift_toggle`, Windows' default). Any other key with them (Alt+Shift+Tab, Alt+Shift+F4, a capital typed with Shift before Alt), or Ctrl held, makes it a chord: no switch until both are up again (`switch_spoiled`). AltGr+Shift is not a switch (it is a level of characters in xkb), and US has nothing to switch to. Latin layouts switch too: one rule for all, and Alt+Shift alone did nothing before. Choosing a layout (`display layout`, the settings window) makes it the one in use. The display says each switch once: `[display] layout: ru -> us (Alt+Shift)` (`Keyboard::take_switch`); `help display` names the key. Ctrl and Alt on Russian still make the US keys after switching back.
- **Colemak's Caps-Backspace repeats** when held, as Backspace does (`Keyboard::repeats`: key code 58 repeats where the layout in use makes it a Backspace).
- **Every place that lists layouts:**
  - the settings window (`user/src/bin/settings.rs`): "colemak" in the Keyboard row (value 7), a row "Others" with ch, se, fi, pt, ru (11, 8, 9, 10, 12). The window is 520 by 464 (was 440 by 420): three buttons in 440 pixels were 74 pixels each, too narrow for "colemak" (84); each row stays 32 pixels tall. No boot test looks at its size or clicks it (edit-test uses Tab and Enter on the first button, which has not moved);
  - `search` (`user/src/bin/search.rs`): "keyboard colemak", "se", "fi", "pt", "ch", "ru";
  - the shell's `help display` (`user/src/bin/shell.rs`) names all 13; `display layout` with no name lists them from `Layout::ALL`, unchanged;
  - `documentation/15-graphics-desktop-and-input.md`: the six layouts, the design table, the settings row.
  
  The boot tests' layout lines (`gui-test.sh`: `display layout dvorak`, `[display] keyboard layout: dvorak` and `: us`) are unchanged; none matches the new `[display] layout:` line.

## Bugs

1. **Spanish's dead tilde was on the wrong key** (layouts-1's table, found by comparing it with xkb's `es`).
   - **Evidence:** the generator gave, for `ES_ALTGR`, nothing at 0x0D (¡'s key) and dead tilde at 0x27 (ñ's); the table had dead ~ at 0x0D and a plain `~` at 0x27. `/usr/share/X11/xkb/symbols/es`: `key <AE12> { [exclamdown, questiondown, dead_cedilla, dead_ogonek] }`, `key <AC10> { [ ntilde, Ntilde, dead_tilde, dead_doubleacute ] }`. layouts-1's journal says it follows xkb's `es`; its test typed AltGr+¡ then n and asked for ñ, so it held the mistake too.
   - **Cause:** typed from memory of a picture, not from the file.
   - **Fix:** 0x0D nothing (xkb's dead cedilla, which `compose` does not know), 0x27 the dead tilde. The plain `~` stays on AltGr+4. The test now types AltGr+ñ then n, and asks that AltGr+¡ makes nothing.
   - **Proof:** with the old `ES_ALTGR` put back, `spanish_has_its_letters_and_dead_accents` fails; with the new one, 142 tests pass.
2. **The right Alt could stay held after a switch** (found by `alt_shift_with_another_key_is_a_chord_not_a_switch`, on the switch's first run).
   - **Evidence:** on Swiss German, switched to US: right Alt (an Alt on US) and Shift switched back to Swiss German; letting the right Alt go then left `alt_held()` true.
   - **Cause:** a key's up is decoded by the layout in use at the up. Down on US set `alt`; up on Swiss German, where the right Alt is AltGr, cleared only `alt_gr`.
   - **Fix:** the right Alt let go clears both `alt` and `alt_gr`, before the AltGr arm (`Decoder::feed`); a switch also clears AltGr and a waiting dead key, as `set_layout` does.
   - **Proof:** the test's `!d.alt_held()` and "qz" after it pass; with the arm after the AltGr one, as first written, it failed.
3. **The first switch rule switched on chords** (the same test, its first runs): it switched on Ctrl+Alt+Shift, and on Shift, a, Alt. **Cause:** it asked only that the newest key was Alt or Shift with both down. **Fix:** Ctrl held, or any other key pressed while Alt or Shift is down, spoils the switch until both are up. **Proof:** the test passes; with the old rule (`switch_armed = alt && shift`) it fails.
4. **Two of my tests were wrong on their first run**, not the tables: Colemak's dead ´ then e was typed with AltGr still held (AltGr+F is ã), and Swedish's Shift+7 (/) was taken for Shift+8 ((). Both tests fixed; the tables matched xkb.

## Tests

- `cd input && cargo test`: 145 (136 before), 9 new:
  - `colemak_moves_the_letters_and_its_caps_lock_is_backspace` (the top and home rows, the ISO key, Shift, AltGr's á é ñ ä €, the dead ´, Caps Lock as Backspace there and a lock elsewhere);
  - `swedish_and_finnish_share_their_keys_but_not_their_altgr` (å ö ä § + ' <, Shift's Å ½ " # ¤ ( * >, AltGr's @ £ $ € { } \ | µ, the dead ´ ` ¨ ~, Caps Lock on å ö ä; Finland's tables equal Sweden's without and with Shift, its AltGr's @ $ ‰ € q ə ʒ |);
  - `portuguese_has_its_cedilla_ordinals_and_dead_tilde` (ç º « ' + \, Shift, AltGr, ã é ñ ô à through the dead keys);
  - `swiss_german_is_qwertz_with_its_accents_on_shift` (z y ü ö ä § $ ', Shift's + " * ç è é à ! £ °, AltGr's | @ # ¢ [ ] { } € \, the dead ^ ¨ and AltGr's ´ ~);
  - `russian_types_cyrillic_and_ctrl_keeps_the_latin_keys` (the three rows, the ISO and backslash keys, Shift's Й Ё " № ; : ? , / |, Caps Lock, the UTF-8 bytes through `keyboard::Keyboard`, no AltGr, Alt+A as ESC a, Ctrl+С as 0x03, and German's Ctrl+Z still z);
  - `alt_shift_alone_switches_to_us_and_back` (Ru to US and back, Alt then Shift and Shift then the right Alt, the switch said once, US letters after it, Ctrl+C after the switch and Alt+A after the switch back, Alt alone no switch, `set_layout` makes the chosen one active);
  - `alt_shift_with_another_key_is_a_chord_not_a_switch` (Alt+Shift+Tab, Alt+Shift+F4, Ctrl+Alt+Shift, Shift a Alt: no switch; then alone: a switch; a PS/2 keyboard's repeats of Alt still a switch; US none; AltGr+Shift none; a Latin layout switches; the right Alt not left held);
  - `keyboard::tests::colemaks_caps_lock_repeats_as_backspace` (held, it repeats Backspace; on US Caps Lock does not repeat, nor on Colemak switched to US);
  - `every_layout_is_listed_once_with_a_name_of_its_own` (ALL's length 13, no layout or name twice, `from_name` round trips, names within `LAYOUT_NAME_MAX`, ALL's order as the settings window and `search` send it, xkb spellings like `gb` and `ch(de)` refused).
- **Mutations:** `latin_shortcuts` false and the Colemak Caps line removed: the Colemak and Russian tests fail (2 of 142, before the switch); the old `ES_ALTGR`: the Spanish test fails; the switch armed by `alt && shift` alone: the chord test fails; `Keyboard::repeats` without its Colemak case: the repeat test fails.
- `cargo check --release` of `settings`, `search`, `shell` and `display` (`user`, its own target directory): no errors, no warnings.

## What is still missing

- **The first five keep their subset of AltGr** (layouts-1's and desktop-5's choice); xkb's third level has more (¹ ¼ ½ ¶ ŧ ← ↓ → ø þ æ ð ...). Filling them in from the generator is a small next step.
- **French follows Windows, not xkb, in two places**, not changed here: AltGr+2 and AltGr+7 are dead ~ and dead ` (xkb's `fr`: plain `asciitilde`, `grave`), and Shift+² makes nothing (xkb: `~`). desktop-5's journal does not say xkb, and its tests ask for the dead keys.
- **US and Dvorak's ISO key makes nothing** (xkb's pc105: < >): kept as they were, a host test asks for it.
- **Caps Lock leaves a letter whose Shift is another letter alone** (Swiss ü ö ä, whose Shift is è é à; Italian's ò): xkb upper-cases them (Ü Ö Ä). The decoder's rule is desktop-5's (a key whose Shift is its capital).
- **xkb's fourth level** (AltGr with Shift) and **its other dead keys** (cedilla, ogonek, caron, ...) are not kept, as before.
- **Which layout is in use is not shown** on the screen: the settings window sends and does not read back (as before), and the switch is said only in the display's log. An indicator in the panel would need the display to tell it.
- **US is the only second layout**: not a pair the user chooses (xkb's `us,ru`), nor more than two.
- **Other Cyrillic layouts** (Ukrainian, Bulgarian, Serbian) and Greek would need only their tables now that Ctrl and Alt work on a non-Latin layout.

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel: the layouts are data in the display's `input` crate, chosen in user space |
| Correctness | Every table generated from xkb's own files and checked against the generator; the existing tables compared with it too (one bug found and fixed); host tests of characteristic keys on each level |
| Security | Nothing changes in who may set a layout (the display's `LAYOUT` setting) |
| Speed | The same lookup per key press (`chars().nth` on 87 characters) |

## Testing note

- Host: `cd input && cargo test` (145, the nine tests above new); `cargo check --release` of `settings`, `search`, `shell`, `display` in `user`.
- **For a night test:** gui-test's layout step could switch to `ru` (`display layout ru`), type the keys labelled `ghbdtn` and Enter, and require `[shell] line: "привет"`, then Ctrl+C at an empty line and require a new prompt. Then Alt+Shift alone, and require `[display] layout: ru -> us (Alt+Shift)`, and `echo us` typed at the shell; Alt+Shift again and `ru` once more. And `colemak`: the keys labelled `hkuu;` type `hello`, as Dvorak's step does.
- By hand: in the settings window, Tab to "ru" in "Others" and Enter; the display logs `[display] keyboard layout: ru`; the terminal then types Cyrillic; Alt+Shift alone switches to US and back (the display's log says each). On Colemak, hold Caps Lock: it deletes as a held Backspace does.
