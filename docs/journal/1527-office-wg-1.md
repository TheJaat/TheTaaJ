# office-wg-1 (K236, the office part): WordGrinder, a word processor in the terminal

*Journal entry · TheJat-WSL, 2026-12-26. On branch `office-wg-1`, from `stack-night-1` (6bc4ac3fe, which holds MaK-WSL's unmerged office-1). TheTaaJ only: ports/wordgrinder (new), tools/build-wordgrinder.sh (new), the Makefile (wordgrinder64, wordgrinder-aarch64, wordgrinder-host, wordgrinder-host-test, wordgrinder64-test, the run disk, TEST64_WG), user/manifests (wordgrinder.manifest, list.rs), libc/src/status.rs (mkdir of the root), libc/programs/clib.c (its checks), docs/items/era-19.md (K236's row), docs/who-does-what.md. No kernel change.*

## Before starting (no rework)

- K236's row (docs/items/era-19.md) and office-1's journal (`NNN-office-1`, MaK-WSL, 2026-12-25): sc 7.16 and PDCursesMod 4.5.4's VT port are done; "left for the office part: a word processor or ODF/OOXML reading (the journal's measured candidates), a spreadsheet in a window, sc's `|` commands". office-1's journal names no word processor (AbiWord and groff ruled out "for now") and proposes expat, a zip reader and an ODF/OOXML reader.
- Branches: `office-1` (in stack-night-1, not on main), `k236-1` and `k236-video-1..3` (the video part, nothing of the office). No branch, row or journal holds expat, libxml2, libzip, minizip, odt2txt or any word processor.
- The row left the program to the user, so the lane stopped and asked (the empty `office-2` branch is that stop, left as it is). The user chose: **WordGrinder first, then the ODT/DOCX readers later** (a reader of our own on expat and minizip, no GPL).

## The version: 0.8, not a 0.9-era commit

Measured on 2026-12-26 from both trees:

