# k275-capi-2 (K275): libtaajui's copy and paste - entries and the text view answer Ctrl+Shift+C/X/V, and a C program's window answers the rest

*Journal entry · MaK-WSL, 2026-12-25. On `k275-capi-1` (e46bfa8fd) with TheJat-WSL's `clipboard-libc-1` merged in (9ff0572c6; TheKernel dc0a1dcc merged into this branch's kernel). Claimed by MaK-WSL (mail 582). TheTaaJ: `gui::ui` (`mod.rs`, `backend.rs`, `c.rs`, `textview.rs`, `tests.rs`), `gui::widgets::TextField` (three methods), the toolkit's version 2.2 and its lock, `libc/include/taaj/ui.h` (libtaajui's header: 1.1; no libc code changed), `taajui/c/notes.c`, `docs/app-guide.md`, K275's row. TheKernel: `kernel64/scripts/gui-test.sh` (the notes step's copy and paste).*

## Why

k275-capi-1 left, first in its "Not done", **the clipboard**: a C program on libtaajui had text fields that could not be copied from or pasted into, because libc's `taaj/window.h` passed the display's COPY, CUT and PASTE on as `TAAJ_WINDOW_OTHER`. TheJat-WSL's `clipboard-libc-1` (mail 567's request) gave them names - `TAAJ_WINDOW_COPY`/`CUT`/`PASTE`, `taaj_window_clipboard_offer`, `taaj_window_clipboard_read`, event-driven only - so libtaajui can now take part in the clipboard the terminal, counter and the editor share.

