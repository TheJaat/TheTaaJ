# Titles and the clipboard from programs: OSC 0, 2 and 52 (term-17)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `term-16` (by merge, never rebased). It changes the `console` crate (TheTaaJ), `gui::terminal`, `term`, `docs/terminal.md` and gui-test (TheKernel). settingsd is not changed: the setting is read through it as term-13's are. Searched first: no branch handled OSC; console swallowed every string whole.*

## Why

Programs name their terminal (shells, `make`, editors set OSC 0 or 2), and a program run over a remote link can only reach the user's clipboard through OSC 52. Without them every tab was "shell", and copying from such a program meant selecting with the mouse.

## What it is

- **The console keeps OSC strings** (`ESC ]` to BEL or ST, up to `OSC_MAX` = 12 KiB + 16). The other strings (DCS, SOS, PM, APC) are swallowed as before, and nothing of any of them is shown.
  - CAN or SUB cancels a string.
  - An ESC that is not ST drops the string and starts its own sequence.
  - Other control codes in a string are nothing.
  - The grid's layout word is now 3 (`0x5447_0003`): its size changed. A terminal that finds a grid of layout 2 in init's kept memory refuses it, as term-7 made it.
- **Titles (OSC 0, 2)** are cleaned by `console::clean_title`, the coordinator's rule:
  - bytes that are not UTF-8 become U+FFFD, one each;
  - control characters (C0, DEL, C1) are taken out;
  - **bidi controls are taken out** (U+202A-202E, U+2066-2069, U+200E/200F, U+061C), so a title cannot turn itself round to look like another;
  - at most 64 characters.

  A pane's title names its tab in the tabs' bar (`gui::terminal::tab_label`): the title of the tab's pane with the keys, or of its first pane, else "shell" or "split" as before. Wide characters are cut whole. The log says `[term] window W: pane P's title: "..."`.
- **The clipboard (OSC 52)**, the coordinator's rule:
  - It is **off by default**: any output, `cat` of a file from the web among it, could otherwise put a command in the clipboard for the user to paste. Only the machine's setting `terminal.clipboard-write=allow`, exactly that value, lets programs set it (`gui::terminal::clipboard_write_allowed`). It is read from settingsd at each request (`setting`, term-13's): requests are rare, and a change counts at once.
  - When it is allowed, each set shows **a notice on the screen**, the desktop's notification "A program in the terminal set the clipboard (N bytes)", besides the log. The coordinator asked for the tabs' bar, but with one tab there is no bar, so the notice goes where it is always seen.
  - Refused, it is logged with how to allow it.
  - **What the clipboard holds is never told** (`?` is logged and not answered).
  - More than 9 KiB decoded (`OSC_CLIPBOARD_MAX`) is refused whole, never cut. So is anything that is not base64 (RFC 4648; padding optional, but whole when given; the leftover bits must be zero).
  - What a program set reaches the shell, when pasted, through term-16's bracketed paste: in the line, not run.
  - A request left in a grid by a crashed program is dropped when the grid is taken over.

## Bugs

None found in the code. Three test expectations of mine were wrong, and I fixed the tests:
- `aGVsbG8` is valid unpadded base64 ("hello"); `aGVsbG9` is the bad one (leftover bits set).
- Two bytes that are not UTF-8 are two U+FFFD.
- The tab label's width matches term's old label (no cell kept back).

## How I checked it

- `cargo test` in `console/`: 38 (2 new), the no-panic fuzz test among them (its state bound now includes the OSC states):
  - `titles_are_kept_cleaned_and_never_shown`:
    - BEL and ST endings, the string fed a byte at a time, and the screen still showing only the text around it;
    - `x\u{202E}gpj.exe` with isolates, RLM, U+0085 and a backspace becomes `xgpj.exey`;
    - invalid UTF-8, and every bidi control listed, taken out;
    - 5000 wide characters give a 64-character title;
    - CAN, OSC 1 and OSC 4 do nothing;
    - an ESC that is not ST drops the string.
  - `a_clipboard_request_is_kept_for_the_terminal_to_decide`:
    - `hello world`, and `newline\nrm -rf ~` as its exact bytes;
    - `?` is a Query;
    - seven bad base64 forms are Bad, and unpadded is taken;
    - a string past OSC_MAX, and one just past the decoded limit, are TooLong;
    - a request is dropped by a reset.
- `cargo test` in `gui/`: 181 (1 new) and the toolkit lock's 4. `the_clipboard_is_written_only_when_allowed_and_tabs_show_titles`:
  - only `allow` (trimmed) allows; none, empty, `yes`, `Allow`, `allow,always`, `1` and `deny` do not;
  - the labels with no title, split, a long title cut, a blank title, wide characters, and the width kept.
- `term` and `display` build for x86_64, and term for AArch64. term's const check that a grid fits in the kept memory passes.
- Boot check added to `gui-test.sh` (TheKernel), in the third, x86 boot (two tabs, so a bar). A file `osc` holds OSC 2 `osc` + U+202E + ` title` and OSC 52 `aGVsbG8=`. `cat osc` must log:
  - the title `"osc title"`, cleaned;
  - `asked to set the clipboard (5 bytes): refused`.

  Then `setting set terminal.clipboard-write allow` and `cat osc` again must log `set the clipboard: 5 bytes`.
- **Boot tests: for the night:** `gui64-test`.

## Not done

- The window's own title from OSC 0/2: it needs a window request, in Track F's lane (`desktop::set_title` is the display's).
- A notice in the tabs' bar itself (the desktop's notification is used; see above).
- OSC 7 (the working directory), OSC 8 (links) and colours (OSC 4, 10, 11).

## For the coordinator

- Merge after `term-16`. TheKernel's commit (gui-test) first.
- The grid's layout is now 3: a terminal running from an older build, which keeps its grid in init's memory, starts afresh once after the update instead of putting the old text back.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `console/`: 38 (2 new), the no-panic fuzz test among them (its state bound now includes the OSC states):
  - `titles_are_kept_cleaned_and_never_shown`:
    - BEL and ST endings, the string fed a byte at a time, and the screen still showing only the text around it;
    - `x\u{202E}gpj.exe` with isolates, RLM, U+0085 and a backspace becomes `xgpj.exey`;
    - invalid UTF-8, and every bidi control listed, taken out;
    - 5000 wide characters give a 64-character title;
    - CAN, OSC 1 and OSC 4 do nothing;
    - an ESC that is not ST drops the string.
  - `a_clipboard_request_is_kept_for_the_terminal_to_decide`:
    - `hello world`, and `newline\nrm -rf ~` as its exact bytes;
    - `?` is a Query;
    - seven bad base64 forms are Bad, and unpadded is taken;
    - a string past OSC_MAX, and one just past the decoded limit, are TooLong;
    - a request is dropped by a reset.
- `cargo test` in `gui/`: 181 (1 new) and the toolkit lock's 4. `the_clipboard_is_written_only_when_allowed_and_tabs_show_titles`:
  - only `allow` (trimmed) allows; none, empty, `yes`, `Allow`, `allow,always`, `1` and `deny` do not;
  - the labels with no title, split, a long title cut, a blank title, wide characters, and the width kept.
- `term` and `display` build for x86_64, and term for AArch64. term's const check that a grid fits in the kept memory passes.
- Boot check added to `gui-test.sh` (TheKernel), in the third, x86 boot (two tabs, so a bar). A file `osc` holds OSC 2 `osc` + U+202E + ` title` and OSC 52 `aGVsbG8=`. `cat osc` must log:
  - the title `"osc title"`, cleaned;
  - `asked to set the clipboard (5 bytes): refused`.

  Then `setting set terminal.clipboard-write allow` and `cat osc` again must log `set the clipboard: 5 bytes`.
- **Boot tests: for the night:** `gui64-test`.
