# ui-font-setting-1: the windows' font chosen in Settings (K272 decided)

*Journal entry · TheJat-WSL, 2026-12-27. On `ui-polish-1` (345585991). The Settings window (`user/src/bin/settings.rs`), `gui::look` (the row's words and the kept face read), `taaj::settings` (`send_set`, `answered`); docs/using-taaj.md, docs/lanes.md.*

## Why

ui-polish-1 made the panel's, the menu's and the title bars' lettering a setting, `desktop.chrome-font` (bitmap or TrueType), left at the bitmap font while K272 waited for the user. The user decided on 2026-12-27: the pixel font stays the default, and it can be changed to TrueType from Settings - the window, not only `setting set`.

## Design

- **The row**: "Font" in the Settings window, after "Screen reader", with two buttons, **pixel** and **TrueType** (`gui::look::FACE_BUTTONS`). Its label says what is kept: "Font: pixel", "Font: TrueType", or "Font" alone when settingsd did not answer or keeps a value it cannot read. That is read once as the window opens (`kept_value`, 1 s at most, as the Keyboard access page reads), untrusted (`gui::look::kept_face`: none kept is the pixel font; anything but `bitmap` or `truetype` is not guessed at), and updated as a button is pressed.
- **The label**: says the value pressed while its write is out, and goes back to the value settingsd last said it keeps if the write is refused, not answered in 5 s, or not sent - and so does the page after Back.
- **The write**: `desktop.chrome-font=bitmap|truetype` (`Face::setting`) through settingsd, not waited for, as the Sound page keeps the volume (settings-sound-2). The page's `Keeping` is now generic: one for the volume, one for the font, each a `LatestWrite` with its own way to send and read its answer. A press while a write is out is held, a newer one replacing it; a failure shows in the status line and is said to the screen reader. At the window's end a held value is still kept, waited for (5 s at most) as the volume's is, and logged as kept or not. The write goes through `taaj::settings::send_set` (new): a Set on the program's "settings" name with the answer's channel kept - the settings manifest already gives `settings` from `settings.change`, so no manifest change.
- **What changes**: the display watches `desktop.chrome-font` (ui-polish-1) and draws the panel, the menu, the title bars and the desk's labels in the new face at once. The terminal's own text keeps its own font (Ctrl+=).
- **Size**: the window is 643 high (598 before): one row and its gap more, rows still 33 pixels. At 1024x768 it fits under the 40-pixel panel with its title bar. On a shorter screen it asks for 536 (800x600's room) and then 416 (640x480's) - the window server refuses a window taller than the room under the panel and has no way to say that room - and the rows' margin and gaps tighten to fit (`gui::widgets::spacing_to_fit`: 16/12 down to 8/4, rows of 24 pixels at the least; host-tested at 643, 536, 480 and 416; 6 hand mutants killed). It is part of the stable toolkit (`gui::widgets`), so the toolkit is 3.2 now (docs/app-guide.md's history, `gui/toolkit.lock`). Making `Desktop::open` clamp a too-tall window instead was weighed and left: the program's buffer would stay taller than its frame, its bottom cut off unseen, and the refusal is what other programs see today. "Font: TrueType" is 14 characters of 12 pixels; the labels are 182 wide now (`LABEL`), since 170 cut "Keyboard access" to "Keyboard acces" (seen in the first screenshot).
- Keyboard and screen reader: the two buttons are in the Tab order after the Screen reader row's; Enter presses; the new value is said.

## Bugs

- **The first screenshot run showed the old window** (520x598, no Font row): the gui64 test disk on hand was built before the change - the settings program is on the disk, not in the ISO. Rebuilt by `make gui64-test` before the screenshots.

- **"Keyboard access" was cut to "Keyboard acces"** in the Settings window (before this step too): 15 characters of 12 pixels in a 170-pixel label. The labels are 182 wide (`LABEL`).

Hand mutants: 6 of the row's mapping (the buttons' faces, a word, the setting's value, none kept, a bad value guessed), all killed by `the_settings_row_keeps_each_face_by_its_word_and_reads_the_kept_one_untrusted`. Booted: gui64-test, screen64-test; a 1024x768 boot opened Settings, Tab to TrueType and Enter: `[settings] asked: Font TrueType (desktop.chrome-font=truetype)`, `[settings] kept: font truetype`, `[display] the system's text: truetype`, the panel and the title bars in TrueType in the screenshot.

- **Settings never opened on an 800x600 screen** (found in review; before this step too: it needed 662 pixels of screen, 707 with the Font row). Fixed as in Design (Size).
- **The Font label showed a value settingsd refused** (found in review): it was set on the press. Now it goes back to the kept one.
- **`finish`'s log said the font was kept, but the write was not waited for** (found in review): it is waited for now, bounded.
- **`send_set` and `set_on` left a channel's two ends open if the text could not be encoded** (found in review): the text is encoded before the channel is made.

- **The label could go back to an older value than settingsd keeps** (found in re-review): a write that ended kept while a newer one was held behind it was never counted, so "TrueType kept, then pixel refused" showed pixel. `LatestWrite` now remembers the last value kept, an intermediate one too (`kept`, host-tested: `the_last_value_kept_is_known_a_write_before_the_last_too`), and the label goes back to it.
- **The About page overflowed a 416-high window** past about 15 lines (found in re-review): it is spaced with `spacing_to_fit` now, and lines that still do not fit are left out, "Back" always shown.
- `spacing_to_fit` saturates its sums (host test with huge inputs), and Settings tries a smaller height only when the refusal is "bigger than the screen" (`Refusal::TooBig`'s words), not on any refusal.

## What is next

- K272's other parts are as `docs/lanes.md` says (bold and italic beyond ASCII).
- A choice of TrueType face, or its size, for the chrome: one face today (DejaVu Sans Mono, DejaVu Sans for what it lacks).

## Testing note

```
cd gui && cargo test --release   # look::tests: the row's words, the setting written, the kept value read
make gui64-test screen64-test
# and Settings at 800x600 and 640x480: it opens at 536 and 416, every row shown
```

By hand: open Settings (the desktop's icon, or `settings &`); the Font row says "Font: pixel"; press TrueType - the panel, the menu and every title bar change at once, the row says "Font: TrueType"; close and open Settings again - still TrueType; press pixel to go back. Tab to the buttons and Enter works too.