The brief also asked for the file chooser in C, notes saving to files through it, and a shared `libtaajui.so`. None of those three was built; "Not done" says exactly why and what each needs (the chooser needs a libc change, which is TheJat-WSL's lane).

## Before building: what there was

- **How libtaajui gets window events**: through libc's `taaj/window.h`, by C names (`gui/src/ui/backend.rs`, k275-capi-1's design: libtaajui keeps no system state of its own and asks libc for windows, memory and the clock). So the clipboard goes the same way: the three new kinds and libc's two calls. gui's Rust side (`taaj::window`) is not reachable from libtaajui.
- **The widgets**: `TextField` had a selection (Shift with the moves, Ctrl+A) but nothing to read it out, take it out or put text in at once; libtaajui's `TextView` (k275-capi-1's own) had no selection at all.
- **The chooser** (k279-chooser-1's journal, entries 594, 1110): a powerbox - the program sends `Request::Choose { save, title, name }` on its *window's* channel and gets `Event::Chosen { status, name }` with one open file handle; `Request::Done(kept)` ends a save. libc's `window.h` has none of these (searched: no `choose`/`chosen` in `libc/`, no branch on origin with `taaj_window_choose`).

## The design

### Where the keys go

The display sends COPY, CUT and PASTE to the window with the focus; libtaajui sends each on to the focused widget:

- **An entry or a text view with the focus answers by itself.** COPY: its selection is offered (`Backend::offer` → `taaj_window_clipboard_offer(window, NULL, text, length)`); with nothing selected, no answer at all - the protocol's rule ("not at all if nothing is selected"), so the next paste gives what was copied before. CUT: the same, then the selection is taken out and `TAAJ_UI_SIGNAL_CHANGED` sent - only once the display took the text, so a cut the display did not take loses nothing. PASTE: the text goes in at the cursor, over the selection, and CHANGED is sent if anything changed.
- **Any other focus** (a list, a button, a drawing area, none): the *window's* `TAAJ_UI_SIGNAL_COPY`, `_CUT` or `_PASTE` handlers are called. Only a window sends them (`connect` on another kind is `TAAJ_UI_EKIND`), so a program connects them once, and its handler looks at what has the focus (`taaj_ui_widget_has_focus`) if it has several things to copy.
- The text widgets are not asked through the window too: one key, one answer. A program that wants its own copy from a text widget can take the focus elsewhere; nothing in this step needed that.

### Event-driven only: the ask and the paste live for the handlers

`clipboard-libc-1`'s rule is that a program cannot read the clipboard when it likes, and answers a copy only when asked. libtaajui keeps the same shape, bounded to the handlers:

- When it calls a window's COPY or CUT handlers it marks the window's copy **asked**; `taaj_ui_clipboard_offer_text(window, utf8)` answers it, **once** (the first answer clears it; a second, or one from another handler of the same signal, is `TAAJ_UI_ENONE`). If the display does not take it (`ENOWINDOW`), the ask stays open and the handler may try again - libc's own rule for a failed offer.
- When it calls a window's PASTE handlers it holds the paste's text; `taaj_ui_clipboard_paste_text(window, buffer, size)` reads it `snprintf`'s way (NULL and 0 ask the length), and every handler of that PASTE may read it.
- **After the handlers** a `Call::Over { window }` - queued after them in the same list of calls, run by `run_calls` with the state taken again - ends both. So an offer from a timer, or a read from a later click, is `TAAJ_UI_ENONE`: never an offer the display would refuse and log ("offered a copy nobody asked for"), never a stale paste. A window destroyed in its own handler leaves nothing behind (`Over` finds no window).
- libtaajui reads the paste from libc **at once**, when it takes the event (`taaj_window_clipboard_read` frees libc's memory: a paste is read once), at most 65536 bytes. The text is UTF-8 by agreement only: a broken byte is U+FFFD, and a 0 byte is left out (it would end the text early for C, which reads it as a string).

### The widgets

- `TextField` (gui's toolkit, used by Rust programs too) gained `selected_text`, `delete_selection` and `insert`. A paste into it is one line: a line end or a tab is a space, `\r` and other control characters are left out (as typing leaves them out), and what does not fit in its `max` is left out. **This is an addition to the toolkit's stable interface**, so its version is 2.2 and `gui/toolkit.lock` was written again (`the_toolkit_is_as_its_lock_says` failed without, as it should); the app guide's history says so. No other branch on origin has a toolkit 2.2 (checked every branch containing 2.1's commit).
- `TextView` gained a **selection**: an anchor, stretched by Shift with every move (arrows, Home, End, Page Up and Down), Ctrl+A for everything, dropped by a move without Shift or a click; typing and Enter replace it, Backspace and Delete take only it. It is drawn as `TextField` draws its own (the theme's button colour behind the text; a selected line end as one cell more). `selected_text`, `delete_selection` (its character count kept exact: the rest of the first line, the lines between, the start of the last, and one per line end) and `insert` (lines split at `\n`, `\r` dropped, within `TEXT_MAX` characters in all).
- **Both inserts are linear** in the text: the line is split at the cursor once and the paste appended, rather than one `Vec::insert` per character - a 64 KiB paste at the start of a long line would otherwise move the line's tail 65536 times. The host test pastes 64 KiB of lines into the middle of a line.

### What libtaajui asks of libc, by C name (no libc change)

`taaj_window_clipboard_offer` and `taaj_window_clipboard_read` (left undefined in libtaajui.a, found in libc.a, as `taaj_window_*` were); the event kinds 13, 14, 15 and `u.paste.length` in the backend's copy of `struct taaj_window_event`'s union (the size asserts at build time - 40 bytes, `u` at 4 - still hold).

## ABI rules (taaj/ui.h 1.1)

k275-capi-1's eight rules all stand. Added, each an addition, so the **minor** version (1.0 → 1.1, `taaj_ui_version()` 0x10001):

1. `TAAJ_UI_SIGNAL_COPY` (11), `_CUT` (12), `_PASTE` (13): a window's only. Numbers 1-10 unchanged; `struct taaj_ui_event` unchanged (56 bytes; the PASTE handler asks the length with the read, so no field was added - that would be a major).
2. `TAAJ_UI_ENONE` (-7): "nothing to answer". Codes -1 to -6 unchanged; `taaj_ui_strerror(-7)` says it.
3. `int taaj_ui_clipboard_offer_text(taaj_ui_widget *window, const char *utf8)`: the bytes the display took (libc cuts at a character's edge to 65536), or `ENONE` (no ask open), `ENOWINDOW` (not taken; the ask stays open), `EKIND` (not a window), `EINVAL` (NULL), `ESTALE`, `ERANGE` (no 0 within `TAAJ_UI_TEXT_MAX`). The text is copied before the call returns.
4. `int taaj_ui_clipboard_paste_text(taaj_ui_widget *window, char *buffer, size_t size)`: `snprintf`'s way, or `ENONE` outside a PASTE handler, and the same checks.
5. An entry and a text view answer the keys themselves; their CHANGED is sent for a cut and a paste as for typing.

## Bugs

1. **The first host run's text view test expected the wrong text** (the test's mistake, not the code's). Evidence: `a_text_view_copies_cuts_and_pastes` failed, `left: "milA\nBxs\nbread"`, `right: "milA\nB\nxs\nbread"`. Cause: Shift+Left twice from `C|s` goes back over the line end - the selection is `"\nC"`, not `"C"` and nothing; typing `x` over it joins the lines, as every editor does. Fix: the expectation, with a comment saying why. Proof: the test passes, and mutation 10 (typing not replacing the selection) fails it.
2. **k275-capi-1's tests pinned version 1.0 and "signal 11 does not exist"** - both true then, both changed on purpose here. Evidence: `the_event_is_laid_out_as_c_says` (`left: 65537`, `right: 65536`) and `kinds_are_checked` (`left: -3`, `right: -1`: 11 is now COPY, a window's signal, so a button's connect is EKIND, not EINVAL). Fix: 1.1, and 14 as the signal that does not exist. Proof: both pass.
3. **The toolkit's lock refused the three new `TextField` methods** - the check doing its job. Evidence: `the toolkit's interface is not its lock's: added - the minor version must go up (now 2.1)` and the three signatures. Fix: `toolkit::VERSION` 2.2, the lock written by `TOOLKIT_LOCK=write`, the history row. Proof: `toolkit_api` passes.
4. **The boot steps' waits could match earlier steps' lines.** Found by reading `qemu-boot.sh`'s rules before the first run, not by a failure: `see:` takes TEXT anywhere in the log, and `copied 9 bytes`, `pasted 9 bytes` (counter's and the terminal's copies earlier in gui64-test) and `note 3: shop` (inside `new note 3: shop`) were already there - each step would have gone on at once. Fix: every new wait is `next:` (after the last key). And `see:` cannot hold a comma (commas stand for spaces), so notes says `copied note 3: 9 bytes`, not `..., 9 bytes`.

## Tests

**Host** (`cd gui && cargo test --features c`, which `kernel64-test` runs): 7 new tests in `gui/src/ui/tests.rs`, 2 changed (Bug 2):
- `an_entry_copies_cuts_and_pastes`: nothing selected - no offer, and the window's COPY not asked; Shift+Left selects, copy offers `"world"`, a cut offers and takes it out with one CHANGED; a paste of `"one\ntwo\tthree\x01 ..."` as one line cut to the entry's 20; over Ctrl+A's selection, broken UTF-8 as U+FFFD; a full entry - no change and no CHANGED; the display refusing - a cut keeps the text.
- `a_text_view_copies_cuts_and_pastes`: Ctrl+A copies every line; a selection across a line end (Shift+Down) cut; a paste of lines (`\r\n`) in the middle of a line; typing over a selection.
- `text_view_selection_counts_its_characters`: the count exact after deleting a selection across lines (the whole `TEXT_MAX` fits again), after a delete and an insert at `TEXT_MAX`; Backspace takes only the selection; a move without Shift drops it; a backwards selection across a line end; a 64 KiB paste of lines.
- `the_window_answers_a_copy_when_no_text_has_the_focus`: COPY on a button is EKIND; **two handlers** - the first's offer taken (9 bytes, "from C é"), its second and the other handler's both `ENONE`; no offer before or after the handlers; a refused offer (`ENOWINDOW`) then a taken one in the same CUT handler; **NULL** window and text (`EINVAL`), a button (`EKIND`), no 0 in 64 KiB (`ERANGE`); a **stale** window (`ESTALE`) for both calls.
- `the_window_reads_a_paste_when_no_text_has_the_focus`: two handlers each read the length, a short buffer (cut before the `é`) and the whole; a 0 byte left out; gone after the handlers; an empty paste is 0 bytes.
- `an_unanswered_copy_is_over_after_its_handlers`: a handler that does not answer; an offer after it is `ENONE` and nothing reaches the display.
- `a_window_destroyed_by_its_own_clipboard_handler`: the COPY handler destroys its window; the paste queued after it is never delivered; the loop goes on.
- `the_clipboard_signals_and_version`.

gui's whole suite with `--features c`: 371 passed; without the feature, all passed; `toolkit_api` passes with the new lock. `cargo clippy --features c --lib --tests`: nothing in `src/ui` (one note in the new `selected_text` loop, fixed).

**Hand mutations**, each applied alone on a copy of the crates (`gui`, its path dependencies; so no build of this tree saw them), `cargo test --features c --lib ui::` run, then put back. 14, all caught - two only after a test was added:

| # | Mutation | Caught by |
|---|---|---|
| 1 | a cut takes the text out though the display did not take it | `an_entry_copies_cuts_and_pastes` |
| 2 | an offer with no ask open | `the_window_answers_a_copy_...` |
| 3 | an answer does not close the ask | the same (the second offer taken) |
| 4 | the paste kept after its handlers | `the_window_reads_a_paste_...` |
| 5 | no `Over` after the COPY handlers | at first nothing: the only COPY handler answered, which closes the ask anyway. `an_unanswered_copy_is_over_after_its_handlers` added, which fails with it |
| 6 | a 0 byte kept in the paste | `the_window_reads_a_paste_...` (C's length and the string's differ) |
| 7 | an entry drops line ends instead of spacing them | `an_entry_copies_cuts_and_pastes` |
| 8 | an entry's `max` ignored by a paste | the same |
| 9 | a selection's line ends not counted out | at first nothing: no test filled the view after deleting across lines. The `TEXT_MAX` refill after Ctrl+A's delete added to `text_view_selection_counts_its_characters`, which fails with it |
| 10 | typing does not replace the selection | `a_text_view_copies_cuts_and_pastes` |
| 11 | Shift ignored by the text view | both text view tests |
| 12 | any widget sends COPY | `the_window_answers_a_copy_...` (the button's connect not EKIND) |
| 13 | a paste into a text view loses the line's tail | both text view tests |
| 14 | Ctrl+A not taken by the text view | both text view tests |

**Builds**, with no warnings (the only ones in the logs are the bootloader's own `print.c`, as on `main`): `make user64 iso64 cprogs64 taajui64 tfstool-rs`, and with the AArch64 trees removed first, `make kernel-aarch64 user-aarch64 cprogs-aarch64 taajui-aarch64`. libtaajui.a still exports `taaj_ui_*` alone (the recipe's check), now 58 of them. `notes.c` also compiled with `-Wpedantic`; `taaj/ui.h` included from C++ (`-std=c++17 -Wpedantic`) with the new calls used.

**Boots**, one at a time under the test lock (`flock /tmp/taaj-test64.lock nice -n 19 make ...`), KVM for the PC, on the final code:

| Boot | Result | What it showed |
|---|---|---|
| `gui64-test` | passed, first run | `[notes] libtaajui 1.1`; `[display] copied 9 bytes from window 10 "notes"` (the text view's selection), `pasted 9 bytes into window 10`, `[notes] new note 4: milk eggs` (the entry took it as one line); `[notes] note 3: shop`, `copied note 3: 9 bytes` (the window's COPY), `pasted 9 bytes as note 5` (PASTE), `cut note 5: 9 bytes` and `deleted note 5: Pasted 5` (CUT); `4 notes: Welcome / Ideas / shop / milk eggs`; `closed (ok)`; the sketch on the screen as drawn; the rest of the test as before |
| `aarch64-gui-test` | passed, first run | the same lines (window 9), `notes: 26 lines` |
| `chooser64-test` | passed, first run | run to show the chooser is as it was (nothing in it changed here): saved, replaced when asked, opened, a second request refused, a given-up save removed; edit through it; a user's session's choices through its own chooser |

## Not done

- **The file chooser for C (`taaj_ui_choose_open` / `_save`) and notes saving and opening its notes through it.** Stopped, as the brief says, because it needs a **libc change** (TheJat-WSL's lane): the chooser is reached only through the *window's* channel (`Request::Choose` 16, `Event::Chosen` 21 carrying one open file handle, `Request::Done` 17), and libtaajui reaches its windows only through libc's `taaj_window_*`, which has none of the three - a CHOSEN event today comes as `TAAJ_WINDOW_OTHER` and its file handle is lost. libtaajui cannot speak on libc's window channel itself (it holds none, by design: no system state of its own). What libc would need, proposed for TheJat-WSL (names theirs to choose):
  - `int taaj_window_choose(taaj_window *w, int save, const char *title, const char *name)` - `Request::Choose` (title at most 48 bytes, `name` a plain name or NULL; libc can check with the same rules as `gui::chooser::plain_name`), 0 or -1 (EBUSY: one choice at a time per window).
  - an event kind `TAAJ_WINDOW_CHOSEN` with `u.chosen.status` (`gui::chooser::Status`: picked, cancelled, refused, failed) and the name's length;
  - `int taaj_window_chosen_fd(taaj_window *w, char *name, size_t size)` - the picked file as a **libc file descriptor** (read-only for an open, write-only for a save's `NAME.saving`), once, so C reads and writes it with `read`/`write`/`fdopen`; this is why it must be libc: the handle has to enter libc's descriptor table;
  - `int taaj_window_chosen_done(taaj_window *w, int kept)` - `Request::Done`.
  libtaajui's side is then small: `taaj_ui_choose_open(window, title, callback, user_data)` and `taaj_ui_choose_save(window, title, suggested, callback, user_data)`, the callback called **once** (`status`, `fd`, the name, user_data - a second CHOSEN for the same choice dropped), `taaj_ui_choose_done(window, kept)`; notes' manifest keeps no `files`. Not built ahead of libc, so that its shape follows libc's rather than being reworked.
- **A shared `libtaajui.so`.** K216's pattern (`k216-shared-7`, not yet merged here) makes libraries signed packages at `/system/lib`, but libtaajui is a Rust static library carrying its own core/alloc made private by an `objcopy` pass; a shared one needs a PIC `cdylib` built against `libc.so` with only `taaj_ui_*` exported, a SONAME and versioning rule, a package, and C programs linked `-pie` against it - about the size of k216-shared-7's own Makefile change. Not simple; left for after k216-shared-7 is merged.
- Dragging text out of a C window (a drop on one already arrives as a PASTE).
- notes' program in its package's `/system/bin`, building libtaajui on TheTaaJ itself, and its outputs in `repro-test.sh` - k275-capi-1's "Not done", unchanged.

## Testing note

```
cd gui && cargo test --features c --lib ui::
make taajui64 && make gui64-test
make taajui-aarch64 && make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| the host tests | `35 passed` (`ui::`), among them `an_entry_copies_cuts_and_pastes` and `the_window_answers_a_copy_when_no_text_has_the_focus` |
| `build/gui64.log` (and the AArch64 run's log) | `[notes] libtaajui 1.1`, `[display] copied 9 bytes from window N "notes"`, `[notes] new note 4: milk eggs`, `[notes] copied note 3: 9 bytes`, `[notes] pasted 9 bytes as note 5`, `[notes] cut note 5: 9 bytes`, `[notes] 4 notes: Welcome / Ideas / shop / milk eggs` |

By hand, in `make run64`: open Notes from the panel menu, type two lines in a note, Ctrl+A and Ctrl+Shift+C, click the title field and Ctrl+Shift+V (the lines as one), Enter. Then click the list, Ctrl+Shift+V: a note "Pasted N" with the lines. Paste into the terminal too: the text copied from notes appears at the prompt.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make chooser64-test` (unchanged here: run to show the chooser is as it was).
