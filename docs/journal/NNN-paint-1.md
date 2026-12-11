# paint-1: a drawing program (K236)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). Stacked on `video-1`. Boot tests: for a night test.*

## What was missing

K236 asks for more applications. TheTaaJ could show a picture (`view`) but not make one, and the image crate could read PNG and JPEG but not write either. Every branch on origin, the mailbox and docs/items were searched first: there was no drawing program and no PNG or DEFLATE encoder.

The coordinator agreed to `paint-1` with these conditions:
- the canvas size is capped;
- the PNG encoder round-trips through our decoder in host tests, and is fuzzed (random pictures encoded, decoded, compared);
- opening a PNG uses the decoder's existing limits;
- saving goes through the file chooser the other apps use, never a raw path from outside;
- undo has a bounded history.

There is no file chooser: none of the applications has one (`gui/`, `user/` and the app guide were searched). The coordinator's decision: paint-1 saves to the file named on its command line, as `edit` does, and a file chooser for every application is an item of its own, **K279**, added to the desktop lane. Saving must not remove the old file and then rename the new one; it writes beside the file and renames over it in one step, if the file system's rename replaces atomically (it does: below).

## What changed

- **`image::deflate`** (new): DEFLATE compression and its zlib stream.
  - One final block with the fixed Huffman codes. Greedy LZ77: at each byte, the last place its next three bytes were seen (a hash table of 32768 places, no chains) is tried within the 32 KiB window; a match of 3 to 258 bytes is written as a length and a distance.
  - The length and distance tables are `inflate`'s own, shared (`pub(crate)`), so the two cannot disagree.
  - Not zlib's ratio, but short: a painted picture is mostly runs of one colour, which this makes a few bytes a row.
- **`image::png::encode`** (new): a `Picture` as a PNG file.
  - 8 bits a sample, not interlaced. RGB (colour type 2) when every pixel is opaque, else RGBA (6).
  - Each row gets the filter (None, Sub, Up, Average or Paeth) whose bytes are smallest taken as signed: the usual guess at what compresses best.
  - The IDAT data is split into 64 KiB chunks, as most writers do.
  - `png::crc32` now uses a table made at compile time, a byte at a time. It was bit by bit, since chunks being read were small; a saved picture's IDAT is megabytes. The decoder uses the same function, and its tests (every chunk's CRC checked) pass unchanged.
- **`gui::canvas`** (new, host-tested): the drawing program's picture, with no window in it.
  - **Bounded:** at most 1920x1200 pixels (`PIXELS_MAX`) and 4096 a side. A picture opened bigger is refused, not made smaller: saving it would lose what was there.
  - **The brush** is round, radius 0 to 32 (`RADIUS_MAX`). `to` puts a dab at every pixel along the line from the last point, so a fast drag (one pointer event 60 pixels on) leaves no gaps.
  - **Undo** keeps, for each stroke, only the rectangle it changed, as it was before. At most 64 strokes (`UNDO_STEPS`) and 16 MiB (`UNDO_BYTES`); the oldest are dropped first. A step bigger than 16 MiB by itself empties the history (none can be with these limits: a whole 1920x1200 canvas is 9.2 MB).
  - While the button is down, the stroke holds one copy of the canvas as it was, to save the rectangle from when it ends: one copy, let go at once.
  - Delete makes the canvas white as one undoable step (`clear`).
