# Input methods: Chinese typed as pinyin, through a window of its own (ime-1, K234)

*Journal entry #NNN · MaK-WSL/desktop (Track F, wave 2 of the night of 2026-12-09): K234's next step. Stacked on `desktop-6`.*

## What was missing

- **No way to type a language whose characters are not on the keyboard.** desktop-5 gave layouts and dead keys (one key's accent on the next letter); Chinese, Japanese and Korean need an **input method**: letters composed, then a character chosen for them. The fonts on the disk have every GB 2312 character (K117), so Chinese could be shown but not typed.

## What was done

### The state machine (`input::ime`, host-tested)

- **The same machine for every method:** the letters composed (at most 24), the candidates for them, a page of nine shown, what is committed. Keys as pinyin input methods have them everywhere: a-z compose; space commits the first candidate; 1-9 a candidate of the page; `-` `=` page; Enter commits the letters as they are; Backspace takes one back; Escape gives them up. With nothing composed every key passes through.
- **Pinyin** (`Method::Pinyin`), from a small table of common syllables and phrases: the candidates are the phrases matching all the letters, then the characters of the longest syllable the letters begin with. A candidate standing for the first syllables commits them and the rest stay ("nihao": 你 takes "ni", "hao" stays). A bigger dictionary, and Japanese, Korean and the Indian scripts' methods, are tables and rules on the same machine.

### The framework (`display`, `gui::protocol`, `idl/window.idl`)

- **An input method is a program with a window** (`Request::InputMethod`, new): the display makes it *the* input method (one at a time; a second is refused) and puts its window away. **Ctrl+Space** turns it on: the window with the focus is remembered as the one typed into, the input method's window is shown beside it without taking the focus, and the keys meant for that window go to the input method's instead (`Event::InputMethod(on)` tells it). What it types comes back as **`Request::Commit(text)`**, and the display gives it to the remembered window as keys (`Event::Key`, in pieces of whole characters). Ctrl+Space again puts it away.
- **`Request::Caret { x, y, height }`** (new): a window may say where its caret is; the input method's window is put under it (under the window's top-left corner until a window says). The terminal saying it is Track B's (`terminal.rs`).
- **Why a program, not the display:** the display is given no file service so that it never waits for the disk while it draws, and the Chinese characters are in a font on the disk (K117) - and a method's dictionary belongs out of the display too. The display only routes keys and text.
- **Its powers** (`ime.manifest`): its window and a read-only view of the files (the fonts). It sees the keys only while the user has it on, and types only into the window that had the focus then.

### `ime` (the program)

- `ime pinyin &` starts it; its window shows the composition on one line and the page of candidates, numbered, on the next, drawn with the disk's fonts. Keys that are not the method's (an arrow's escape sequence, a control key, any key with nothing composed) are committed back as they came, so the window typed into works as before while the method is on.
- An application (`APP_PROGRAMS += ime`): on the run disks and on `gui64-test`'s disk.

## Bugs

1. **The ime crate's `shown` did not compile.** Evidence: `lifetime may not live long enough` on `Ime::shown`. Cause: the page returned borrows the caller's candidate array, not the `Ime`. Fix: an explicit lifetime tying the result to the array. Proof: `cd input && cargo test` (91).
2. **The three applications overflowed gui64-test's disk (as desktop-5's bug 1).** Evidence: `ime` is 496 KB and `browse` 521 KB (both carry the shaper and Unicode's tables); the 12 MiB test disk had about 260 blocks free before them, and `TEST_DISK_MIN_FREE` is 192. Cause: the boot check of the input method needs the program on that disk. Fix: `gui64-test`'s disk is 16 MiB (`BOOT_TEST_DISK_BLOCKS`, as audio64's), the other test disks unchanged (growing them is sysinfo-1's). Proof: `gui64-test` passed (Testing note).

3. **Turned off, the input method still took the keys.** Evidence: in `gui64-test`'s boot, after Ctrl+Space off and gldemo's window closed, "browse /www/index.html" reached the shell as `[ime] committed "browse"`, `"wwwindexhtml"`. Cause: when a window closes the focus goes to the next window on the stack, and that was the input method's own; the display sent it the keys as to any focused window, and the program composed them, not knowing it was off. Fix: the display never lets an input method that is off take the keys - they go to the window it typed into - and the program gives back unchanged any key that reaches it while off. Proof: the boot's browse steps (gl-1's and browse-1's Testing notes).

4. **`kernel64-test` did not compile the protocols' cross-check.** Evidence: `error[E0004]: non-exhaustive patterns: window::Request::InputMethod(_), Commit(_) and Caret(_) not covered` in `protocols/src/tests_display_window.rs`. Cause: that test matches every request `make idl` generates, and checks each against `gui::protocol`'s bytes; the three new ones had no case. Fix: three cases, each encoded both ways and compared. Proof: `cd protocols && cargo test` (41), `kernel64-test` (Testing note).

## What is left

- **Japanese** (kana from romaji, then kanji candidates), **Korean** (jamo composed into syllables, no candidates), **the Indian scripts** (InScript layouts and transliteration): tables on the same machine.
- **A full pinyin dictionary** (phrases by frequency, learned choices), read from the disk by the program.
- **The caret:** `Request::Caret` from the terminal (Track B) and the toolkit's text fields; then the window follows the caret as it moves.
- **The composition drawn in the window typed into** (preedit inline, as on Linux and Windows) - this step shows it in the input method's window.

## Testing note

- Host: `cd input && cargo test` (91, `ime::` 8: nihao, paging, digits, Backspace, Escape, Enter, a partial candidate), `cd gui && cargo test` (145: the protocol's new requests and event round trip; an empty Commit and a short Caret refused).
- `cd protocols && cargo test` (41: the three new requests' bytes the same from the IDL and from `gui::protocol`).
- `make idl-check`: `window 1 InputMethod 9`, `Commit 10 text:bytes`, `Caret 11 x:u16 y:u16 height:u16`, `InputMethodOn reply kind:u8 on:u8` appended to `idl/abi.lock`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test`'s new boot - `ime pinyin &`, "echo " typed, Ctrl+Space, "nihao", space, Ctrl+Space, Enter: `[ime] committed "你好"`, `[display] the input method typed "你好" into window 1`, `[shell] line: "echo 你好"`. `screen64-test`, `aarch64-gui-test`, `kernel64-test` passed on the whole stack.
