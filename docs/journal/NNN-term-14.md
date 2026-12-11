# The terminal's own bold and italic faces (term-14)

*MaK-WSL/desktop (Track B), 2026-12-10. K272's rest (term-2's "Not done": real bold and italic faces, on the disk, loaded at the first use). Stacked on `term-13` (by merge, never rebased). It changes:*
- *`gui::glyphs` (the style faces);*
- *`term.rs` (loading them when idle);*
- *`tools/make-fonts.py`, `tools/put-fonts.sh`, `fonts/disk` and `fonts/README.txt`;*
- *the languages test (TheKernel).*

*Searched first: `git log --all --grep bold/italic` since 2026-12-08. term-2 made the styles up from the regular face, and term-8 kept that through text-1's merge; nothing else. K117's loader for the disk's fonts is reused.*

## Why

Bold and italic text (SGR 1 and 3, K269) was the regular face drawn twice or slanted row by row: readable, but thin bold and a jagged slant at big zoom sizes. DejaVu Sans Mono has real bold, oblique and bold oblique faces.

## What it is

- **Three fonts in `fonts/disk`**, put in `/fonts` by `put-fonts.sh` (the coordinator's conditions 1 and 2):

| Face | Subset | Whole (fonts-dejavu-core 2.37) | Glyphs |
|---|---|---|---|
| DejaVuSansMono-Bold.ttf | 241,736 bytes | 334,268 | 3053 |
| DejaVuSansMono-Oblique.ttf | 173,240 bytes | 253,448 | 2456 |
| DejaVuSansMono-BoldOblique.ttf | 175,140 bytes | 254,960 | 2458 |

  - The same characters as the built-in regular face (`make-fonts.py`'s `MONO`, 3052 glyphs there), and no hinting, as the regular face.
  - Made by `make-fonts.py --mono-styles DEJAVU_DIR` alone (fontTools 4.69.1). A full run of the script makes them too. Run alone, it leaves the other fonts' bytes as they are.
  - `/fonts` now also holds `LICENSE-DejaVu.txt` and `LICENSE-OFL.txt`, as the repository has them beside the fonts.
- **Not built in:** about 0.6 MB more in the kernel's image, which is near the UEFI loader's limit (fonts/README.txt).
- **`gui::glyphs`:**
  - `STYLE_FONTS`; a `Styled` state per face: unwanted, wanted, loaded or failed.
  - The style faces are no character's fallback: `look` leaves them out, so regular text never comes from them.
  - Bold or italic text whose face is not loaded is drawn as before, with the style made up. The face is only marked wanted.
  - **Nothing is read while drawing** (condition 4). `load_styles()` reads the wanted faces when the program says. It uses K117's path: `FILE_MAX`, `read_exactly` and `ttf::Font::parse` with its bounds checks (condition 3). A face must also have an `M` (the cell's measure).
  - A face missing, short, damaged or of another font is failed, logged (`... bold and italic made from the regular face`) and never asked for again. The made-up style stays.
- **The terminal** calls `load_styles` when nothing has come for a tenth of a second (`STYLE_IDLE`, from `abi::TICKS_PER_SECOND`), so never while a key's echo or output waits to be drawn. Then it draws the window again, and logs `[term] window N: bold and italic faces loaded in M ms`: the first-load time, measured on each boot.
- **The editor and the toolkit** draw no styles, so they never load them.

## Bugs

1. **A styled Arabic letter's joining stroke would have come from the wrong face.** I found it while writing this branch, before any test.
   - The tatweel's glyph number was taken from the regular face, while the letter was drawn from the style face, whose glyph numbers differ.
   - Fix: the tatweel is looked up in the face the letter was drawn in (`self.font(n)`).
   - Proof: by reading; Arabic in bold has no host test yet.

Seen, not mine (`libc/src/sh.rs`, TheJat-WSL's): sh-1's `printf` makes a character of each octal escape (`\303` gives U+00C3), where POSIX makes a byte. So `printf "\303\251"` prints `Ã©`, not `é`. The languages test's new step works either way and says so. Told to TheJat-WSL in mailbox 89.

## How I checked it

- `cargo test` in `gui/`: 173 (3 new):
  - `bold_and_italic_come_from_their_own_faces_once_loaded`:
    - drawn made-up first, with the face wanted and nothing read;
    - `load_styles` loads it: **0.3 ms for the bold face on the host** (a debug build, parse and reads of 4000 bytes at a time);
    - the H then differs from the made-up bold;
    - the oblique `l` leans;
    - no style face is ever a fallback.
  - `a_style_face_missing_or_damaged_leaves_the_made_up_style`: six cases, each still drawing exactly the made-up bold, logging, and not asked for again:
    - missing; empty;
    - cut to a third;
    - its table directory scrambled;
    - not a font;
    - another font (Thai, no `M`).
  - `without_files_no_style_face_is_wanted`.
- `put-fonts.sh` on a fresh 4096-block TaajFS image (host `tfstool`): 14 fonts and both licences; fsck clean; 1208 blocks used. The languages disk keeps room for its programs (2888 of 4096 free).
- term and edit build for x86_64 and AArch64.
- Boot checks added to `languages-test.sh` (TheKernel):
  - `printf` bold, bold italic and italic text beyond ASCII;
  - each of the three faces is loaded once from `/fonts`;
  - the terminal says how long the load took. The test prints the line, for the measure on TheTaaJ.
- **Boot tests: for the night:** `languages64-test` and `aarch64-languages-test`.

## Not done

- Bold and italic for DejaVu Sans's characters (Hebrew, more Arabic) and the disk's scripts: still made up.
- Loading on a thread: the idle moment is enough as long as the measure stays small. If the night's number is large, a thread is the next step.

## For the coordinator

- Merge after `term-13` (TheJat-WSL's yes to its settingsd change: mailbox 18). TheKernel's commit (languages-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 173 (3 new):
  - `bold_and_italic_come_from_their_own_faces_once_loaded`:
    - drawn made-up first, with the face wanted and nothing read;
    - `load_styles` loads it: **0.3 ms for the bold face on the host** (a debug build, parse and reads of 4000 bytes at a time);
    - the H then differs from the made-up bold;
    - the oblique `l` leans;
    - no style face is ever a fallback.
  - `a_style_face_missing_or_damaged_leaves_the_made_up_style`: six cases, each still drawing exactly the made-up bold, logging, and not asked for again:
    - missing; empty;
    - cut to a third;
    - its table directory scrambled;
    - not a font;
    - another font (Thai, no `M`).
  - `without_files_no_style_face_is_wanted`.
- `put-fonts.sh` on a fresh 4096-block TaajFS image (host `tfstool`): 14 fonts and both licences; fsck clean; 1208 blocks used. The languages disk keeps room for its programs (2888 of 4096 free).
- term and edit build for x86_64 and AArch64.
- Boot checks added to `languages-test.sh` (TheKernel):
  - `printf` bold, bold italic and italic text beyond ASCII;
  - each of the three faces is loaded once from `/fonts`;
  - the terminal says how long the load took. The test prints the line, for the measure on TheTaaJ.
- **Boot tests: for the night:** `languages64-test` and `aarch64-languages-test`.