- **`paint`** (new, `APP_PROGRAMS`, `paint.manifest`: windows, files, tmp, mnt).
  - `paint FILE.png [WIDTHxHEIGHT]`: FILE is read if it is there (at most 32 MiB, `image::png::decode` with `Limits::default()`, then `Canvas::open`'s limits), else a new white canvas, 640x400 or the size given. A name not ending in `.png` is refused: it saves PNG.
  - The bar at the top: eight colours (clicked, or keys 1 to 8) and the brush's size. The left button paints; `[` and `]` change the brush; Ctrl+Z undoes; Ctrl+S saves; the arrows move round a canvas bigger than the window (at most 800x520 of it shown).
  - **Saving:** encoded, written to `FILE.saving`, then renamed over FILE. See "Why the save is safe".
  - **Closing** (Escape or the close box) with changes not saved warns the first time and closes the second.
  - **The log**, for tests: `[paint] FILE: WxH (new)` or `(opened)`, `saved FILE: N bytes`, `undone` / `nothing to undo`, `closed: N strokes kept for undo` (the count tells one closing from the next).
- **`fuzz/src/bin/png_encode.rs`** (new target): a picture made from the input - its size from the first two bytes (up to 256x64), opaque or not from the third, its pixels from the rest, repeated so short inputs give long runs - encoded, decoded with the decoder, and compared; any difference panics. Then the raw input alone through `deflate::zlib` and back through `inflate::zlib`.
- **`paint64-test`** (new boot test, `kernel/kernel64/scripts/paint-test.sh`, in `TEST64_PARTS`). See the Testing note.
- **K279** (new item, `docs/items/era-19.md`, the desktop lane): a file chooser for every application.

### Why the save is safe

- **Writes are durable when answered:** the file service commits every write, flushing the disk's cache, before it answers (TaajFS's `Volume::commit`; libc's `fsync` relies on the same and has nothing left to do). So once `write` of `FILE.saving` returns, it is on the medium.
- **Rename replaces in one commit:** TaajFS's `Volume::rename` takes the old entry out and puts the moved one in in the same commit, "so that the name never stops being there" (its own comment), and frees the old file's blocks. Tests: `a_rename_replaces_what_unix_lets_it` (taajfs) and `a_rename_replaces_a_file_on_a_disk` (the file server, through a remount). FAT and `/tmp` replace too (`renames_replace_as_posix_says`, `a_rename_replaces_a_file_in_memory`), though FAT promises nothing across a crash.
- So a crash at any point leaves the old picture or the new one under FILE. At worst a `FILE.saving` is left beside it.
- **Two comments say otherwise, and are out of date** (not this lane's files, so not changed here; told to the coordinator): `Volume::rename`'s doc comment still says "Refused: a `to` that already names something (nothing is ever replaced by a move - remove it first)", and `taaj::files::Files::rename`'s says "Refused if `to` already names something". The code below both replaces, as POSIX does.

## Bugs

None found. The first version of `save` removed FILE and then renamed `FILE.saving` to it, because `Files::rename`'s comment said a rename never replaces. The coordinator pointed out that a crash between the two loses the picture, before it was ever booted. The code was read: the rename does replace, in one commit, so the remove was dropped (above).

## Limits

- **The file named on the command line only:** no "save as" and no file chooser until K279.
- **Compression** is a single block of fixed codes and greedy matching: on photographs it will be well behind zlib's best (not measured). A painted picture is mostly runs, which it makes small (a white 1024x768 canvas with a line across: under 40 KB, tested).
- **No transparency to paint with:** the colours are opaque. A PNG with transparency opened keeps it where not painted over, and is saved as RGBA.
- **No zoom, no shapes, no fill, no text:** a brush and undo. Redo is not there either.
- **While painting** one extra copy of the canvas is held (9.2 MB at the most), for the undo rectangle.

## Testing note

- **Host:**
  - `image`, 24 tests (4 new):
    - `deflate`: what is written inflates to what was given - empty, one byte, repeats, one run of 1000 (distance 1, lengths of 258), 100000 bytes of few symbols, and every length from 3 to 258; and a flat 2.3 MB is made smaller than 1%;
    - `png`: random pictures of 1x1, 1x9, 9x1, 37x29, 64x64 and 300x7, opaque and not, three seeds each, decode to the same picture, with colour type 2 or 6 as they should; every test PNG of the crate decoded, encoded and decoded again, the same; a painted 1024x768 is under 40 KB, and 512x512 of noise is split into several IDAT chunks and still decodes.
  - `gui`, 187 tests, 6 of them the canvas's: the limits (1920x1200 and one row more, 0, 4097 a side, wrong pixel counts); a stroke with a 60-pixel jump has no gap and undo takes it back exactly; the brush is round and clipped at the edges, off the canvas paints nothing and adds no step, a radius of 1000 is 32; undo in order, and past 64 steps the oldest go (the 10 oldest dots stay after undoing all); two 9.2 MB clears keep only one step within 16 MiB; saving clears "changed" and undo sets it again.
  - The test's own PNG reader (Python's zlib and the five filters, in `paint-test.sh`) was run on the host against a 640x400 picture `png::encode` wrote: it read it exactly.
  - `make user64 unsafe-check`, lanes-check.
- **Fuzzing** (`tools/fuzz.sh run 600 png_encode png`, `FUZZ_JOBS=2`): `png_encode` 600 s, coverage 310, corpus 489, no crash and no difference; `png` 600 s, coverage 542, corpus 249, no crash.
- **For the night test: `paint64-test`** (new, in `TEST64_PARTS`; written, not booted - development only). It puts `paint` on a 16 MiB test disk (`make-test-disk`'s third argument), boots, types `display accel 0` (so the mouse lands to the pixel), then `paint pic.png &`, and with the PS/2 mouse:
  - drags a stroke from (450, 380) to (580, 380) in black, then one from (450, 420) to (580, 420) in red (key 3) - inside a 640x400 canvas wherever its window is put;
  - Ctrl+Z, Ctrl+S, Escape; then `paint pic.png &` again and Escape.
  - The log must say: `pic.png: 640x400 (new)`; the display's `left button at (450, 380)` and `(450, 420)`; `undone`; `saved pic.png: N bytes`; `pic.png: 640x400 (opened)`; `closed: 1 strokes kept for undo` and `closed: 0 strokes kept for undo`; and no kernel panic.
  - Then `pic.png` is taken off the disk and read on the host with Python's zlib (not TheTaaJ's decoder, which would agree with its own encoder): every CRC right, 640x400 RGB, only black and white in it (the red stroke undone), and a black run of 120 pixels or more (the first stroke, 130 across). No `pic.png.saving` may be left.
