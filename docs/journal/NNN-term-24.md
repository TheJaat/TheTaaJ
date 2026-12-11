# Links a program writes (term-24, OSC 8)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-23`. Boot tests: for the night.*

## Why

From term-17's "Not done": OSC 8, links. Programs mark text as a link with an address of their own choosing: `ls --hyperlink`, compilers' messages, `gcc`'s and `cargo`'s diagnostics, man pages. TheTaaJ's terminal showed the text and dropped the address.

The coordinator's conditions:
- links are shown underlined;
- opening one needs an explicit Ctrl+click, and shows the full target first;
- only file paths starting with "/" act, opened as term-14's clicked paths are (as separate arguments);
- no URL scheme opens anything until a browser exists;
- the address length is capped, and control and bidi characters are taken out, as for OSC titles.

The danger it answers: the text of an OSC 8 link is the program's to choose and need not look like where it goes.

## What it is

### console (the grid)

- **A link's cells:** a new look bit, `LINK` (bit 30). Its text-colour bits name an entry of `Grid::links`, and the entry holds the address and the colour.
  - A look stays one u32, so the grid's and the history's memory do not grow per cell.
  - A link keeps its address as it scrolls into the history.
- **`Grid::links`:** 64 entries, each an address of at most 512 bytes (`LINK_BYTES`), its colour, and its flags.
  - An address that was cut, or had control or bidi characters or what is not UTF-8 taken out (`clean_link`), is marked **altered**. It is shown and never acted on.
  - The same address in the same colour takes the same entry.
  - A colour changed inside a link (SGR) takes an entry of its own with the same address.
- **Past 64 links, the oldest is forgotten** (`forget_link`): every cell naming its entry, on the screen, the main screen set aside, and the history, becomes plain text in the link's colour, before the entry holds another address. No cell is ever taken for a link it was not written as.
- **How it reads and draws:**
  - `attr` and `shown` give a link's cell in its colour, underlined.
  - `shown_link(back, column, row)` gives its address and whether it is whole.
  - The 24-bit colour collector (term-7) keeps an entry's colour in use.
- **Ending:**
  - `OSC 8 ; ;` ends a link.
  - `ESC c` ends it.
  - So does a crash (`adopt`): the links kept are kept.
  - `reset` forgets them all.
- **`LAYOUT` 0x5447_0008.** The grid is 1,543,656 bytes.
- **Init's kept memory** (2 MiB) holds the first pane's grid (rounded to 1,543,680), a 256-byte header, and 3 slots of 64 KiB for the other panes (`PANES_MAX` is 4). That leaves **356,608 bytes (about 348 KiB) free**.
  - A new compile-time check, `KEPT_MARGIN`, the coordinator's guard: at least 64 KiB must stay free. A grid that grows past that fails the build, not a boot.
  - Checked: with a 400 KiB margin the build fails with the check's message.

### gui::terminal

- **`link_path`:** an address as a path to open, if it is one.
  - Accepted: a path starting with `/`, as it is, or this machine's `file://` address (no host, or `localhost`), %-decoded.
  - Refused: any other scheme, another host, a control character, a bad escape, and what is not UTF-8.
- **`link_click`:** the two-step rule.
  - A Ctrl+click shows the address.
  - The next Ctrl+click on the same link within `LINK_CONFIRM` (10 s) opens it.
  - A not-path or an altered address is never opened, however often it is clicked.

### term

- A Ctrl+click on a link cell shows **the whole address over the pane's bottom rows**, inverted like the search bar, as many rows as it needs. It stays until the next key or click.
  - Not a desktop notice: those hold 120 bytes, and the address can be 512.
- The second Ctrl+click opens the path with `follow` (the shell's OPEN, then `open_link`, the path its own argument), as a path Ctrl+clicked in the text is.
- The log gives the address's length and what was done, never the address.

`docs/terminal.md`'s OSC row says it.

## Bugs

- **Found in my own term-23, fixed there** (TheKernel 479b325): its gui-test step waited with `see:seven` for the text `cat osc7` prints. `see:` reads the serial log, and a terminal's screen is not in it, so the step only timed out after 10 s, with "never saw" on stderr; nothing failed. It now waits for the terminal's log line `said its directory`.

## How I checked it

- `cargo test` in `console/`: 50 (1 ignored). New tests:
  - `links_are_kept_with_their_cells_and_shown_underlined`: colour and underline, written over becomes plain, kept in the history, a colour changed inside a link.
  - `a_link_s_address_is_cleaned_cut_and_then_never_whole`: a bidi override (`/a<RLO>gpj.exe`), bytes that are not UTF-8, 513 bytes cut and not whole, 512 whole.
  - `a_forgotten_link_s_cells_are_plain_never_another_s`: 65 links, the first's cell plain in its colour; the same address shares an entry; open across a crash ends; reset forgets.
- `cargo test` in `gui/`: 189. New tests:
  - `only_a_path_is_a_link_to_open`: `/`, `file:///`, `FILE://localhost`; not http, https, mailto, javascript, another host, a relative path, `-rf`, `%0A`, a bad escape, `%ff`.
  - `a_link_opens_on_the_second_ctrl_click_only`: a first click shows; a second opens; too late, or another link between, shows again; a URL or an altered address never opens.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, run on the next test night** (`gui-test`'s third boot): `cat osc8`, a link with `file:///docs/hidden-address`. Then `cat osc7`, whose log line it waits for. The log must never hold `hidden-address`.
- **Not boot-tested:** the Ctrl+click and the bar. gui-test has no Ctrl+click on a pane's text; the host tests of `link_click` and `link_path` are the proof.
- Boot tests: for the night.

## Not done

- A Ctrl+click on a link scrolled into the history works (the history keeps it). A link split by a wide character's wrap is still one link.
- No program of TheTaaJ's own writes OSC 8 yet: `ls --hyperlink` would be the first (a shell item, TheJat-WSL's `ls`?).
- URLs: shown, never opened, until a browser (K235).

## For the coordinator

- Merge after `term-23`. TheKernel: `term-24` (gui-test), on term-23's kernel.
- `LAYOUT` goes to 8: term-19 to term-24 in one night cost one blank kept screen.
- The grid grows by 33 KiB (64 entries of 524 bytes). Of init's kept 2 MiB, about 348 KiB is left. My earlier "90 KiB" counted 8 panes; `PANES_MAX` is 4. `KEPT_MARGIN` (64 KiB) now fails the build before the room runs out.

## Testing note

- `cargo test` in `console/`: 50 (1 ignored). New tests:
  - `links_are_kept_with_their_cells_and_shown_underlined`;
  - `a_link_s_address_is_cleaned_cut_and_then_never_whole`;
  - `a_forgotten_link_s_cells_are_plain_never_another_s`.
- `cargo test` in `gui/`: 189. New tests:
  - `only_a_path_is_a_link_to_open`;
  - `a_link_opens_on_the_second_ctrl_click_only`.
- `term` built for x86_64 and AArch64, with no warnings. `KEPT_MARGIN`'s check fails the build when the margin is set beyond the room (checked with 400 KiB).
- **Boot check, run on the next test night** (`gui-test`'s third boot): `cat osc8`, a link with `file:///docs/hidden-address`, then `cat osc7`, whose log line it waits for. The log must never hold `hidden-address`.
- **Not boot-tested:** the Ctrl+click and the bar. gui-test has no Ctrl+click on a pane's text; the host tests are the proof.
- Boot tests: for the night.
