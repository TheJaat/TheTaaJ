# HTML read and laid out: `browse`, a reader of local pages (browse-1, K235)

*Journal entry #NNN · MaK-WSL/desktop (Track F, wave 2 of the night of 2026-12-09): K235's first code. Stacked on `gl-1`.*

## What was missing

- **No program showed a web page.** `docs/browser.md` (desktop-5) chose NetSurf's engine, ported, as the browser; the port is several branches of C work. Nothing in the system read HTML at all - not the site `httpd` serves, nor a help page.

## What was done

### `html` (new crate, `no_std`, host-tested)

- **`token`:** the HTML standard's tokenizer states that pages use - tags and attributes quoted or not (the first of two with one name wins), comments, the doctype, character references (numeric, and the 32 named ones pages use most; NUL, surrogates and values past Unicode as U+FFFD), raw text for `script` and `style`, escapable raw text for `title` and `textarea`. It never fails: what it cannot read is text, as in a browser.
- **`dom`:** the tree builder for the common cases - `html`, `head` and `body` made when missing, the head's elements kept in the head, void elements never left open, the end tags people leave out implied (`p` before a block, `li`, `dt`/`dd`, a row's cells and the row), an end tag closing what is inside it, a stray one ignored, `</br>` as `<br>`. Not here: the adoption agency for misnested formatting, tables' foster parenting, forms.
- **`layout`:** CSS's normal flow with a browser's default style - blocks down the page with collapsed margins, words set on lines and wrapped at the width, `pre` kept line for line, lists indented with bullets or numbers, headings bigger, links coloured and underlined with their boxes kept for clicks and keys, a table's row on one line, an image's alternative text. The text is measured by the caller, so the layout has no font in it. No CSS is read.
- **`resolve`:** a link against the page within a site's root - absolute from the root, relative from the page's directory, never above the root; a link off the machine (`https:`, `mailto:`) is not followed.

### `browse FILE.html` (an application)

- Reads the page through the file service (at most 1 MiB; not UTF-8 is read as Latin-1), builds the tree, lays it out at the window's width and draws it: ASCII with the bitmap font at each heading's scale, other text with the toolkit's fonts (from the disk, K117). Scrolls with the arrows, Page Up/Down, Home, End and the wheel; Tab chooses the next link, Enter or a click follows it, Backspace goes back; laid out again when resized. The page's directory is the site's root.
- **Fetching over the network waits for K228:** the network service offers TCP and TLS, not HTTP; `browse` logs that a link off the machine waits for it.
- **Its powers** (`browse.manifest`): its window and a read-only view of the files - what docs/browser.md asks of a browser process.
- **Why our own reader when the plan is NetSurf:** the coordinator's step for tonight, and it stays useful after the port: the system's own pages (help, the site) without a 300k-line engine, and a known-good layout to compare the port's against. Written down in `docs/browser.md`.

### Measured

`gui64-test` (KVM, MaK-WSL, one CPU), the site's pages at 640 pixels wide:

| Page | Bytes | Nodes | Words | Read | Parsed | Laid out | Drawn |
|---|---|---|---|---|---|---|---|
| `/www/index.html` (first) | 1,974 | 86 | 181 | 487 us | 611 us | 28 us | 1,434 us |
| `/www/about/index.html` | 1,549 | 112 | 135 | 762 us | 47 us | 24 us | 1,415 us |
| `/www/index.html` (back) | 1,974 | 86 | 181 | 394 us | 35 us | 41 us | 1,538 us |

Drawing is most of it (the window's 640x480 filled and the text drawn); laying out is tens of microseconds. The first parse's 611 us is the program's first allocations.

## Bugs

1. **A table's cells were nested inside each other.** Evidence: `the_tree_has_the_end_tags_left_out` showed the second `td` inside the first, and the second `tr` inside that. Cause: the implied end tags ran only for the elements that close a `p`, and `tr`, `td`, `th` are not among them. Fix: they also run for `tr`, `td`, `th`; a `p` is still closed only by the blocks the standard lists. Proof: the test's outline is the standard's tree.
2. **A test expected the standard to be otherwise.** Evidence: `tags_attributes_and_references` expected `a<b</p>` to give a `b` tag. Cause: the test - the standard reads a tag's name up to a space, `/` or `>`, so it is a start tag `b<` with an attribute `p`, which the tokenizer gave. Fix: the test checks that reading and uses `<b></b>` for the rest. Proof: 11 tests pass.

3. **"/" and "." typed in the test's boot never reached the shell (open).** Evidence: `browse /www/index.html` arrived as `[shell] line: "browse wwwindexhtml"`, first typed in the boot, before the input method or any new program ran; at the boot's end `echo a/b.c` arrives as `echo abc`. On the host, the display's keyboard (`input::keyboard`) gives "/" and "." for those keys, also after Ctrl+Space; other GUI boots type them (`edit64-test`'s `view pics/pic.jpg`). Cause: not found tonight - something in this second boot on gui64's disk, between QEMU and the shell. Fix for now: `browse DIR` opens `DIR/index.html` and the test types `browse www`. The boot reports where "echo a/b.c" goes (a FINDING line) until the cause is found. Proof: the browse checks pass; the finding is printed.
4. **`libc/Cargo.lock` was not committed with the new `html` crate.**
   - **Evidence:** Track D's ready-check, 2026-12-10: "libc/Cargo.lock is not in step with its Cargo.toml". A build had to write the lock, leaving the tree changed, and merge-item.py merges nothing in that state.
   - **Cause:** libc's lock covers the workspace's crates, and this branch added `html`. Each build here wrote its entry, and I restored the file every time (`git checkout -- libc/Cargo.lock`), taking a lock this branch's own crate had changed for drift.
   - **Fix:** `cargo metadata --offline` in `libc/`, and the lock committed, then merged forward through the branches stacked on this one.
   - **Proof:** ready-check's lock check passes here and on every branch after it.

## What is left

- **The lost "/" and "." of bug 3:** find where they go (the display's key path logged for that boot, then the terminal's).

- **NetSurf, ported** (docs/browser.md's order); this reader stays for the system's own pages.
- **HTTP** when the network service offers it (K228); then `https:` through TheTaaJ's TLS.
- **Pictures** through the `image` crate; **CSS** (at least colours, `display`, margins); forms; the adoption agency.
- **Wide characters measured by the font** (CJK takes two cells); Shift+Tab (the toolkit's key reader has no back-tab).

## Testing note

- Host: `cd html && cargo test` (11): the tokenizer on attributes and references, raw text, broken input never a panic, the implied end tags, end tags closing what is inside, the site's front page (its links, its heading, its five bullets, its `pre`), narrower is taller, the about page's table rows, collapsing margins, resolving links inside the site. Added to `kernel64-test`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test`'s disk has the site (`put-site`); `browse www` (the directory's index.html), Tab and Enter on the https link (`is off this machine`), Tab and Enter on `/about/` (`following /about/ to /www/about/index.html`, the about page laid out), Backspace (`back to /www/index.html`). `aarch64-gui-test` and `kernel64-test` passed on the whole stack.
