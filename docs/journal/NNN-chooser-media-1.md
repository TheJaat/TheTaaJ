# NNN - chooser-media-1: `player` and `video` through the file chooser (K279's rest)

Branch `chooser-media-1`, MaK-WSL/desktop (Track F), stacked on
`chooser-view-1`. TheKernel branch `chooser-media-1`.

## What was missing

`player FILE` and `video FILE` took a path and had the file service to
open it with. They were the last applications in K279's list (after
`paint` in chooser-1, `view` in chooser-view-1, and Track B's `edit` in
chooser-edit-1) still without a way to be given only the file the user
picked.

Searched first: no other branch moves `player` or `video` (all of
`origin/*`, the mailbox).

## What changed

- `taaj::chosen` (new, outside the toolkit's locked interface): `open_one`
  asks the chooser for a file to open and waits for its answer, letting
  the window's other events go (its close box is a cancel);
  `read_whole` reads a handed-out file whole, up to a limit, through its
  own handle; `said` names a status for the log. `view` and `paint` now
  use `read_whole` in place of their own copies.
- `player` with no FILE opens its window, asks for a sound ("Play a
  sound"), reads the file it is given whole (at most 32 MiB, as before)
  and plays it in that window. `player FILE` is unchanged, the sound card
  still looked for before its window opens.
- `video` with no FILE opens a small window (160x90) to ask for a film
  ("Play a film"), then closes it once the chooser has answered and plays
  in a window of the film's size, as with FILE. An open needs nothing
  more of the window that asked (only a save waits for Done).
- Either one cancelled (or refused, or failed) ends, saying so in the
  log: `the chooser: cancelled`.

**The handle and `video`'s jumps** (the coordinator's question). `video`
never reads a film whole: `image::avi` reads the headers, the index at
the end, then each chunk where the index says, and Left and Right jump
by the index. The chooser's handle is a channel to the file opened to
read, and `File::read_at` sends the offset with every READ; the file
service's node for an opened file reads `store.read(name, offset)` - no
place is kept on the channel, so reads at any offset in any order work
the same as on a file `video` opened itself. New host test
`fileserver::nodes::tests::a_file_opened_to_read_is_read_at_any_offset_in_any_order`:
a 9000-byte file opened to read, read at 8990, 0, 4096, 17, 8999, 4000
and 9000 (the end: nothing) in that order, each the right bytes; a WRITE
through it refused.

## Bugs

None found in this step.

## Limits

- No `o` for another file in `player` or `video` (as `view` has): start
  it again.
- `video`'s asking window shows nothing and closes when the film's own
  window opens: a window that flashes for the time it takes to choose.
- Their manifests still give the files, for `player FILE` and `video
  FILE`; started without FILE they use none (as `view` and `paint`).
- `player` reads the whole file through the handle, a message's worth at
  a time (no memory-object read for a handed-out file yet): a large WAV
  takes longer to start than with FILE.

## Testing note

- Host: `fileserver` 90 (the new any-offset test with them),
  `make user64 unsafe-check`, lanes-check.
- Boot (written, for the night run): `chooser-media64-test` in test64
  (`chooser-media-test.sh`, a PC with the HD Audio card): `player`, then
  `tone.wav` picked in the chooser - read and played to the end;
  `video`, `test-clip.avi` picked - its headers read and all 30 frames
  gone through (shown or passed over) through the chooser's handle; a
  third request cancelled ends `video`. The sound is not measured here:
  `audio64-test` and `video64-test` measure `player FILE` and `video
  FILE`.
- **For whoever merges with `chooser-edit-1`:** K279's row, its lanes
  line and chapter 15's "A file chooser, in brief" are changed on both
  sides - keep both.