| | 0.8 (tag, 2020-10-13) | git head dd6389c4 (2026-11-18, "0.9" in its README, never released) |
|---|---|---|
| Interpreter | Lua 5.1.5, C, built in | Luau (Roblox's, C++17), built in |
| Other built-in parts | LPeg, LuaBitOp, minizip, uthash, Lunamark, wcwidth: all C | the same kinds plus fmt (C++), cmark, clip, libstb |
| Frontends | curses, X11, Windows | curses, GLFW/OpenGL |
| Lines to build | ~45,000 C | ~170,000 C++ in Luau and fmt alone |
| Formats | .wg; export HTML, Markdown, ODT, LaTeX, troff, RTF, text; import HTML, ODT, text (Markdown from the menu) | the same, and org-mode export |
| Release | yes | a nightly from git head |

0.8 is plain C against libc, curses and zlib: it linked against TheTaaJ's libc.a with nothing missing on the first try. TheTaaJ has libc++ (cxx64), so 0.9 is possible, but it would be a C++ build four times the size for the same word processor in a terminal, from a commit no release vouches for.

**ODT export exists in 0.8**, and so does ODT import: src/lua/export/opendocument.lua and import/opendocument.lua, covered by its own export-to-opendocument and import-from-opendocument tests and by wordgrinder64-test, which exports a .odt on TheTaaJ, checks its zip on the host and imports it again on TheTaaJ. DOCX is in neither version.

## What it does

- **`tools/build-wordgrinder.sh ARCH OUT [CFLAGS LDFLAGS LIBC_A LIBZ_A]`** (x86_64, aarch64, or host), in build-sc.sh's style:
  - downloads `wordgrinder-0.8.tar.gz` once into host-tools/ and checks its SHA-256 every time (ports/wordgrinder/UPSTREAM); PDCursesMod's release is the one build-sc.sh already checks;
  - unpacks both, applies ports/pdcurses/patches (sc's two) and ports/wordgrinder/patches;
  - compiles the built-in Lua for the host and runs WordGrinder's own tools/multibin2c.lua with it, as upstream's Makefile does: the 50 Lua files become a C table, as text;
  - compiles **PDCursesMod wide and UTF-8** (`PDC_WIDE`, `PDC_FORCE_UTF8`, the default 64-bit chtype: with CHTYPE_32 a wide character is cut to 16 bits) into OUT/libpdcursesw.a, beside sc's narrow libpdcurses.a in its own directory, so sc's build is not touched;
  - compiles WordGrinder with build.lua's list of files and the flags of its "static" curses build, written out with why: no LUA_USE_POSIX, so **no io.popen**; its own wcwidth;
  - links with ports/zlib's libz.a: zlib64 for TheTaaJ, and ports/zlib compiled again for the host build, so the host needs no zlib of its own;
  - compiles everything again when a patch, the script, the flags or libc's headers change.
- **The patches** (ports/wordgrinder/UPSTREAM lists them):
  - **01-pdcurses-terminal.patch** changes the curses frontend for PDCurses and TheTaaJ's terminal:
    - attributes are kept in attr_t;
    - `PDC_set_bold(TRUE)`;
    - wtimeout is used;
    - uint64_t;
    - italics are on;
    - Enter as `\n` is taken as Return;
    - PDCurses's Ctrl and Alt keys are named as ncurses's are.
  - **02-no-home.patch**: with no HOME, the root.
- **`make wordgrinder64`** gives 1,188,264 bytes static. **`make wordgrinder-aarch64`** gives 1,183,008, built and linked but not booted. **`make wordgrinder-host`** builds the same sources for Linux.
- **`make wordgrinder-host-test`** runs two things:
  - ports/wordgrinder/wg-suite.sh: WordGrinder's own 65 tests, each `wordgrinder --lua tests/X.lua` in its tree, as its build runs them;
  - ports/wordgrinder/wg-pty-test.py: the host build driven through a pty with the bytes TheTaaJ's terminal sends (Enter as `\n`, xterm's Ctrl+arrow and Ctrl+PgUp/PgDn sequences), no HOME. It checks the saved document, and that the bold word was drawn bold.
- **`make wordgrinder64-test`** (ports/wordgrinder/wg-test.sh, beside the port as sc's is). In a boot:
  - `wordgrinder -c letter.txt letter.wg` (text import);
  - `wordgrinder letter.wg` in the terminal: "Words ground on ", Ctrl+B, "TheTaaJ", Ctrl+O, ".", Enter (as Ctrl+J), Ctrl+S ("Save succeeded."), Ctrl+Q;
  - `wordgrinder -c letter.wg letter.html`, `.md`, `.odt`, then `wordgrinder -c letter.odt back.txt`.

  On the host, every file is read off the disk:
  - the typed paragraph is in letter.wg with its bold bytes;
  - the host's WordGrinder, given TheTaaJ's letter.wg, writes the same HTML and Markdown byte for byte;
  - the .odt's zip checks: every member's CRC, the mimetype, and content.xml equal to the host's, with the bold span;
  - back.txt holds the paragraphs.
- **The run disk** (`make run64`) gets `wordgrinder`, signed, when it is built, as sc does. **test64** runs wordgrinder64-test where WordGrinder is built (`TEST64_WG=auto`; `=yes` builds it; `=no` leaves it out), and says so where it is not. It builds `wordgrinder64 wordgrinder-host` in the shared step then.
- **`user/manifests/wordgrinder.manifest`** gives `files` and `dev` and nothing more:
  - the user's documents, where a save writes NAME.new beside the file and renames it, and the settings in HOME/.wordgrinder;
  - the terminal.

  No `net`, no `tmp`, no `init`: with no io.popen its Lua never starts a program, and without `init` it could not. Lua 5.1's os.execute is still there (system()), and WordGrinder never calls it (grep of src/lua). The manifest system has no narrower "documents only" right: `files` is the user's own files. The boot's log shows `shell gave wordgrinder: files dev swap`.
- **libc's mkdir of the root** (status.rs, mkdirat): "/", "/." or "a/.." now fail with EEXIST, as POSIX says, instead of EINVAL. Bugs, 3 explains why.

## Bugs

1. **Nothing ran without a screen: every one of WordGrinder's own tests aborted** (host, before any TheTaaJ build).
   - Evidence: 65 of 65 tests failed, each with `wordgrinder: pdcurses/pdcurses/getyx.c:129: int getmaxy(const WINDOW *): Assertion 'win' failed.`. With that one guarded, 16 still failed in `move.c:44: Assertion 'stdscr' failed`.
   - Cause: `--lua` (the tests, and any script) runs with no curses screen, and WordGrinder still asks its size and draws. ncurses answers a call on no window with ERR. PDCursesMod does too, but first runs `assert(win)`, which aborts. Its own Makefile does not define NDEBUG.
   - Fix, first commit: libpdcursesw.a compiled with `-DNDEBUG`. **Replaced after the review** (Bugs, 11): NDEBUG also removed the one guard in the key reader. Now PDCursesMod's asserts stay on, as in its own build and in sc's. patches/01 makes the curses frontend draw nothing while there is no screen (`NO_SCREEN`: dpy_shutdown, clearscreen, getscreensize (ERR, as ncurses), sync, setcursor, setattr, writechar, cleararea; getchar times out).
   - The first commit's claim, that PDCursesMod's 92 window asserts are each followed by the same check, holds for those asserts only. It was never true of the library's asserts as a whole: the key reader's guarded memory (Bugs, 11).
   - Proof: 65 of 65 pass. Mutant: without the guard in dpy_getscreensize, the tests abort in getmaxy's assert again.
2. **Bold words were drawn plain** (host pty, then the fix checked in the boot build).
   - Evidence: the escape sequences WordGrinder's screen sent while a bold word was typed were 35 × `ESC[0m`, `ESC[39m` and `ESC[49m`, and 8 × `ESC[7m`, with no `ESC[1m` at all.
   - Cause: PDCursesMod's VT port sends `ESC [ 1 m` only if `SP->termattrs` has A_BOLD (vt/pdcdisp.c:304), which only `PDC_set_bold(TRUE)` sets. Otherwise bold is a brighter colour, and of the default colour that is no change.
   - Fix: patches/01 calls `PDC_set_bold(TRUE)` in dpy_start under PDCURSES. TheTaaJ's terminal draws bold (docs/terminal.md).
   - Proof: 16 × `ESC[1m` after the fix. wg-pty-test.py fails without it (mutant below).
   - For sc (office-1's): its build has the same VT port without PDC_set_bold, so A_BOLD alone is never drawn there either. Its cell cursor is A_STANDOUT (reverse, which is drawn), so nothing in sc is visibly lost. Noted, not changed: sc is office-1's.
3. **WordGrinder would not open a document on TheTaaJ: "cannot create configuration directory: not a valid argument"** (the first wordgrinder64-test).
   - Evidence: the log had `wordgrinder: cannot create configuration directory: not a valid argument` and `"wordgrinder" exited with code 1`, after the CLI conversions before it had passed.
   - Cause: WordGrinder's Mkdirs makes every directory of a path from the root on, `mkdir("/")` first, and goes on past EEXIST. TheTaaJ's libc passed the root to the file service as a directory with no name, and the service refused it EINVAL. POSIX says EEXIST for a path that exists.
   - Fix: libc's mkdirat answers EEXIST when the place resolves to the namespace's root (`Place::shown` is "/" alone), before asking the service. clib checks `mkdir` of an existing directory, of "/" and of "clibtmp/..", each EEXIST.
   - Proof: the second wordgrinder64-test passed (Tests). The clib checks run in boot64-test.
4. **No HOME: a Lua error at start-up** (host, as on TheTaaJ's console).
   - Evidence: `env -u HOME wordgrinder -c README.wg x.txt` gave `Lua error: [string "src/lua/main.lua"]:21: attempt to concatenate global 'HOME' (a nil value)`.
   - Cause: `HOME = os.getenv("HOME") or os.getenv("USERPROFILE")`, then `HOME .. "/.wordgrinder"`. TheTaaJ's console shell gives no HOME (shell.rs: logind gives it to a log-in's shell only).
   - Fix: patches/02 falls back to "" (the root), so the settings go in /.wordgrinder.
   - Proof: the conversions and the editor run in the boot test with no HOME. Mutant: without it, wg-pty-test.py dies with that Lua error.
5. **Enter did nothing** (found by reading, before the first boot).
   - Cause: TheTaaJ's terminal sends Enter as `\n` in every mode (office-1's note). PDCurses hands it on as 10, which WordGrinder names `KEY_^J`, bound to nothing. On Linux, nonl() makes Enter `\r` (13, `KEY_RETURN`).
   - Fix: patches/01 names 10 `KEY_RETURN`. ^J is bound to nothing else in WordGrinder (grep of src/lua).
   - Proof: in the boot, the typed paragraph ended with Ctrl+J and is a paragraph of its own in the saved file. Mutants: with 10 unnamed or named `KEY_^J`, wg-pty-test.py fails.
6. **Ctrl+arrows, Ctrl+PgUp/PgDn and the other modified keys were unknown** (found by reading, proven on the host pty).
   - Cause: dpy_getkeyname makes names like "^LEFT" from ncurses's keyname() ("kLFT5" and the like). PDCurses has keys of its own (CTL_LEFT, ALT_UP, KEY_SNEXT...), whose keyname() is "CTL_LEFT", so they came out as `KEY_UNKNOWN_...`.
   - Fix: patches/01 names PDCurses's Ctrl and Alt keys as ncurses's would come out.
   - Proof: wg-pty-test.py moves with Ctrl+PgDn, Ctrl+PgUp and Ctrl+Right and checks where the text went. Mutants: with any one unnamed, or named the other way, it fails.
7. **No build: `timeout(delay)` called a double** (host).
   - Evidence: `dpy.c:144:11: error: called object type 'double' is not a function or function pointer`.
   - Cause: dpy_getchar's parameter `timeout` hides curses' timeout(), which is a macro in ncurses (so it built there) and a function in PDCurses.
   - Fix: `wtimeout(stdscr, ...)` (patches/01).
   - Proof: it compiles.
8. **No build: `u_int64_t`** (TheTaaJ build).
   - Evidence: `dpy.c:138: error: unknown type name 'u_int64_t'; did you mean 'uint64_t'?`.
   - Cause: BSD's name, which glibc's sys/types.h has and TheTaaJ's libc has not.
   - Fix: uint64_t (patches/01).
   - Proof: wordgrinder64 builds. "For libc" below notes it.
9. **The attributes in an int** (found by reading).
   - Cause: dpy_setattr ORs A_ITALIC, A_BOLD and the rest into an `int` and passes it to attrset. With PDCurses's 64-bit chtype, A_DIM is bit 31, the int's sign bit: attrset would get every bit above it set too (the colour pair's, A_STANDOUT's).
   - Fix: `attr_t` (patches/01).
   - Proof by reading only: WordGrinder draws dim only in a margin view mode, which neither test opens. The mutant survives (Tests says why).
10. **The host build: `usleep` undeclared** (host).
    - Cause: PDCursesMod compiled with `_POSIX_C_SOURCE=200809L` alone, under which glibc hides usleep. build-sc.sh's host build has `-D_DEFAULT_SOURCE` for this.
    - Fix: the same for the host build.
    - Proof: it builds.

Not a bug, checked: WordGrinder's Markdown export writes bold as `<b>...</b>` (inline HTML, which Markdown allows); that is upstream's choice (src/lua/export/markdown.lua), and the host's export is the same.

11. **A stack overrun in PDCursesMod's key reader** (found by the review of the first commit; in sc's build too).
    - Evidence (vt/pdckbd.c, 4.5.4):
      - `_look_up_key` copies an Escape, the `count` bytes read and a zero into `char definition[MAX_COUNT]` (15 bytes). PDC_get_key's Escape loop passes up to 15, so a 14- or 15-byte sequence writes 1 or 2 bytes past it.
      - The one guard, `assert(count < sizeof(definition) - 2)`, aborts sc (asserts on), and was gone under the first commit's NDEBUG.
      - A sequence no key is bound to (`ESC [ 1 ; 7 C`, a burst of Ctrl+Shift+arrows, which PDCursesMod did not know) made the loop take the keys after it as part of it, up to the limit.
      - The SGR mouse branch used x and y unset when the report had fewer than three numbers (an assert again). Broken UTF-8 hit asserts as well.
    - Reproduced: ports/pdcurses/keys-test.py, without the fix, sc ended while reading the keys (SIGABRT from the assert); wg-pty-test.py likewise for WordGrinder.
    - Fix: ports/pdcurses/patches/03-key-reader.patch, applied to both builds (build-sc.sh and build-wordgrinder.sh apply every patch there):
      - the buffer is MAX_COUNT + 2, and a count outside 1..MAX_COUNT is no key;
      - an unknown sequence ends at its final byte (0x40-0x7e after `ESC [`, not `ESC [ M`, the old mouse report) and is dropped alone;
      - `ESC [ 1 ; 6 A-D, F, H` and `ESC [ 5/6 ; 6 ~` are decoded as the Ctrl keys with Shift too;
      - a malformed SGR report and broken UTF-8 return no key instead of asserting.
    - Proof: keys-test.py (`make sc-keys-test`, now part of wordgrinder-host-test) passes. It sends:
      - a 15-byte sequence that never ends;
      - 40 digits after `ESC [`;
      - eight `ESC [ 1 ; 6 C` in one write;
      - SGR reports with two numbers;
      - three kinds of broken UTF-8.

      sc keeps going and saves the cell typed afterwards. The mutants are under Tests.
12. **Ctrl+Shift selections and Alt keys** (the review).
    - Cause: PDCurses gives Ctrl+Shift+Right as CTL_RIGHT with the Shift modifier (after patch 03), which WordGrinder named "^RIGHT". Esc and a letter in one read (Alt+F, or Esc-F typed quickly) came as PDCurses's ALT_F, which no WordGrinder key matches. ncurses gives Escape, then F, which opens the menu and then its File menu.
    - Fix (patches/01):
      - the Ctrl keys with Shift get codes of their own, named "S^LEFT", "S^RIGHT", "S^UP", "S^DOWN", "S^PGUP", "S^PGDN", "S^HOME" and "S^END";
      - ALT_A..Z (Shift: the capital; Ctrl: the control key), ALT_0..9 and ALT_ESC are given as Escape, with the second key held for the next read.
    - Proof: wg-pty-test.py sends three `ESC [ 1 ; 6 C` in one write from a line's start and types over the selection ("P 3 four!"). It sends `ESC f` in one write, and the File menu ("Save document set") is drawn. Mutants are under Tests.

13. **Patch 03's own regression, and what Escape and a NUL did** (the second review, of cc24dbfcc).
    - Evidence (vt/pdckbd.c):
      - The new "stop at the final byte" rule took the lookup's -1 for "no key". But -1 is also `_key_defined_ext`'s answer for a prefix of a longer key. So the Linux console's F1-F5 (`ESC [ [ A`..`E`) stopped after `ESC [ [`, and their letters were typed into the document or sheet. The reviewer checked the whole table: these five are the only entries affected.
      - Escape then a NUL (Ctrl+Space): the reviewer saw `_single_char_cases`' `strchr(text, 0)` match the string's end and read `codes[14]`, past the array. Read further, that path is not reached: `_look_up_key` builds a C string, the NUL ends it, and the lookup of "" answered "a prefix of every key", so the reader took the next 14 bytes after it. In wg-pty-test.py, before the fix, `ESC NUL !` lost the `!`. Under ASan (a host sc built with -fsanitize=address, by hand, not kept), the strchr mutant survives for that reason.
    - Fix (ports/pdcurses/patches/03, both builds):
      - stop only when the lookup's own answer is "no key" (0), not "prefix" (-1);
      - an unbound SS3 (`ESC O x`) stops at its one byte too;
      - a zero byte anywhere is no key, and the reader stops there;
      - `if( c && tptr)` in _single_char_cases, as asked;
      - an SGR report with a column or row below 1 is dropped.
    - Proof: wg-pty-test.py sends, in one write after End: an unbound CSI, an unbound SS3, `ESC[[A`..`ESC[[E`, `ESC NUL` and then `!`. The line must read "3 four!", with no letter typed and no key lost. keys-test.py sends `ESC NUL`, `ESC O z` and `ESC[<0;-5;3M` to sc.
      - Mutants killed by wg-pty-test.py: the prefix test removed; the SS3 stop removed; the zero-byte stop removed; the zero-byte lookup check removed.
      - Mutants that survive: `c && tptr` back to `tptr` (unreachable, as above); the SGR coordinate check removed (a mouse event off the screen, which nothing notices).
      - Under ASan, the first round's surviving mutant (the buffer back at MAX_COUNT) is **killed**: keys-test.py on the ASan sc fails without the fix and passes with it.

    - Afterwards:
      - `make wordgrinder-host-test` passes: sc-keys-test, 65 of 65, wg-pty-test.py;
      - rebuilt with the final patch: wordgrinder64, wordgrinder-aarch64, sc64, sc-aarch64, iso64;
      - boots `make wordgrinder64-test`, `make sc64-test` and `make quickboot64-test`: **passed**.

## For libc

- `u_int64_t` (and BSD's other `u_int*_t`) in sys/types.h: glibc and the BSDs have them; WordGrinder's patch works round it.
- mkdir of the root: fixed here (Bugs, 3). The file service still refuses EINVAL a directory with no name, which is correct for it.

## Tests

- `make wordgrinder-host`, `make wordgrinder64`, `make wordgrinder-aarch64`: built. warnings.log holds only minizip's K&R definitions (`-Wdeprecated-non-prototype`), on all three. On TheTaaJ, every symbol is found in libc.a and libz.a.
- `make sc64 sc-host`: still built (sc's tree and patches unchanged).
- **`make wordgrinder-host-test`**: WordGrinder's own tests, 65 passed, 0 failed; wg-pty-test.py passed.
- **Hand mutants** (13, each applied alone to the built tree or the script, rebuilt, then restored):
  - Killed by wg-pty-test.py:
    - Enter: 10 unnamed;
    - Enter: 10 named `KEY_^J`;
    - CTL_RIGHT unnamed;
    - CTL_PGDN unnamed;
    - CTL_PGUP unnamed;
    - CTL_RIGHT named `^LEFT`;
    - CTL_PGDN named `^PGUP`;
    - no `PDC_set_bold`;
    - no HOME fallback (patches/02).
  - Killed by wg-suite.sh: no `-DNDEBUG` for PDCurses (0 of 65). That was the first commit; NDEBUG is gone since (Bugs, 1 and 11).
  - Killed by the boot: libc's root check absent. That was the first wordgrinder64-test, before the fix: wordgrinder exited 1.
  - **Survived: attributes in an int.** A_DIM, the only attribute it breaks, is drawn only in a margin view mode, which neither test opens; the fix rests on reading curses.h (Bugs, 9).
- `cd servicefile && cargo test --release`: 56 + 6 passed, the manifests' list (user_files) among them.
- **`make wordgrinder64-test`** (KVM, under the boot slot): passed after the libc fix.
  - The log has:
    - `shell gave wordgrinder: files dev swap`;
    - "Importing...", "Saving...";
    - WordGrinder's screen ("Welcome to WordGrinder!");
    - "Save succeeded.";
    - the four conversions ("Loading...", "Exporting...", "Importing...");
    - six `"wordgrinder" exited with code 0`.
  - On the host: letter.wg has `P Words ground on ^XTheTaaJ^P.`; letter.html and letter.md equal the host's exports of it; the .odt's members check and its content.xml equals the host's, with `<text:span text:style-name="B">TheTaaJ</text:span>`; back.txt has every paragraph.
- After the last change to patches/01 (PDC_set_bold), in one boot slot, one after another:
  - `make wordgrinder64-test`: **passed** again;
  - `make sc64-test`: **passed** (sc unchanged, the same PDCursesMod download);
  - `make boot64-test`: **passed**, with `library: 812 checks, all passed` (clib's three new mkdir checks among them);
  - `make quickboot64-test`: **passed**.
- test64's wiring checked with make's --eval: with WordGrinder built, TEST64_PARTS has `wordgrinder64-test` and TEST64_SHARED has `wordgrinder64 wordgrinder-host`; with `TEST64_WG=no`, neither. test64 itself was not run.
- Not run: an AArch64 boot of WordGrinder; `make run64` by hand.
- Reviewed (the whole diff, before the commit):
  - the libc change's paths: the root reached by "/", "/.", "a/.." or a directory descriptor on the root;
  - the confined (no namespace) case, where `shown` is still from the root;
  - that nothing else in mkdirat changed;
  - the patch's switch: no case collides with the one above it, all under PDCURSES;
  - the manifest asks for nothing beyond files and dev;
  - the build script's stamp covers the patches, the script, the flags and libc's headers;
  - every download is checked by SHA-256;
  - no host paths in the committed files.

  Found and fixed during it:
  - the first comments said every attribute was lost in an int (wrong: only A_DIM, bit 31);
  - "every assert is followed by a check" was wrong for PDCursesMod as a whole, and is now said of its window asserts only, which were read.

### After the review (second commit)

- `make wordgrinder-host-test`: sc-keys-test passed; WordGrinder's own tests, 65 of 65; wg-pty-test.py passed, with the new steps (the Ctrl+Shift burst, unknown and overlong sequences, Esc-F).
- **Mutants** (each applied alone to the built trees, both builds where the file is PDCursesMod's, rebuilt, every host test run, restored):
  - Killed by wg-pty-test.py:
    - the final-byte stop removed;
    - `[1;6C` taken out of the table;
    - Ctrl+Shift not mapped in dpy.c;
    - the Alt letter not split;
    - the held key never given.
  - Killed by keys-test.py:
    - the UTF-8 check put back as an assert;
    - the SGR check put back as an assert. It first survived: `ESC [ < x;y;z M` ends at its first letter by the new final-byte rule, so it never reached the mouse branch. The test now sends `ESC [ < 12;34 M`, and the mutant is killed.
  - Killed by wg-suite.sh: the no-screen guard taken out of dpy_getscreensize.
  - Without patch 03 at all: both keys-test.py (sc) and wg-pty-test.py (WordGrinder) fail, the program ended by the assert.
  - **Survived at first: the buffer back at MAX_COUNT with the count check kept.** That is a 1-2 byte overrun at count 14-15, which nothing notices without a sanitizer. With a host sc built with ASan, keys-test.py kills it (Bugs, 13).
- Built: wordgrinder64 and wordgrinder-aarch64, sc64 and sc-aarch64, iso64.
- Boots, one after another in one boot slot: `make wordgrinder64-test` **passed**, `make sc64-test` **passed** (sc rebuilt with patch 03), `make quickboot64-test` **passed** (2.09 s). boot64-test was not run again: nothing it covers changed since the first commit's run (libc untouched).
- Reviewed (the second diff, before its commit):
  - patch 03's bounds: c[] and tbuff[] indices at every count;
  - the final-byte rule against the traditional `ESC [ M` report (excluded) and the SGR report (parameter bytes only until its `M`/`m`);
  - the held key: one at a time, given before anything is read;
  - the new key codes sit past KEY_TIMEOUT and collide with nothing PDCurses returns;
  - the NO_SCREEN guards cover every curses call in the frontend but initscr's own;
  - no host paths in the committed files.
- The manifest's comment now says that os.execute is still in Lua, and that without init it is refused. README.wg is no longer copied into the build output, since nothing installed it.

## What is left (the office part of K236)

- The office formats' readers the user chose next: expat (MIT) and minizip (already inside WordGrinder; zlib's licence) as libraries of their own, then an ODT/DOCX reader of our own (no GPL). WordGrinder reads ODT already; DOCX is nowhere yet.
- A dictionary for WordGrinder's spelling checker (SCOWL's lists in its extras/, not installed).
- WordGrinder on AArch64 in a boot (built and linked, not booted: an AArch64 boot test types into the serial port, as office-1 says for sc).
- From office-1, still open: sc's `|` commands, and a spreadsheet in a window.
- For sc's owner: A_BOLD alone is not drawn by its PDCurses build (Bugs, 2); `PDC_set_bold(TRUE)` would draw it.

## Testing note

`make wordgrinder64` takes seconds, and downloads the release the first time. Then `make run64`, and in a terminal, `wordgrinder` (a blank document) or `wordgrinder NAME.wg`:
- Esc is the menu;
- Ctrl+B, Ctrl+I and Ctrl+U are bold, italic and underline, Ctrl+O plain;
- Ctrl+S saves, Ctrl+Q quits.

`wordgrinder -c letter.wg letter.odt` (or .html, .md, .txt, .tex, .tr) converts without the screen. `make wordgrinder64-test` is the boot test. `make wordgrinder-host-test` runs WordGrinder's own tests and the pty check on Linux. The build's warnings are in `build/wordgrinder/x86_64/warnings.log`.
