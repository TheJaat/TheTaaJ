# NNN - chooser-view-1: `view` through the file chooser (K279's rest)

Branch `chooser-view-1`, MaK-WSL/desktop (Track F), stacked on
`chooser-1`. TheKernel branch `chooser-view-1`.

## What was missing

`view FILE` took a path and was given every file it could read (its
manifest: `files`, `tmp` and `mnt`, read-only). K279 moves each
application onto the file chooser (chooser-1), so that it is given only
the file the user picked; `view` is in this lane's part of it (`edit` is
Track B's `chooser-edit-1`; `video` and `player` are still to do).

Searched first: no other branch moves `view` (all of `origin/*`, the
mailbox).

## What changed

- `view` with no FILE opens its window (800x560, the biggest it opens)
  and asks the chooser for a picture at once (`App::choose_open`). It
  calls nothing in the file service: the picture is the one file the
  chooser gives it, open only to read, read whole through that handle
  (at most 16 MiB, as before) and decoded as before.
- `o` asks for another picture, with FILE or without; the window's title
  follows the picture. Cancelled with a picture shown, nothing changes;
  cancelled (or refused, or failed) before any picture was shown, `view`
  ends - there is nothing for its window to show.
- `view FILE` is unchanged: the same window size, keys and log lines
  (edit-test.sh still checks it).
- `chooser-view64-test` in test64 (`chooser-view-test.sh`, written, not
  booted): the host puts a 64x48 PNG on the disk; `view`, then typing
  `pic.png` in the chooser and Enter, shows it; `o` and Escape keep it;
  `q` closes; `view` and Escape at once ends `view`.

## Bugs

None found in this step. (The two fixes the coordinator asked for first
are on `chooser-1`, its journal's bugs 6 and 7.)

## Limits

- Without FILE the window is always 800x560: a picture is fitted to it,
  not the window to the picture (the window is opened before the
  picture is known; `view` does not resize it afterwards).
- The manifest still gives `view` the read-only files, for `view FILE`;
  started without FILE it uses none of them. Starting a program with
  fewer handles than its manifest lists, by how it is started, is not
  built.
- Fonts: without the files `view` cannot load the toolkit's glyphs and
  uses the built-in ones; it draws no text of its own, so nothing shows
  the difference.

## Testing note

- Host: nothing new to test on the host - `view`'s change is the window
  and the chooser's answer (gui::chooser and the protocol are chooser-1's
  tests). `make user64 unsafe-check`, lanes-check.
- Boot (written, for the night run): `chooser-view64-test`.
- **For whoever merges with `chooser-edit-1`:** both branches change
  K279's row in `docs/items/era-19.md`, its line in `docs/lanes.md`, and
  chapter 15's "A file chooser, in brief" - keep both branches' words.
